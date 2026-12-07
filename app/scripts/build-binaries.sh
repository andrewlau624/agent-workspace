#!/bin/sh
# Builds the two executables the app bundle carries next to its own (tauri.conf.json > bundle.externalBin):
# the release `cockpit` CLI, and the Claude sidecar compiled with its dependencies into one file
# (`bun build --compile`; it runs the user's `claude`, see src-tauri/src/boot.rs). Tauri wants each
# named with the target triple. Run by `bun tauri build` (beforeBuildCommand), which sets
# TAURI_ENV_TARGET_TRIPLE; by hand it builds for this Mac.
set -eu
ROOT="$(cd "$(dirname "$0")/../.." && pwd)"
OUT="$ROOT/app/src-tauri/binaries"
HOST="$(rustc --print host-tuple)"
TRIPLE="${TAURI_ENV_TARGET_TRIPLE:-$HOST}"
mkdir -p "$OUT"
cd "$ROOT"

bun_target() {
  case "$1" in
    aarch64-apple-darwin) echo bun-darwin-arm64 ;;
    x86_64-apple-darwin) echo bun-darwin-x64 ;;
    *) echo "build-binaries: unsupported target $1" >&2; exit 1 ;;
  esac
}

build() { # <triple>: cockpit and cockpit-sidecar for one architecture, into $OUT
  if [ "$1" = "$HOST" ]; then
    cargo build --release --locked -p cockpit
    cp target/release/cockpit "$OUT/cockpit-$1"
  else
    cargo build --release --locked -p cockpit --target "$1"
    cp "target/$1/release/cockpit" "$OUT/cockpit-$1"
  fi
  (cd sidecar/claude && bun build --compile --minify --target="$(bun_target "$1")" index.ts --outfile "$OUT/cockpit-sidecar-$1")
}

if [ "$TRIPLE" = universal-apple-darwin ]; then
  for t in aarch64-apple-darwin x86_64-apple-darwin; do build "$t"; done
  for name in cockpit cockpit-sidecar; do
    lipo -create -output "$OUT/$name-universal-apple-darwin" "$OUT/$name-aarch64-apple-darwin" "$OUT/$name-x86_64-apple-darwin"
  done
else
  build "$TRIPLE"
fi
