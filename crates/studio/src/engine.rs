//! Deterministic headless project renderer.
use crate::{Error, Result, model::*};
use alujo_kernel::Stereo;
use std::path::Path;
mod dsp;
pub struct Render {
    pub master: Vec<Stereo>,
    pub stems: Map<Vec<Stereo>>,
    pub dry: Map<Vec<Stereo>>,
}
pub fn presets() -> Vec<String> {
    ["", "bright ", "dark ", "soft "]
        .into_iter()
        .flat_map(|flavour| {
            [
                "bass", "lead", "pad", "pluck", "keys", "organ", "bell", "brass", "string", "flute",
            ]
            .into_iter()
            .map(move |voice| format!("{flavour}{voice}"))
        })
        .collect()
}
pub fn kits() -> Vec<String> {
    ["studio", "electro", "room", "tape", "metal"]
        .map(str::to_string)
        .to_vec()
}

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
mod fx;
mod graph;
mod synth;
pub use graph::Graph;

#[cfg(test)]
mod tests;
