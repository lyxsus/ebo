#!/bin/sh
# Build the filesystem host in a private directory outside the repository.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
rustc --edition=2024 "$here/sources.rs" -o "$work/sources"
"$work/sources" "$@"
