# Local decoder benchmark

Run from the Ebo checkout. The Rust example uses the checked generation
engine, its checkpoint snapshot loader and Ebo argmax. A compile-time
feature records inclusive timings in nanoseconds. No timers in default builds.
The Ebo preparation and report drivers use Bash, jq and awk. Only the
independent peer benchmark requires Python with PyTorch, Transformers,
safetensors, MLX and mlx-lm. Activate its environment or set
`EBO_PEER_PYTHON` to its interpreter. No model download or network is required.
Set `EBO_BIN` or `DECODER_BENCH` to use executables outside `target/release`.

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
bash conformance/decoder/prepare.sh int8 "$QWEN" "$out/q8"
bash conformance/decoder/bench_ebo.sh "$out" "$GPT" "$QWEN" "$out/g8" "$out/q8"
bash conformance/decoder/bench_peers.sh "$out" "$GPT" "$QWEN"
bash conformance/decoder/prepare.sh projection "$QWEN" "$out/projection"
bash conformance/decoder/report.sh summary "$out" > "$out/summary.json"
```

Check logs for refused devices and failed configurations. The summary only
includes complete four-pass files. Rep 0 warms the process. Each subsequent
repetition starts with an empty cache. The first measurement covers the five
prompt IDs for “The capital of France is” and greedy selection. Each of
the next three consumes one more fixed ID from the same model-specific
sequence in [tokens.json](decoder/tokens.json) on every backend.
Uncached runs recompute the prefix. Predictions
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
`bash conformance/decoder/report.sh report "$out"` after all 48 cases
finish. The report fails on missing or partial data. Use a fresh destination
for reruns. The Int8 setup time includes conversion in PyTorch and MLX but
Ebo loads the converted files, so setup times are diagnostic only.

The projection driver stages `project.ebo` and `widen.ebo` beside temporary
tensor files, runs `reuse.ebo` through the decoder, and retains the four
JSONL logs. Set `DECODER_DEVICE=cpu` or `DECODER_DEVICE=metal` to run
both storage precisions on just that device. Test the report and shard
checks without model data using
`ebo test conformance/decoder/report.ebo` and
`ebo test conformance/decoder/checkpoint.ebo`.

The paired diagnostic changes the fusion switch within a single process.
After warm-up it runs on/off, off/on, on/off. Use `metal-cache-paired` for
the GPU version. For GPT-2 substitute `gpt2-cached.ebo`, the GPT directory
and `[464,3139,286,4881,318,262,3139,286]`. The rows include the switch
value. For each setting summarize the nine decode observations separately.

```sh
target/release/examples/decoder_bench examples/transformers/qwen3-cached.ebo \
    "$QWEN" '[785,6722,315,9625,374,12095,13,785]' cpu-cache-paired 6
```

## MLX generation comparison

Run from the checkout with local snapshots and the
[native MLX dependencies](../docs/transformers.md#automatic-backend-selection-on-apple-silicon).
The peer is a direct C++ MLX implementation compiled for comparison only.
The harness and the logit checks use Rust.

```sh
bash scripts/build-mlx.sh --bench
cargo build --release --locked -p ebo-cli --example bench_mlx --example check_mlx
target/release/examples/check_mlx "$GPT"
target/release/examples/bench_mlx gpt2 "$GPT" 33 3 > target/gpt2-mlx.jsonl
target/release/examples/bench_mlx qwen3 "$QWEN" 5 1 > target/qwen3-mlx.jsonl
target/release/mlx-pack "$QWEN" target/qwen3-1.7b-affine64
target/release/examples/bench_mlx qwen3 target/qwen3-1.7b-affine64 5 1 > target/qwen3-packed.jsonl
target/release/examples/bench_mlx qwen3 "$QWEN4" 5 1 > target/qwen3-4b-packed.jsonl
```

The last two benchmark arguments are prediction count and repetition count.
The harness rotates the order of fresh processes, feeds the first five IDs
from tokens.json and checks every generated ID. It fails on fallback,
early termination or disagreement. Each engine uses greedy decoding
with a KV cache. The harness selects the packed Ebo source for 4-bit
configs. `mlx-pack` requires a new directory and creates a token-ID-only
checkpoint from dense Qwen3. It preserves one-dimensional weights and
uses affine groups of 64 for matrices. Set QWEN4 to a separate MLX
4-bit Qwen3 snapshot. Ebo's optional `EBO_TIME_PASSES=1` writes pass duration
and cumulative nanoseconds to stderr. Decode throughput uses elapsed time
from the first prediction to the last, including Ebo's loop and in-process
graph execution. Wall time includes startup, loading, prefill and exit.
Filesystem caches are left warm. Each prediction synchronizes on the ID.
The direct peer shares the MLX loader, attention cache and GELU routine
with the embedded backend. It bypasses Ebo and graph dispatch entirely. Both paths
use the same storage and projection precision. With `EBO_MLX_STATS=1`
the harness records active MLX bytes after load, peak active allocation
and final allocator cache bytes. These counters exclude process overhead
and do not measure physical residency or system swap.

For repeated MLX-only measurements append `--mlx-only`. For example,
`target/release/examples/bench_mlx qwen3 "$QWEN" 33 3 --mlx-only` runs
three pairs, alternating which executable starts first. Use a different
JSONL file for each checkpoint. The five-prediction four-way run remains
the comparison to native CPU and Metal.

For the longer native control, select the faster of CPU and Metal in the
five-prediction run for each snapshot. Use the same token IDs as the MLX
pair. For example, with a 4-bit snapshot:

```sh
EBO_TIME_PASSES=1 target/release/ebo model generate examples/transformers/qwen3-cached-4bit.ebo "$QWEN4" '[785,6722,315,9625,374]' --steps 33 --kv-cache --device metal 2>target/qwen4.time
awk '$1=="ebo_pass_ns" {if (++n==1) first=$3; last=$3} END {if (n!=33) exit 1; print 32e9/(last-first)}' target/qwen4.time
```

Compare the generated IDs with the paired JSONL. For dense BF16 use
`qwen3-cached.ebo` and `--device cpu`. The JSONL files ending in
`-native33.jsonl` save the cumulative pass times as well as the ID match.
