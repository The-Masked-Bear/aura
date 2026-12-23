# Changelog

All notable changes to AURA are documented in this file.
Format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and [Semantic Versioning](https://semver.org/).

## [0.2.0] — 2026-12-23

### Added
- **Systematic Cauchy Reed-Solomon FEC (`src/fec.rs`, `FPAR` chunk):** Optional `--parity K:P` over `GF(2^8)` (`0x11D`) self-heals up to `P` wiped/corrupted `AFRM` frames per stripe via `aura repair`, re-signs `END!`, and restores exact `BLAKE3-256` master integrity without altering audio payloads.
- **Lossless 1-bit DSD64–DSD512 codec & Sony `.dsf` I/O (`src/dsd.rs`, `DSD1` chunk):** Order-10 adaptive binary arithmetic coder (Witten-Neal-Cleary 32-bit E1/E2/E3) with stereo `L ^ R` XOR decorrelation (`dsd-encode`, `dsd-decode`).
- **Bitstream v1.1 adaptive extensions (`src/codec.rs`, 100% v1.0 backward-compatible):** Greedy spanning decorrelation tree (`EXT_TREE`) for multi-channel `5.1` / `7.1.4` / HOA layouts and transient-driven variable sub-block splitting (`EXT_SPLIT`).
- **Multi-threaded encoding & constant-RAM streaming I/O (`src/container.rs`):** `std::thread::scope` parallel frame encoding (`--threads N`, ~2.4× faster on 4 cores), streaming WAV→AURA (`encode --stream`), and constant-RAM `verify --stream`.
- **Overlap-add radix-2 FFT HRIR & `.ahri` bank loader (`src/hrtf.rs`):** 252-direction analytical/parametric pinna + head-shadow HRIR bank (plus loader for external measured `.ahri` banks) and listener head-pose rotation (`--fft-hrtf --hrtf path.ahri --head-pose y,p,r`).
- **Zero-dependency OSC 1.0 UDP head-tracking & playback (`src/osc.rs`, `aura play`):** Supports `/head/pose`, `/aura/listener/ypr`, `/tracking/euler`, and `/quaternion` with live `--osc-bind` / `--stdout`.
- **Zero-dependency WebAssembly decoder (`src/wasm.rs`, 257 KB `docs/aura_decoder.wasm`):** C-ABI exports (`aura_alloc`, `aura_free`, `aura_last_error`, `aura_inspect_json`, `aura_decode_binaural_f32`, `aura_repair`) with exact `Box<[u8]>` layout safety and live drag-and-drop self-healing lab in `docs/index.html`.
- **Benchmarking vs WavPack `5.6.0 -hx` & `benches/real_bench.sh`:** Added WavPack and DSD64 comparisons to `aura bench`, plus a reusable script for real studio `.wav` folders.
- **Cross-OS release workflow (`.github/workflows/release.yml`):** Automated release build matrix (`x86_64-unknown-linux-gnu`, `aarch64-apple-darwin`, `x86_64-pc-windows-msvc`, plus `aura_decoder.wasm`).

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
