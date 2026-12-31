# Native MLX graph execution on Apple M2 Pro

Local release build, 29 December 2026. The Mac had 16 GiB unified memory.
Both MLX paths used the same Homebrew MLX 0.32.0 dynamic library. The
[standalone C++ peer](../conformance/decoder/mlx_peer.cpp) executes the
models directly and shares the checkpoint reader, cache and GELU routine.
The [in-process bridge](../crates/ebo-cli/mlx/bridge.cpp) runs a graph produced by
[lowering Ebo expressions](../crates/ebo-cli/src/system/model/mlx/lower.rs).
Only the benchmark peer has handwritten model definitions. Both production
and benchmarking use native binaries. This changes the reference from the
earlier mlx-lm measurements.

[Reproduction commands and timing boundaries](../conformance/decoder-benchmark.md#mlx-generation-comparison)

## Qwen3 with MLX inside Ebo

The release CLI ran without a companion executable. It opened one MLX
session per model and passed IDs and output buffers directly across the
Rust/C++ boundary. The standalone executable was used only as a control.

Decode rates below cover 32 intervals after the first prediction. The
two MLX columns show medians of three fresh runs each, alternating order.
Native Ebo ran once on the faster device from the earlier short runs.
Peak GB counts active MLX allocations inside Ebo, excluding host overhead
and cached buffers.

| Checkpoint and paired runs | Native Ebo tok/s | Ebo MLX tok/s | Standalone MLX tok/s | Ebo MLX peak GB |
|---|---:|---:|---:|---:|
| [1.7B BF16](../conformance/decoder/results/in-process/qwen3-1.7b-bf16-long.jsonl) | [CPU 13.11](../conformance/decoder/results/in-process/qwen3-1.7b-bf16-native33.jsonl) | 36.86 | 39.92 | 4.09 |
| [1.7B 4-bit](../conformance/decoder/results/in-process/qwen3-1.7b-q4-long.jsonl) | [Metal 10.74](../conformance/decoder/results/in-process/qwen3-1.7b-q4-native33.jsonl) | 77.93 | 100.59 | 1.25 |
| [4B 4-bit](../conformance/decoder/results/in-process/qwen3-4b-q4-long.jsonl) | [Metal 6.04](../conformance/decoder/results/in-process/qwen3-4b-q4-native33.jsonl) | 39.06 | 42.70 | 2.43 |

Both MLX paths agreed on all 33 IDs in every run. Native Metal matched
both packed sequences. On BF16, CPU first differed at prediction six
(15344 versus 279). Native CPU can compute projections in FP32 while MLX
uses BF16 operands. These runs use the same checkpoints and prompt as the
earlier separate-process measurements below. Standalone throughput also
varied between sessions, so the difference does not isolate the cost of IPC.

In the shorter four-way check, all engines agreed on the five predictions
for each checkpoint. Each rate below covers just four timed intervals.

| Checkpoint | CPU tok/s | Metal tok/s | Ebo MLX tok/s | Standalone MLX tok/s |
|---|---:|---:|---:|---:|
| [1.7B BF16](../conformance/decoder/results/in-process/qwen3-1.7b-bf16.jsonl) | 11.28 | 9.24 | 36.86 | 41.89 |
| [1.7B 4-bit](../conformance/decoder/results/in-process/qwen3-1.7b-q4.jsonl) | 0.59 | 13.55 | 82.94 | 99.31 |
| [4B 4-bit](../conformance/decoder/results/in-process/qwen3-4b-q4.jsonl) | 0.26 | 8.34 | 41.33 | 47.71 |

## Earlier GPT-2 measurements with a separate worker

Snapshot `607a30d783dfa663caf39e06633721c8d4cfcd7e`. All four paths
generated the same 33 IDs from the five-token prompt “The capital of France is”.
Decode throughput excludes the first prediction. Wall time covers all 33.
Three fresh processes per backend ran in rotating order.
[Raw runs with token IDs](../conformance/decoder/results/gpt2-native-graph.jsonl)

| Backend | Median tokens/s | Range | Median command seconds |
|---|---:|---:|---:|
| Native Ebo CPU | 68.50 | 58.52–69.31 | 4.30 |
| Native Ebo Metal | 14.42 | 13.80–16.04 | 4.47 |
| Ebo MLX graph | 157.57 | 153.49–162.02 | 0.47 |
| Direct MLX C++ | 136.42 | 121.91–169.54 | 0.44 |

The Ebo graph median was 10.9× native Metal and 2.3× native CPU.
The two MLX ranges overlap. The sample is too small to conclude that
either MLX path is consistently faster or to estimate graph dispatch
overhead independently.

## Earlier Qwen3 measurements with a separate worker

The same M2 Pro ran the five-token prompt and five greedy predictions
again. These are single runs with four timed decode intervals. Peak GB
is the MLX allocator's peak active bytes divided by 10⁹ for the Ebo worker.
It excludes cached buffers, host overhead and the Ebo CLI.

| Checkpoint | Ebo CPU tok/s | Ebo Metal tok/s | Ebo MLX tok/s | Direct MLX tok/s | Ebo MLX peak GB |
|---|---:|---:|---:|---:|---:|
| [1.7B BF16](../conformance/decoder/results/qwen3-1.7b-bf16.jsonl) | 13.05 | 6.08 | 26.79 | 42.99 | 4.09 |
| [1.7B affine 4-bit](../conformance/decoder/results/qwen3-1.7b-q4.jsonl) | 0.49 | 9.48 | 61.83 | 75.96 | 1.25 |
| [4B affine 4-bit](../conformance/decoder/results/qwen3-4b-q4.jsonl) | 0.21 | 5.17 | 35.53 | 47.45 | 2.43 |

The dense 1.7B snapshot is the same as below. The [native converter](../conformance/decoder/mlx_pack.cpp)
quantized its matrices into groups of 64 with 4-bit affine codes. The
4B snapshot was `mlx-community/Qwen3-4B-4bit` revision
`4dcb3d101c2a062e5c1d4bb173588c54ea6c4d25`. It omits the output head,
so the worker shares embedding codes, scales and offsets with the head.

In the five-prediction test each checkpoint produced identical IDs across all four backends. The
1.7B BF16 and 4B 4-bit continuations were `[12095,13,576,6722,315]`.
Converting 1.7B to 4-bit changed the continuation to
`[304,279,3283,315,12095]`. These checks do not establish equivalent
model quality. Native CPU and Metal used the same Ebo decoder as the
MLX worker for each checkpoint. Native dense Ebo can compute in FP32
from mapped BF16 weights. MLX uses BF16 projection operands and widens
the result. All four paths used the packed file directly for each 4-bit run.

### Longer Qwen3 runs

The 33-prediction check used 32 timed intervals. MLX figures are medians
of three fresh processes per path in alternating order. For each checkpoint
the faster native device in the short test ran once. Rates are tokens/s.
The two MLX paths agreed on all 33 IDs in every repetition.

| Checkpoint and MLX runs | Native Ebo run | Ebo MLX | Direct MLX | Native agreement |
|---|---:|---:|---:|---|
| [1.7B BF16](../conformance/decoder/results/qwen3-1.7b-bf16-long.jsonl) | [CPU 15.48](../conformance/decoder/results/qwen3-1.7b-bf16-native33.jsonl) | 39.21 | 43.89 | First difference at prediction 6 |
| [1.7B 4-bit](../conformance/decoder/results/qwen3-1.7b-q4-long.jsonl) | [Metal 8.36](../conformance/decoder/results/qwen3-1.7b-q4-native33.jsonl) | 77.04 | 91.37 | All 33 IDs |
| [4B 4-bit](../conformance/decoder/results/qwen3-4b-q4-long.jsonl) | [Metal 4.73](../conformance/decoder/results/qwen3-4b-q4-native33.jsonl) | 43.28 | 47.06 | All 33 IDs |

The 1.7B MLX worker used 4.064 GB active after loading BF16 versus
1.143 GB for 4-bit. Peak active allocation fell from 4.087 to 1.248 GB
(69% lower). For 4B 4-bit the corresponding figures were 2.265 GB
after loading and 2.433 GB peak. These are allocator measurements,
not a guarantee that other processes or the system stopped swapping.

To reproduce the BF16 difference, pass the shared prefix
`[785,6722,315,9625,374,12095,13,576,6722,315]` to the dense cached
program with `--steps 1 --kv-cache --logits FILE`. In the last row CPU
scored ID 15344 at 21.3100 and ID 279 at 21.3052. MLX returned 21.25
for both and selected the lower index, 279. The difference reproduces
without carrying cache state across passes. The BF16 projection rounds
before widening the logits to FP32. This check identifies a tie at the
output but does not isolate earlier layers' contributions.

## Earlier Qwen3-1.7B run with FP32 expansion

Snapshot `70d244cc86ccca08cf5af4e1e306ecf908b1ad5e`. One process per
backend, five predictions including prefill. All returned
`[12095, 13, 576, 6722, 315]`.
[Raw runs](../conformance/decoder/results/qwen3-native-graph.jsonl)

| Backend | Tokens/s | Command seconds |
|---|---:|---:|
| Native Ebo CPU | 0.202 | 42.58 |
| Native Ebo Metal | 6.721 | 19.69 |
| Ebo MLX graph | 0.0245 | 200.01 |
| Direct MLX C++ | 0.0297 | 167.16 |

Both MLX paths expanded the checkpoint to FP32. Native Ebo can retain
mapped BF16 weights and compute in FP32. System-wide swap use reached
20,417 MiB during Ebo MLX generation. Four decode intervals per process
under these conditions cannot establish normal resident throughput or
separate paging cost from execution overhead. Native Metal was fastest
for this run. This measurement predates automatic MLX selection.

## Does editing the Ebo graph change execution?

The [native check](../crates/ebo-cli/examples/check_mlx.rs) compares every
prompt logit and three greedy IDs against CPU. Cached MLX uses two-token
prefill chunks, while CPU reads the full prompt.

| Ebo source | Logits checked | Maximum absolute error | First three IDs on both paths |
|---|---:|---:|---|
| Three-way lookup and iterate | 9 | 0 | 0, 1, 2 |
| Same source with negated logits | 9 | 0 | 1, 0, 2 |
| Seeded two-layer Qwen3, cached and uncached | 85 each | 4.77e-7 | 4, 12, 8 |
| GPT-2, cached and uncached | 251,285 each | 0.000309 | 262, 3139, 286 |
| Cached GPT-2, negated hidden state before projection | 251,285 | 0.000309 | 37574, 13945, 36481 |

The two edits changed only Ebo source. The worker and checkpoint stayed
fixed. The 1.7B checkpoint was checked for greedy IDs only. The numerical
tests ran after a translator change that separates internal op names from
user functions and rejects ambiguous parameters. The timed graphs did not
use such names.

An additional tied-embedding fixture uses the same binary fractions in
BF16 and affine 4-bit forms. All 32 packed logits matched CPU exactly.
The 32 BF16 outputs matched CPU rounded to BF16 exactly, with maximum
absolute difference 0.01171875 from unrounded CPU logits. Both predicted
`[6,6,6]`. These are deterministic small tests.

## Automatic selection verification

Run `bash conformance/decoder/check_auto.sh "$QWEN" "$QWEN4"` from the
checkout with the dense 1.7B and packed 4B snapshots above. The script
copies just the release CLI into a fresh directory before running it.
The installed MLX dynamic library remains available.

Both default generation runs reported requested device `auto`, selected
device `mlx`, no fallback and IDs `[12095,13,576,6722,315]`. Both chat
sessions used MLX for the first question, a follow-up and the first
question repeated after `/reset`. The context counts were 26 → 46 → 26
and 26 → 47 → 26 respectively. A 1 MiB automatic MLX cap forced
generation and chat to select Metal and report the budget reason.
Explicit MLX still ran under that automatic cap.
