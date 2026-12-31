//! Deterministic headless project renderer.
use crate::Stereo;
use crate::{Error, Result, model::*};
use alujo_devices::{dsp, fx, synth};
use std::path::Path;
pub struct Render {
    pub master: Vec<Stereo>,
    pub stems: Map<Vec<Stereo>>,
    pub dry: Map<Vec<Stereo>>,
}
pub use alujo_devices::fx::{Fx as MonitorEffect, latency as insert_latency};
pub use alujo_devices::{has_preset, kits, presets};
pub fn render(project: &Project, root: &Path, stems: bool) -> Result<Render> {
    Graph::compile(project, root, stems)?.finish()
}
/// Preview a tick range after four bars of warm-up. This is approximate
/// and must not be used to create or verify an exact export receipt.
pub fn render_quick(
    project: &Project,
    root: &Path,
    stems: bool,
    range: [i64; 2],
) -> Result<Render> {
    Graph::compile_window(project, root, stems, Some(range))?.finish()
}
mod events;
mod stream;
pub use events::{ClipReader, pad_defaults};
pub use synth::synth_defaults;

mod graph;

pub use graph::{ExternalInsert, Graph, Live, Monitor};

#[cfg(test)]
mod tests;
