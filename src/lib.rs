//! AURA — Adaptive Uncompressed-fidelity Reference Audio.
//! Zero-compromise, 100% bit-exact lossless audio codec & 3D spatial object container.

pub mod bits;
pub mod blake3;
pub mod codec;
pub mod container;
pub mod demo;
pub mod dsd;
pub mod fec;
pub mod float_lift;
pub mod format;
pub mod hrtf;
pub mod metadata;
#[cfg(not(target_arch = "wasm32"))]
pub mod osc;
pub mod rans;
pub mod spatial;
#[cfg(target_arch = "wasm32")]
pub mod wasm;
#[cfg(any(target_arch = "wasm32", test))]
pub mod wasm_import;
pub mod wav;
