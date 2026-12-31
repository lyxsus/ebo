#!/bin/sh
profile=release
. "$(dirname "$0")/common.sh"
suite=$PWD/conformance/finite/representation.ebo
mkdir "$work/compiler"
cp examples/compiler/execute.ebo "$work/compiler/"
cp examples/review.ttl "$work/"
cp -R examples/queries "$work/"
cd "$work"
check() {
    "$cli" apply "$suite" "$1" '[]' >source
    jq -r . source >"$1.ebo"
    timeout 120 "$cli" run --checked --json "$1.ebo" >report
    jq -ce '.values' report >values
    result=$("$cli" apply "$suite" "$2" @values)
    test "$result" = true || { echo "Representation check failed for $1" >&2; exit 1; }
    echo "ok $1"
}
check sets checkSets
check query checkQuery
