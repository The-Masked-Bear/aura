# Architecture & Engineering Decisions

This document explains *why* AURA v0.2.0 is structured the way it is—the trade-offs considered, why naive approaches lose efficiency or bit-exactness, and how each module earns its place.

## Core Philosophy

Most audio formats compromise in one of two directions:
- **Lossy codecs** (Opus, AAC, streaming Dolby Atmos `E-AC-3 JOC`) discard perceptual energy or force sample-rate conversion (e.g., 48 kHz internal grid in Opus).
- **Classic lossless codecs** (FLAC) constrain arithmetic and framing for 1990s/2000s embedded decoders—leaving out IEEE floating-point masters, 1-bit DSD, adaptive predictors, delayed inter-channel decorrelation, multi-channel spanning trees, forward error correction, discrete 3D objects, and cryptographic frame verification.

AURA keeps **every single bit of every track untouched**, then applies deterministic integer DSP, entropy coding, and optional Reed-Solomon parity to deliver archival safety, superior compression, and browser-native WASM playback.

---

## Key Design Decisions

### 1. Zero External Crates (Pure Rust → 257 KB WASM)
Every component—`BLAKE3`, Cauchy Reed-Solomon (`GF(2^8)`), `rANS`, `LPC` / `Burg`, integer `LMS`, Order-10 binary arithmetic coding (`DSD`), radix-2 Cooley-Tukey `FFT`, `OSC 1.0` UDP parsing, `WAV`/`RF64`/`.dsf` I/O, and binaural `HRIR`/`VBAP` rendering—lives in `src/` with **zero dependencies**.
- **Result:** Reproducible offline builds, near-zero supply-chain risk, and a **257 KB** zero-dependency `wasm32-unknown-unknown` decoder (`docs/aura_decoder.wasm`) exporting `aura_alloc`, `aura_free`, `aura_last_error`, `aura_inspect_json`, `aura_decode_binaural_f32`, and `aura_repair` using exact `Box<[u8]>` layout matching.

### 2. IEEE-754 Integer-Grid Lifting (`src/float_lift.rs`)
Scans each frame for the dominant reference exponent `e_ref`, maps normal floats onto a predictable integer grid strictly with bit shifts, stores dropped mantissa bits in `low_bits`, and routes `-0.0`, subnormals, `> e_ref`, `Inf`, and custom `NaN` payloads to a sparse exception list—guaranteeing `to_bits()` identity and beating `wavpack -hx` by `-3.23%` on `+3.8 dBFS` 32-bit float / 96 kHz masters.

### 3. Lag-Centered ±96-Tap Cross-FIR, MST Tree & Sub-Block Splits (`src/codec.rs`)
- **Spaced-mic Haas FIR:** Strided cross-correlation scan across `[-96..+96]` locates acoustic arrival delay `center_lag`, fitting a compact 7–11 tap quantized FIR (`-4.64%` below `flac -8`, `-6.83%` below `wavpack -hx`).
- **Greedy Spanning Decorrelation Tree (`EXT_TREE`, v1.1):** For 3+ channel integer layouts (`5.1`, `7.1.4`, `HOA`), computes pairwise channel correlation and builds a greedy spanning tree subtracting quantized `Q8` scaled parent references before temporal prediction.
- **Transient Sub-Block Splits (`EXT_SPLIT`, v1.1):** Automatically splits blocks at energy transients so sudden drum attacks do not pollute stationary LPC windows.
- **100% backward compatible:** Gated behind `EXT_FLAG_BIT (0x80)` in the block header byte.

### 4. Deterministic Integer LMS + 4-Subbucket rANS vs. Rice (`src/rans.rs`)
Both encoder and decoder execute strictly integer `i64`/`i128` causal LMS updates (`i64` fast path for `|x| < 2^38`) with symmetric clamping—zero floating-point drift across x86_64, ARM64, and WASM. Residuals compete directly between 32-bit byte-renorm 4-subbucket context `rANS` and partitioned Golomb-Rice (orders 0–6).

### 5. Systematic Cauchy Reed-Solomon Self-Healing (`src/fec.rs`)
With `--parity K:P`, every stripe of `K` encoded `AFRM` chunks emits an independent `FPAR` chunk containing `P` systematic Cauchy RS parity shards over `GF(2^8)` (`0x11D`). Audio frames remain completely unmodified; `repair_aura_bytes` detects damaged/truncated frames via `BLAKE3-128`/decode failure, inverts the Cauchy submatrix over surviving data + parity rows, restores wiped frames byte-for-byte, and re-signs the trailing `END!` digest.

### 6. Lossless 1-Bit DSD64–DSD512 (`src/dsd.rs`)
Sony `.dsf` bit-streams pack into `DSD1` chunks using stereo `L ^ R` XOR decorrelation and an Order-10 adaptive binary arithmetic coder (textbook Witten-Neal-Cleary 32-bit E1/E2/E3 renormalization), achieving `55.6%` of raw size on stereo DSD64 in `72 ms` with exact `BLAKE3-256` verification.

### 7. Multi-Threaded Frame Encoding & Constant-RAM Streaming (`src/container.rs`)
- `std::thread::scope` parallelizes independent `AFRM` frame encodes across CPU cores (`--threads N`, auto by default), cutting 6s encode wall time by **~2.4×** on 4 cores.
- `encode_wav_to_aura_stream` encodes large studio WAV masters in constant RAM, patching `AHDR`'s master `BLAKE3-256` hash in-place and stream-hashing `[0..cur_offset)` in 64 KB chunks to sign `END!`.
- `verify_aura_stream` verifies arbitrarily large `.aura` containers without buffering the whole file in memory.

### 8. Overlap-Add FFT HRIR & OSC Head-Tracking (`src/hrtf.rs`, `src/osc.rs`)
- Pure-Rust radix-2 Cooley-Tukey FFT drives overlap-add convolution against a built-in **252-direction analytical/parametric pinna and spherical head-shadow HRIR bank** (honestly distinct from measured third-party KEMAR/CIPIC datasets to avoid licensing ambiguity), plus an `.ahri` loader for user-supplied measured banks.
- `src/osc.rs` listens non-blockingly on UDP for OSC 1.0 head-tracker packets (`/head/pose`, `/aura/listener/ypr`, `/tracking/euler`, `/quaternion`) so `aura play` rotates the soundstage around the listener in real time.

### 9. Empirical Block-Size Choice
A sweep across `4096`, `6144`, and `8192` established `4096` as the sweet spot for `Default` (tightest on 44.1 kHz transients with fast random-access seek latency) and `6144` for `Max` archival encodes.

---

## Module Dependency Graph

```text
bits.rs ──┬── rans.rs ────────┐
          ├── float_lift.rs ──┼── codec.rs ───┐
format.rs ┴───────────────────┘               ├── container.rs ──┬── spatial.rs ──┬── main.rs
blake3.rs ────────────────────────────────────┤                  │    ▲           │
fec.rs ───────────────────────────────────────┤                  │  hrtf.rs       ├── wasm.rs
dsd.rs ───────────────────────────────────────┤                  │  osc.rs ───────┘
wav.rs ───────────────────────────────────────┴──────────────────┴── demo.rs
```
