#!/bin/sh
# Rebuild both plugins and copy them into ~/.config/zellij/plugins.
# Homebrew's cargo has no wasm target, so go through rustup explicitly.
set -e
cd "$(dirname "$0")"
PATH="/opt/homebrew/opt/rustup/bin:$PATH"
rustup toolchain install stable --profile minimal --target wasm32-wasip1
rustup run stable cargo build --release
mkdir -p ~/.config/zellij/plugins
cp target/wasm32-wasip1/release/sidebar.wasm ~/.config/zellij/plugins/rex-sidebar.wasm
cp target/wasm32-wasip1/release/palette.wasm ~/.config/zellij/plugins/rex-palette.wasm
cp target/wasm32-wasip1/release/dashboard.wasm ~/.config/zellij/plugins/rex-dashboard.wasm
echo "Installed. Reload with: zellij action start-or-reload-plugin file:~/.config/zellij/plugins/rex-sidebar.wasm"
