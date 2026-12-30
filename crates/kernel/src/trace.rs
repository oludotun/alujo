//! State is captured on replay for one selected node, avoiding a multi-GB trace.
use std::io::{self, BufRead, Write};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Target {
    pub block: usize,
    pub node: usize,
}

#[derive(Default)]
pub struct Trace {
    pub enabled: bool,
    pub target: Option<Target>,
    pub dump: Option<String>,
    pub hashes: Vec<blake3::Hash>,
}
impl Trace {
    pub fn capture(&mut self, block: usize, node: usize, describe: impl FnOnce() -> String) {
        if self.target == Some(Target { block, node }) {
            self.dump = Some(describe());
        }
    }
    pub fn record(&mut self, samples: impl Iterator<Item = f32>) {
        if self.enabled {
            let mut h = blake3::Hasher::new();
            for sample in samples {
                h.update(&sample.to_le_bytes());
            }
            self.hashes.push(h.finalize());
        }
    }
    pub fn write(&self, mut writer: impl Write, nodes: usize) -> io::Result<()> {
        for (i, h) in self.hashes.iter().enumerate() {
            writeln!(writer, "{} {} {}", i / nodes, i % nodes, h)?;
        }
        writer.flush()
    }
}

pub fn compare(a: impl BufRead, b: impl BufRead) -> io::Result<Option<Target>> {
    let (mut a, mut b) = (a.lines(), b.lines());
    loop {
        let (left, right) = (a.next().transpose()?, b.next().transpose()?);
        if left != right {
            let line = left.or(right).unwrap();
            let mut fields = line.split_whitespace();
            let mut read = || {
                fields
                    .next()
                    .and_then(|v| v.parse().ok())
                    .ok_or(io::Error::other("invalid trace"))
            };
            return Ok(Some(Target {
                block: read()?,
                node: read()?,
            }));
        }
        if left.is_none() {
            return Ok(None);
        }
    }
}
