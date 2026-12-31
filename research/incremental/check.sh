#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
ebo=${EBO_BIN:-target/debug/ebo}
source=research/incremental/check.ebo
for i in 0 1 2 3 4; do
    case $i in
        0|1|2) expected="invalid graph or input changes" ;;
        *) expected="graph must be pure, unique and topologically ordered" ;;
    esac
    if result=$("$ebo" apply "$source" reject "[$i]" 2>&1); then
        echo "Accepted invalid revision control $i" >&2
        exit 1
    fi
    case "$result" in *"$expected"*) ;; *) echo "$result" >&2; exit 1 ;; esac
done
"$ebo" apply "$source" report '[]'
