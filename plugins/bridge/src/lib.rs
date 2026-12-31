//! Plugin IPC. Only the worker owns a bridge. Never call it on a device callback.
#![deny(unsafe_code)]
use serde::{Deserialize, Serialize};
use std::{io, path::PathBuf};

mod buffered;
#[allow(unsafe_code)]
#[cfg_attr(windows, path = "windows.rs")]
#[cfg_attr(unix, path = "unix.rs")]
mod platform;
mod wire;
pub use buffered::{Control, Port};
mod server;
mod supervisor;

pub use server::{Processor, serve};
pub use supervisor::{Host, Mode, Status};

fn invalid(reason: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, reason)
}

pub const MAX_FRAMES: usize = 4096;
pub const MAX_CHANNELS: usize = 64;
pub const MAX_STATE: usize = 1024 * 1024;
pub const SCAN: &str = "@alujo.scan";
pub use wire::{DESCRIBE, EDITOR, RESTORE, RESTORE_STAGE, SAVE};
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Descriptor {
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub version: String,
    pub params: Vec<ParamInfo>,
    pub state: bool,
    #[serde(default)]
    pub instrument: bool,
    #[serde(default)]
    pub latency: u32,
    #[serde(default = "one")]
    pub outputs: usize,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParamInfo {
    pub id: u32,
    pub name: String,
    pub min: f64,
    pub max: f64,
    pub default: f64,
    pub step: f64,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub unit: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub display: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub programs: Vec<(String, f64)>,
}
fn one() -> usize {
    1
}
impl Descriptor {
    pub fn valid(&self) -> bool {
        let mut ids = std::collections::BTreeSet::new();
        self.latency <= 384000
            && (1..=32).contains(&self.outputs)
            && !self.id.is_empty()
            && self.id != SCAN
            && !self.id.contains(char::is_control)
            && self.id.len() <= 1024
            && !self.name.is_empty()
            && self.name.len() <= 1024
            && self.params.len() <= 4096
            && self.params.iter().all(|p| {
                ids.insert(p.id)
                    && p.id != u32::MAX
                    && p.name.len() <= 1024
                    && p.unit.len() <= 512
                    && p.display.len() <= 512
                    && p.programs.len() <= 1024
                    && p.programs
                        .iter()
                        .all(|(title, v)| title.len() <= 512 && (p.min..=p.max).contains(v))
                    && p.min.is_finite()
                    && p.max.is_finite()
                    && p.min < p.max
                    && (p.min..=p.max).contains(&p.default)
                    && p.step.is_finite()
                    && p.step >= 0.
            })
    }
}
pub const MAX_EVENTS: usize = 256;

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plugin {
    #[serde(default)]
    pub bus: usize,
    #[serde(default)]
    pub expected_latency: Option<u32>,
    pub path: PathBuf,
    pub id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Plan {
    pub rate: u32,
    pub frames: usize,
    pub channels: usize,
    pub chain: Vec<Plugin>,
}

impl Plan {
    pub fn validate(&self) -> io::Result<()> {
        if !(8000..=384000).contains(&self.rate)
            || !(1..=MAX_FRAMES).contains(&self.frames)
            || !(1..=MAX_CHANNELS).contains(&self.channels)
            || !(1..=100).contains(&self.chain.len())
            || self.chain.iter().any(|p| {
                p.bus >= 32
                    || !p.path.is_absolute()
                    || p.path.to_str().is_none_or(|s| s.contains('\0'))
                    || p.id.is_empty()
                    || p.id.len() > 1024
                    || p.id.contains('\0')
            })
        {
            return Err(invalid("invalid plugin layout or identity"));
        }
        Ok(())
    }
    fn samples(&self) -> usize {
        self.frames * self.channels
    }

    fn check(&self, audio: &[f32], events: &[Parameter]) -> io::Result<()> {
        if audio.len() != self.samples() || audio.iter().any(|v| !v.is_finite()) {
            return Err(invalid("wrong channel length or nonfinite audio"));
        }
        if !valid_events(events, self.frames, self.chain.len()) {
            return Err(invalid("invalid or unsorted parameter event"));
        }
        Ok(())
    }
}

/// Timestamped parameter value in the plugin's native units, addressed
/// to one member of the chain. Frame zero starts a new device block.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Parameter {
    pub stage: u32,
    pub frame: u32,
    pub id: u32,
    pub value: f64,
}

impl Parameter {
    /// The invalid parameter ID tags a compact note. All 48 payload bits
    /// are exact integers in binary64 (key, gate, velocity and note ID).
    pub fn note(frame: u32, key: u8, on: bool, velocity: f64, voice: u32) -> Self {
        let bits = u64::from(key & 127)
            | (u64::from(on) << 7)
            | (u64::from((velocity * 65535. + 0.5) as u16) << 8)
            | (u64::from(voice & 0xffffff) << 24);
        Self {
            stage: 0,
            frame,
            id: u32::MAX,
            value: bits as f64,
        }
    }
    pub fn as_note(&self) -> Option<(u8, bool, f64, u32)> {
        if self.id != u32::MAX
            || !(0.0..281474976710656.).contains(&self.value)
            || (self.value as u64) as f64 != self.value
        {
            return None;
        }
        let bits = self.value as u64;
        Some((
            (bits & 127) as u8,
            bits & 128 != 0,
            ((bits >> 8) & 65535) as f64 / 65535.,
            (bits >> 24) as u32,
        ))
    }
}
fn valid_events(events: &[Parameter], frames: usize, stages: usize) -> bool {
    events.len() <= MAX_EVENTS
        && events.windows(2).all(|pair| pair[0].frame <= pair[1].frame)
        && events.iter().all(|e| {
            (e.frame as usize) < frames
                && (e.stage as usize) < stages
                && (e.id != u32::MAX || e.as_note().is_some())
                && e.value.is_finite()
        })
}

fn fade(last: &mut [f32], out: &mut [f32], n: usize) {
    for (prev, channel) in last.iter_mut().zip(out.chunks_exact_mut(n)) {
        for (i, sample) in channel.iter_mut().enumerate() {
            *sample = *prev * ((n - 1 - i) as f32 / n as f32);
        }
        *prev = 0.;
    }
}
