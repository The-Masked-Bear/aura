# Architecture & Engineering Decisions

This document explains *why* AURA is structured the way it is—the trade-offs considered, why naive approaches lose efficiency or bit-exactness, and how each stage earns its complexity.

## Core Philosophy

Most audio formats compromise in one of two directions:
- **Lossy codecs** (Opus, AAC, streaming Dolby Atmos E-AC-3 JOC) discard perceptual energy or force sample-rate conversion (e.g., 48 kHz internal grid in Opus).
- **Classic lossless codecs** (FLAC) deliberately constrain arithmetic and framing to stay simple on 1990s/2000s embedded decoders—leaving out IEEE floating-point masters, adaptive predictors, delayed inter-channel decorrelation, discrete 3D objects, and cryptographic frame verification.

AURA takes a third path: **keep every single bit of every track untouched, then apply modern deterministic integer DSP and entropy coding to remove every shred of mathematical redundancy.**

---

## Key Design Decisions

### 1. Zero External Crates (Pure Rust)
All components—including `BLAKE3`, `rANS`, `LPC` / `Burg`, integer `LMS`, `WAV`/`RF64` I/O, and binaural `HRTF`/`VBAP` rendering—live in `src/` with zero dependencies.
- **Why:** Reproducible offline builds, near-zero supply-chain risk, trivial auditability of the cryptographic and bitstream code, and frictionless compilation to `wasm32-unknown-unknown` in future browser builds.

### 2. IEEE-754 Integer-Grid Lifting (`src/float_lift.rs`)
Standard FLAC only accepts integer PCM (up to 32-bit int), making it unusable for 32-bit/64-bit float DAW masters with inter-sample peaks above `0 dBFS`.
- **How AURA does it:** Scans each frame for the dominant reference exponent `e_ref`, maps normal floats onto a predictable signed integer grid (`i32`-range for `f32`, 53-bit `i64`-range for `f64`) strictly with bit shifts (no floating-point multiplies), and routes any shifted-out precision bits into a dedicated `low_bits` lane plus a sparse exception list for `-0.0`, subnormals, `> e_ref`, `Inf`, and custom `NaN` payloads.
- **Result:** **0 bytes** of sideband overhead on 24-bit-origin float files, tight compression on native float masters (`58.1%` of raw on `+3.8 dBFS` 32-bit float / 96 kHz), and guaranteed `to_bits()` equality for every possible IEEE-754 bit pattern.

### 3. Lag-Centered Cross-Channel Causal FIR (`src/codec.rs`)
Stereo formats traditionally stop at `Mid/Side` (`(L+R)/2, L−R`), which assumes zero time delay between channels. On real acoustic spaced-mic recordings, Haas wideners, or stereo room bleed, `Mid/Side` breaks down completely.
- **Why not a wide 65-tap FIR?** Wide filters waste dozens of bytes per block in coefficient headers and are slow to solve.
- **AURA's trick:** Run a fast strided cross-correlation scan across `[-48..+48]` (or `[-96..+96]` in `Max` mode) to locate the dominant time-of-arrival peak `center_lag`. Then solve a tiny ridge-regularized FIR of just 7–11 taps centered around `center_lag`.
- **Result:** Cancels fractional acoustic mic delays up to ±96 samples with ~15 bytes of header overhead, cutting spaced-mic stereo **4.37% below `flac -8`**.

### 4. Pure-Integer Causal Adaptive LMS + Clamped Prediction (`src/codec.rs`)
Floating-point adaptive filters can diverge by 1 LSB across CPU architectures or SIMD rounding modes—fatal for lossless audio.
- **AURA's guarantee:** Both encoder and decoder run the exact same `lms_apply` state machine using strictly integer `i64`/`i128` arithmetic (with an automatic `i64` fast path whenever `|x| < 2^38`). Predicted values are clamped symmetrically to `[lo, hi]` derived from the block's dynamic range—impossible to overflow and never hurting valid predictions.
- **Benefit:** Volume-invariant normalized sign-sign updates track pitch vibrato, transients, and complex polyphony identically at `-60 dBFS` and `0 dBFS`.

### 5. Fast Two-Stage Candidate Screening
Trying every stereo transform × LPC order × window × LMS configuration × entropy coder brute-force is prohibitively slow.
- **AURA's trick:** Uses fast integer bit-length (`64 - u.leading_zeros()`) screening and single-pass Levinson-Durbin (generating orders `4..=32` from one autocorrelation pass) to rank candidates, then runs full multi-context `rANS` + Rice competition only on the top winners.
- **Measured effect:** Roughly **7× faster encoding** while simultaneously **beating** the earlier brute-force compression ratio through better header compactness and block sizing.

### 6. Context-Modeled rANS vs. Partitioned Golomb-Rice (`src/rans.rs`)
- **rANS** uses 32-bit byte-renormalized state (`RANS_L = 1 << 23`, `PROB_SCALE = 4096`)—mathematically overflow-free even for degenerate single-symbol distributions.
- Residuals are zigzag-mapped and split into **exact tokens `0..15`** plus **4 sub-buckets per octave** (`msb >= 4`) with equiprobable raw bypass bits. This captures sharp zero-peaked distributions and Gaussian noise floors far more closely than fixed Rice codes.
- On very short blocks or sudden transients where frequency-table serialization overhead outweighs rANS's gain, AURA directly competes **partitioned Golomb-Rice (orders 0–6)** and keeps whichever output is strictly fewer bytes.

### 7. Why `block_size = 4096` Is the Default (Empirical Result)
Larger blocks don't always win on real music because chords, drum hits, and vocal phrasing shift every 100–250 ms:

| Block Size (`Default`, 6.0s) | Music 16 / 44.1 | Hi-Res 24 / 96 | Spaced-Mic 24 / 48 |
| :---: | :---: | :---: | :---: |
| **`4096`** | **410.8 KB (-3.92%)** | 1,889.5 KB (-0.30%) | 932.5 KB (-4.37%) |
| `6144` | 414.9 KB (-2.98%) | **1,888.0 KB (-0.38%)** | **926.9 KB (-4.94%)** |
| `8192` | 417.1 KB (-2.46%) | 1,890.1 KB (-0.27%) | 927.8 KB (-4.85%) |

`4096` wins cleanly on standard 44.1 kHz transients while halving seek granularity and streaming latency compared to `8192`; `Max` uses `6144` for higher-sample-rate archival material.

### 8. Cryptographic Integrity at Three Levels (`src/blake3.rs`, `src/container.rs`)
1. **Per-frame `BLAKE3-128`** inside every `AFRM` chunk isolates silent bit-rot to the exact track and sample offset.
2. **Per-track & Master `BLAKE3-256`** inside `AHDR` guarantees decoded PCM matches the studio master end-to-end.
3. **Whole-container `BLAKE3-256`** inside `END!` catches metadata, trajectory keyframe, chapter, lyric, or seek-table tampering.

---

## Module Dependency Graph

```text
bits.rs ──┬── rans.rs ────────┐
          ├── float_lift.rs ──┼── codec.rs ──┐
format.rs ┴───────────────────┘              ├── container.rs ── spatial.rs ── main.rs
blake3.rs ───────────────────────────────────┤                       ▲
wav.rs ──────────────────────────────────────┴───────────────────────┘ (demo.rs)
```
