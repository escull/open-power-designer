#!/usr/bin/env bash
# SPDX-License-Identifier: GPL-3.0-or-later
# Build the Windows 11 portable zip from Linux (no installer).
#   ./tools/make_beta_zip.sh            -> dist/OpenPowerDesigner-beta-<date>.zip
# Needs: rustup target add x86_64-pc-windows-gnu, and gcc-mingw-w64-x86-64 (sudo apt install gcc-mingw-w64-x86-64).
set -euo pipefail
cd "$(dirname "$0")/.."
TARGET=x86_64-pc-windows-gnu
command -v x86_64-w64-mingw32-gcc >/dev/null || { echo "missing: sudo apt install gcc-mingw-w64-x86-64" >&2; exit 1; }
rustup target list --installed | grep -q "^$TARGET$" || { echo "missing: rustup target add $TARGET" >&2; exit 1; }

# Our own seed only: every row needs a source (checked again when the program starts).
[ -f release/seed/cores.csv ] && [ -f release/seed/materials.csv ] || { echo "release/seed needs cores.csv and materials.csv" >&2; exit 1; }

# Build without the developer feature; keep the build folder's name out of panic messages.
RUSTFLAGS="--remap-path-prefix=$PWD=/opd --remap-path-prefix=$HOME/.cargo=/cargo --remap-path-prefix=$HOME/.rustup=/rustup" \
  cargo build --release --target $TARGET -p opd-app

EXE=target/$TARGET/release/opd-app.exe
STAMP=$(date +%Y-%m-%d)
NAME=OpenPowerDesigner-beta-$STAMP
OUT=dist/$NAME
rm -rf "$OUT" && mkdir -p "$OUT/data/seed"
cp "$EXE" "$OUT/OpenPowerDesigner.exe"
cp release/seed/*.csv "$OUT/data/seed/"
printf 'theme=light\n' > "$OUT/data/settings.txt"
cp release/README.txt "$OUT/README.txt"
cp LICENSE THIRD_PARTY.md "$OUT/"

# No developer paths or home folder may end up in the executable.
if strings -a "$OUT/OpenPowerDesigner.exe" | grep -q -F -e "$HOME/" -e "$PWD/"; then echo "a local path is in the exe" >&2; exit 2; fi

( cd dist && rm -f "$NAME.zip" && zip -qr "$NAME.zip" "$NAME" )
ls -l "dist/$NAME.zip"
echo "ok: dist/$NAME.zip"
