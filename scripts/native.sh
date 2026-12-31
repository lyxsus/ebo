#!/bin/sh
# Run from the repository root, including in the installer-only checkout.
set -eu
exec cargo run --quiet --locked --manifest-path scripts/native/Cargo.toml -- "$@"
