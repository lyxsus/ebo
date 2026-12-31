#!/usr/bin/env bash
# File and output adapter for report.ebo. Run with "summary DIR..." or "report DIR".
set -euo pipefail
export LC_ALL=C
program="$(dirname "$0")/report.ebo"
ebo=${EBO_BIN:-target/release/ebo}
if ! { [[ $# == 2 && $1 == report ]] || [[ $# -ge 2 && $1 == summary ]]; }; then
    echo "usage: $0 summary DIR... | report DIR" >&2
    exit 2
fi
mode=$1
shift
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
shopt -s nullglob
if [[ $mode == report ]]; then
    "$ebo" apply "$program" names '[]' | jq -r '.[]' > "$work/names"
fi
summaries() {
    for dir in "$@"; do
        [[ -d $dir ]] || { echo "No such directory: $dir" >&2; return 1; }
        if [[ $mode == report ]]; then
            files=()
            while IFS= read -r name; do files+=("$dir/$name.jsonl"); done < "$work/names"
        else
            files=("$dir"/*.jsonl)
            [[ ${#files[@]} -gt 0 ]] || continue
        fi
        for file in "${files[@]}"; do
            name=${file##*/}
            # A text array preserves the exact decimal spellings for parseJson.
            jq -Rn '[inputs]' < "$file" > "$work/lines.json"
            if ! jq -e 'length == 4' "$work/lines.json" >/dev/null; then
                if [[ $mode == report ]]; then echo "Incomplete case: $file" >&2; return 1; fi
                continue
            fi
            "$ebo" apply "$program" summarize "@$work/lines.json" |
                jq -c --arg key "${name%.jsonl}" '{key:$key, value:(.metrics + (.profiles | from_entries))}'
        done
    done
}
summaries "$@" | jq -s '
    if (unique_by(.key) | length) == length then from_entries
    else error("Repeated decoder case") end' > "$work/all.json"
if [[ $mode == summary ]]; then
    cat "$work/all.json"
    exit
fi
jq -Rs . < "$work/all.json" > "$work/input.json"
"$ebo" apply "$program" report "@$work/input.json" > "$work/order.json"
jq --slurpfile cases "$work/order.json" '
    . as $all | [$cases[0][] | {key, value:($all[.key] + {matched})}] | from_entries
' "$work/all.json" > "$work/summary.json"
{
    printf '%s\r\n' 'model,engine,device,case,setup_s,first_prompt_ms,warm_prompt_ms,decode_ms,minimum_ms,maximum_ms,tokens_per_s,matched_of_12'
    jq -r --slurpfile all "$work/summary.json" '
        .[] | $all[0][.key] as $r | [.labels[], ($r | .load_s,.first_ms,.prompt_ms,.decode_ms,.min_ms,.max_ms,.tok_s,.matched)] | @tsv
    ' "$work/order.json" | awk -F '\t' '{
        printf "%s,%s,%s,%s", $1,$2,$3,$4
        for (i=5; i<=11; i++) {
            s = sprintf("%.3f",$i)
            sub(/0{1,2}$/,"",s)
            printf ",%s",s
        }
        printf ",%s\r\n",$12
    }'
} > "$work/timings.csv"
mv "$work/summary.json" "$1/summary.json"
mv "$work/timings.csv" "$1/timings.csv"
jq -r '"\(map(.matched)|add) of \(length * 12) matched", (.[] | select(.matched != 12) | "\(.key): \(.matched) of 12")' "$work/order.json"
