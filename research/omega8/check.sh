#!/bin/sh
set -eu
cd "$(dirname "$0")/../.."
ebo=${EBO_BIN:-target/release/ebo}
source=research/omega8/check.ebo
"$ebo" test "$source"
result=$("$ebo" apply "$source" decisions @research/omega8/decisions.json)
test "$result" = true || { echo "Decision mismatch" >&2; exit 1; }
for i in 0 1 2 3 4; do
    if result=$("$ebo" apply "$source" reject "[$i]" 2>&1); then
        echo "Accepted invalid factor control $i" >&2
        exit 1
    fi
    case "$result" in *"invalid factor"*) ;; *) echo "$result" >&2; exit 1 ;; esac
done
echo "50 exact decision comparisons, 5 invalid rows, 11 native factor checks passed"
