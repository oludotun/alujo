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
pub use wire::{DESCRIBE, RESTORE, SAVE};
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Descriptor {
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub version: String,
    pub params: Vec<ParamInfo>,
    pub state: bool,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParamInfo {
    pub id: u32,
    pub name: String,
    pub min: f64,
    pub max: f64,
    pub default: f64,
    pub step: f64,
}
impl Descriptor {
    pub fn valid(&self) -> bool {
        let mut ids = std::collections::BTreeSet::new();
        !self.id.is_empty()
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
                !p.path.is_absolute()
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

fn valid_events(events: &[Parameter], frames: usize, stages: usize) -> bool {
    events.len() <= MAX_EVENTS
        && events.windows(2).all(|pair| pair[0].frame <= pair[1].frame)
        && events.iter().all(|e| {
            (e.frame as usize) < frames
                && (e.stage as usize) < stages
                && e.id != u32::MAX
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
