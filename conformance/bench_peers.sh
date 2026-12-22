#!/bin/bash
# Same arguments as bench_ebo.sh, without the final two quantized paths.
set -eu
out=$1
for model in gpt2 qwen3; do
 if [ "$model" = gpt2 ];then folder=$2; else folder=$3; fi
 for engine in torch mlx;do
  for device in cpu metal;do
    log="$out/$model-$engine-$device.log"
    if [ -e "$log" ]; then continue;fi
    echo "$log"
    (date -u; uptime; /usr/bin/time -l ../.venv/bin/python -u conformance/bench_peers.py "$out" "$model" "$folder" "$engine" "$device") > "$log" 2>&1 || tail -27 "$log"
  done
 done
done
