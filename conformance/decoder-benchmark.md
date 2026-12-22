# Local decoder benchmark

Run from the Ebo checkout. The Rust example uses the checked generation
engine, its checkpoint snapshot loader and Ebo argmax. A compile-time
feature records inclusive timings in nanoseconds. No timers in default builds.
The two comparison scripts require a local Python environment with PyTorch,
Transformers, safetensors, MLX and mlx-lm. The shell driver uses
`../.venv/bin/python` on macOS. No model download or network is required.

Set GPT and QWEN to the GPT-2 and Qwen3-1.7B snapshot folders. For the
two-shard Qwen checkpoint the second file must contain only lm_head.weight.
The helper quantizes shard one, reindexes the scales, and links shard two.
All generated checkpoints are private scratch data. Allow space for
private weight snapshots as well. Do not run other benchmarks concurrently.

```sh
cargo build --release --locked -p ebo-cli
cargo build --release --locked -p ebo-cli --features decoder-profile --example decoder_bench
out=$(mktemp -d target/decoder.XXXXXX)
mkdir "$out/g8"
cp "$GPT/config.json" "$out/g8/"
target/release/ebo model quantize "$GPT/model.safetensors" "$out/g8/model.safetensors"
../.venv/bin/python conformance/bench_qwen_int8.py "$QWEN" "$out/q8"
bash conformance/bench_ebo.sh "$out" "$GPT" "$QWEN" "$out/g8" "$out/q8"
bash conformance/bench_peers.sh "$out" "$GPT" "$QWEN"
../.venv/bin/python conformance/bench_projection.py "$QWEN" "$out/projection"
../.venv/bin/python conformance/bench_summary.py "$out" > "$out/summary.json"
```

Check logs for refused devices and failed configurations. The summary only
includes complete four-pass files. Rep 0 warms the process. Each subsequent
repetition starts with an empty cache. The first measurement covers the five
prompt IDs for “The capital of France is” and greedy selection. Each of
the next three consumes one more fixed ID from the same model-specific
sequence on every backend. Uncached runs recompute the prefix. Predictions
are recorded separately from the supplied IDs. Timings include input creation,
all-position vocabulary projection, final-position argmax and synchronization.
Loading, compilation during startup, tokenizer work, quantization and printing
are outside token latency. Compare median prefill over three observations and
median decode over nine. Report 1000 / median milliseconds as tokens per second,
not sustained request throughput. Compare all four predicted IDs for each
repetition with the PyTorch CPU SDPA reference. This only checks top-1 parity.

The Torch paths use four intra-op threads. MLX uses default scheduling.
Both request resident FP32 parameters. Ebo reads GPT-2 FP32 and Qwen BF16
from snapshot storage and computes in FP32. All Int8 variants quantize block
projection weights only. Ebo and PyTorch use symmetric row scales, MLX uses
64-element affine groups. Ebo runs Int8 projections on CPU even in Metal mode.
Ebo plain disables planner fusion and tiling. Peer eager changes only
scaled dot-product attention to explicit primitives. The switches test
different optimizations. No timing establishes a general fusion speedup.

Profile entries are [calls, cumulative nanoseconds, input bytes].
Terms overlap. For example project includes matrix conversion and Metal
execution. Upload includes buffer creation and input copies, submit covers
encoding through commit, wait includes completion and result readback.
Read measures dense array materialization. The optional projection diagnostic
reuses one Qwen matrix 32 times and changes only its storage dtype within a
device. Its first step has one query row. It is a working-set control,
not a model-throughput measurement.

For the combined CSV and agreement counts, run
`../.venv/bin/python conformance/bench_report.py "$out"` after all 48 cases
finish. The report fails on missing or partial data. Use a fresh destination
for reruns. The Int8 setup time includes conversion in PyTorch and MLX but
Ebo loads the converted files, so setup times are diagnostic only.

The paired diagnostic changes the fusion switch within a single process.
After warm-up it runs on/off, off/on, on/off. Use `metal-cache-paired` for
the GPU version. For GPT-2 substitute `gpt2-cached.ebo`, the GPT directory
and `[464,3139,286,4881,318,262,3139,286]`. The rows include the switch
value. For each setting summarize the nine decode observations separately.

```sh
target/release/examples/decoder_bench examples/transformers/qwen3-cached.ebo \
    "$QWEN" '[785,6722,315,9625,374,12095,13,785]' cpu-cache-paired 6
```
