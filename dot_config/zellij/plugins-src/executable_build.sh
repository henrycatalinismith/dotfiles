#!/bin/sh
# Rebuild both plugins and copy them into ~/.config/zellij/plugins.
# Homebrew's cargo has no wasm target, so go through rustup explicitly.
set -e
cd "$(dirname "$0")"
rustup run stable cargo build --release
cp target/wasm32-wasip1/release/sidebar.wasm ../plugins/rex-sidebar.wasm
cp target/wasm32-wasip1/release/palette.wasm ../plugins/rex-palette.wasm
echo "Installed. Reload with: zellij action start-or-reload-plugin file:~/.config/zellij/plugins/rex-sidebar.wasm"
