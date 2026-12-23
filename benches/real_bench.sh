#!/usr/bin/env bash
# Reproducible real-world lossless audio benchmark comparing Raw PCM, FLAC -8, WavPack -hx, and AURA v0.2.
#
# Usage:
#   ./benches/real_bench.sh /path/to/folder-of-wav-files
#
# Suggested public-domain / CC-licensed real studio masters:
#   - EBU SQAM (Sound Quality Assessment Material) 16-bit/44.1 kHz WAV set
#   - 2L Nordic Sound Hi-Res Test Bench (24-bit/96 kHz, 24-bit/192 kHz, DXD 352.8 kHz, DSD64/128)
#   - Your own DAW exports (16/24/32i/32f/64f WAV or RF64)

set -euo pipefail

DIR="${1:-}"
if [[ -z "$DIR" || ! -d "$DIR" ]]; then
  echo "Usage: $0 <directory-containing-wav-files>" >&2
  exit 1
fi

AURA_BIN="${AURA_BIN:-./target/release/aura}"
if [[ ! -x "$AURA_BIN" ]]; then
  echo "Building AURA release binary..."
  cargo build --release
  AURA_BIN="./target/release/aura"
fi

TMP_DIR="$(mktemp -d)"
trap 'rm -rf "$TMP_DIR"' EXIT

printf "%-42s %10s %10s %10s %10s %9s %9s\n" "File" "Raw PCM" "FLAC -8" "WV -hx" "AURA" "vs FLAC" "vs WV"
printf "%s\n" "----------------------------------------------------------------------------------------------------------"

shopt -s nullglob
for wav in "$DIR"/*.wav "$DIR"/*.WAV; do
  name="$(basename "$wav")"
  raw="$(stat -c%s "$wav" 2>/dev/null || stat -f%z "$wav")"

  flac_sz="N/A"
  vs_flac="N/A"
  if command -v flac >/dev/null 2>&1; then
    flac_out="$TMP_DIR/out.flac"
    if flac -8 -f -s "$wav" -o "$flac_out" 2>/dev/null; then
      fb="$(stat -c%s "$flac_out" 2>/dev/null || stat -f%z "$flac_out")"
      flac_sz="$(awk -v b="$fb" 'BEGIN{printf "%.1fKB", b/1024}')"
    fi
  fi

  wv_sz="N/A"
  vs_wv="N/A"
  if command -v wavpack >/dev/null 2>&1; then
    wv_out="$TMP_DIR/out.wv"
    if wavpack -q -y -hx "$wav" -o "$wv_out" 2>/dev/null; then
      wb="$(stat -c%s "$wv_out" 2>/dev/null || stat -f%z "$wv_out")"
      wv_sz="$(awk -v b="$wb" 'BEGIN{printf "%.1fKB", b/1024}')"
    fi
  fi

  aura_out="$TMP_DIR/out.aura"
  "$AURA_BIN" encode "$wav" "$aura_out" --level default >/dev/null
  ab="$(stat -c%s "$aura_out" 2>/dev/null || stat -f%z "$aura_out")"

  if [[ "$flac_sz" != "N/A" ]]; then
    vs_flac="$(awk -v a="$ab" -v f="$fb" 'BEGIN{printf "%+.2f%%", (a-f)/f*100}')"
  fi
  if [[ "$wv_sz" != "N/A" ]]; then
    vs_wv="$(awk -v a="$ab" -v w="$wb" 'BEGIN{printf "%+.2f%%", (a-w)/w*100}')"
  fi

  raw_kb="$(awk -v b="$raw" 'BEGIN{printf "%.1fKB", b/1024}')"
  aura_kb="$(awk -v b="$ab" 'BEGIN{printf "%.1fKB", b/1024}')"
  printf "%-42.42s %10s %10s %10s %10s %9s %9s\n" "$name" "$raw_kb" "$flac_sz" "$wv_sz" "$aura_kb" "$vs_flac" "$vs_wv"
done
