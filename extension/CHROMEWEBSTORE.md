# CHROMEWEBSTORE.md — AURA Player & Verifier Extension

**Last Updated:** 2026-12-30  
**Version:** 1.1.2  
**Manifest:** V3  
**Category:** Music & Audio / Productivity

## Store Listing Copy

- **Title:** AURA — Lossless & Spatial Audio Player
- **Short Description (≤132 chars):** Play .aura lossless and 3D spatial audio offline, auto-convert renamed music files, and verify cryptographic authenticity.
- **Detailed Description:**
  Open, play, convert, and verify `.aura` audio files directly in your browser without uploading a single byte to any server.
  - Play genuine `.aura` files in untouched full quality or 3D spatial binaural audio with adjustable head orientation (yaw, pitch, roll) and dynamic range profiles.
  - Open or drop any music file renamed to `.aura` (FLAC, WAV/RF64, AIFF/AIFC, AU, DSF, DFF, MP3, M4A/AAC, OGG/Opus, WebM) to automatically convert it into a real `.aura` container tagged honestly with its source fidelity.
  - Scan a local folder on desktop Chromium browsers to convert renamed `.aura` files in place with optional backups.
  - Verify container integrity, per-frame and whole-file checksums, self-healing error-correction parity, and author ECDSA P-256 signatures, and pin trusted signer fingerprints.

## Permissions Justification

| Permission | Plain-English Reason |
| :--- | :--- |
| `storage` | Saves your local extension preferences (auto-open, auto-convert, auto-sign, compression level), your device signing keypair, and your list of pinned trusted signer fingerprints locally on your device. |
| `tabs` | Detects when you open a local `file:///*.aura` audio file in a browser tab so the extension can open it in the built-in offline AURA Player tab instead of triggering a raw file download. |
| `contextMenus` | Adds "Open / Convert with AURA Player" and "Verify .aura Authenticity" items when you right-click an audio element or file link. |
| `notifications` | Confirms to you when a file is opened, converted into a real `.aura` container, or sent to the verifier. |

No broad `<all_urls>` host permissions are requested.

## Privacy & Data Use Disclosure

- **Data collected:** None. All decoding, conversion, hashing, signing, and verification run 100% locally and offline on the user's device.
- **External transmission:** None. Audio files, metadata, artwork, and private signing keys never leave the device.
- **Remote code:** None. All WebAssembly and JavaScript assets are bundled locally in the extension package.

## Assets & Checklist

- [x] `manifest_version: 3`
- [x] `icons/icon-16.png` (16×16), `icons/icon-48.png` (48×48), `icons/icon-128.png` (128×128)
- [x] `'wasm-unsafe-eval'` CSP configured cleanly in `extension_pages`
- [x] No inline scripts or inline event handlers
- [ ] Add 1280×800 store screenshot before Chrome Web Store submission
- [ ] Host live privacy policy URL matching the disclosure above

> Note: The packaged `manifest.json` targets Chromium MV3 (`background.service_worker`). Firefox MV3 (`gecko`) requires `background.scripts` in place of `service_worker` if packaging separately for AMO.

## Version History

- **1.1.2 (2026-12-30):** Hardened URL scheme and settings validation, async race guards across play/decode/artwork/verify, debounced fingerprint verification, Safari `< 15` chunk parser compatibility, separate synced + unsynced lyrics display, `XMET TRUNCATED` badge in Verify, and updated zero-dep Rust WASM decoder.
- **1.1.1 (2026-12-29):** Locked zero-override converter preserving original `META` untouched and storing provenance separately in `PROV`.
- **1.0.0 (2026-12-27):** Initial Manifest V3 release with offline `.aura` playback (Direct & 3D Spatial FFT-HRIR), automatic conversion of renamed audio files, desktop folder scanner, ECDSA P-256 `ASIG` signing, pinned-signer verification, and Reed-Solomon `FPAR` self-healing.
