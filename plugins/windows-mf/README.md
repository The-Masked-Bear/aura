# AURA Windows Media Foundation Extension (`aura_mf.dll`)

Native pure-Rust COM `IMFByteStreamHandler` + `IMFMediaSource` + `IMFMediaStream` plugin that lets **Windows Media Player Legacy (`wmplayer.exe`)** and Win32 Media Foundation applications open and play `.aura` files directly (plus renamed `WAV/RF64` files).

## Install (Windows 10 / 11 x64)
1. Download `aura-windows-mf-x64.zip` from GitHub Releases / Actions artifacts and unzip it.
2. Open **PowerShell as Administrator** inside the unzipped folder.
3. Run:
   ```powershell
   powershell -ExecutionPolicy Bypass -File .\install-aura-windows.ps1
   ```
4. Open any `.aura` file in **Windows Media Player Legacy (`wmplayer.exe`)**.

To remove cleanly:
```powershell
powershell -ExecutionPolicy Bypass -File .\uninstall-aura-windows.ps1
```

## Windows 11 Legacy vs. New Media Player App
- **Windows Media Player Legacy (`wmplayer.exe`) & Win32 Media Foundation apps:** Work immediately via `aura_mf.dll` + `regsvr32`.
- **New Windows 11 `Media Player` app (MSIX/UWP):** Microsoft restricts this app to **Store / signed MSIX `uap4:MediaCodec` extensions** — unpackaged registry DLLs are ignored by the modern UWP shell. A draft reference `AppxManifest.xml` is included in this folder for MSIX Store packaging when paired with a WinRT `IMFTransform` host and signed with a trusted certificate.
- **Current limitations:** Buffers files up to 512 MiB in memory (no incremental `SEEK` streaming yet), does not decode `DSD1` 1-bit audio, and does not yet expose `META`/`PROV`/`XMET`/`ASIG` via Media Foundation property stores. The module definition file targets `x64` (`aura_mf.def`); 32-bit `x86` builds use stdcall-decorated export names.

## Build from Source (Windows x64)
```powershell
cargo build --release --manifest-path plugins/windows-mf/Cargo.toml
```
