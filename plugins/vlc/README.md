# AURA VLC 3.x Demux Plugin (`libaura_plugin.so`)

Native VLC 3.x demuxer module backed by the zero-dependency pure-Rust `libaura_c.a` static library. Lets **VLC** open, seek, and play `.aura` lossless and 3D spatial audio files (rendered to stereo Float32 binaural) with zero signing gates.

## Build & Install (Linux)
```bash
sudo apt-get install libvlc-dev libvlccore-dev pkg-config
cd plugins/vlc
make rust-lib
make
./install-vlc-plugin.sh
```

Or test without installing system-wide using VLC's plugin path override:
```bash
mkdir -p /tmp/vlc-aura/demux
cp build/libaura_plugin.so /tmp/vlc-aura/demux/
VLC_PLUGIN_PATH=/tmp/vlc-aura cvlc path/to/file.aura
```

## Notes
- Detects genuine `AURA\x00\x01\x00\x00` headers with priority `60`, plus renamed `WAV/RF64` files **only** when the filename ends in `.aura` (so regular `.wav` files continue using VLC's built-in WAV demuxer).
- Outputs standard uncompressed PCM (`s16l`, `s24l`, `s32l`, or `fl32`) directly into VLC's audio pipeline with sample-accurate seeking.
- **Current limitations:** Buffers files up to 512 MiB in memory via `libaura_c.a` (no incremental `SEEK` streaming yet), does not decode `DSD1` 1-bit audio, and does not yet expose `META`/`PROV`/`XMET`/`ASIG` through `aura_c.h`.
- macOS / Windows VLC SDK builds can compile the exact same [aura_vlc.c](aura_vlc.c) against the platform's VLC 3.x SDK headers and target `libaura_c.a` / `aura_c.lib`.
