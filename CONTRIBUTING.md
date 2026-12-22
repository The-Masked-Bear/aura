# Contributing to AURA

Thanks for your interest in advancing zero-compromise lossless audio.

## Non-Negotiable Engineering Invariants

1. **Zero Lossy Shortcuts.** No psychoacoustic discarding, forced resampling, or lossy fallback tiers anywhere in the codec core.
2. **Bit-Exact Determinism Across Architectures.** Decoder state machines and adaptive predictors (LPC, integer lifting, LMS, cross-channel FIR) must use strictly deterministic integer arithmetic (`i64` / `i128`) so x86_64, ARM64, and WASM produce identical bit patterns.
3. **Zero Unnecessary Dependencies.** Core encoding, decoding, hashing, and container parsing should stay dependency-free in pure Rust to preserve instant builds, auditability, and seamless WebAssembly portability.
4. **Honest Benchmarking.** Every compression claim must be backed by reproducible commands, raw PCM baselines, and explicit disclosure of synthetic vs. real studio masters. Do not cherry-pick trivial signals without labeling them.

## Local Checks

```bash
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --release
cargo run --release -- bench --duration 6 --level default
```

## Areas Where Contributions Shine

- WebAssembly (`wasm32-unknown-unknown`) decoder bindings for drag-and-drop `.aura` playback in browsers.
- Measured KEMAR / SOFA HRTF impulse convolution as an optional spatial renderer backend.
- Multi-channel adaptive decorrelation trees for 5.1, 7.1.4, and Higher-Order Ambisonics (HOA) beds.
- Lossless 1-bit DSD packing (DST/WavPack-style) as a native sample format extension.
- Reproducible real-world studio master benchmark corpora.
