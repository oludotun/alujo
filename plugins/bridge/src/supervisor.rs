//! One outstanding request per process. All waits, launches and teardown
//! belong on engine worker/control threads, never on the audio callback.
// Control, worker and test deadlines are outside the deterministic graph.
#![allow(clippy::disallowed_methods, clippy::disallowed_types)]
use crate::{MAX_EVENTS, Parameter, Plan, invalid, platform::Channel, wire::*};
#[cfg(all(test, windows))]
#[path = "endurance.rs"]
mod endurance;
use std::{
    io,
    path::{Path, PathBuf},
    process::Child,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Direct,
    Buffered,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Ready,
    Priming,
    Processed,
    Missed(u8),
    Suspended,
    Crashed,
    InvalidReply,
}

struct Session {
    child: Child,
    channel: Channel,
    seq: u32,
    pending: bool,
    stale: bool,
}

impl Session {
    fn start(exe: &Path, plan: &Plan, limit: Duration) -> io::Result<Self> {
        let mut nonce = [0; 16];
        getrandom::fill(&mut nonce).map_err(|_| io::Error::other("no session entropy"))?;
        let key = format!("{:032x}", u128::from_le_bytes(nonce));
        let mut channel = Channel::open(&key, None)?;
        channel.hello(plan)?;
        let child = channel.launch(exe, &key)?;
        let mut s = Self {
            child,
            channel,
            seq: 1,
            pending: true,
            stale: false,
        };
        s.channel.notify()?;
        if !s.channel.wait(Some(&s.child), limit)? {
            return Err(io::ErrorKind::TimedOut.into());
        }
        s.channel.check_ready()?;
        s.pending = false;
        Ok(s)
    }
    fn submit(&mut self, p: &Plan, input: &[f32], events: &[Parameter]) -> io::Result<()> {
        debug_assert!(!self.pending);
        self.seq = next(self.seq);
        self.channel.send(REQUEST, self.seq, p, input, events)?;
        self.pending = true;
        self.channel.notify()
    }
    fn receive(
        &mut self,
        limit: Duration,
        p: &Plan,
        out: &mut [f32],
        params: &mut Vec<Parameter>,
    ) -> io::Result<bool> {
        if !self.channel.wait(Some(&self.child), limit)? {
            return Ok(false);
        }
        self.pending = false;
        self.channel.receive(RESPONSE, self.seq, p, out, params)
    }
    fn close(&mut self) -> io::Result<()> {
        if self.child.try_wait()?.is_some() {
            return Ok(());
        }
        if !self.pending {
            self.channel.stop(next(self.seq));
            if self.channel.notify().is_ok() {
                let start = Instant::now();
                while start.elapsed() < Duration::from_millis(250) {
                    if let Some(status) = self.child.try_wait()? {
                        return if status.success() {
                            Ok(())
                        } else {
                            Err(io::ErrorKind::BrokenPipe.into())
                        };
                    }
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
        }
        let _ = self.child.kill();
        self.child.wait()?;
        Err(io::ErrorKind::TimedOut.into())
    }
}
impl Drop for Session {
    fn drop(&mut self) {
        let _ = self.close();
    }
}

pub struct Host {
    exe: PathBuf,
    pub(crate) plan: Plan,
    session: Option<Session>,
    pub(crate) mode: Mode,
    last: Vec<f32>,
    returned: Vec<Parameter>,
    status: Status,
    misses: u8,
    crashes: u8,
    checkpoint: Option<Vec<u8>>,
}

impl Host {
    pub fn start(exe: &Path, plan: Plan, mode: Mode, timeout: Duration) -> io::Result<Self> {
        plan.validate()?;
        let exe = exe.canonicalize()?;
        let session = Session::start(&exe, &plan, timeout)?;
        Ok(Self {
            exe,
            last: vec![0.; plan.channels],
            plan,
            session: Some(session),
            mode,
            returned: Vec::with_capacity(MAX_EVENTS),
            status: Status::Ready,
            misses: 0,
            crashes: 0,
            checkpoint: None,
        })
    }
    fn control(&mut self, kind: u32, data: &[u8], timeout: Duration) -> io::Result<Vec<u8>> {
        let s = self.session.as_mut().ok_or(io::ErrorKind::BrokenPipe)?;
        if s.pending || (kind < RESTORE_STAGE && self.plan.chain.len() != 1) {
            return Err(invalid("requires idle single host"));
        }
        let seq = next(s.seq);
        s.channel.put_blob(REQUEST, seq, kind, data)?;
        s.pending = true;
        s.seq = seq;
        let result = (|| {
            s.channel.notify()?;
            if !s.channel.wait(Some(&s.child), timeout)? {
                return Err(io::ErrorKind::TimedOut.into());
            }
            let reply = s.channel.blob(RESPONSE, seq, kind)?;
            s.pending = false;
            Ok(reply)
        })();
        if result.is_err() {
            self.session.take();
            self.status = Status::Crashed;
        }
        result
    }
    pub fn scan(exe: &Path, path: &Path) -> io::Result<Vec<crate::Descriptor>> {
        let deadline = Instant::now() + Duration::from_secs(30);
        let plan = Plan {
            rate: 48000,
            frames: 128,
            channels: 2,
            chain: vec![crate::Plugin {
                bus: 0,
                expected_latency: None,
                path: path.into(),
                id: crate::SCAN.into(),
            }],
        };
        let mut host = Self::start(exe, plan, Mode::Direct, Duration::from_secs(30))?;
        let data = host.control(
            DESCRIBE,
            &[],
            deadline.saturating_duration_since(Instant::now()),
        )?;
        let list: Vec<crate::Descriptor> = serde_json::from_slice(&data)?;
        let mut ids = std::collections::BTreeSet::new();
        if list.is_empty()
            || list.len() > 4096
            || !list.iter().all(|d| d.valid() && ids.insert(&d.id))
        {
            return Err(invalid("no compatible stereo effects or invalid metadata"));
        }
        host.close()?;
        Ok(list)
    }
    /// Restore a single stage during construction of a grouped live chain.
    pub fn restore_stage(&mut self, index: usize, bytes: &[u8]) -> io::Result<()> {
        if index >= self.plan.chain.len() {
            return Err(invalid("invalid stage"));
        }
        self.control(RESTORE_STAGE + index as u32, bytes, Duration::from_secs(5))?;
        Ok(())
    }
    pub fn editor(&mut self) -> io::Result<Vec<(u32, f64)>> {
        let replies = self.control(EDITOR, &[], Duration::from_secs(1800))?;
        Ok(serde_json::from_slice(&replies)?)
    }
    pub fn save(&mut self) -> io::Result<Vec<u8>> {
        let bytes = self.control(SAVE, &[], Duration::from_secs(5))?;
        self.checkpoint = Some(bytes.clone());
        Ok(bytes)
    }
    pub fn restore(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.control(RESTORE, bytes, Duration::from_secs(5))?;
        self.checkpoint = Some(bytes.to_vec());
        Ok(())
    }
    /// Move a new direct host onto a dedicated worker and obtain a
    /// nonblocking one-period endpoint for the device callback.
    pub fn into_buffered(self) -> io::Result<(crate::Control, crate::Port)> {
        crate::buffered::attach(self)
    }
    pub fn status(&self) -> Status {
        self.status
    }
    pub fn pid(&self) -> Option<u32> {
        self.session.as_ref().map(|s| s.child.id())
    }
    pub fn parameters(&self) -> &[Parameter] {
        &self.returned
    }
    pub fn latency_frames(&self) -> usize {
        if self.mode == Mode::Buffered {
            self.plan.frames
        } else {
            0
        }
    }

    /// Execute on a worker. Supply the absolute playout cutoff. The worker
    /// may wake late, but a late block is never accepted as current audio.
    pub fn process(
        &mut self,
        input: &[f32],
        params: &[Parameter],
        output: &mut [f32],
        deadline: Instant,
    ) -> io::Result<Status> {
        output.fill(0.);
        self.returned.clear();
        self.plan.check(input, params)?;
        if output.len() != self.plan.samples() {
            return Err(invalid("wrong output length"));
        }
        if matches!(
            self.status,
            Status::Suspended | Status::InvalidReply | Status::Crashed
        ) {
            return Ok(self.status);
        }
        let result = self.exchange(input, params, output, deadline);
        match result {
            Ok(Status::Processed) => {
                for (prev, channel) in self
                    .last
                    .iter_mut()
                    .zip(output.chunks_exact(self.plan.frames))
                {
                    *prev = channel[self.plan.frames - 1];
                }
                self.crashes = 0;
                self.misses = 0;
                self.status = Status::Processed;
            }
            Ok(Status::Priming) => self.status = Status::Priming,
            other => {
                self.returned.clear();
                crate::fade(&mut self.last, output, self.plan.frames);
                self.status = if let Err(e) = other {
                    self.crashes = self.crashes.saturating_add(1);
                    if e.kind() == io::ErrorKind::InvalidData {
                        Status::InvalidReply
                    } else {
                        Status::Crashed
                    }
                } else {
                    self.misses += 1;
                    if self.misses >= 8 {
                        Status::Suspended
                    } else {
                        Status::Missed(self.misses)
                    }
                };
            }
        }
        Ok(self.status)
    }

    fn exchange(
        &mut self,
        input: &[f32],
        events: &[Parameter],
        out: &mut [f32],
        deadline: Instant,
    ) -> io::Result<Status> {
        let s = self.session.as_mut().ok_or(io::ErrorKind::BrokenPipe)?;
        let missed = Status::Missed(0);
        if s.stale {
            // Do not touch an in-flight request. Drain its eventual result
            // once, into local scratch, and never reuse its samples/events.
            if !s.receive(Duration::ZERO, &self.plan, out, &mut self.returned)? {
                return Ok(missed);
            }
            s.stale = false;
            out.fill(0.);
            self.returned.clear();
        }
        if !s.pending {
            if Instant::now() >= deadline {
                return Ok(missed);
            }
            s.submit(&self.plan, input, events)?;
            if self.mode == Mode::Buffered {
                return Ok(Status::Priming);
            }
        }
        if !s.receive(
            deadline.saturating_duration_since(Instant::now()),
            &self.plan,
            out,
            &mut self.returned,
        )? {
            s.stale = true;
            return Ok(missed);
        }
        if Instant::now() > deadline {
            return Ok(missed);
        }
        if self.mode == Mode::Buffered {
            s.submit(&self.plan, input, events)?;
        }
        Ok(Status::Processed)
    }

    /// Call on a control thread. A successful audio return breaks a crash
    /// streak. After three consecutive faults a user action is required.
    pub fn restart(&mut self, manual: bool, timeout: Duration) -> io::Result<()> {
        if self.crashes >= 3 && !manual {
            return Err(io::Error::other("automatic restart limit reached"));
        }
        if manual {
            self.crashes = 0
        }
        self.session.take();
        self.last.fill(0.);
        self.returned.clear();
        self.misses = 0;
        self.status = Status::Crashed;
        match Session::start(&self.exe, &self.plan, timeout) {
            Ok(s) => {
                self.session = Some(s);
                if let Some(bytes) = self.checkpoint.take() {
                    let r = self.control(RESTORE, &bytes, timeout);
                    self.checkpoint = Some(bytes);
                    if let Err(e) = r {
                        self.crashes = self.crashes.saturating_add(1);
                        return Err(e);
                    }
                }
                self.status = Status::Ready;
                Ok(())
            }
            Err(e) => {
                self.crashes = self.crashes.saturating_add(1);
                Err(e)
            }
        }
    }
    pub fn close(mut self) -> io::Result<()> {
        if let Some(mut s) = self.session.take() {
            if s.pending && !s.stale {
                let mut scratch = vec![0.; self.plan.samples()];
                let _ = s.receive(
                    Duration::from_millis(200),
                    &self.plan,
                    &mut scratch,
                    &mut self.returned,
                )?;
            }
            s.close()?;
        }
        Ok(())
    }
}
