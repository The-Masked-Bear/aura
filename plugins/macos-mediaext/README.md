# AURA macOS 15+ MediaExtension Format Reader (`AuraFormatReader.appex`)

Uses Apple's official **macOS 15 Sequoia `MediaExtension.framework`** (`MEFormatReader`) backed by the zero-dependency pure-Rust static library `libaura_c.a`. Exposes uncompressed Linear PCM directly to **QuickTime Player, Finder Quick Look, Safari, and AVFoundation apps** (no second decoder extension required).

## Honest macOS Compatibility
- **QuickTime Player / Finder Quick Look / Safari / AVFoundation:** Supported on **macOS 15+** once signed with an Apple Developer Team ID provisioning profile and enabled in System Settings.
- **Apple Music (`Music.app`):** Apple does **not** allow third-party `MediaExtension` format readers inside `Music.app`.
- **Current limitations:** Buffers files up to 512 MiB in memory via `libaura_c.a` (no incremental `SEEK` streaming yet), does not decode `DSD1` 1-bit audio, and does not yet expose `META`/`PROV`/`XMET`/`ASIG` through `aura_c.h` (`loadMetadata` returns empty).
- **Signing requirement:** Apple enforces the `com.apple.developer.mediaextension.formatreader` entitlement on an explicit App ID — CI builds and tests the Rust `libaura_c.a` static library and type-checks the Swift extension (`-target arm64-apple-macos15.0` on Xcode 26 / `macos-latest`), while building & signing the `.appex` host app requires Xcode on a Mac with your own Apple Developer Team ID. (Note: Xcode 16.4 / `MacOSX15.5.sdk` exhibits a Swift compiler diagnostic on `NS_SWIFT_ASYNC_NAME(getter:...)` protocol requirements in `MEFormatReader.h`; use Xcode 26+ when compiling the Swift target targeting macOS 15.0+.)

## Build & Enable on a Mac (macOS 15+ / Xcode 26+)
```bash
# 1. Build the zero-dependency Rust static library
cargo build --release --manifest-path plugins/macos-mediaext/aura-c/Cargo.toml

# 2. Generate Xcode project (install xcodegen via brew if needed)
cd plugins/macos-mediaext && xcodegen generate

# 3. Open AuraMediaExtension.xcodeproj in Xcode:
#    - Set your Apple Developer Team on both targets
#    - Enable the "Media Extension Format Reader" capability on AuraFormatReader
#    - Build & Run AuraMediaHost.app

# 4. Turn it ON in macOS:
#    System Settings → General → Login Items & Extensions → Media Extensions → AURA Format Reader
```
