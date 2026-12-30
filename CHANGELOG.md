# Changelog

All notable changes to AURA are documented in this file.
Format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and [Semantic Versioning](https://semver.org/).

## [0.3.2] — 2026-12-30

Deep audit bug-fix & publishing release across core Rust codec, WASM decoder, web studio, MV3 extension (`v1.1.2`), native OS media plugins, and CI/release workflows:

### Fixed
- **Core Rust codec & container hardening (`src/*.rs`):** Collapsed `lms_apply` onto `i128` accumulation; enforced singleton/post-`ASIG` chunk rejection and `END!` `chunk_count`/`seek_offset` checks; fixed 53-byte empty-label `TrackDesc` bounds; rejected aliased streaming encode paths; guarded peaks/DRC against `NaN`/`Inf` latching; and hardened `bits`, `fec`, `dsd`, `hrtf`, `osc`, `wav`, `wasm`, and `wasm_import` (duplicate AIFF/DFF chunk and truncation rejection).
- **Web studio & MV3 extension `v1.1.2` (`docs/`, `extension/`):** Added monotonic race guards (`loadGen`/`decodeGen`/`artGen`/`verGen`), Safari `< 15` safe 64-bit chunk parsing (no `getBigUint64`), ARIA tab semantics, simultaneous synced + unsynced lyrics display, `XMET TRUNCATED` badges, `isPinnableSignature` pin gating, 200 ms debounced verify-only expected-fingerprint checking, unity-gain WASM playback gain node, non-blocking `AudioContext.resume()`, `dragleave` flicker fix, `CLEAR LIST` button, `pointercancel` radar cleanup, `setPosition` fallback, `runTermCmd` HTML escaping, reduced-motion cursor gating, URL scheme / literal-`%` / 2 s debounce hardening in `extension/background.js`, and bumped `docs/sw.js` to `aura-pwa-v4`.
- **Native OS plugins (`plugins/`):**
  - `plugins/macos-mediaext/aura-c` (`0.3.2`): Pre-slice `MAX_INPUT_BYTES` guard, `catch_unwind` on all `extern "C"` functions, UTF-8-safe error writer, `checked_mul` + 1 GiB cap, explicit `DSD1` rejection, Rust 1.78-compatible bounds check.
  - `plugins/macos-mediaext/AuraFormatReader`: Replaced `unowned` parent with strong `let parent` (UAF fix), validated `fileLength`/header bounds, checked `CMBlockBuffer*` returns, and fixed partial-chunk `stepInDecodeOrder`.
  - `plugins/windows-mf` (`0.3.2`): Added `DllLock` RAII guard across COM structs, `catch_unwind` on `extern "system"` entrypoints, poisoned-mutex recovery, `VT_I8` seek/start timestamps, dedicated `AURA.AudioFile` ProgID, and safer install/uninstall PowerShell scripts (little-endian `SubType` GUID in `AppxManifest.xml`).
  - `plugins/vlc`: Replaced `__uint128_t` with `muldiv_u64_sat`, clamped bitrate/`NaN` seek positions, gated `-Wl,--exclude-libs,ALL` to Linux, and fixed installer paths.
  - `plugins/ffmpeg`: Fixed FFmpeg 5.1+/6.x/7.x compile error where `av_channel_layout_default` returns `void` (verified locally via `make -C plugins/ffmpeg clean test`), added `AVSEEK_FLAG_BYTE` rejection and `stream_index == -1` handling, and supported tarball layout in `Makefile`.
- **CI & release workflows (`.github/workflows/`):** Added `--locked`, job timeouts, `SHA256SUMS.txt` generation, WASM `\x00asm` sanity check, `aura-c` fmt/clippy checks, and resilient macOS runner handling (`continue-on-error: true`, `timeout-minutes: 15`) so Linux/Windows/WASM artifacts publish reliably.

### Tests
- `24/24` root unit tests, `40/40` integration tests (including 6 new `v032_*` tests plus fixed `resign_end_footer` updating `chunk_count`/`seek_offset`), `1/1` `aura-c` unit test, local `cvlc` decode smoke test (`1.5 MB` WAV), local `aura_ffmpeg_smoke` pass, and Node.js WASM smoke tests against the `649,319`-byte (`634 KB`) `aura_decoder.wasm` (16 exports).

## [0.3.1] — 2026-12-29

Strictly untouched original metadata (`PROV` chunk separation + zero-trim/zero-fabrication parser fixes + locked read-only converter UI):

### Added
- **Separate `PROV` container provenance chunk (`src/container.rs`, `src/wasm.rs`, `src/main.rs`, `docs/SPEC.md`):** Conversion/encoder metadata (`aura_source_format`, `aura_source_lossless`, `aura_source_detail`, `aura_origin`, `aura_conversion_note`, `aura_encoder`, `aura_raw_meta_truncated`) is now written to an optional `PROV` chunk on both PCM and `DSD1` containers (CLI `aura dsd-encode` also writes `format` to `PROV`). Original `META` tags are never polluted with AURA-injected keys. Older decoders safely skip `PROV`, and `aura_inspect_json` retains legacy `META` fallback for pre-`v0.3.1` files.
- **Explicit `raw_truncated` tracking (`src/metadata.rs`, `src/wasm_import.rs`):** `MetadataBundle` tracks `raw_truncated` (backwards-compatible flag bit `32`) when `XMET` limits are reached and reports `rawMetadataTruncated` honestly in `aura_inspect_json`, website badges, and extension badges.
- **Original unsynced lyrics display (`docs/aura-engine.js`, `docs/index.html`, `extension/player.js`):** When `LYRC` synced lyrics are absent, the inspector now renders untouched `lyrics` / `unsyncedlyrics` / `lyrics:*` tag text with `white-space:pre-wrap`, clearly labeled as original unsynced lyrics, and shows `PROV` in its own dedicated section separate from original `META`.

### Fixed
- **Removed metadata override inputs (`docs/index.html`, `extension/player.html`, `docs/aura-engine.js`):** Removed manual Title/Artist override fields from the website and extension converters; `AuraEngine.convertToAura()` always passes empty override strings so original title, artist, album, lyrics, chapters, artwork, and custom tags can never be overwritten.
- **Zero-mutation parser fixes (`src/metadata.rs`):**
  - Stopped trimming leading/trailing whitespace and newlines in `set_tag`, `set_tag_if_empty`, ID3v2 (`T*`/`TXXX`/`COMM`/`USLT`/`SYLT`/`CHAP`), Vorbis vendor, WAV `adtl`, AIFF `MARK`, and MP4 `chpl`/`----` values (only stripping `\0` padding).
  - Removed `" / "` substring deduplication in `set_tag` so values literally containing `" / "` are never dropped.
  - Disambiguated colliding bilingual ID3v2 `COMM`/`USLT` frames by 3-byte language code (`lyrics:jpn`, `comment:fra`) and appended multiple `SYLT` frames instead of dropping subsequent frames.
  - Removed fabricated `wav_valid_bits`, `wav_channel_mask`, `wav_ixml`, and `wav_axml` tags from `META`.
  - Saved full padded `id3 `/`ID3 ` chunks verbatim in WAV, AIFF, DSF, and DFF (including trailing padding bytes).
  - Added raw `MP4:chpl`, `MP4:uuid` (XMP), `trak`-level metadata traversal, robust ISO BMFF/QuickTime `meta` FullBox detection, UTF-16/integer `----` freeform atom decoding, raw `MKV:Info` preservation, extra MKV artwork extensions (`.jpeg`/`.webp`/`.gif`/`.bmp`/`.avif`), raised Ogg packet limit with early header stop, and ASF `BOOL`/`WORD` tags.
- **No fabricated `"Unknown"` artist (`src/wasm.rs`, `docs/index.html`, `extension/player.js`):** Replaced `"Untitled AURA"`/`"Untitled DSD AURA"`/`"Unknown"` fallbacks with empty strings when the source file has no embedded title/artist. Bumped `docs/sw.js` to `aura-pwa-v3`.

## [0.3.0] — 2026-12-27

Zero-loss metadata preservation (`XMET`), deep audit bug fixes across Rust/WASM/website/extension, and full codec decoder hardening:

### Added
- **Zero-dependency lossless metadata engine (`src/metadata.rs`):** Extracts structured `META` tags (all keys, multi-value join `" / "`, no 256-comment/6-key caps), cover art (`ARTW`, preferring Front Cover `type == 3`), chapters (`CHAP`), synced lyrics (`LYRC`), and verbatim original raw metadata container blocks (`XMET` schema v1) across **WAV/RF64** (`LIST INFO`/`adtl`, `bext`, `iXML`, `axml`, `cue `, `id3 `, `WAVE_FORMAT_EXTENSIBLE` channel mask/valid bits, and unknown chunks), **FLAC** (`ID3v2`, `VORBIS_COMMENT`, all `PICTURE` blocks, `CUESHEET`, `APPLICATION`, unknown blocks, trailing `ID3v1`/`APEv2`), **AIFF/AIFC** (`NAME`/`AUTH`/`(c) `/`ANNO`/`COMT`/`MARK`/`ID3 `), **AU/SND** annotation, **DSF** (`ID3v2`), **DSDIFF `.dff`** (`COMT`/`DIIN`/`ID3 `), **MP3** (`ID3v2.2/2.3/2.4`, `ID3v1/v1.1`, `APEv2`), **MP4/M4A/ALAC** (`moov/udta/meta/ilst`, `----`, `covr`, `chpl`), **Ogg** (multi-page `OpusTags`, `VorbisComment`, `OggFLAC`, `METADATA_BLOCK_PICTURE`), **WebM/Matroska** (`Info`, `Tags`, `Attachments`, `Chapters`), and **WMA/ASF** (`ContentDescription`, `ExtendedContentDescription`, `WM/Picture`).
- **`XMET` chunk & `DSD1` full metadata support (`src/container.rs`, `docs/SPEC.md`):** Added `RawMetaBlock`, `encode_raw_metadata`/`decode_raw_metadata` (capped at `1024` blocks and `64 MiB` WASM / `128 MiB` native), `DsdExtras`, `encode_dsd_aura_full`, and `decode_dsd_aura_full` (preserving `META`, `CHAP`, `LYRC`, `ARTW`, and `XMET` in `DSD1` containers).
- **WASM, CLI, website & extension metadata inspector (`src/wasm.rs`, `src/main.rs`, `docs/`, `extension/`):** Added `aura_extract_metadata_bundle`, `aura_encode_pcm_f32_with_meta`, and `aura_extract_raw_meta_block` exports (keeps peak WASM RAM minimal by extracting metadata before Web Audio PCM allocation); updated `aura_inspect_json` (PCM & DSD1) to expose `tags`, `rawMetadata`, `rawMetadataBytes`, and `artworkBytes`; added cover art, full `META` tag table, chapters, synced lyrics, and one-click **Download Raw** `XMET` buttons in both the website (`#wb-play`) and MV3 extension (`v1.1.0`, `player.html`). CLI `aura encode` and `aura dsd-encode` now preserve original WAV/DSF metadata automatically; `aura info` displays `Artwork` and `XMET` blocks.
- **DSD1 cryptographic signing & re-signing:** Enabled `ASIG` ECDSA-P256 signing and re-signing on `DSD1` containers (no `SEEK` chunk).

### Fixed
- **Embedded tag overwrite bug (`docs/aura-engine.js`):** Stopped passing filename-parsed `title`/`artist` (including `"Unknown"`) as overrides that wiped real embedded FLAC/WAV/MP3 tags.
- **Decoder hardening (`src/rans.rs`, `src/float_lift.rs`, `src/fec.rs`, `src/wasm_import.rs`):** Added checked arithmetic and allocation bounds across `unlift_f32`/`unlift_f64`, `decode_residuals` (raw length, Rice shift overflow, hybrid frequencies), and `FecStripe::decode` (trailing byte rejection); fixed `decode_flac` trailing `ID3v1`/`APEv2` when `total_samples == 0`, strict `parse_dsf_bytes` chunk/stride/block checks, AIFF `twos` support, and AU EOF truncation validation.
- **Signature & WASM fixes (`src/wasm.rs`, `docs/aura-crypto.js`):** `scan_asig_and_payload_hash` now selects the first `ASIG` chunk; `aura_attach_signature` allows re-signing `DSD1` containers; `aura_decode_spatial_f32` checks `u32::try_from(frames)`; `verifySignature` verifies `sampleRate`, `totalFrames`, and `sourceFormat` against inspected container fields (keeping `v: 1` canonical JSON backwards-compatible).
- **Website & extension bugs (`docs/index.html`, `docs/sw.js`, `extension/player.js`):** Isolated `#wb-play` from top procedural studio `PEAKS`/`DURATION`; fixed `wasmPauseOffset` in `tick()`; clamped `< 0.01s` start offset in playback; cleared stale UI/state on errors; used `BigInt` chunk-size bounds in `detectFparCount`/`wasmCorruptBtn` and disabled `wbVerRepair`/`btnRepairVer` when no `FPAR` chunk exists; refreshed `wsChunks`/`wsRatio` after signing; stripped only known audio extensions when renaming to `.aura`; wrapped `decodeCurrentAudio` and `chrome.runtime.sendMessage({ type: "NOTIFY" })` in `try/catch`; guarded `playMode`/`btnResetHead`/`btnSignCurrent` on `verified`; bumped `docs/sw.js` to `aura-pwa-v2`.

### Tests
- `20/20` unit tests (including 4 new `src/metadata.rs` parser/round-trip tests) and `33/33` integration tests (including `v03_` `XMET` PCM/`FPAR` repair/stream verify, `DSD1` full extras, hardening regressions, and `MetadataBundle` WAV tests), plus end-to-end Node.js smoke tests against the compiled `625,842`-byte (`611 KB`) `docs/aura_decoder.wasm`.

## [0.2.2] — 2026-12-23

Hard-recheck remediation release closing all 10 findings (`R-01`–`R-10`) from the v0.2.1 full hard recheck:

### Fixed
- **`R-01` DSD1 allocation & arithmetic bounds (`src/dsd.rs`):** Validated `sample_rate > 0`, `1 <= ch_count <= 64` (before allocating `Vec::with_capacity`), `ch_len == total_bits.div_ceil(8)`, `checked_mul` total output against `MAX_DSD_OUTPUT_BYTES` (`128 MiB` WASM / `512 MiB` native), `usize::try_from` / `checked_add` for raw and arithmetic ranges, `MODE_ARITH_O10_XOR` channel count, and trailing payload rejection.
- **`R-02` Overflow-safe FEC `K:P` validation & stripe byte cap (`src/fec.rs`, `src/container.rs`):** Added `validate_parity_params` (no addition: rejects `k == 0`, `p == 0`, `p > 16`, `k > 255 - p`) and `MAX_STRIPE_BYTES` (`64 MiB` WASM / `256 MiB` native), reused across `parse_parity_spec`, `FecStripe::build`, `encode_aura_with_options`, and `encode_wav_to_aura_stream_with_meta` (preventing `usize::MAX:1` release wrap-around and `p > 16` pre-stripe accumulation).
- **`R-03` Full-decode track coverage & master agreement (`src/container.rs`):** `decode_aura` now enforces final `AFRM` frame count equals `TrackDesc.total_frames` and channel count matches `t.channels`; both `decode_aura` and `verify_aura_stream` enforce track-0 agreement with master `AHDR` fields.
- **`R-04` Strict `END!` footer & EOF enforcement (`src/container.rs`):** `decode_aura`, `decode_dsd_aura`, `verify_aura_stream`, and `repair_aura_bytes` now require exact `48`-byte `END!` payload length and reject trailing bytes after `END!`.
- **`R-05` Non-destructive exclusive `SEEK` spool file (`src/container.rs`):** Streaming encode now allocates a unique collision-resistant spool filename with `OpenOptions::create_new(true)` in the destination directory and only attaches `SpoolGuard` after creation succeeds.
- **`R-06` Unified block-size validation (`src/container.rs`, `src/main.rs`):** Added `validate_block_size` (`16..=65536`) and enforced it at `encode_aura_with_options` (before mutating `doc`), `encode_wav_to_aura_stream_with_meta`, `cmd_encode`, and `cmd_bench`.
- **`R-07` Strict RF64 `ds64` validation in both WAV parsers (`src/wav.rs`, `src/container.rs`):** Added shared `parse_ds64_chunk` (`>= 28` bytes, exact `tableLength * 12`, `riffSize >= dataSize`, duplicate rejection); removed the `parse_wav` fallback to remaining bytes and enforced `riffSize`, `dataSize`, and `sampleCount` consistency in both `parse_wav` and streaming encode.
- **`R-08` Live playback peak-limiter policy (`src/spatial.rs`):** `render_document_live` now applies a stateful linked peak limiter capped at `opts.normalize_peak_db` (instant attack, ~80 ms release, strict post-release clamp so rising slopes cannot overshoot ceiling, non-finite samples zeroed).
- **`R-09` Spatial, stem, keyframe & DRC metadata validation (`src/container.rs`):** Validated every decoded control float for finiteness and semantic intervals inside `decode_stems`, `decode_objects`, `decode_keyframes`, and `decode_drc`, plus `OBJM` keyframe `frame <= max_track_frames` in `decode_aura`.
- **`R-10` Website `prefers-reduced-motion` accessibility (`docs/index.html`):** Gated JS click sparks, parallax `requestAnimationFrame`, `.tilt-card` 3D tilt, cursor ink trail, touch sway, and phone-motion listeners / iOS permission unlock on `matchMedia("(prefers-reduced-motion: reduce)")` (with live `change` listener, still zero toggle buttons).

### Added
- 9 regression tests (`r01`–`r09`) in `tests/integration.rs` covering every sign-off gate from the v0.2.1 hard recheck.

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
