#!/usr/bin/env bash
# All installer and archive checks use synthetic releases under one private root.
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
tool=$work/sources
rustc --edition=2024 "$here/sources.rs" -o "$tool"
export EBO_BIN=$(command -v "${EBO_BIN:-ebo}")
if [[ $EBO_BIN != /* ]]; then EBO_BIN=$PWD/$EBO_BIN; fi
"$EBO_BIN" test "$here/catalog.ebo"
cd "$work"

stage() {
    local name=$1 content=$2 version package
    shift 2
    for version in "$@"; do
        package=$name/ebo-test/$version
        mkdir -p "$package"
        printf 'test manifest %s' "$version" >"$package/package.ebo"
        printf '%s' "$content" >"$package/lib.ebo"
        printf test >"$package/README.md"
    done
    "$tool" index "$name"
}
reject() {
    local reason=$1
    shift
    if "$tool" "$@" >out 2>err; then echo "Unexpected success for $*" >&2; exit 1; fi
    grep -Fq "$reason" err || { cat err >&2; exit 1; }
}

stage installed original 0.1.0
stage patch original 0.1.1
cp -R installed before
"$tool" merge patch installed
"$tool" verify installed
diff -r before/ebo-test/0.1.0 installed/ebo-test/0.1.0
grep -q '0.1.1' installed/README.md
cp -R installed after
"$tool" merge patch installed
diff -r after installed

stage conflict changed 0.0.9 0.1.0
reject 'published content' merge conflict installed
diff -r after installed

cp -R after drift
echo changed >drift/ebo-test/0.1.0/lib.ebo
reject 'checksum mismatch' merge patch drift
ln -s missing drift/ebo-test/0.1.0/link
reject 'Unexpected registry entry' verify drift
ln -s installed alias
reject 'Expected a registry directory' verify alias

"$tool" archive patch first.tar.gz
"$tool" archive patch second.tar.gz
cmp first.tar.gz second.tar.gz
mkdir extracted
tar -xzf first.tar.gz -C extracted
diff -r patch extracted/ebo-registry
reject 'exists' archive patch first.tar.gz

printf occupied >other.tar.gz
stage staging/patch original 0.1.2
reject 'different archive' release staging/patch other installed
diff -r after installed
[[ $(cat other.tar.gz) == occupied ]]

mkdir -p checkout/{packages,releases}
stage checkout/registry original 0.1.0
stage incoming/patch original 0.1.1
digest=$("$tool" release incoming/patch patch checkout/registry)
[[ ! -e checkout/patch.tar.gz ]]
[[ $(shasum -a 256 checkout/releases/patch.tar.gz | cut -d' ' -f1) == "$digest" ]]
"$tool" verify checkout/registry
echo "Verified additive and idempotent installation, preflight conflicts, drift, symlinks, deterministic archives and checkout paths."
