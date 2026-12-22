#!/bin/bash
# From Ebo root. Args: empty results directory, GPT-2 snapshot, Qwen3 snapshot, GPT-2 Int8 directory, Qwen3 Int8 directory.
set -eu
out=$1
for model in gpt2 qwen3;do
 if [ "$model" = gpt2 ];then
  folder=$2;quant=$4;ids='[464,3139,286,4881,318,262,3139,286]'
 else
  folder=$3;quant=$5;ids='[785,6722,315,9625,374,12095,13,785]'
 fi
 for flag in cpu-cache metal-cache cpu-full cpu-cache-plain cpu-int8-cache metal-full metal-cache-plain metal-int8-cache;do
  file="$out/$model-ebo-$flag.jsonl"
  if [ -s "$file" ];then continue;fi
  case "$flag" in
   *int8*) src=$model-int8;root=$quant;;
   *cache*) src=$model-cached;root=$folder;;
   *) src=$model;root=$folder;;
  esac
  [ -f "$root/config.json" ] || continue
  date -u;echo "$file";uptime
  target/release/examples/decoder_bench "examples/transformers/$src.ebo" "$root" "$ids" "$flag" "${REPS:-3}" > "$file"
 done
done
