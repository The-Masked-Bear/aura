# AURA for Android (`com.themaskedbear.aura`)

Native, zero-external-dependency Android converter, player, verifier, and auto-updater for **`.aura`** lossless audio — powered directly by the pure-Rust `aura-audio` codec engine (`libaura_jni.so`, compiled for `arm64-v8a`, `armeabi-v7a`, and `x86_64` with 16 KB ELF page alignment for Android 15/16).

## What's New in `v0.2.5`

- **Complete flagship UI/UX redesign:** Replaced the boxy grid-paper interface with a calm, OLED obsidian Apple-Music-inspired player (optional light mode).
  - **Edge-to-edge dynamic ambient wallpaper:** Extracts a 2-color palette from embedded cover art and generates a silky 3-pass blurred background behind Now Playing.
  - **Floating frosted Mini-Player pill + bottom tab bar:** `Library`, `Convert`, and `Verify` with crisp procedural 24×24 vector icons (zero emoji, zero bitmap icons).
  - **Full-screen Now Playing sheet:** Swipe-down drag handle, artwork scale breathing (`0.89 → 1.00`), karaoke synced lyrics (tap line to seek), glass 3D spatial radar, minimal expanding scrubber / borderless waveform toggle, and hairline L/R studio peak meter.
  - **Interactive Signal Path modal:** Tap the Lossless pill or `⋯` button to inspect live `SRC → OUT` path, underruns, `BLAKE3-256`, and switch `Auto 32f` / `16-bit` / `48k Safe`, `Direct` vs `Spatial FX`, and `DRC`.
  - **Apple-style Library & Settings:** Async cached cover-art thumbnails per track, animated 3-bar equalizer indicator, clean hairline list dividers, segmented controls, and redesigned obsidian/crimson app icon.

## Previously Fixed in `v0.2.4`

- **Fixed speed drift, skipping, and distortion during playback:**
  - `MediaPlaybackService` now writes in a strict `AudioTrack.write()` loop (never silently dropping partial writes or error codes).
  - Verifies `track.getSampleRate()` after creation and locks Rust's **16-tap Blackman-Harris windowed-sinc resampler** to the hardware's exact sample rate (eliminates chipmunk/slow-mo playback when a phone HAL rewrites `44.1 kHz` / `96 kHz` to `48 kHz`).
  - Uses a generous `>= 250 ms` `AudioTrack` ring buffer + `2048`-frame JNI blocks (eliminating constant underruns/crackling on mobile CPUs).
  - Added an **Output Engine selector** right in the Player (`AUTO 32f`, `16-BIT PCM`, `48k SAFE`) plus live `PATH: ... · N underruns` telemetry.
- **Bit-transparent `DIRECT` playback by default:** Plain stereo/mono `.aura` files bypass synthetic HRIR binaural processing and the `-1 dB` pumping limiter unless you manually enable `SPATIAL / HEAD-TRACK FX` or change `DRC`.
- **Streaming `< 4 MiB` player + instant seek:** Replaced full-song `decode_aura()` + full-song clone inside `player.rs` with a `SEEK`-indexed single-block reader with per-frame `BLAKE3-128` verification.
- **Major UI/UX & Android audio hygiene overhaul:**
  - Embedded `ARTW` album art display (plus spinning geometric vinyl fallback) in both the Player and lock-screen/notification.
  - Persistent bottom **Mini-Player bar** across tabs.
  - Real-time dual-channel segmented `L` / `R` LED peak meter.
  - Full `PREV` / `-10s` / `PLAY` / `+10s` / `NEXT` / `STOP` queue controls + `auto-advance`.
  - `AudioManager` audio focus (pause/duck) and `ACTION_AUDIO_BECOMING_NOISY` (instant pause on headphone unplug).
  - Live conversion progress bar + elapsed timing + tactile press animations.
- **FLAC robustness polish:** Verified frame-header `sr_code` consistency and added negative LPC `qlp_shift` handling.

## Supported / Rejected Formats

- **Supported lossless inputs (magic-byte detected):** `WAV / RF64` (`8`/`16`/`24`/`32`-bit PCM, `32`/`64`-bit float), `FLAC` (`8`–`32`-bit, `1`–`8` ch, Vorbis comments + cover art, ID3v2-safe), `AIFF / AIFC` (`NONE`, `sowt`, `fl32`, `fl64`), `AU / SND`, `DSF`, `DSDIFF (.dff)`.
- **Rejected lossy inputs:** `MP3`, `AAC` (ADTS/M4A), `Opus`, `Vorbis`, `WMA`, `AC-3`/`E-AC-3`, `WebM`/`MKV`, `AMR`.
- **Not yet bundled:** `ALAC (.m4a)`, `WavPack (.wv)`, `Monkey's Audio (.ape)`, `Ogg-FLAC`, compressed `DST` inside `.dff`.

## Build & Persistent Auto-Update Signing

```bash
rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
./android/build.sh
```

Output: `dist/aura-android-v0.2.4.apk`.

For seamless in-place Android auto-updates across future GitHub Actions releases, set these repository secrets once:
- `AURA_KEYSTORE_B64` (base64 of your `.jks` signing keystore)
- `AURA_KEY_ALIAS`
- `AURA_KEY_PASS`

> Note: Moving between differently signed builds requires uninstalling the old APK once if the certificates differ. Verified via host Rust tests (including `/usr/bin/flac` bit-exact checks, direct passthrough, and sinc resampler pitch/frame locks), `aapt2`, 16 KB `zipalign`, JNI symbol checks, and `apksigner verify` — physical-device Android HAL quirks have not been tested on real hardware in this environment.
