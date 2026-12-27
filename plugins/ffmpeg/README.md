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
3. Configure FFmpeg with `--enable-libaura --extra-cflags="-DAURA_FFMPEG_IN_TREE"` (for FFmpeg 6.x/7.x `FFInputFormat`). For FFmpeg 5.x/standalone `AVInputFormat`, omit `AURA_FFMPEG_IN_TREE`.
4. Note: [aura-ffmpeg.patch](aura-ffmpeg.patch) is a minimal reference diff; line numbers vary across FFmpeg releases, whereas `auradec.c` itself is compiled and smoke-tested on every CI run.
