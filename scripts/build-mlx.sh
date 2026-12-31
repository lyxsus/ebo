#!/usr/bin/env bash
# Native MLX and nlohmann/json headers, e.g. brew install mlx nlohmann-json
set -eu
cd "$(dirname "$0")/.."
prefix=${MLX_PREFIX:-/opt/homebrew}
out=${CARGO_TARGET_DIR:-target}/release
mkdir -p "$out"
flags=(-std=c++20 -O3 -Wall -Wextra -isystem "$prefix/include" -L"$prefix/lib" -Wl,-rpath,"$prefix/lib" -lmlx)
EBO_MLX=1 cargo build --release --locked -p ebo-cli --bin ebo
if [[ ${1:-} == --bench ]]; then
    "${CXX:-c++}" conformance/decoder/mlx_pack.cpp "${flags[@]}" -o "$out/mlx-pack"
    "${CXX:-c++}" conformance/decoder/mlx_peer.cpp "${flags[@]}" -o "$out/mlx-peer"
fi
