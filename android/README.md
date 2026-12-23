# AURA for Android (`com.themaskedbear.aura`)

Native, zero-external-dependency Android converter, player, and verifier for **`.aura`** lossless audio — powered directly by the pure-Rust `aura-audio` codec engine (`libaura_jni.so`, compiled for `arm64-v8a`, `armeabi-v7a`, and `x86_64` with 16 KB ELF page alignment for Android 15/16).

## Features

- **Convert tab — Bit-exact lossless multi-file converter**
  - Supported inputs (detected by magic bytes, not file extension):
    - **WAV / RF64** (`Int16`, `Int24`, `Int32`, `Float32`, `Float64`, `WAVE_FORMAT_EXTENSIBLE`, bounded-RAM streaming for files > 128 MiB)
    - **FLAC** (`8`–`32`-bit, `1`–`8` ch, full `CONSTANT`/`VERBATIM`/`FIXED`/`LPC`/Rice decoder with `VORBIS_COMMENT` metadata & `PICTURE` art extraction)
    - **AIFF / AIFC** (`NONE` BE, `sowt` LE, `fl32`/`FL32`, `fl64`/`FL64`)
    - **Sun/NeXT AU / SND** (`Int16`, `Int24`, `Int32`, `Float32`, `Float64`)
    - **Sony DSF** (`DSD64`–`DSD512`, 1-bit lossless → `DSD1`)
    - **DSDIFF (`.dff`)** (uncompressed 1-bit `DSD64`–`DSD512` → `DSD1`)
  - Strict lossy rejection (never transcodes lossy audio): `MP3`, `AAC` (ADTS/M4A), `Opus`, `Vorbis`, `WMA`, `AC-3`/`E-AC-3`, `WebM`/`MKV`, `AMR`.
  - Not yet bundled in Android v0.2.2: `ALAC (.m4a)`, `WavPack (.wv)`, `Monkey's Audio (.ape)`, `Ogg-FLAC`, compressed `DST` inside `.dff`.
  - Presets (`FAST` / `DEFAULT` / `MAX`), Reed-Solomon self-healing parity (`OFF` / `RS(16:2)` / `RS(16:4)`), optional tag override, post-encode `verify_aura_stream` check, copyable `BLAKE3-256` hash, and export to `Downloads/AURA/`.

- **Player tab — Local `.aura` playback & 3D spatial engine**
  - Opens `.aura` files straight from Android's Files app (`ACTION_VIEW`), share intents (`ACTION_SEND`), or the in-app picker & local library.
  - Renders PCM / 3D spatial / HOA / stems through `AudioTrack` (`ENCODING_PCM_FLOAT`, 32-bit IEEE float stereo; falls back to 16-bit PCM only if a device rejects float output).
  - Plays 1-bit `DSD1` `.aura` files via real-time **`DSD→PCM 44.1 kHz` preview** while preserving the archived 1-bit PDM stream strictly untouched.
  - Background foreground `MediaPlaybackService` with lock-screen / Bluetooth `MediaSession` controls.
  - Interactive `PEAK` waveform scrubber with chapter markers, synced lyric banner, 3D head-tracking radar (touch or optional phone gyroscope via `TYPE_GAME_ROTATION_VECTOR`), `FFT-HRIR` binaural toggle, and DRC profile switching (`reference` / `cinema` / `night`).

- **Verify tab — Integrity check & Reed-Solomon self-healing**
  - Full streaming chunk + `BLAKE3-256` master hash verification.
  - `repair_aura_bytes` reconstruction of corrupted `AFRM` frames using embedded `FPAR` parity stripes, footer re-signing, and re-verification.

## Zero-Dependency Build

Requires only JDK 11+, Android SDK (`platforms/android-35`, `build-tools/35.0.0`), Android NDK `27.2.12479018`, and Rust targets:

```bash
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
./android/build.sh
```

Output: `dist/aura-android-v0.2.2.apk` (zero Maven, zero Gradle downloads, zero `crates.io` dependencies).

To sign with your own release keystore:

```bash
AURA_KEYSTORE=/path/to/release.jks \
AURA_KEY_ALIAS=myalias \
AURA_KEY_PASS=mypassword \
./android/build.sh
```

## Host Verification

```bash
cargo test --manifest-path android/aura-jni/Cargo.toml
```

Tests include bit-exact FLAC decoding verified against `/usr/bin/flac` (`16-bit`/`24-bit`, mono/stereo, `-0`/`-5`/`-8`), AIFF/AIFC, AU/SND, DSF, DSDIFF (`.dff`), lossy magic-byte rejections, `convert`/`verify`/`repair`/`inspect`, and `PlayerSession` PCM + DSD preview roundtrips.

## Architecture

- `android/aura-jni/` — standalone Rust crate (`staticlib`) + thin `jni_bridge.c` NDK shim linked into a single `libaura_jni.so` per ABI. Keeps the root `aura-audio` crate untouched and zero-dependency.
- `android/app/` — pure Android SDK (`minSdk 26`, `targetSdk 35`) UI & `MediaPlaybackService` styled to match The-Masked-Bear neobrutalist design system (`#F4F4F0` grid, dark mode, thick borders, offset shadows).
- `android/build.sh` — direct `cargo` + NDK `clang` + `aapt2` + `javac` + `d8` + `zipalign -P 16` + `apksigner` pipeline.

> **Verification note:** Build artifacts are verified via host Rust unit/integration tests (including `/usr/bin/flac` bit-exact checks), `aapt2`, `readelf` 16 KB LOAD alignment checks, exported JNI symbol checks, and `apksigner verify`. Not yet tested on a physical Android handset.
