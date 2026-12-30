#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
if [[ -n "${1:-}" ]]; then
  SRC="$1"
elif [[ -f "$SCRIPT_DIR/libaura_plugin.so" ]]; then
  SRC="$SCRIPT_DIR/libaura_plugin.so"
else
  SRC="$SCRIPT_DIR/build/libaura_plugin.so"
fi

if [[ ! -f "$SRC" ]]; then
  echo "Plugin not found: $SRC" >&2
  echo "Run 'make rust-lib && make' first (or pass the path to libaura_plugin.so)." >&2
  exit 1
fi

SUDO=""
if [[ "${EUID:-$(id -u)}" -ne 0 ]]; then
  SUDO="sudo"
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
$SUDO install -d -m 0755 "$DEST"
$SUDO install -m 0644 "$SRC" "$DEST/$(basename "$SRC")"

if command -v vlc-cache-gen >/dev/null 2>&1; then
  $SUDO vlc-cache-gen "$PLUGINS_DIR" || true
else
  for cache_gen in \
    /usr/lib/x86_64-linux-gnu/vlc/vlc-cache-gen \
    /usr/lib/aarch64-linux-gnu/vlc/vlc-cache-gen \
    /usr/lib/vlc/vlc-cache-gen \
    /usr/local/lib/vlc/vlc-cache-gen; do
    if [[ -x "$cache_gen" ]]; then
      $SUDO "$cache_gen" "$PLUGINS_DIR" || true
      break
    fi
  done
fi

echo "Done! VLC can now open and seek .aura files directly."
