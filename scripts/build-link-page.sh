#!/usr/bin/env bash
# Builds the download page that "Link from this PC" share links open
# (apps/link-page) into a folder ready to put on any HTTPS host:
# the files of web/ and pkg/ (iroh compiled to WebAssembly).
#
#   scripts/build-link-page.sh [out-dir]      (default: dist/link-page)
#
# Needs the wasm32-unknown-unknown Rust target, wasm-pack, and clang for
# ring's C code. On Windows, point CC_wasm32_unknown_unknown and
# AR_wasm32_unknown_unknown at Visual Studio's clang.exe and llvm-ar.exe.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
OUT="${1:-dist/link-page}"
case "$OUT" in /*|?:*) ;; *) OUT="$ROOT/$OUT" ;; esac

cd "$ROOT/apps/link-page"
wasm-pack build --target web --release --out-dir web/pkg --no-typescript --no-pack

rm -rf "$OUT"
mkdir -p "$OUT/pkg"
cp web/index.html web/link.js web/review.js web/sw.js web/hls.light.min.mjs web/hls.LICENSE.txt "$OUT/"
cp web/pkg/hearthdrive_link.js web/pkg/hearthdrive_link_bg.wasm "$OUT/pkg/"
echo "Link page built in $OUT"
