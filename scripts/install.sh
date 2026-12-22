#!/bin/sh
set -eu
prefix=${1:-"$HOME/.local"}
build=${2:-target/release}
case "$(uname -s)" in
    Darwin) lib=libebo_ffi.dylib ;;
    Linux) lib=libebo_ffi.so ;;
    *) echo "Expected Linux or macOS" >&2; exit 1 ;;
esac
test -x "$build/ebo" && test -f "$build/$lib" && test -f include/ebo.h || {
    echo "Run cargo build --release --locked -p ebo-cli first" >&2
    exit 1
}
mkdir -p "$prefix/bin" "$prefix/lib" "$prefix/include"
install -m 755 "$build/ebo" "$prefix/bin/ebo"
install -m 755 "$build/$lib" "$prefix/lib/$lib"
install -m 644 include/ebo.h "$prefix/include/ebo.h"
