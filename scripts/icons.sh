#!/bin/sh
# Renders Skein's app icons from the master src-tauri/icons/skein.svg with the Tauri CLI's
# `tauri icon`, keeping only the files tauri.conf.json lists (no Windows, Android or iOS sets).
# Needs ui/node_modules (cd ui && npm ci). Light: fine on any machine.
set -eu
cd "$(dirname "$0")/.."
tmp=$(mktemp -d); trap 'rm -rf "$tmp"' EXIT
ui/node_modules/.bin/tauri icon src-tauri/icons/skein.svg -o "$tmp" >/dev/null 2>&1
for f in 32x32.png 128x128.png 128x128@2x.png icon.png icon.icns; do
  cp "$tmp/$f" "src-tauri/icons/$f"
done
ls -l src-tauri/icons
