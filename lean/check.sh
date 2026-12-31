#!/usr/bin/env bash
# Build ebo-cli --bins, the kernel_cases example and Lean's lake targets first.
set -euo pipefail
cd "$(dirname "$0")/.."
bin=target/debug
ebo=$bin/ebo
checker=lean/.lake/build/bin/ebo-lean-check
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
cert=$work/certificate.json
cases=$work/cases

# Lean 4.19 bundles a linker whose output recent macOS loaders reject.
# Link the same Lake objects and Lean libraries with the platform linker.
if [[ $(uname -s) == Darwin ]]; then
    checker=$work/ebo-lean-check
    prefix=$(cd lean && lean --print-prefix)
    /usr/bin/clang++ -o "$checker" lean/.lake/build/ir/{Main,Ebo/Kernel,Ebo/Polynomial}.c.o.export \
        -L "$prefix/lib" -L "$prefix/lib/lean" -lleancpp -lInit -lStd -lLean -lleanrt -lLake -lgmp -luv
fi

compare() {
    printf '%s: ' "$1"
    "$checker" "$cases"
    : > "$cases"
}

# Require an actual exported rejection. A crash or an empty stream fails.
exercise() {
    local mode=$1 source=$2 name=$3 other=$4
    local -a export_args
    if [[ $mode == certificates ]]; then
        "$ebo" proof issue "$source" ${name:+"$name"} > "$cert"
        export_args=("$ebo" proof export "$source" "$cert" ${name:+"$name"})
    else
        "$bin/ebo-reflect" "$source" "$name" --prove "$other" > "$cert"
        export_args=("$bin/ebo-reflect" "$source" "$name" --prove "$other" --export "$cert")
    fi
    "${export_args[@]}" >> "$cases"
    "$ebo" apply lean/certificates.ebo "$mode" "@$cert" > "$work/edits"
    jq -ce '.[]' "$work/edits" > "$work/variants"
    while IFS= read -r wire; do
        printf '%s\n' "$wire" > "$cert"
        if [[ $mode == identities ]]; then
            export_args[4]=$(jq -er '.right' "$cert")
        fi
        if "${export_args[@]}" > "$work/rejected" 2> "$work/error" || [[ ! -s $work/rejected ]]; then
            echo "Expected rejection with evidence for $source $name" >&2
            cat "$work/error" >&2
            exit 1
        fi
        cat "$work/rejected" >> "$cases"
    done < "$work/variants"
}

"$bin/examples/kernel_cases" > "$cases"
compare 'generated certificates'
exercise certificates examples/review.ebo '' ''
exercise certificates examples/programs/dispatch.ebo '' ''
exercise certificates examples/logic/rules.ebo support ''
exercise certificates examples/programs/outage.ebo '' ''
compare 'certificates of Ebo programs'
exercise identities integration/reflection/open.ebo factored distributed
exercise identities integration/reflection/open.ebo shifted expanded
compare 'polynomial identities'
