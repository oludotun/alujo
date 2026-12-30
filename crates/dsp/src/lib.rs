//! Arithmetic shared by the native audio engine.
pub mod math;
pub mod random;
// Only these two modules access CPU registers and architecture intrinsics.
#[allow(unsafe_code)]
pub mod environment;
#[allow(unsafe_code)]
pub mod simd;
