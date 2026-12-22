<p align="center">
  <img src="assets/banner.svg" alt="AURA — Zero-Compromise Pure Lossless Audio Codec &amp; 3D Spatial Container" width="100%" />
</p>

<p align="center">
  <a href="https://github.com/The-Masked-Bear/aura/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/The-Masked-Bear/aura/ci.yml?branch=main&style=flat-square&label=CI" alt="CI Status" /></a>
  <img src="https://img.shields.io/badge/Rust-1.78%2B%20%7C%200%20deps-38bdf8?style=flat-square" alt="Zero-dependency Pure Rust" />
  <img src="https://img.shields.io/badge/Lossless-100%25%20Bit--Exact-34d399?style=flat-square" alt="100% Bit-Exact Lossless" />
  <img src="https://img.shields.io/badge/Integrity-BLAKE3--128%20%2F%20256-10b981?style=flat-square" alt="BLAKE3 Verified" />
  <img src="https://img.shields.io/badge/License-MIT%20%7C%20Apache--2.0-fbbf24?style=flat-square" alt="MIT OR Apache-2.0 License" />
</p>

<p align="center">
  <a href="https://the-masked-bear.github.io/aura/"><strong>Interactive 3D Studio Preview</strong></a> ·
  <a href="docs/ARCHITECTURE.md"><strong>Architecture</strong></a> ·
  <a href="docs/SPEC.md"><strong>Bitstream Spec</strong></a> ·
  <a href="#benchmarks"><strong>Benchmarks</strong></a> ·
  <a href="#quickstart"><strong>Quickstart</strong></a>
</p>

---

**AURA** (*Adaptive Uncompressed-fidelity Reference Audio*) is a **zero-dependency, pure-Rust, 100% bit-exact lossless audio codec and discrete object-based 3D spatial container**.

It was built around a single uncompromising rule: **no lossy layers, no psychoacoustic discarding, and no forced resampling—ever.** Every sample from studio master to speaker stays mathematically identical, whether it is CD-quality stereo, `+3.8 dBFS` 32-bit float DXD, 12-channel `7.1.4` surround, or a multi-stem scene with moving 3D audio objects.

---

## Why AURA Exists

| Capability | WAV / RF64 | FLAC 1.4 | Opus | Streaming Atmos (`E-AC-3 JOC`) | **AURA v1.0** |
| :--- | :---: | :---: | :---: | :---: | :---: |
| **100% Bit-Exact Lossless** | Yes | Yes | No | No | **Yes** |
| **IEEE 32-bit & 64-bit Float (`>0 dBFS`)** | Yes | No | N/A | No | **Yes (bit-exact `to_bits()`)** |
| **Arbitrary Sample Rates (no resampling)** | Yes | Limited | Forced 48 kHz | Fixed | **Yes (`u32` Hz)** |
| **Delayed Cross-Channel Decorrelation** | — | No | — | Lossy joint | **Yes (±96-sample FIR)** |
| **Discrete Lossless 3D Objects + Keyframes** | No | No | No | Lossy | **Yes (`OBJD` / `OBJM`)** |
| **Built-In Stems, Lyrics, Chapters & Peaks** | Partial | Partial | Tags | No | **Yes (native chunks)** |
| **Non-Destructive DRC Profiles** | No | No | No | Metadata | **Yes (`Reference` / `Cinema` / `Night`)** |
| **Cryptographic Bit-Rot Protection** | No | MD5 | No | No | **Yes (Per-frame BLAKE3-128 + Master 256)** |
| **Zero External Crate Dependencies** | — | — | — | Proprietary | **Yes (Pure Rust)** |

> **Honest scope note:** On pure objective audio fidelity, storing discrete lossless beds and moving 3D objects surpasses lossy streaming Atmos (`E-AC-3 JOC`). Commercially, Dolby Atmos's moat is DAW integration, AV receiver hardware, and licensing rather than compression math—AURA focuses on open, verifiable reference fidelity and codec engineering.

---

## Pipeline Architecture

```mermaid
flowchart LR
    A["Master Audio\n(16/24/32i · 32/64f)"] --> B{"Float?"}
    B -- Yes --> C["Exact IEEE-754\nInteger-Grid Lifting\n+ low_bits & exceptions"]
    B -- No --> D["Wasted-LSB\nElimination"]
    C --> D
    D --> E["Multi-Channel Decorrelation\nIndep · M/S · L/S · R/S · Lifting\nLag-Centered ±96-tap Cross-FIR"]
    E --> F["Stage 1 Predictor\nConstant · Verbatim · Fixed 0–4\nWindowed LPC / Burg (≤32)"]
    F --> G["Stage 2 Adaptive\nPure-Integer Causal LMS\n(i64 / i128 deterministic)"]
    G --> H["Entropy Competition\n4-Subbucket Context rANS\nvs. Partitioned Rice (0–6)"]
    H --> I[".aura Container\nAFRM + BLAKE3-128\nSEEK + Master BLAKE3-256"]
```

Every `.aura` file is decoded and verified back against **three independent cryptographic checks**: per-frame `BLAKE3-128`, per-track/master `BLAKE3-256`, and the whole-container `END!` digest. Flipping a single bit anywhere in an audio frame immediately triggers a precise `BIT-ROT DETECTED` error identifying the exact track and sample offset.

---

## Benchmarks

Measured with `aura bench --duration 6 --level default --block-size 4096` against **`flac 1.4.3 -5` and `-8`**. Every `.aura` size below **already includes** its `SEEK` table, 256-bin `PEAK` waveform preview, 3 `DRCP` profiles, and per-frame `BLAKE3-128` + master `BLAKE3-256` hashes:

<p align="center">
  <img src="assets/benchmark.svg" alt="AURA v1.0 vs FLAC 1.4.3 Compression Benchmark Chart" width="100%" />
</p>

| Test Signal *(6.0s deterministic musical masters)* | Raw PCM | FLAC `-5` | FLAC `-8` | **AURA v1.0** | vs. FLAC `-8` | Encode Time |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: |
| **Music 16-bit / 44.1 kHz Stereo** | 1,033.6 KB | 464.2 KB | 427.6 KB | **410.8 KB** | **-3.92%** | 1.96 s *(3.1× RT)* |
| **Hi-Res 24-bit / 96 kHz Stereo** | 3,375.0 KB | 1,955.8 KB | 1,895.2 KB | **1,889.5 KB** | **-0.30%** | 4.14 s *(1.5× RT)* |
| **Spaced-Mic Haas 24-bit / 48 kHz** | 1,687.5 KB | 1,033.5 KB | 975.0 KB | **932.5 KB** | **-4.37%** | 2.11 s *(2.8× RT)* |
| **Hot Master 32-bit Float / 96 kHz (+3.8 dBFS)** | 4,500.0 KB | N/A | N/A\* | **2,613.8 KB** | **FLAC N/A** | 4.22 s *(58.1% raw)* |

*\*Standard FLAC does not support IEEE 32-bit float PCM or unclipped `>0 dBFS` headroom.*

> **Disclosure:** Benchmark signals are reproducible synthetic musical mixes generated in [`src/demo.rs`](src/demo.rs) (multi-voice chords, bass, kick/snare/hi-hat transients, vibrato lead, analog-style noise floor, spaced-mic Haas delay, and `+3.8 dBFS` float headroom). Because lossless codecs behave differently on real studio recordings, run `aura encode` on your own `.wav` masters to measure real-world performance.

---

## Flagship 3D Spatial Scene (`examples/orbital_horizon_3d.aura`)

Included right in this repository so you can inspect, verify, seek, and render immediately:
- **5 discrete 24-bit / 48 kHz lossless tracks:** stereo `pad` bed, stereo `drums` stem, mono `bass` stem, moving 3D object `crystal_arp`, and overhead 3D object `sky_chime`
- **34 sample-accurate `OBJM` keyframes** (cubic-interpolated 360° azimuth orbit + elevation arc), **4 chapters**, **4 synced lyric lines**, **3 non-destructive DRC profiles**, and **200 `PEAK` bins**
- **8,064,000 bytes raw PCM → 1,422,170 bytes `.aura` (`17.64%`)**
- **480 chunks / 470 frames verified in `0.48s`** · **Exact cross-boundary random-access seek in `23.70 ms`**
- **Master `BLAKE3-256`:** `8d4a9f74325d2b6381f3144cbc001ae698d27d6b9eb3ab9213c2a78c9d34e376`

---

## Clever Engineering Highlights

1. **Lag-centered cross-channel FIR** — Finds the acoustic arrival-delay peak via fast strided cross-correlation (`±48` / `±96` samples) and fits a compact 7–11 tap quantized FIR around it—eliminating spaced-mic and Haas delays with ~15 bytes of overhead instead of wide, slow filter tables.
2. **Bit-exact IEEE-754 float lifting** — Maps `f32`/`f64` samples to integer grids strictly with bit shifts, storing shifted-out mantissa bits in a compact sideband and routing `-0.0`, subnormals, `Inf`, and custom `NaN` payloads to a sparse exception list.
3. **Deterministic cross-CPU adaptive LMS** — Pure `i64`/`i128` causal state machine with symmetric range clamping guarantees bit-identical reconstruction across x86_64, ARM64, and WASM—zero floating-point drift.
4. **4-subbucket context rANS + Rice competition** — Models sharp zero-peaked and Gaussian residual tails down to fractional bits on long frames, while letting partitioned Golomb-Rice (orders 0–6) win whenever frequency-table overhead matters.
5. **Empirical block-size tuning** — A sweep across `4096`, `6144`, and `8192` showed `4096` beats larger blocks on musical transients while halving seek granularity. Read the full rationale in [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md).

---

## Quickstart

Requires **Rust 1.78+**. Zero external crates to download; installs `flac` only if running `aura bench`.

```bash
git clone https://github.com/The-Masked-Bear/aura.git
cd aura
cargo build --release

# Verify the included 5-track 24-bit/48 kHz 3D spatial demo
./target/release/aura verify examples/orbital_horizon_3d.aura
./target/release/aura info examples/orbital_horizon_3d.aura
./target/release/aura seek-test examples/orbital_horizon_3d.aura 95000 60000

# Render non-destructively to headphones (binaural HRTF) or 12-channel 7.1.4!
./target/release/aura render examples/orbital_horizon_3d.aura out_binaural.wav --target binaural --profile reference
./target/release/aura render examples/orbital_horizon_3d.aura out_night.wav    --target binaural --profile night
./target/release/aura render examples/orbital_horizon_3d.aura out_714.wav      --target 7.1.4    --format i24

# Solo stems or remix dynamically without touching the lossless master
./target/release/aura render examples/orbital_horizon_3d.aura drums_only.wav --solo drums --target stereo
./target/release/aura render examples/orbital_horizon_3d.aura no_bass.wav    --stem bass=0 --target binaural

# Encode & decode your own studio WAV masters (16/24/32-bit int, 32/64-bit float, any sample rate)
./target/release/aura encode master.wav master.aura --level default --title "My Track" --artist "Me"
./target/release/aura decode master.aura restored.wav

# Run the reproducible FLAC 1.4.3 benchmark suite
./target/release/aura bench --duration 6 --level default --block-size 4096
```

### Run Tests

```bash
cargo test --release
```

Covers BLAKE3 official test vectors, all 5 sample formats × 3 compression presets, pathological IEEE-754 float bit patterns, 12-channel `7.1.4` roundtrips, single-bit-flip corruption detection, frame-straddling random-access seeking, and full 3D spatial rendering across all targets and DRC profiles.

---

## Container Format Overview

Full wire-level details live in [`docs/SPEC.md`](docs/SPEC.md).

| FourCC | Role |
| :--- | :--- |
| `AHDR` | Stream header: sample rate, format, bed layout, track descriptors, master `BLAKE3-256` |
| `META` | UTF-8 key-value metadata (title, artist, album, BPM, mastering notes, custom tags) |
| `STEM` | Multi-stem roles (`Bed`, `Vocals`, `Drums`, `Bass`, `Dialogue`, `SFX`, `Ambience`) & default gains |
| `OBJD` / `OBJM` | Discrete 3D object definitions & sample-accurate keyframes (`Step` / `Linear` / `Cubic`) |
| `DRCP` | Non-destructive dynamic range / loudness listening profiles (`reference`, `cinema`, `night`, custom) |
| `CHAP` / `LYRC` | Sample-accurate chapters and time-synced lyrics |
| `PEAK` | Precomputed multi-resolution min/max waveform bins for instant scrubber rendering |
| `ARTW` | Embedded cover artwork (MIME + bytes) |
| `AFRM` | Compressed lossless audio frame + per-frame **`BLAKE3-128`** bit-rot hash |
| `SEEK` | O(log N) sample-accurate random-access frame index |
| `END!` | Footer with chunk count, seek offset, and whole-file **`BLAKE3-256`** digest |

---

## Roadmap & Known Limitations

**Honest limitations today:**
- Playback ecosystem: `.aura` currently decodes via this Rust library/CLI (no native hardware/AVR or FFmpeg demuxer yet).
- Binaural rendering uses an analytical spherical-head ITD/ILD + early-reflection model rather than measured KEMAR/SOFA HRTF impulse responses.
- Multi-channel decorrelation pairs standard stereo groups (`L/R`, `Ls/Rs`, `Lrs/Rrs`, `Ltf/Rtf`, `Ltr/Rtr`) rather than full arbitrary channel trees.

**Planned next milestones:**
- [ ] `wasm32-unknown-unknown` decoder bindings so browsers decode real `.aura` files via drag-and-drop.
- [ ] Optional measured KEMAR / SOFA HRTF convolution backend for studio-grade out-of-head binaural rendering.
- [ ] Adaptive multi-channel decorrelation tree for 5.1, 7.1.4, and Higher-Order Ambisonics (HOA).
- [ ] Lossless 1-bit DSD bit-packing support.
- [ ] Multi-threaded frame encoding & SIMD-accelerated autocorrelation / rANS decoding.

---

## License

Dual-licensed under either of:
- [MIT License](LICENSE-MIT)
- [Apache License, Version 2.0](LICENSE-APACHE)

at your option. Contributions welcome — see [CONTRIBUTING.md](CONTRIBUTING.md).
