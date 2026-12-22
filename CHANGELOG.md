# Changelog

All notable changes to AURA are documented in this file.
Format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and [Semantic Versioning](https://semver.org/).

## [0.1.0] — 2026-12-22

### Added
- Zero-dependency pure-Rust lossless audio codec and `.aura` v1.0 container engine.
- Native bit-exact support for `Int16`, `Int24`, `Int32`, `Float32`, and `Float64` PCM at arbitrary sample rates (`u32` Hz), preserving `>0 dBFS` headroom, `-0.0`, subnormals, `Inf`, and custom `NaN` payloads via IEEE-754 integer-grid lifting.
- Multi-stage lossless prediction pipeline: wasted-LSB elimination, stereo/multi-channel decorrelation (Independent, Mid/Side, Left/Side, Right/Side, integer lifting, and lag-centered ±96-sample cross-channel causal FIR), fixed polynomial (orders 0–4), windowed LPC (Levinson-Durbin & Burg up to order 32), and pure-integer causal adaptive LMS cascade.
- Context-modeled 32-bit byte-renorm rANS entropy coder (4 sub-buckets per octave + raw bypass lane) competed directly against partitioned Golomb-Rice (orders 0–6).
- Spec-exact pure-Rust BLAKE3-256 & BLAKE3-128 cryptographic hashing for per-frame bit-rot detection, per-track hashes, master verification, and whole-file footer digest.
- Chunked self-describing container supporting `AHDR`, `META`, `STEM`, `OBJD`, `OBJM`, `DRCP`, `CHAP`, `LYRC`, `PEAK`, `ARTW`, `AFRM`, `SEEK`, and `END!`.
- Non-destructive 3D spatial renderer supporting analytical spherical-head binaural HRTF (ITD + ILD + rear pinna + early reflections), Stereo, Surround 5.1, and Immersive 7.1.4 panning, interactive stem solo/mute/gain, and `reference` / `cinema` / `night` DRC profiles.
- Full CLI (`encode`, `decode`, `verify`, `info`, `seek-test`, `demo-scene`, `render`, `bench`) and WAV/`WAVE_FORMAT_EXTENSIBLE`/RF64 I/O.
- Verified suite of 10 unit tests and 6 integration tests plus interactive browser preview (`docs/index.html`).
