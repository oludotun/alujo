//! Arithmetic shared by the native audio engine.
pub mod math;
pub mod random;
// Only these two modules access CPU registers and architecture intrinsics.
#[allow(unsafe_code)]
pub mod environment;
#[allow(unsafe_code)]
pub mod simd;

pub type Stereo = [f32; 2];

/// F3 specifies the byte stream independently of any audio container.
pub fn pcm_hash<const CHANNELS: usize>(rate: u32, frames: &[[f32; CHANNELS]]) -> blake3::Hash {
    let mut h = blake3::Hasher::new();
    h.update(&rate.to_le_bytes());
    h.update(&(CHANNELS as u32).to_le_bytes());
    h.update(&(frames.len() as u64).to_le_bytes());
    for &s in frames.iter().flatten() {
        let value = if s == 0.0 { 0.0 } else { s };
        h.update(&value.to_le_bytes());
    }
    h.finalize()
}
