<p align="center">
  <img src="assets/banner.svg" alt="AURA v0.3.2 — Zero-Compromise Pure Lossless Audio Codec &amp; 3D Spatial Container" width="100%" />
</p>

<p align="center">
  <a href="https://github.com/The-Masked-Bear/aura/actions/workflows/ci.yml"><img src="https://img.shields.io/github/actions/workflow/status/The-Masked-Bear/aura/ci.yml?branch=main&style=flat-square&label=CI" alt="CI Status" /></a>
  <a href="https://crates.io/crates/aura-audio"><img src="https://img.shields.io/crates/v/aura-audio?style=flat-square&label=crates.io&color=FF7A00&labelColor=111111" alt="crates.io" /></a>
  <a href="https://docs.rs/aura-audio"><img src="https://img.shields.io/docsrs/aura-audio?style=flat-square&label=docs.rs&color=8CFFFB&labelColor=111111" alt="docs.rs" /></a>
  <a href="https://github.com/The-Masked-Bear/aura"><img src="https://img.shields.io/badge/GitHub-The--Masked--Bear%2Faura-FFFFFF?style=flat-square&logo=github&labelColor=111111" alt="GitHub Repository" /></a>
  <img src="https://img.shields.io/badge/Rust-1.78%2B%20%7C%200%20deps-8CFFFB?style=flat-square&labelColor=111111" alt="Zero-dependency Pure Rust" />
  <img src="https://img.shields.io/badge/WASM-634%20KB-FFDE59?style=flat-square&labelColor=111111" alt="WASM Decoder" />
  <img src="https://img.shields.io/badge/Lossless-100%25%20Bit--Exact-B2FF9E?style=flat-square&labelColor=111111" alt="100% Bit-Exact Lossless" />
  <img src="https://img.shields.io/badge/License-MIT%20%7C%20Apache--2.0-FF90E8?style=flat-square&labelColor=111111" alt="MIT OR Apache-2.0 License" />
</p>

<p align="center">
  <strong>Also available on:</strong>
  <a href="https://github.com/The-Masked-Bear/aura">GitHub</a> ·
  <a href="https://crates.io/crates/aura-audio">crates.io (<code>aura-audio</code>)</a> ·
  <a href="https://docs.rs/aura-audio">docs.rs</a> ·
  <a href="https://github.com/The-Masked-Bear/aura/releases/latest">GitHub Releases</a> ·
  <a href="https://the-masked-bear.github.io/aura/">AURA Studio</a>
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

## What's New in v0.3.2 (Deep Audit Hardening & Publishing Release)

- **Core Rust Codec & Container Audit Fixes:** Hardened `bits`, `fec`, `dsd`, `hrtf`, `osc`, `wav`, `codec`, `spatial`, `container`, `wasm`, `wasm_import`, and CLI (`src/main.rs`) — including `i128` LMS accumulation, strict singleton & post-`ASIG` chunk rejection, `END!` `chunk_count`/`seek_offset` checks, 53-byte empty-label `TrackDesc` parsing, aliased streaming path rejection, `NaN`/`Inf` peak & DRC safety, and expanded unit/integration tests (`24/24` unit, `40/40` integration, `1/1` `aura-c`).
- **Website, MV3 Extension (`v1.1.2`) & Native OS Plugins:** Added race guards, Safari `< 15` 64-bit chunk length parsing, ARIA tabs, synced + unsynced lyrics display, `XMET TRUNCATED` verify badges, debounced verify-only expected-fingerprint checking, unity-gain WASM playback, `catch_unwind` + `DSD1` guards in `libaura_c`, FFmpeg 5.1+ `void av_channel_layout_default` compile fix (tested locally via `aura_ffmpeg_smoke` and `cvlc`), Windows MF COM/RAII/registry fixes, macOS MediaExtension `unowned` UAF fix, and resilient CI/release workflows (`--locked`, `SHA256SUMS.txt`).
- **WASM Decoder:** `649,319` bytes (`634 KB`) zero-dependency `wasm32-unknown-unknown` binary with 16 C-ABI exports, synced identically across `docs/` and `extension/lib/`.

## What's New in v0.3.1 (Strictly Untouched Original Metadata)

- **Separate `PROV` Provenance Chunk (`META` stays 100% untouched):** Conversion/encoder metadata (`aura_source_format`, `aura_source_lossless`, `aura_origin`, `aura_encoder`, `aura_conversion_note`) now lives in a dedicated optional `PROV` chunk on both PCM and `DSD1` containers — never injected into the original file's `META` tags.
- **Zero-Override, Locked Converter UI:** Removed Title/Artist override fields from both the website and MV3 extension (`v1.1.1`). `AuraEngine.convertToAura()` refuses to overwrite any original embedded tag; the inspector displays `META`, `PROV`, verbatim `XMET` raw blocks, chapters, and synced/unsynced lyrics separately without fabricated `"Unknown"` fallbacks.
- **Zero-Trim, Zero-Fabrication Metadata Parser (`src/metadata.rs`):** Preserves leading/trailing whitespace and newlines across lyrics, titles, artists, comments, and chapters; disambiguates bilingual `USLT`/`COMM` frames by language code; appends multiple `SYLT` frames; removes fabricated `wav_valid_bits`/`wav_channel_mask`/`wav_ixml`/`wav_axml` tags; preserves full padded `id3 ` chunks in WAV/AIFF/DSF/DFF; captures `MP4:chpl`/`MP4:uuid`/`trak` metadata, `MKV:Info`, and ASF `BOOL`/`WORD` items; and tracks `rawMetadataTruncated` explicitly instead of silently dropping oversized blocks.

## What's New in v0.3.0 (Zero-Loss Metadata Preservation & Hardening Release)

- **Zero-Loss Metadata Engine (`src/metadata.rs` + `XMET` chunk):** Converting any supported audio file via the website, MV3 extension (`v1.1.0`), or CLI now preserves **all** structured tags (including custom & multi-value tags), cover artwork (`ARTW`, preferring Front Cover), chapters (`CHAP`), synced lyrics (`LYRC`), and **verbatim raw metadata container blocks** (`XMET`) across WAV/RF64 (`LIST INFO`/`adtl`, `bext`, `iXML`, `axml`, `cue `, `id3 `), FLAC (`VORBIS_COMMENT`, all `PICTURE` blocks, `CUESHEET`, `APPLICATION`, `ID3v2`/`v1`/`APEv2`), AIFF/AIFC, AU/SND, DSF, DSDIFF, MP3, MP4/M4A/ALAC, Ogg (`OpusTags`, `VorbisComment`, `OggFLAC`), WebM/Matroska, and WMA/ASF.
- **Metadata Inspector & Raw Block Downloads:** Both the website (`#wb-play`) and MV3 extension (`player.html`) now display embedded cover art, every `META` tag, chapters, synced lyrics, and one-click **Download Raw** buttons for each preserved `XMET` block, plus preserved-metadata summaries in conversion history.
- **DSD1 Full Metadata & ECDSA Signing:** `DSD1` containers now carry `META`, `CHAP`, `LYRC`, `ARTW`, `XMET`, and re-signable `ASIG` ECDSA-P256 authenticity signatures.
- **Deep Audit Bug Fixes & Hardening:** Stopped filename tags from overwriting real embedded tags during conversion; hardened `src/rans.rs`, `src/float_lift.rs`, `src/fec.rs`, and `src/wasm_import.rs` (AIFF `twos`, AU EOF checks, strict DSF bounds, FLAC trailing tags); tightened `verifySignature` stream-header checks; fixed website/extension UI state, `PEAKS`/`DURATION` isolation, `< 0.01s` seek clamp, `BigInt` chunk-size scans, and `FPAR` repair button gating; bumped `docs/sw.js` to `aura-pwa-v2`.

## Core Capabilities (v0.3.x / Bitstream v1.1)

- **Self-Healing Cauchy Reed-Solomon FEC (`FPAR`):** `--parity K:P` protects stripes of `K` frames with `P` parity shards over `GF(2^8)`. `aura repair` (and the live browser button) reconstructs wiped/corrupted frames byte-for-byte and re-signs `END!`.
- **Lossless 1-Bit DSD64–DSD512 (`DSD1`):** Order-10 adaptive binary arithmetic coding + stereo `L ^ R` XOR with native Sony `.dsf` encode/decode (`dsd-encode` / `dsd-decode`).
- **MST 7.1.4 Decorrelation Tree & Transient Sub-Block Splits:** `EXT_TREE` decorrelates arbitrary 3+ channel layouts; `EXT_SPLIT` isolates sharp attacks (100% backward-compatible with `v1.0` `.aura` files).
- **Multi-Threaded Encoding & Bounded-RAM Streaming:** `std::thread::scope` parallel frame encoding (**~2.4× faster** on 4 cores), plus `encode --stream` (exclusive disk-spooled `SEEK`) and `verify --stream`.
- **Overlap-Add FFT HRIR + `.ahri` Bank Loader + Live OSC Head-Tracking:** 252-direction analytical/parametric pinna HRIR convolver (loads validated external measured `.ahri` banks) and zero-dep UDP OSC 1.0 head-tracking driving live 512-frame blocks in `aura play`.
- **Zero-Dependency WASM Decoder:** Try drag-and-drop verification, live bit-rot injection, Reed-Solomon self-healing, and real FFT-HRIR Web Audio decoding at **[the-masked-bear.github.io/aura/#wasm-lab](https://the-masked-bear.github.io/aura/#wasm-lab)**. *(The page clearly separates the simulated hero stream, procedural Web Audio preview rack, and mock CLI from the real compiled `aura_decoder.wasm` engine.)*

---

## Why AURA Exists

| Capability | WAV / RF64 | FLAC 1.4 | WavPack 5.6 | Streaming Atmos (`E-AC-3 JOC`) | **AURA v0.3.2** |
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

> **Honest scope note:** On pure objective audio fidelity, discrete lossless beds + moving 3D objects surpass lossy streaming Atmos (`E-AC-3 JOC`). Commercially, Atmos's moat is DAW licensing and AV receiver hardware—AURA focuses on open, verifiable reference fidelity. Default FFT HRIR uses a built-in analytical/parametric pinna model (pass `--hrtf custom.ahri` for measured KEMAR/CIPIC/SOFA responses). Published on [crates.io](https://crates.io/crates/aura-audio) as `aura-audio`; no upstream FFmpeg patch is claimed yet.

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
# Install directly from crates.io
cargo install aura-audio

# Or build from source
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

24 unit tests + 40 integration & audit regression tests (plus `1/1` `aura-c` C-ABI unit test) verify official `BLAKE3-team/BLAKE3` chunk-boundary vectors (`1`–`8192` bytes), all 5 PCM formats × 3 presets, pathological IEEE-754 floats, `7.1.4` MST spanning tree, transient sub-block splits, `FPAR` Reed-Solomon multi-frame recovery, bounded-RAM streaming WAV→AURA + `verify --stream` (including tampered per-track/master hash rejection), hostile truncated/overflow container rejection, AmbiX `HOA1/2/3` non-zero channel decoding + `Custom` error rejection, live UDP OSC block updates, strict WAV/DSF/AHRI validation, `RF64` header emission above 4 GiB, frame-straddling seek accuracy, `PROV`/`XMET`/`ASIG` separation & singleton checks, and `NaN`/`Inf` peak/DRC safety.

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
