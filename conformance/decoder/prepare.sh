#!/usr/bin/env bash
# Use the checkout's CLI and decoder harness, accepting explicit build locations.
set -euo pipefail
export LC_ALL=C
if [[ $# != 3 || ( $1 != int8 && $1 != projection ) ]]; then
    echo "usage: $0 int8|projection QWEN_DIR NEW_DEST" >&2
    exit 2
fi
here=$(cd "$(dirname "$0")" && pwd)
ebo=${EBO_BIN:-target/release/ebo}
bench=${DECODER_BENCH:-target/release/examples/decoder_bench}
source_dir=$(cd "$2" && pwd -P)
out=$3
shopt -s nullglob
shards=("$source_dir"/model-*.safetensors)
if [[ $1 == int8 ]]; then
    [[ ${#shards[@]} == 2 ]] || { echo "Expected two Qwen shards" >&2; exit 1; }
    mkdir "$out"
    first=${shards[0]##*/}
    second=${shards[1]##*/}
    work=$(mktemp -d "$out/input.XXXXXXXX")
    trap 'rm -rf "$work"' EXIT
    cp "$source_dir/config.json" "$work/"
    "$ebo" model quantize "${shards[0]}" "$work/$first"
    inspect() {
        "$ebo" model tensor inspect "$1" | jq --arg name "${1##*/}" '{name:$name,keys:(.tensors|keys)}'
    }
    { inspect "$work/$first"; inspect "${shards[1]}"; } | jq -s . > "$work/shards.json"
    "$ebo" apply "$here/checkpoint.ebo" index "@$work/shards.json" | jq '{weight_map:from_entries}' > "$work/index.json"
    ln -s "${shards[1]}" "$out/$second"
    mv "$work/$first" "$out/$first"
    mv "$work/index.json" "$out/model.safetensors.index.json"
    mv "$work/config.json" "$out/config.json"
    exit
fi
# Keep the large input read-only and local to a short-lived import directory.
[[ ${#shards[@]} -gt 0 ]] || { echo "No Qwen shards" >&2; exit 1; }
case ${DECODER_DEVICE:-both} in
    both) devices=(cpu metal) ;;
    cpu|metal) devices=("$DECODER_DEVICE") ;;
    *) echo "Expected DECODER_DEVICE=cpu, metal or both" >&2; exit 2 ;;
esac
mkdir "$out"
work=$(mktemp -d "$out/input.XXXXXXXX")
trap 'rm -rf "$work"' EXIT
ln -L "${shards[0]}" "$work/input.safetensors" 2>/dev/null || cp "${shards[0]}" "$work/input.safetensors"
cp "$here/project.ebo" "$here/widen.ebo" "$work/"
mkdir "$work/bf16" "$work/fp32"
"$ebo" model tensor export "$work/project.ebo" "$work/bf16/model.safetensors" w x
"$ebo" model tensor export "$work/widen.ebo" "$work/fp32/model.safetensors" w x
for storage in bf16 fp32; do
    echo '{"vocab_size":2048}' > "$work/$storage/config.json"
    for device in "${devices[@]}"; do
        "$bench" "$here/reuse.ebo" "$work/$storage" '[0,0,0,0]' "$device" 3 > "$work/results.jsonl"
        mv "$work/results.jsonl" "$out/$storage-$device.jsonl"
    done
done
