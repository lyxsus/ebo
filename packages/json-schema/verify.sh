#!/bin/sh
# Use JSON-Schema-Test-Suite revision 5010d028b8ad1ae1cce4ee85e495730cd38f374a.
set -eu
root=$(cd "$(dirname "$0")/../.." && pwd)
suite=${1:?expected a local JSON-Schema-Test-Suite checkout}
shift
cli=${EBO_BIN:-$root/target/debug/ebo}
registry=${EBO_REGISTRY:-$root/../ebo-registry/registry}
while [ "$#" -gt 0 ]; do
    case "$1" in
        --registry) registry=$2 ;;
        --ebo) cli=$2 ;;
        *) echo "Unknown option $1" >&2; exit 2 ;;
    esac
    shift 2
done
test ! -L "$registry"
EBO_REGISTRY=$(cd "$registry" && pwd)
export EBO_REGISTRY
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
# Check the complete published inventory before trusting checksum paths.
(
    cd "$EBO_REGISTRY"
    find . ! -type d ! -type f >"$work/invalid"
    test ! -s "$work/invalid"
    find . -type f ! -path './SHA256SUMS' >"$work/files"
    sed 's|^\./||' "$work/files" | LC_ALL=C sort >"$work/names"
    cut -c67- SHA256SUMS | LC_ALL=C sort >"$work/expected"
    cmp "$work/expected" "$work/names"
    shasum -a 256 -c SHA256SUMS >/dev/null
)
cp "$root/packages/json-schema/cases.ebo" "$work/lib.ebo"
cp "$root/packages/json-schema/package.ebo" "$root/packages/json-schema/package.lock.ebo" "$work/"
"$cli" package fetch --locked --offline "$work/lib.ebo" >/dev/null
for name in \
    additionalProperties allOf anyOf boolean_schema const contains content default \
    dependentRequired dependentSchemas enum if-then-else infinite-loop-detection items \
    maxItems maxLength maxProperties maximum minItems minLength minProperties minimum \
    multipleOf not oneOf pattern patternProperties properties propertyNames required \
    type unevaluatedItems unevaluatedProperties uniqueItems \
    optional/bignum optional/ecmascript-regex optional/float-overflow \
    optional/non-bmp-regex optional/zero-terminated-floats; do
    jq -Rs . "$suite/validation/tests/$name.json" >"$work/raw"
    timeout 180 "$cli" apply "$work/lib.ebo" run "@$work/raw" >>"$work/results" ||
        { echo "Failed $name" >&2; exit 1; }
done
jq -s '{dialect:"2020-12",passed:(map(.passed)|add),refusedDynamicRef:(map(.refusedDynamicRef)|add)}' "$work/results"
