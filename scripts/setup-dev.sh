#!/usr/bin/env bash
# Prepare a Debian/Ubuntu machine for Xdongle development.
# Idempotent: safe to run several times.
set -euo pipefail

cd "$(dirname "$0")/.."

echo "==> System packages (sudo)"
sudo apt-get update
sudo apt-get install -y build-essential pkg-config libusb-1.0-0-dev git curl gh evtest joystick

echo "==> Rust (rustup)"
if ! command -v rustup >/dev/null 2>&1; then
    curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal
fi
# shellcheck source=/dev/null
. "$HOME/.cargo/env"
# Installs the exact toolchain pinned in rust-toolchain.toml.
rustup show active-toolchain || rustup toolchain install

echo "==> Build check"
cargo build --workspace
cargo test --workspace

if ! gh auth status >/dev/null 2>&1; then
    echo "==> GitHub CLI not authenticated: run 'gh auth login'"
fi

echo "==> Done"
