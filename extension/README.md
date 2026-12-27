# AURA Browser Extension (Manifest V3) & Cross-Platform Setup

Runs **100% offline** with the bundled pure-Rust `aura_decoder.wasm` engine — no servers, no uploads, no external dependencies.

## Install by Platform

### Windows & macOS (Chrome, Edge, Brave, Opera, Arc)
1. Unzip `aura-extension-mv3.zip` (or use this `extension/` folder).
2. Open `chrome://extensions` (or `edge://extensions`).
3. Turn **Developer mode** ON.
4. Click **Load unpacked** and pick the `extension/` folder.
5. Click **Details** on AURA Player and turn ON **Allow access to file URLs** — now opening or double-clicking local `file:///*.aura` files routes straight into the AURA Player & Auto-Converter.

*Bonus desktop option:* Install the official [AURA Studio PWA](https://the-masked-bear.github.io/aura/) from Chrome/Edge — it registers an OS `.aura` double-click file handler directly on Windows and macOS.

### Firefox (Windows, macOS, Linux & Firefox Android)
1. Open `about:debugging#/runtime/this-firefox` (desktop) or load the signed `.xpi` package on Firefox Android.
2. Click **Load Temporary Add-on...** and select `extension/manifest.json`.

### iOS (iPhone / iPad) & Android Chrome
iOS Safari and Android Chrome do not load unpacked desktop extensions. On mobile:
1. Visit **https://the-masked-bear.github.io/aura/** in Safari (iOS) or Chrome (Android).
2. Tap **Share → Add to Home Screen** (iOS) or **Menu → Install app** (Android).
3. The full Player, Converter, Spatial FFT-HRIR engine, and Authenticity Verifier work **offline** right from your home screen.

## What happens when you rename a file to `.aura`?

- **Renaming alone** (e.g. `song.flac` → `song.aura`) only changes the filename label; the bytes stay FLAC/MP3/WAV until processed.
- **When opened, dropped, or scanned by the AURA extension or website**, AURA detects the real format by magic bytes, **automatically converts the bytes into a genuine `.aura` container** (bit-exact lossless for WAV/RF64/FLAC/AIFF/AU/DSF/DFF; transparently tagged `lossy origin` for MP3/M4A/AAC/OGG/Opus/WebM), attaches an **ECDSA P-256 `ASIG` authenticity signature**, plays it immediately, and lets you save/overwrite the genuine file.
- Desktop Chrome/Edge users can click **Scan & Auto-Convert Folder** to automatically detect and convert renamed `.aura` files inside a music folder on disk (with optional `.orig.<ext>` backups).
