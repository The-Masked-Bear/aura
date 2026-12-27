#!/usr/bin/env bash
set -euo pipefail

SRC="${1:-build/libaura_plugin.so}"
if [[ ! -f "$SRC" ]]; then
  echo "Plugin not found: $SRC" >&2
  echo "Run 'make rust-lib && make' first." >&2
  exit 1
fi

PLUGINS_DIR=""
if command -v pkg-config >/dev/null 2>&1 && pkg-config --exists vlc-plugin; then
  PLUGINS_DIR="$(pkg-config --variable=pluginsdir vlc-plugin)"
fi

if [[ -z "$PLUGINS_DIR" ]]; then
  for cand in \
    /usr/lib/x86_64-linux-gnu/vlc/plugins \
    /usr/lib/aarch64-linux-gnu/vlc/plugins \
    /usr/lib/vlc/plugins \
    /usr/local/lib/vlc/plugins; do
    if [[ -d "$cand" ]]; then
      PLUGINS_DIR="$cand"
      break
    fi
  done
fi

if [[ -z "$PLUGINS_DIR" ]]; then
  echo "Could not detect VLC plugins directory. Copy $SRC into <vlc>/plugins/demux/ manually." >&2
  exit 1
fi

DEST="$PLUGINS_DIR/demux"
echo "Installing $SRC -> $DEST/"
sudo install -d -m 0755 "$DEST"
sudo install -m 0644 "$SRC" "$DEST/$(basename "$SRC")"

if command -v vlc-cache-gen >/dev/null 2>&1; then
  sudo vlc-cache-gen "$PLUGINS_DIR" || true
elif [[ -x /usr/lib/x86_64-linux-gnu/vlc/vlc-cache-gen ]]; then
  sudo /usr/lib/x86_64-linux-gnu/vlc/vlc-cache-gen "$PLUGINS_DIR" || true
fi

echo "Done! VLC can now open and seek .aura files directly."
