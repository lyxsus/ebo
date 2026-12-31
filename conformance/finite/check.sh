#!/bin/sh
# Stage the Turtle reader and its only input in an isolated source root.
# The remaining calls are pure Ebo transformations.
set -eu
cd "$(dirname "$0")/../.."
ebo=${EBO_BIN:-ebo}
suite=conformance/finite
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
for name in contracts views wiring plans factors lineage attention variance probes composition merge; do
    "$ebo" test "$suite/$name.ebo"
done
cp examples/review.ttl "$suite/facts.ebo" "$work/"
"$ebo" run --offline --json --select facts "$work/facts.ebo" >"$work/graph"
jq -ce '.values.facts' "$work/graph" >"$work/facts"
jq -Rs . examples/review.ebo >"$work/source"
"$ebo" apply "$suite/review.ebo" read "@$work/source" >"$work/query"
args=$(jq -cs . "$work/facts" "$work/query")
for name in wiring plans factors lineage knowledge; do
    case "$name" in
        wiring) input="@$work/facts" ;;
        *) input=$args ;;
    esac
    result=$("$ebo" apply "$suite/$name.ebo" review "$input")
    test "$result" = true || { echo "Review $name check failed" >&2; exit 1; }
    echo "ok review $name"
done
refuse() {
    if message=$("$ebo" apply "$suite/$1.ebo" "$2" "$3" 2>&1); then
        echo "Unexpected acceptance from $1 $2" >&2
        exit 1
    fi
    case "$message" in
        *"$4"*) echo "ok refused $4" ;;
        *) echo "$message" >&2; exit 1 ;;
    esac
}
refuse factors rejectCross "@$work/query" 'use general joins'
"$ebo" apply "$suite/lineage.ebo" derive "$args" >"$work/proofs"
refuse lineage rejectExpansion "@$work/proofs" 'expand the expression only within the monomial budget'
refuse knowledge rejectRead '[]' 'unavailable read'
refuse knowledge rejectPremises '[]' 'inconsistent premises'

# Rust enumerates u16 gate costs. Ebo checks the complete independent
# cost vector, code assignments, observable monoids and shared circuits.
rustc --edition=2024 -O conformance/process/gates.rs -o "$work/gates"
"$work/gates" >"$work/costs"
base64 <"$work/costs" | tr -d '\r\n' | jq -Rs . >"$work/costs.json"
result=$("$ebo" apply "$suite/encoding.ebo" verify "@$work/costs.json")
test "$result" = true || { echo "Encoding check failed" >&2; exit 1; }
echo "ok 156 monoids, 24 encodings, 65536 gate costs"
