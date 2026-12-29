# AURA Bitstream & Container Specification (v1.1)

**AURA** (*Adaptive Uncompressed-fidelity Reference Audio*) is a **zero-compromise, 100% bit-exact lossless** audio codec and object-based spatial container. There are **no lossy tiers**, no forced resampling, and no psychoacoustic discarding of audio data. Bitstream `v1.1` is **100% backward-compatible** with `v1.0` decoders on streams that do not set extended block flags.

## Design Goals
1. **Unrestricted Master Fidelity:** Native lossless storage for `Int16`, `Int24`, `Int32`, `Float32` (IEEE 754 bit-exact, including `>0 dBFS`, `-0.0`, subnormals, `Inf`/`NaN`), `Float64`, and **1-bit DSD64–DSD512** (`.dsf`) at arbitrary sample rates up to `u32::MAX` Hz.
2. **Superior Lossless Compression:** Beats `flac 1.4.3 -8` and `wavpack 5.6.0 -hx` via:
   - Exact wasted-LSB elimination per subframe.
   - Multi-channel decorrelation: Independent, Mid/Side, Left/Side, Right/Side, reversible integer lifting, **lag-centered ±96-sample cross-channel causal FIR**, and **`v1.1` greedy spanning decorrelation tree (`EXT_TREE`)** for 3+ channel beds (`5.1`, `7.1.4`, `HOA`).
   - Transient-driven **variable sub-block splitting (`EXT_SPLIT`)**.
   - Cascaded temporal prediction: Constant/Silence, Verbatim, Fixed Polynomial (orders 0–4), Windowed LPC (Levinson-Durbin / Burg, orders 1–32), and **pure-integer causal adaptive LMS**.
   - **Context-modeled 32-bit byte-renorm rANS** (4 sub-buckets per octave + raw bypass) competing directly against partitioned Golomb-Rice (orders 0–6).
3. **Self-Healing Forward Error Correction (`FPAR`):** Optional systematic Cauchy Reed-Solomon parity stripes over `GF(2^8)` (`0x11D`). Audio payloads remain untouched; up to `P` wiped or corrupted `AFRM` frames per stripe of `K` can be reconstructed byte-for-byte.
4. **Lossless Object-Based 3D Spatial Audio:** Discrete channel beds (`Mono`, `Stereo`, `Surround51`, `Atmos714`, `HOA1/2/3`, `Custom`) plus moving 3D objects with cubic keyframed trajectories (`OBJD` / `OBJM`), rendered analytically or via **252-direction overlap-add FFT HRIR** (with external `.ahri` bank support) and live **OSC 1.0** head-tracking.

## Container Framing
Every `.aura` file starts with the 8-byte signature:
`41 55 52 41 00 01 00 00` (`"AURA\x00\x01\x00\x00"`).

Followed by self-describing chunks:
```text
[4 bytes: FourCC]
[8 bytes: payload_len (little-endian u64)]
[payload_len bytes: payload]
```

### Standard Chunks
| FourCC | Description |
| :--- | :--- |
| `AHDR` | Stream header: version (`1.0` / `1.1`), flags, sample rate, sample format, total frames, block size, bed layout & channels, tracks, master `BLAKE3-256` |
| `META` | Structured UTF-8 key-value metadata |
| `STEM` | Multi-stem definitions (name, role, channels, gain, spatial anchor) |
| `OBJD` / `OBJM` | 3D audio object definitions & sample-accurate keyframes (`Step`/`Linear`/`Cubic`) |
| `DRCP` | Non-destructive dynamic range / loudness listening profiles (`reference`, `cinema`, `night`, custom) |
| `CHAP` / `LYRC` | Sample-accurate chapter markers and synchronized lyrics |
| `PEAK` | Multi-resolution precomputed min/max waveform peaks |
| `ARTW` | Embedded cover artwork (MIME type + raw bytes) |
| `XMET` | Verbatim preserved raw original metadata container blocks (`[u8 ver=1][varint count]([str kind][varint len][raw_bytes])*`) — e.g. `ID3v2`, `ID3v1`, `APEv2`, `FLAC:VORBIS_COMMENT`, `FLAC:PICTURE`, `FLAC:CUESHEET`, `WAV:LIST:INFO`, `WAV:bext`, `WAV:iXML`, `WAV:ID3v2`, `AIFF:COMT`, `MP4:meta`, `MP4:chpl`, `MP4:uuid`, `OGG:OpusTags`, `MKV:Info`, `MKV:Tags`, `ASF:*` — for zero-loss metadata round-trips |
| `PROV` | Optional encoder/conversion provenance key-value map (same wire layout as `META`) kept strictly separate so original `META` tags remain untouched (`aura_source_format`, `aura_source_lossless`, `aura_source_detail`, `aura_origin`, `aura_conversion_note`, `aura_encoder`, `aura_raw_meta_truncated`); safely skipped by older decoders |
| `AFRM` | Compressed lossless audio frame (`track_id`, `sample_offset`, `frame_count`, channel payload, `BLAKE3-128` hash) |
| `FPAR` | Optional `v1.1` systematic Cauchy Reed-Solomon parity stripe (`stripe_id`, `first_frame_idx`, `k`, `p`, original frame lengths, `p` parity shards over `GF(2^8)`) |
| `DSD1` | Optional `v1.1` lossless 1-bit DSD64–DSD512 stream (Order-10 adaptive binary arithmetic coding + stereo `L ^ R` XOR); supports full `META`, `CHAP`, `LYRC`, `ARTW`, `XMET`, `PROV`, and `ASIG` chunks |
| `SEEK` | O(log N) random-access index (`track_id`, `sample_offset`, `frame_count`, `byte_offset`, `chunk_total_len`) |
| `ASIG` | Optional UTF-8 JSON authenticity signature chunk (placed after `SEEK` and before `END!`): `ECDSA-P256-SHA256` signature binding `masterBlake3`, `payloadBlake3` (all bytes prior to `ASIG`), `sourceFormat`, `sourceLossless`, `origin`, `signerName`, `signerFingerprint`, and embedded SPKI public key. Covered by `END!` whole-file digest; safely skipped by older decoders. |
| `END!` | Footer (`48` bytes): `chunk_count: u64`, `seek_offset: u64`, and whole-file `BLAKE3-256` digest (`32` bytes) |

## Safety Bounds & Streaming Guarantees (`v0.2.1`)
- `AHDR` enforces `block_size` in `16..=65536`, non-zero `sample_rate`, `<= 64` bed channels, `<= 256` tracks, unique `track_id`s, and forbids duplicate `AHDR` chunks.
- `encode_wav_to_aura_stream_with_meta` spools 32-byte `SEEK` entries to a temp file (`Drop`-cleaned) so encoding memory is bounded by block/stripe buffers.
- `verify_aura_stream` stream-hashes metadata, `SEEK`, and unknown chunks in a fixed 64 KB buffer (bounded by the largest single verified `AHDR`/`AFRM`/`FPAR` chunk) and verifies every track's `master_blake3` plus canonical aggregate `header.master_blake3`.
- `read_seek_slice` strictly validates `END!`, `SEEK` offsets, `AFRM` FourCC, payload lengths, and `(track_id, sample_offset, frame_count)`. For full-file authentication, use `verify_aura_stream` or `decode_aura`.
- Unsupported/mismatched bed downmix layouts (such as `Custom`) return an explicit error; `HoaOrder1/2/3` (`4/9/16` ch) decode via a 14-direction elevated AmbiX (`ACN`/`SN3D`) virtual dome.

## Bitstream v1.1 Block Flags
Inside an `AFRM` codec payload, bit 7 (`0x80`, `EXT_FLAG_BIT`) of the leading channel-count byte signals a `v1.1` extended header byte immediately following:
- `0x01` (`EXT_SPLIT`): Block splits into adaptive power-of-two sub-blocks when transient energy spikes.
- `0x02` (`EXT_TREE`): Greedy spanning decorrelation tree (`(dst_ch, ref_ch, q8_coeff)` edges) applied across arbitrary `ch_count >= 3` non-float channels.
When bit 7 is `0`, the block follows the exact `v1.0` layout.

## External HRIR Bank Format (`.ahri`)
Compact little-endian binary bank loaded by `--hrtf path.ahri` (`<= 256 MiB`, finite `f32` taps, `sample_rate` must match the program sample rate):
```text
[4 bytes: "AHRI"]
[u32: sample_rate_hz]     (non-zero)
[u32: ir_len]             (1..=16384)
[u32: entry_count]        (1..=65536)
repeat entry_count:
  [f32: azimuth_deg] [f32: elevation_deg]
  [ir_len * f32: left_ir] [ir_len * f32: right_ir]
```
When no `--hrtf` file is supplied, AURA synthesizes its built-in 252-direction analytical/parametric pinna & spherical head-shadow HRIR bank (zero external dataset licensing requirements).
