#!/usr/bin/env bash
# Release smoke test for the two local snapshots recorded in docs/mlx-generation.md.
set -euo pipefail
cd "$(dirname "$0")/../.."
ebo=${EBO_BIN:-target/release/ebo}
dense=${1:?pass Qwen3-1.7B and mlx-community/Qwen3-4B-4bit directories}
four=${2:?missing Qwen3-4B-4bit directory}
tmp=$(mktemp -d target/auto-mlx.XXXXXX)
# Run the CLI in isolation so a stale sibling executable cannot mask a regression.
mkdir "$tmp/bin"
cp "$ebo" "$tmp/bin/ebo"
ebo="$tmp/bin/ebo"
echo "Logs: $tmp"
unset EBO_MLX_MAX_MIB
check() {
    local tag=$1 root=$2 suffix=$3
    local program="examples/transformers/qwen3-cached${suffix}.ebo"
    "$ebo" model generate "$program" "$root" '[785,6722,315,9625,374]' --steps 5 >"$tmp/$tag.json"
    jq -e '.requestedDevice=="auto" and .device=="mlx" and .fallback==null and
           .generated==[12095,13,576,6722,315]' "$tmp/$tag.json" >/dev/null
    printf '%s\n' 'What is the capital of France?' 'And Germany?' /reset 'What is the capital of France?' /exit |
        "$ebo" chat "$root" --stats --seed 17 --max-tokens 8 >"$tmp/$tag.txt" 2>"$tmp/$tag.stats"
    test "$(grep -c 'device mlx]' "$tmp/$tag.stats")" = 3
    awk '/context / {split($0,a,"context ");split(a[2],b,"/");n[++i]=b[1]+0}
         END {exit !(i==3 && n[2]>n[1] && n[3]==n[1])}' "$tmp/$tag.stats"
    echo "$tag passed"
}
check bf16 "$dense" ''
check packed "$four" -4bit
export EBO_MLX_MAX_MIB=1
generate=("$ebo" model generate examples/transformers/qwen3-cached-4bit.ebo "$four" '[785,6722,315,9625,374]' --steps 2)
"${generate[@]}" --device auto >"$tmp/fallback.json"
jq -e '.device=="metal" and (.fallback|contains("exceeds budget"))' "$tmp/fallback.json" >/dev/null
printf '%s\n' 'Hello' /exit | "$ebo" chat "$four" --stats --device auto --temperature 0 --max-tokens 2 >"$tmp/fallback.txt" 2>"$tmp/fallback.stats"
grep -q 'exceeds budget' "$tmp/fallback.stats"
grep -q 'device metal]' "$tmp/fallback.stats"
"${generate[@]}" --device mlx --kv-cache >"$tmp/explicit.json"
jq -e '.device=="mlx" and .fallback==null' "$tmp/explicit.json" >/dev/null
echo 'Fallback and override passed'
