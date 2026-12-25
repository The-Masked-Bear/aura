# AURA for Android (`com.themaskedbear.aura`)

Native, zero-external-dependency Android converter, player, verifier, and auto-updater for **`.aura`** lossless audio — powered directly by the pure-Rust `aura-audio` codec engine (`libaura_jni.so`, compiled for `arm64-v8a`, `armeabi-v7a`, and `x86_64` with 16 KB ELF page alignment for Android 15/16).

## What's New in `v0.2.7`

- **Major stability & bug-fix audit:**
  - **Serialized audio engine:** Eliminated concurrent `openAndPlay` race conditions and UI-thread ANRs on `seek` / `setOptions` / `setOutputMode` via a dedicated single-thread command executor and generation counters.
  - **Zero-skip pause/resume:** Preserves unwritten `AudioTrack` buffer tails across pause/resume cycles instead of discarding samples.
  - **Faster track switching:** Rust decode worker starts lazily after hardware sample rate and audio options are finalized (no redundant thread restarts on open).
  - **Lifecycle & crash hardening:** Proper `onStopped()` sync from notification `Stop` and sleep timer, `onTaskRemoved()` cleanup when paused, animation-cancel guards against blank sheets on rapid dismiss/reopen, keyboard IME handling so search/tag inputs never collide with the bottom dock, and atomic `library.json` saves with in-memory caching.
  - **Converter & updater hardening:** Automatic RAII cleanup of partial `.aura` outputs on failed WAV/FLAC encodes, `frame_bps > target_bps` guard, FLAC residual quotient overflow guard, orphan MediaStore `IS_PENDING` cleanup on failed export, exact `.apk.sha256` asset matching with retry & fail-closed rejection, `Locale.US` formatting, and `H:MM:SS` duration display.
  - **Visual & contrast polish:** Explicit multi-stop scrim keeps white titles readable even on bright covers, neutral pearl/sage palette for monochrome album art, thumbnail cache keyed by file size & `mtime`, wider single-line timestamps, zero underrun drawable churn, and draft/scroll preservation on Convert.
- **New player & library features:**
  - **Shuffle & Repeat** (`Off` / `All` / `One`) in Now Playing & Queue + **Shuffle All** in Library.
  - **Sleep Timer** (`Off`, `15m`, `30m`, `60m`, `Track End`) with live remaining countdown.
  - **Live Queue controls:** Play Next insertion, active queue order reflecting Shuffle, and per-row removal.
  - **Share `.aura` files** directly via `AuraFileProvider` (`/aura/` route).
  - **Smart file routing & BLAKE3 deduplication:** Picking FLAC/WAV in Library `Open` converts it; picking `.aura` in Convert plays it; re-opening/scanning existing `.aura` files reuses the library copy instead of duplicating storage.
  - **Batch conversion polish:** `Cancel` button while encoding, `Clear` button on results, delete confirmation dialog, album metadata persistence & search, and horizontal swipe left/right on the Mini-Player to skip tracks.

## Previously in `v0.2.6`

- **Material 3 Expressive UI redesign:**
  - **Warm sage-charcoal dark palette** (`#10130F` background, `#1A1E18` cards, `#A4DCA2` sage-mint primary, optional `#F6FAF1` sage-cream light mode) plus dynamic pastel tinting extracted from each track's album artwork.
  - **Animated wavy progress bar:** Runs along the very top edge of the docked Mini-Player and doubles as the interactive Now Playing scrubber (gently ripples while playing, flattens when paused) with a vertical pill thumb & end dot.
  - **Full-bleed Now Playing sheet:** Upper album art melts seamlessly into the deep art-tinted bottom surface, with left-aligned title/artist + live 1-line lyric preview, 3-pill horizontal transport controls (with morphing `Play/Pause` pill), live media volume slider (`STREAM_MUSIC`), and bottom action chips (`Lyrics` · connected `Spatial FX` / `Meter` · `Output`).
  - **Heavily blurred Lyrics & Spatial modes:** Tap any lyric line to seek; orbit 3D spatial sound with direct `Spatial FX`, `Gyro`, and `Re-center` pills.
  - **Searchable Library:** Rounded pill search bar (live filtering), underline category tabs (`Songs` · `Hi-Res` · `DSD`), sort pill (`Latest` / `Title` / `Quality`), and connected `List` / `Grid` view toggle with 2-column square art cards.
  - **Expressive Convert & Integrity screens:** Stacked grouped cards (`24dp` outer / `8dp` inner corners), chunky checkmark toggle switches, and inline lossy-blocking info callout.
  - **In-app bottom sheet modals:** Rounded bottom sheets for **Audio Output & Signal Path** (stacked checkmark rows for `Auto 32f` / `16-bit PCM` / `48k Safe`), **Queue**, and **Track Actions**.
  - **Organic fallback artwork & redesigned launcher icon:** Cached scalloped abstract artwork for untagged files and a sage-charcoal/mint waveform app emblem.

## Previously in `v0.2.5`

- **Complete UI/UX redesign:** Replaced the boxy grid-paper interface with a calm, OLED obsidian player (optional light mode).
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

Output: `dist/aura-android-v0.2.7.apk`.

For seamless in-place Android auto-updates across future GitHub Actions releases, set these repository secrets once:
- `AURA_KEYSTORE_B64` (base64 of your `.jks` signing keystore)
- `AURA_KEY_ALIAS`
- `AURA_KEY_PASS`

> Note: Moving between differently signed builds requires uninstalling the old APK once if the certificates differ. Verified via host Rust tests (including `/usr/bin/flac` bit-exact checks, direct passthrough, and sinc resampler pitch/frame locks), `aapt2`, 16 KB `zipalign`, JNI symbol checks, and `apksigner verify` — physical-device Android HAL quirks have not been tested on real hardware in this environment.
