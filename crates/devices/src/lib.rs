#[cfg(test)]
use alujo_analysis::audio;
use alujo_dsp::Stereo;
#[cfg(test)]
use alujo_model::model;
use alujo_model::model::{Device, Map};
pub mod control;
pub mod dsp;
pub mod fx;
mod patches;
pub mod synth;
pub use patches::{has_preset, presets};
pub fn kits() -> Vec<String> {
    ["studio", "electro", "room", "tape", "metal"]
        .map(str::to_string)
        .to_vec()
}
