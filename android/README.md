# AURA for Android (`com.themaskedbear.aura`)

Native, zero-external-dependency Android converter, player, verifier, and auto-updater for **`.aura`** lossless audio — powered directly by the pure-Rust `aura-audio` codec engine (`libaura_jni.so`, compiled for `arm64-v8a`, `armeabi-v7a`, and `x86_64` with 16 KB ELF page alignment for Android 15/16).

## What's Fixed in `v0.2.3`

- **Bounded-RAM streaming FLAC & WAV converters (`< 4 MiB` RAM):** Eliminated full-song in-memory `Vec<Vec<i64>>` + duplicate canonical buffer allocations that could OOM-kill long 16/24/32-bit Hi-Res songs on phones.
- **Real-world format quirks:** Supports ID3v2-wrapped `.flac` files (including stacked ID3v2 headers), `total_samples == 0` streamed FLACs with trailing padding, `frame_bps != STREAMINFO bps`, 8-bit unsigned WAV (widened losslessly to `Int16`), odd-sized `LIST`/`INFO` chunks, and live-recorder `0xFFFFFFFF` WAV sizes.
- **Open `.aura` files directly from your phone:** Registered `ACTION_VIEW` for `application/octet-stream`, `audio/*`, and `pathSuffix=".aura"` (API 31+) + legacy `pathPattern` + `ACTION_SEND`/`ACTION_SEND_MULTIPLE`; fixed cold-start playback queueing (`pendingPlayPath`); added 8-byte magic probing (`AURA\0\x01\0\0`) for extensionless `content://` URIs.
- **Auto-save to `Downloads/AURA/` + Folder Scanner + `SAVE AS`:** Converted tracks auto-save into public `Downloads/AURA/` (toggleable), and both Convert & Player tabs include a recursive `SCAN FOLDER` (`ACTION_OPEN_DOCUMENT_TREE`) button.
- **Built-in GitHub Releases Auto-Updater:** Checks `The-Masked-Bear/aura` releases (silently every 6 h + manual **`UPDATE`** button), downloads `aura-android-vX.Y.Z.apk` with live progress, verifies its exact **SHA-256** checksum against `.apk.sha256`, and launches Android's package installer via the zero-dep `AuraFileProvider`.

## Supported / Rejected Formats

- **Supported lossless inputs (magic-byte detected):** `WAV / RF64` (`8`/`16`/`24`/`32`-bit PCM, `32`/`64`-bit float), `FLAC` (`8`–`32`-bit, `1`–`8` ch, Vorbis comments + cover art, ID3v2-safe), `AIFF / AIFC` (`NONE`, `sowt`, `fl32`, `fl64`), `AU / SND`, `DSF`, `DSDIFF (.dff)`.
- **Rejected lossy inputs:** `MP3`, `AAC` (ADTS/M4A), `Opus`, `Vorbis`, `WMA`, `AC-3`/`E-AC-3`, `WebM`/`MKV`, `AMR`.
- **Not yet bundled:** `ALAC (.m4a)`, `WavPack (.wv)`, `Monkey's Audio (.ape)`, `Ogg-FLAC`, compressed `DST` inside `.dff`.

## Build & Persistent Auto-Update Signing

```bash
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
./android/build.sh
```

Output: `dist/aura-android-v0.2.3.apk`.

For seamless in-place Android auto-updates across future GitHub Actions releases, set these repository secrets once:
- `AURA_KEYSTORE_B64` (base64 of your `.jks` signing keystore)
- `AURA_KEY_ALIAS`
- `AURA_KEY_PASS`

> Note: Moving from `v0.2.2` to `v0.2.3` (or whenever changing signing keys) requires uninstalling the old APK once if the certificates differ. Verified via host Rust tests (including `/usr/bin/flac` bit-exact checks), `aapt2`, 16 KB `zipalign`, JNI symbol checks, and `apksigner verify` — not yet tested on a physical Android device in this environment.
