#!/bin/sh
# The dev window: a development build that reloads as you edit.
set -e
cd "$(dirname "$0")"
. "$HOME/.cargo/env"
./ui/node_modules/.bin/tauri dev
