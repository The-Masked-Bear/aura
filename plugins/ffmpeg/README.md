# AURA FFmpeg `libavformat` Demuxer (`auradec.c`)

Native FFmpeg `libavformat` demuxer backed by the zero-dependency pure-Rust `libaura_c.a` static library. Because it emits standard uncompressed PCM codec IDs (`PCM_S16LE`, `PCM_S24LE`, `PCM_S32LE`, `PCM_F32LE`), **FFmpeg, ffprobe, ffplay, mpv**, and any `libavformat`-based player get full `.aura` lossless and 3D spatial audio playback (including sample-accurate seeking) with no separate `libavcodec` decoder required.

## Standalone Build & Smoke Test (Linux)
```bash
sudo apt-get install libavformat-dev libavcodec-dev libavutil-dev pkg-config
cd plugins/ffmpeg
make rust-lib
make test
```

## Integrating into an FFmpeg Source Tree
1. Build and install `libaura_c.a` and `aura_c.h`:
   ```bash
   cargo build --release --manifest-path plugins/macos-mediaext/aura-c/Cargo.toml
   sudo cp plugins/macos-mediaext/aura-c/target/release/libaura_c.a /usr/local/lib/
   sudo cp plugins/macos-mediaext/aura-c/include/aura_c.h /usr/local/include/
   ```
2. Copy `plugins/ffmpeg/auradec.c` into `<ffmpeg>/libavformat/auradec.c` and apply `plugins/ffmpeg/aura-ffmpeg.patch` (adjusting line offsets if your FFmpeg branch differs):
   ```bash
   git apply plugins/ffmpeg/aura-ffmpeg.patch
   ```
3. Configure FFmpeg with `--enable-libaura --extra-cflags="-DAURA_FFMPEG_IN_TREE"` (for FFmpeg 6.x/7.x/8.x `FFInputFormat`). Note that FFmpeg 5.x also uses the internal `FFInputFormat` in-tree; without `AURA_FFMPEG_IN_TREE`, `auradec.c` compiles the standalone `aura_ff_*` C entry points for external linking and smoke testing.
4. **Current limitations:** Buffers files up to 512 MiB in memory via `libaura_c.a` (no incremental `SEEK` streaming yet), does not decode `DSD1` 1-bit audio, and does not yet expose `META`/`PROV`/`XMET`/`ASIG` through `aura_c.h`.
5. Note: [aura-ffmpeg.patch](aura-ffmpeg.patch) is a minimal reference diff; line numbers vary across FFmpeg releases, whereas `auradec.c` itself is compiled and smoke-tested on every CI run.
