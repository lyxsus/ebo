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
if [ "$lib" = libebo_ffi.dylib ]; then
    # Leave a correctly linked and signed distribution byte-identical.
    # Ordinary Cargo builds can still carry an absolute install name.
    if [ "$(otool -D "$prefix/lib/$lib" | tail -n 1)" != "@rpath/$lib" ]; then
        install_name_tool -id "@rpath/$lib" "$prefix/lib/$lib"
    fi
    if ! codesign --verify --strict "$prefix/lib/$lib" 2>/dev/null; then
        codesign --force --sign - --timestamp=none "$prefix/lib/$lib"
    fi
fi
install -m 644 include/ebo.h "$prefix/include/ebo.h"
