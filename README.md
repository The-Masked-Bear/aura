<p align="center">
  <img src="assets/banner.svg" alt="AURA v0.2.2 — Zero-Compromise Pure Lossless Audio Codec &amp; 3D Spatial Container" width="100%" />
</p>

<p align="center">
  <a href="https://github.com/The-Masked-Bear/aura/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/The-Masked-Bear/aura/ci.yml?branch=main&style=flat-square&label=CI" alt="CI Status" /></a>
  <img src="https://img.shields.io/badge/Rust-1.78%2B%20%7C%200%20deps-8CFFFB?style=flat-square&labelColor=111111" alt="Zero-dependency Pure Rust" />
  <img src="https://img.shields.io/badge/WASM-276%20KB-FFDE59?style=flat-square&labelColor=111111" alt="WASM Decoder" />
  <img src="https://img.shields.io/badge/Lossless-100%25%20Bit--Exact-B2FF9E?style=flat-square&labelColor=111111" alt="100% Bit-Exact Lossless" />
  <img src="https://img.shields.io/badge/License-MIT%20%7C%20Apache--2.0-FF90E8?style=flat-square&labelColor=111111" alt="MIT OR Apache-2.0 License" />
</p>

<p align="center">
  <a href="https://the-masked-bear.github.io/aura/#wasm-lab"><strong>Live WASM Self-Healing Lab</strong></a> ·
  <a href="https://the-masked-bear.github.io/aura/"><strong>3D HRTF Studio</strong></a> ·
  <a href="docs/ARCHITECTURE.md"><strong>Architecture</strong></a> ·
  <a href="docs/SPEC.md"><strong>Bitstream Spec v1.1</strong></a> ·
  <a href="#benchmarks"><strong>Benchmarks</strong></a> ·
  <a href="#quickstart"><strong>Quickstart</strong></a>
</p>

---

**AURA** (*Adaptive Uncompressed-fidelity Reference Audio*) is a **zero-dependency, pure-Rust, 100% bit-exact lossless audio codec and discrete object-based 3D spatial container**.

Built around one non-negotiable rule: **no lossy layers, no psychoacoustic discarding, and no forced resampling—ever.** Every sample stays mathematically identical from studio master to speaker, whether CD-quality stereo, `+3.8 dBFS` 32-bit float DXD, 1-bit **DSD64–DSD512**, 12-channel `7.1.4` surround, or a multi-stem scene with moving 3D audio objects.

---

## What's New in v0.2.2 (Hard-Recheck Remediation Release)

Closes all 10 findings (`R-01`–`R-10`) from the v0.2.1 hard recheck:

- **Bounded DSD1 & Overflow-Safe FEC (`R-01`, `R-02`):** `decode_dsd_chunk` bounds `ch_count` (`1..=64`), ties `ch_len` to `ceil(total_bits / 8)`, caps expanded output (`MAX_DSD_OUTPUT_BYTES`), and rejects trailing payload bytes; `validate_parity_params` checks `k > 255 - p` with zero addition and caps stripe RAM (`MAX_STRIPE_BYTES`) across all parity parsers and encoders.
- **Unified Container, EOF, Spool & RF64 Rules (`R-03`–`R-07`):** `decode_aura` verifies final track frame coverage and master/track-0 agreement; all parsers require exact 48-byte `END!` at EOF; streaming encode uses exclusive `create_new` unique spool files; `validate_block_size` (`16..=65536`) covers public API, streaming, CLI, and `bench`; both `parse_wav` and streaming encode share strict `ds64` validation for RF64.
- **Live Headroom Limiter & Metadata Validation (`R-08`, `R-09`):** `render_document_live` applies a linked peak limiter capped at `opts.normalize_peak_db`; `STEM`/`OBJD`/`OBJM`/`DRCP` reject `NaN`/`Inf` and out-of-range control values and keyframes past the track timeline.
- **Website Accessibility (`R-10`):** JS sparks, parallax `rAF`, card tilt, cursor trail, touch sway, and phone-motion listeners now honor OS `prefers-reduced-motion: reduce`.
- **Integrity vs Authenticity & Memory Model:** Stored `BLAKE3` digests are unkeyed hashes for accidental **bit-rot / integrity checking**, not cryptographic authenticity against an adversary who can rewrite the file. For multi-GB or untrusted archives, run `aura verify --stream` (bounded RAM); `read_aura_file` reads the full archive into memory before decode.

## Core Capabilities (v0.2.x / Bitstream v1.1)

- **Self-Healing Cauchy Reed-Solomon FEC (`FPAR`):** `--parity K:P` protects stripes of `K` frames with `P` parity shards over `GF(2^8)`. `aura repair` (and the live browser button) reconstructs wiped/corrupted frames byte-for-byte and re-signs `END!`.
- **Lossless 1-Bit DSD64–DSD512 (`DSD1`):** Order-10 adaptive binary arithmetic coding + stereo `L ^ R` XOR with native Sony `.dsf` encode/decode (`dsd-encode` / `dsd-decode`).
- **MST 7.1.4 Decorrelation Tree & Transient Sub-Block Splits:** `EXT_TREE` decorrelates arbitrary 3+ channel layouts; `EXT_SPLIT` isolates sharp attacks (100% backward-compatible with `v1.0` `.aura` files).
- **Multi-Threaded Encoding & Bounded-RAM Streaming:** `std::thread::scope` parallel frame encoding (**~2.4× faster** on 4 cores), plus `encode --stream` (exclusive disk-spooled `SEEK`) and `verify --stream`.
- **Overlap-Add FFT HRIR + `.ahri` Bank Loader + Live OSC Head-Tracking:** 252-direction analytical/parametric pinna HRIR convolver (loads validated external measured `.ahri` banks) and zero-dep UDP OSC 1.0 head-tracking driving live 512-frame blocks in `aura play`.
- **Zero-Dependency WASM Decoder:** Try drag-and-drop verification, live bit-rot injection, Reed-Solomon self-healing, and real FFT-HRIR Web Audio decoding at **[the-masked-bear.github.io/aura/#wasm-lab](https://the-masked-bear.github.io/aura/#wasm-lab)**. *(The page clearly separates the simulated hero stream, procedural Web Audio preview rack, and mock CLI from the real compiled `aura_decoder.wasm` engine.)*

---

## Why AURA Exists

| Capability | WAV / RF64 | FLAC 1.4 | WavPack 5.6 | Streaming Atmos (`E-AC-3 JOC`) | **AURA v0.2.2** |
| :--- | :---: | :---: | :---: | :---: | :---: |
| **100% Bit-Exact Lossless** | Yes | Yes | Yes | No | **Yes** |
| **IEEE 32/64-bit Float (`>0 dBFS`)** | Yes | No | 32f | No | **Yes (`f32` & `f64` `to_bits()`)** |
| **1-Bit DSD64–DSD512 (`.dsf`)** | No | No | Yes | No | **Yes (`DSD1`)** |
| **Delayed Cross-FIR + MST Channel Tree** | — | No | No | Lossy joint | **Yes (±96-tap + `EXT_TREE`)** |
| **Self-Healing FEC (`FPAR`)** | No | No | No | No | **Yes (Cauchy RS over `GF(2⁸)`)** |
| **Discrete Lossless 3D Objects + Live OSC** | No | No | No | Lossy | **Yes (`OBJD`/`OBJM` + OSC)** |
| **Stems, Lyrics, Chapters, DRC & Peaks** | Partial | Partial | Partial | Metadata | **Yes (native chunks)** |
| **Cryptographic Bit-Rot Protection** | No | MD5 | MD5 | No | **Yes (`BLAKE3-128` + `256`)** |
| **Zero-Dep WASM Browser Decoder** | — | External | External | Proprietary | **Yes (pure Rust)** |

> **Honest scope note:** On pure objective audio fidelity, discrete lossless beds + moving 3D objects surpass lossy streaming Atmos (`E-AC-3 JOC`). Commercially, Atmos's moat is DAW licensing and AV receiver hardware—AURA focuses on open, verifiable reference fidelity. Default FFT HRIR uses a built-in analytical/parametric pinna model (pass `--hrtf custom.ahri` for measured KEMAR/CIPIC/SOFA responses). No `crates.io` publish or upstream FFmpeg patch is claimed yet.

---

## Benchmarks

Measured with `aura bench --duration 6 --level default --block-size 4096` (multi-threaded auto, 4 cores) against **`flac 1.4.3 -8`** and **`wavpack 5.6.0 -hx`**. Every `.aura` size **already includes** `SEEK`, `PEAK`, `DRCP`, and per-frame `BLAKE3-128` + master `BLAKE3-256` hashes:

<p align="center">
  <img src="assets/benchmark.svg" alt="AURA v0.2 vs FLAC 1.4.3 -8 and WavPack 5.6.0 -hx Benchmark Chart" width="100%" />
</p>

| Test Signal *(6.0s deterministic musical masters)* | Raw Size | FLAC `-8` | WavPack `-hx` | **AURA v0.2** | vs. FLAC `-8` | vs. WV `-hx` | Encode Time |
| :--- | :---: | :---: | :---: | :---: | :---: | :---: | :---: |
| **Music 16-bit / 44.1 kHz Stereo** | 1,033.6 KB | 427.6 KB | 429.3 KB | **407.0 KB** | **-4.83%** | **-5.19%** | 823 ms *(7.3× RT)* |
| **Hi-Res 24-bit / 96 kHz Stereo** | 3,375.0 KB | 1,895.2 KB | 1,971.7 KB | **1,887.0 KB** | **-0.43%** | **-4.30%** | 1.83 s *(3.3× RT)* |
| **Spaced-Mic Haas 24-bit / 48 kHz** | 1,687.5 KB | 975.0 KB | 998.0 KB | **929.8 KB** | **-4.64%** | **-6.83%** | 881 ms *(6.8× RT)* |
| **Hot Master 32-bit Float / 96 kHz (+3.8 dBFS)** | 4,500.0 KB | N/A\* | 2,700.8 KB | **2,613.5 KB** | **FLAC N/A** | **-3.23%** | 1.67 s *(58.1% raw)* |
| **DSD64 1-bit Stereo (2.8224 MHz)** | 172.3 KB | N/A\* | — | **95.7 KB** | **55.6% raw** | — | 72 ms |

*\*Standard FLAC rejects IEEE 32-bit float PCM and 1-bit DSD streams.*

> **Disclosure:** Benchmark signals are reproducible synthetic musical mixes from [`src/demo.rs`](src/demo.rs). To benchmark real studio recordings (EBU SQAM, 2L Hi-Res, or your own DAW exports — parses WAV `data` payload bytes), run:
> ```bash
> ./benches/real_bench.sh /path/to/your/wav/folder
> ```

---

## Included 3D Spatial & Self-Healing Masters

- **`examples/orbital_horizon_3d.aura`** *(v1.0, `1.42 MB`)* — 5 discrete 24-bit/48 kHz tracks, 34 `OBJM` keyframes, 4 chapters, 4 lyrics, 3 DRC profiles, 200 `PEAK` bins (`8.06 MB` raw → `17.64%`). Verifies backward compatibility with `v1.1` decoders!
- **`docs/orbital_horizon_fec.aura`** *(v1.1, `1.73 MB`)* — Same master protected with **30 systematic Cauchy RS `16:2` `FPAR` parity stripes**. Powers the interactive browser WASM bit-rot & self-healing demo.
- **Master `BLAKE3-256`:** `8d4a9f74325d2b6381f3144cbc001ae698d27d6b9eb3ab9213c2a78c9d34e376`

---

## Quickstart

Requires **Rust 1.78+**. Zero external crates to fetch.

```bash
git clone https://github.com/The-Masked-Bear/aura.git
cd aura
cargo build --release

# Bounded-RAM streaming verification & random-access seek proof
./target/release/aura verify examples/orbital_horizon_3d.aura --stream
./target/release/aura verify docs/orbital_horizon_fec.aura --stream
./target/release/aura seek-test examples/orbital_horizon_3d.aura 95000 60000

# Encode studio WAV/RF64 masters (streaming, multi-threaded, metadata preserved, RS FEC!)
./target/release/aura encode master.wav archive.aura --parity 16:2 --threads 0 --stream --title "Master" --artist "Artist"

# Decode primary track, a specific track ID, or all discrete tracks to WAV/RF64
./target/release/aura decode examples/orbital_horizon_3d.aura out_bed.wav --track 0
./target/release/aura decode examples/orbital_horizon_3d.aura --all-tracks ./stems_out/

# Self-heal a corrupted .aura file byte-for-byte
./target/release/aura repair corrupt.aura healed.aura

# Lossless 1-bit DSD64–DSD512 (.dsf)
./target/release/aura dsd-encode album.dsf album.aura
./target/release/aura dsd-decode album.aura restored.dsf

# Render binaural FFT-HRIR (with listener head pose or custom .ahri bank) or 7.1.4
./target/release/aura render examples/orbital_horizon_3d.aura out.wav --target binaural --fft-hrtf --head-pose 45,10,0
./target/release/aura render examples/orbital_horizon_3d.aura out_714.wav --target 7.1.4 --format i24

# Live head-tracked playback over UDP OSC 1.0 (512-frame streaming blocks)
./target/release/aura play examples/orbital_horizon_3d.aura --fft-hrtf --osc-bind 127.0.0.1:9000 --stdout | aplay -

# Build the zero-dependency WASM decoder
rustup target add wasm32-unknown-unknown
cargo rustc --lib --target wasm32-unknown-unknown --release --crate-type cdylib

# Run reproducible FLAC -8 + WavPack -hx + DSD64 benchmark
./target/release/aura bench --duration 6 --level default --block-size 4096
```

### Run Test Suite

```bash
cargo test --release
```

Unit tests + 20 integration & audit regression tests verify official `BLAKE3-team/BLAKE3` chunk-boundary vectors (`1`–`8192` bytes), all 5 PCM formats × 3 presets, pathological IEEE-754 floats, `7.1.4` MST spanning tree, transient sub-block splits, `FPAR` Reed-Solomon multi-frame recovery, bounded-RAM streaming WAV→AURA + `verify --stream` (including tampered per-track/master hash rejection), hostile truncated/overflow container rejection, AmbiX `HOA1/2/3` non-zero channel decoding + `Custom` error rejection, live UDP OSC block updates, strict WAV/DSF/AHRI validation, `RF64` header emission above 4 GiB, and frame-straddling seek accuracy.

---

## Container Format Overview

Full wire-level spec: [`docs/SPEC.md`](docs/SPEC.md) · Engineering rationale: [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md)

| FourCC | Role |
| :--- | :--- |
| `AHDR` | Stream header (`v1.0`/`v1.1`), sample rate, format, bed layout, tracks, master `BLAKE3-256` |
| `META` / `ARTW` | UTF-8 key-value metadata and embedded cover artwork |
| `STEM` / `OBJD` / `OBJM` | Multi-stem roles & discrete 3D objects with cubic keyframed trajectories |
| `DRCP` / `CHAP` / `LYRC` / `PEAK` | Non-destructive DRC profiles, chapters, synced lyrics, precomputed waveform bins |
| `AFRM` | Compressed lossless audio frame + per-frame **`BLAKE3-128`** digest |
| `FPAR` | Optional systematic Cauchy Reed-Solomon parity stripe over `GF(2⁸)` |
| `DSD1` | Optional lossless 1-bit DSD64–DSD512 stream (Order-10 binary AC + stereo XOR) |
| `SEEK` / `END!` | O(log N) random-access index & whole-file **`BLAKE3-256`** footer digest |

---

## License

Dual-licensed under [MIT](LICENSE-MIT) OR [Apache-2.0](LICENSE-APACHE) at your option. Contributions welcome — see [CONTRIBUTING.md](CONTRIBUTING.md).
