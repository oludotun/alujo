//! Entrypoint for the child process. Plugin code sees only private copies.
use crate::{MAX_EVENTS, Parameter, Plan, invalid, platform::Channel, wire::*};
use std::{io, time::Duration};

pub trait Processor {
    /// Process one channel-major block in place, with sorted input and output events.
    fn render(
        &mut self,
        audio: &mut [f32],
        input: &[Parameter],
        output: &mut Vec<Parameter>,
    ) -> io::Result<()>;
    fn control(&mut self, _kind: u32, _data: &[u8]) -> io::Result<Vec<u8>> {
        Err(invalid("unsupported control"))
    }
    fn idle(&mut self) -> io::Result<()> {
        Ok(())
    }
}

pub fn serve<P: Processor>(load: impl FnOnce(&Plan) -> io::Result<P>) -> io::Result<()> {
    let mut args = std::env::args().skip(1);
    if args.next().as_deref() != Some("--session") {
        return Err(invalid("launch via the plugin bridge"));
    }
    let key = args.next().unwrap_or_default();
    let pid = args
        .next()
        .and_then(|v| v.parse::<u32>().ok())
        .filter(|&v| v != 0)
        .ok_or_else(|| invalid("invalid parent"))?;
    if key.len() != 32 || !key.bytes().all(|b| b.is_ascii_hexdigit()) || args.next().is_some() {
        return Err(invalid("invalid IPC key"));
    }
    let channel = Channel::open(&key, Some(pid))?;
    if !channel.wait(None, Duration::from_secs(10))? {
        return Err(io::ErrorKind::TimedOut.into());
    }
    let mut seq = 1;
    let result = (|| {
        let plan = channel.plan()?;
        let mut chain = load(&plan)?;
        let mut audio = vec![0.; plan.samples()];
        let mut events = Vec::with_capacity(MAX_EVENTS);
        let mut produced = Vec::with_capacity(MAX_EVENTS);
        channel.ready();
        channel.notify()?;
        loop {
            seq = next(seq);
            while !channel.wait(None, Duration::from_millis(20))? {
                chain.idle()?;
            }
            if let Some(kind) = channel.command(seq)? {
                let reply = chain.control(kind, &channel.blob(REQUEST, seq, kind)?)?;
                channel.put_blob(RESPONSE, seq, kind, &reply)?;
                channel.notify()?;
                continue;
            }
            if !channel.receive(REQUEST, seq, &plan, &mut audio, &mut events)? {
                return Ok(());
            }
            produced.clear();
            chain.render(&mut audio, &events, &mut produced)?;
            channel.send(RESPONSE, seq, &plan, &audio, &produced)?;
            channel.notify()?;
        }
    })();
    if result.is_err() {
        channel.fail(seq);
        let _ = channel.notify();
    }
    result
}
