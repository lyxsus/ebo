#!/bin/sh
# Build the native candidate without changing the developer's default toolchain.
set -eu
if [ -n "${RUSTFLAGS:-}" ] || [ -n "${CARGO_ENCODED_RUSTFLAGS:-}" ]; then
    echo "Review and clear existing Rust flags before the native distribution build" >&2
    exit 1
fi
rustc -Vv
cargo -V

# Cargo's encoded flags preserve spaces in source, cache and target paths.
CARGO_ENCODED_RUSTFLAGS=$(python3 -B scripts/native_paths.py)
export CARGO_ENCODED_RUSTFLAGS
export EBO_NATIVE_DISTRIBUTION=1
export CARGO_PROFILE_RELEASE_LTO=thin
export CARGO_PROFILE_RELEASE_CODEGEN_UNITS=1
cargo build --release --locked -p ebo-cli --bin ebo --lib
