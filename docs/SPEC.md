# AURA Bitstream & Container Specification (v1.0 Draft)

**AURA** (*Adaptive Uncompressed-fidelity Reference Audio*) is a **zero-compromise, 100% bit-exact lossless** audio codec and object-based spatial container. There are **no lossy tiers**, no forced resampling, and no psychoacoustic discarding of audio data.

## Design Goals
1. **Unrestricted Master Fidelity:** Native lossless storage for `Int16`, `Int24`, `Int32`, `Float32` (IEEE 754 bit-exact, including headroom above 0 dBFS, `-0.0`, subnormals, `Inf`/`NaN`), and `Float64` at any sample rate up to `u32::MAX` Hz (44.1, 48, 88.2, 96, 176.4, 192, 352.8 DXD, 384, 768 kHz+).
2. **Superior Lossless Compression:** Beats FLAC on typical music and hi-res audio via:
   - Exact wasted-LSB elimination per subframe.
   - Multi-channel decorrelation: Independent, Mid/Side, Left/Side, Right/Side, **reversible integer-lifting correlation removal**, and **non-zero-delay cross-channel causal FIR prediction** (eliminating inter-channel room/Haas delays).
   - Cascaded temporal prediction: Constant/Silence, Verbatim, Fixed Polynomial (orders 0–4), Windowed LPC (Levinson-Durbin / Burg, orders 1–32), and **pure-integer causal adaptive NLMS / Sign-Sign LMS** stage.
   - **Context-modeled 32-bit byte-renorm rANS** entropy coding with hybrid sub-exponential token + raw bypass bits (plus partitioned Golomb-Rice fallback for tiny blocks).
3. **Lossless Object-Based 3D Spatial Audio:** Discrete lossless channel beds (`Mono`, `Stereo`, `Surround51`, `Atmos714`, `HOA1/2/3`, `Custom`) plus independent lossless **3D audio objects** with exact sample-accurate keyframed trajectories (`x, y, z` / azimuth, elevation, distance, spread, gain, room send).
4. **Modern Native Container Features:** Multi-stem grouping & solo/mute roles, non-destructive DRC/loudness profiles (`Reference`, `Cinema`, `Night`, custom), synced lyrics, chapters, precomputed multi-resolution waveform peaks, rich metadata, embedded cover artwork, instant random-access seek table, and **per-frame BLAKE3-128 + whole-master BLAKE3-256** integrity verification.

## Container Framing
Every `.aura` file starts with the 8-byte signature:
`41 55 52 41 00 01 00 00` (`"AURA\x00\x01\x00\x00"`).

Followed by a sequence of self-describing chunks:
```text
[4 bytes: FourCC]
[8 bytes: payload_len (little-endian u64)]
[payload_len bytes: payload]
```

### Standard Chunks
| FourCC | Description |
| :--- | :--- |
| `AHDR` | Stream header: version, flags, sample rate, sample format, total frames, block size, bed layout & channel count, stem count, object count, master BLAKE3-256 digest |
| `META` | Structured track/album metadata (UTF-8 key-value pairs) |
| `STEM` | Multi-stem definitions (name, role, channel indices, gain, spatial anchor) |
| `OBJD` | 3D audio object definitions (id, name, category, linked audio track, defaults) |
| `OBJM` | Sample-accurate 3D object trajectory keyframes (`Step`/`Linear`/`Cubic`) |
| `DRCP` | Non-destructive dynamic range / loudness listening profiles |
| `CHAP` | Sample-accurate chapter / section markers |
| `LYRC` | Sample-accurate synchronized lyrics |
| `PEAK` | Multi-resolution precomputed min/max waveform peaks |
| `ARTW` | Embedded cover artwork (MIME type + raw bytes) |
| `AFRM` | Compressed lossless audio frame (`track_id`, `sample_offset`, `frame_count`, channel payloads, BLAKE3-128 hash of canonical raw PCM bytes) |
| `SEEK` | Random-access index mapping frame entries to `(track_id, sample_offset, byte_offset, byte_len)` |
| `END!` | Footer with chunk count, seek chunk offset, and whole-file integrity digest |
