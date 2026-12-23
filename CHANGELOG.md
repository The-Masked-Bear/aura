# Changelog

All notable changes to AURA are documented in this file.
Format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and [Semantic Versioning](https://semver.org/).

## [0.2.1] — 2026-12-23

Security, integrity, spatial rendering, and honesty audit release resolving all 13 findings (`AUR-01`–`AUR-13`) and 3 hardening notes from the v0.2.0 technical audit:

### Fixed
- **`AUR-01` Streaming block-size guard:** `encode_wav_to_aura_stream` and `aura encode` now reject `block_size` outside `16..=65536` and invalid FEC parity before entering the encode loop.
- **`AUR-02` Hostile-input bounds checks:** Added checked arithmetic and hard caps across `src/bits.rs`, `src/container.rs`, and `src/hrtf.rs` (`read_bytes`, `MAX_STRING_BYTES`, `MAX_CHUNK_BYTES`, `MAX_TRACKS`, `MAX_ITEMS`, `MAX_PEAKS`, `MAX_ARTWORK_BYTES`, `MAX_DECODE_PCM_BYTES`, duplicate `AHDR` / `track_id` rejection, monotonic `AFRM` offset checks).
- **`AUR-03` Streaming multi-track hash verification:** `verify_aura_stream` now maintains per-track `BLAKE3-256` hashers, checks exact frame coverage and `track.master_blake3`, and verifies canonical aggregate `header.master_blake3` even when `END!` is re-signed.
- **`AUR-04` HOA AmbiX downmix & explicit layout errors:** Replaced silent `Stereo` fallback with explicit 14-direction AmbiX (ACN/SN3D) decoding for `HoaOrder1` (4 ch), `HoaOrder2` (9 ch), and `HoaOrder3` (16 ch), and returned `Err` for unsupported/mismatched layouts (`Custom`).
- **`AUR-05` Real-time live OSC head-tracking:** Added `render_document_live` (`src/spatial.rs`) with continuous delay/filter/early-reflection/FFT overlap-add/DRC state and shortest-arc `lerp_angle_deg` pose interpolation; wired `aura play` to stream 512-frame blocks directly into stdout or the OS audio player's stdin while reading `OscTracker::current()` per block (plus `--hrtf path.ahri`). Rejected non-finite OSC floats.
- **`AUR-06` Strict WAV & DSF validation:** Enforced strict RIFF/RF64 sizes, `fmt_tag` (`1`, `3`, `0xFFFE` with exact PCM/IEEE-FLOAT GUIDs), `block_align == frame_bytes`, trailing partial-frame rejection, and strict DSF chunk/version/block-size validation (`MAX_DSF_BYTES = 1 GiB`).
- **`AUR-07` Hardened `SEEK` random-access slicing:** `read_seek_slice` now validates `END!` length, `SEEK` offsets, `chunk_total_len`, `AFRM` FourCC, payload length, `(track_id, sample_offset, frame_count)` match, and output bounds, with doc note clarifying full-file auth uses `verify_aura_stream` / `decode_aura`.
- **`AUR-08` HRIR `.ahri` validation & sample-rate match:** `HrirBank::load_ahri` rejects zero sample rate, out-of-range `ir_len`/`count`, `>256 MiB` files, and non-finite taps; `render_document` and `render_document_live` reject mismatched `hrtf_bank.sample_rate`.
- **`AUR-09` Bounded-RAM streaming & temp-file cleanup:** `encode_wav_to_aura_stream_with_meta` spools 32-byte `SEEK` entries to disk with a `Drop` cleanup guard; `verify_aura_stream` stream-hashes metadata/`SEEK`/unknown chunks in a fixed 64 KB buffer.
- **`AUR-10` Streaming metadata & multi-track CLI decode:** Added `encode_wav_to_aura_stream_with_meta` so `--stream --title --artist` preserves `META`; added `--track ID` (with secondary-track notice) and `--all-tracks <out_dir>` to `aura decode`.
- **`AUR-11` Website honesty labels:** Explicitly labeled hero stream as `SIMULATED VISUALIZER`, top 3D studio rack as `PROCEDURAL WEB AUDIO PREVIEW (PannerNode HRTF)`, `#wasm-lab` as `REAL COMPILED RUST WASM ENGINE`, and interactive terminal as `MOCK CLI // CANNED OUTPUT`.
- **`AUR-12` Automatic 64-bit `RF64` write:** Added `encode_wav_header` automatically emitting valid `RF64` + `ds64` headers whenever `data_len` or RIFF size exceeds `u32::MAX`.
- **`AUR-13` Real benchmark payload parsing:** Updated `benches/real_bench.sh` to parse actual WAV `data` chunk payload size (`PCM Payld`) instead of raw file size.

### Security / CI / Tests
- Scoped `release.yml` top-level permissions to `contents: read` (keeping `contents: write` strictly on `publish`).
- Added official `BLAKE3-team/BLAKE3` chunk-boundary test vectors (`1`, `1024`, `1025`, `2048`, `2049`, `4096`, `8192`) in `src/blake3.rs` plus 10 integration regression tests (`AUR-01`–`AUR-12`).
- Switched `ci.yml` macOS matrix runner to `macos-15` with `timeout-minutes: 25` to avoid `macos-latest` queue cancellations.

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
