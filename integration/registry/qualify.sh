#!/usr/bin/env bash
# Qualify the registry with fresh, offline consumers and isolated caches.
set -euo pipefail
root=$(cd "$(dirname "$0")/../.." && pwd)
here=$root/integration/registry
absolute() { case "$1" in /*) printf '%s\n' "$1" ;; *) printf '%s/%s\n' "$PWD" "$1" ;; esac; }
cli=$(absolute "${EBO_BIN:-$root/target/release/ebo}")
scope=$root/../eboscope
mode=stage
dest=
while (($#)); do
    case $1 in
        --ebo) cli=$(absolute "$2") ;;
        --eboscope) scope=$(absolute "$2") ;;
        --output|--verify)
            [[ $mode == stage && -n $2 ]] || { echo "Choose either --output or --verify" >&2; exit 2; }
            mode=${1#--}; dest=$(absolute "$2") ;;
        *) echo "Unknown option $1" >&2; exit 2 ;;
    esac
    shift 2
done
export EBO_BIN=$cli
base=${TMPDIR:-/tmp}
if [[ $mode == output ]]; then base=$(dirname "$dest"); fi
work=$(mktemp -d "$base/ebo-libs.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
sources=$work/sources
rustc --edition=2024 "$here/sources.rs" -o "$sources"
if [[ $mode == verify ]]; then
    llm=$dest
    semiotics=$dest
else
    installed=$(absolute "${EBO_REGISTRY:-$root/../ebo-registry/registry}")
    llm=$work/llm
    semiotics=$work/semiotics
    "$sources" subset "$installed" "$llm" ebo-llm/0.2.0 ebo-http/0.1.0 ebo-json-schema/0.1.3
    "$sources" subset "$installed" "$semiotics" ebo-semiotics/0.1.0
fi

call() { (cd "$cwd" && EBO_REGISTRY=$registry timeout 120 "$cli" "$@"); }
checked() {
    call package fetch "$@" --offline main.ebo >/dev/null
    call check --locked --offline main.ebo >/dev/null
}
tests() {
    call test main.ebo >"$work/test"
    grep -Fx "$1/$1 passed" "$work/test" >/dev/null || { cat "$work/test" >&2; exit 1; }
}
example() {
    local name=$1 version=$2
    local guide=$registry/ebo-$name/$version/README.md
    "$sources" verify "$registry"
    cwd=$work/$name-example
    mkdir "$cwd"
    echo ':: = <ebo:project/>. project: Package { name "consumer"; version "0.1.0"; edition "2027"; entry "main.ebo" }.' >"$cwd/package.ebo"
    call add "$name" --source "pkg:ebo-$name" --version "$version" >/dev/null
    if [[ $name == llm ]]; then
        sed -n '/^    \.\.\.std::prelude\./,/^The two plans/{ /^The two plans/d; s/^    //; p; }' "$guide" >"$cwd/main.ebo"
    else
        awk '/^```ebo$/ {example=1;next} example && /^```/{exit} example' "$guide" >"$cwd/main.ebo"
    fi
    checked
    grep -Fq "\"pkg:ebo-$name@$version\"" "$cwd/package.lock.ebo"
}

registry=$llm
example llm 0.2.0
grep -Fq '"pkg:ebo-json-schema@0.1.3"' "$cwd/package.lock.ebo"
for plan in localPlan remotePlan; do
    call run --locked --offline --json --select "$plan" main.ebo | jq -e --arg name "$plan" '.values[$name].tag=="Ready"' >/dev/null
done
cwd=$work/fixture
mkdir "$cwd"
cp "$root"/integration/llm/{main,package,package.lock}.ebo "$cwd/"
checked --locked
tests 21
call apply main.ebo roundtrips '[64]' | jq -e '.==64' >/dev/null
payload='[{"id":"offline","brief":{"goal":"Inspect the stock"},"text":"The kit has 8 parts.","seed":7,"kind":"table","rows":3,"columns":["sku"],"model":"offline-example"}]'
operators=0
for manifest in "$scope"/operators/*/package.ebo; do
    grep -Fq 'pkg:ebo-llm' "$manifest" || continue
    source=$(dirname "$manifest")
    for resolution in locked fresh; do
        cwd=$work/operator-$operators-$resolution
        mkdir "$cwd"
        cp "$source"/{main,package}.ebo "$cwd/"
        if [[ $resolution == locked ]]; then
            cp "$source/package.lock.ebo" "$cwd/"
            checked --locked
            cmp "$source/package.lock.ebo" "$cwd/package.lock.ebo"
        else
            checked
        fi
        grep -Fq '"pkg:ebo-json-schema@0.1.3"' "$cwd/package.lock.ebo"
        grep -Fq '"pkg:ebo-llm@0.2.0"' "$cwd/package.lock.ebo"
        call apply main.ebo prepare "$payload" >"$work/$resolution"
        jq -e '.tag=="Ready" and .requestId=="offline"' "$work/$resolution" >/dev/null
        if grep -Fq 'pub test_' "$cwd/main.ebo"; then call test main.ebo >/dev/null; fi
    done
    cmp "$work/locked" "$work/fresh"
    operators=$((operators+1))
done
[[ $operators == 10 ]]
"$sources" verify "$registry"

registry=$semiotics
example semiotics 0.1.0
tests 1
suite=$scope/packages/semiotics/tests.ebo
[[ $(grep -Fc 'm = src::"lib.ebo".' "$suite") == 1 ]]
sed 's/m = src::"lib\.ebo"\./m = packages::semiotics./' "$suite" >"$cwd/main.ebo"
checked --locked
tests 12
"$sources" verify "$registry"

echo '{"llm":{"examplePlans":2,"tests":21,"roundtrips":64,"matchingOperatorPlans":10},"semiotics":{"example":1,"tests":12}}' >"$work/report"
if [[ $mode == verify && -d $llm/ebo-openapi ]]; then
    cwd=$work/combined
    mkdir "$cwd"
    cp "$here"/{main,package,package.lock}.ebo "$cwd/"
    checked --locked
    for package in ebo-http ebo-json-schema; do
        [[ $(grep -Fc "name \"$package\"" "$cwd/package.lock.ebo") == 1 ]]
    done
    jq -n --rawfile contract "$root/integration/openapi/shop.json" --rawfile body "$root/integration/openapi/offers.json" \
        '{contract:$contract,body:$body}' >"$work/input"
    "$cli" apply "$here/check.ebo" requests "@$work/input" | jq -ce '.[]' >"$work/requests"
    while IFS= read -r row; do
        printf '%s' "$row" >"$cwd/input.json"
        call apply main.ebo previewJson @input.json >>"$work/views"
    done <"$work/requests"
    jq -s . "$work/views" >"$work/all"
    "$cli" apply "$here/check.ebo" consumer "@$work/all" >"$work/consumer"
    jq -s '.[0] + {consumer:.[1]}' "$work/report" "$work/consumer"
elif [[ $mode != verify ]]; then
    release() {
        if [[ $mode == output ]]; then set -- "$@" "$dest"; fi
        "$sources" release "$@"
    }
    a=$(release "$llm" ebo-llm-0.2.0)
    b=$(release "$semiotics" ebo-semiotics-0.1.0)
    jq --arg a "$a" --arg b "$b" '.llm.archiveSha256=$a | .semiotics.archiveSha256=$b' "$work/report"
else
    cat "$work/report"
fi
