# Ebo, PyTorch and MLX on Apple M2 Pro

Local engineering benchmark on 22 December 2026 UTC. The Mac had 16 GiB unified memory and 12 CPU cores. The Ebo release profile used the generation path from 97e34fd with local timing instrumentation and unrelated tracing code present but disabled. PyTorch 2.15.0 used Transformers 5.27.0, MLX 0.32.5 used mlx-lm 0.32.2. GPT-2 snapshot 607a30d783dfa663caf39e06633721c8d4cfcd7e and Qwen3-1.7B snapshot 70d244cc86ccca08cf5af4e1e306ecf908b1ad5e were local.

## Update: weights that stay on the GPU

Measured on 23 December 2026 on the same Mac with the same inputs and timers,
after Metal began to [read the checkpoint in place](transformers.md#metal-matrix-products).
The tables further down keep the original figures.

| Model | Weights on Metal | Warm prompt ms | Decode ms | Min–max ms | Tokens/s | Bytes uploaded per token |
|---|---|---:|---:|---:|---:|---:|
| qwen3 | in place | 230–249 | 104–153 | 98–195 | 6.5–9.6 | 2.07 MB |
| gpt2 | in place | 75.4 | 41.8 | 40.6–42.5 | 23.9 | 0.26 MB |
| gpt2 | uploaded once | 125.6 | 55.9 | 50.9–78.4 | 17.9 | 0.26 MB |
| gpt2 | copied every time | 147.1 | 127.3 | 118.4–142.4 | 7.9 | 494 MB |

Qwen shows the range of medians over three processes with nine decode
positions each. The prompt column uses the two that ran the final kernel. Other
programs kept the machine at a load average of about 8 to 13 throughout, and
the slower Qwen runs had more of them. The copying control for Qwen uploaded
6.88 GB per token and took 12 to 20 s per token in its single warm-up pass, when
memory was also short. The original table has 6.7 s. All predictions matched
the original top-1 choices. In a separate run, 12 greedy Qwen tokens were the
same on CPU and Metal, and the largest difference among the five prompt rows of
logits was 0.00015.

GPT-2's file puts its matrices at odd byte offsets, which Metal cannot address.
They were first uploaded once and reused. The later in-place row reads them from
a [snapshot that aligns them](transformers.md#metal-matrix-products), at a load
average of about 7. Qwen's 198 submissions per token, down from
1,094, are its 197 projections and the device probe. Attention now stays on CPU
at these lengths.

The CPU rows predate the [vector kernels](transformers.md#execution-plans). On a Linux machine with four Intel Xeon cores at 2.3 GHz, those kernels moved cached GPT-2 decode from about 100 to 40 ms per token and cached Qwen3-0.6B from about 545 to 175 ms. PyTorch took 16 and 72 ms there with four threads. The logits kept the same bits. These are medians over nine tokens in each of two runs.

The same kernels on this Apple M2 Pro, with cached decoding and a load average of about 7:

| Model | Device | Warm prompt ms | Decode ms | Min–max ms | Tokens/s | Repetitions |
|---|---|---:|---:|---:|---:|---:|
| gpt2 | cpu | 25.9 | 15.4 | 14.8–15.8 | 65.1 | 3 |
| qwen3 | cpu | 166.7 | 104.5 | 99.6–139.5 | 9.6 | 2 |

GPT-2 is therefore faster on CPU than on Metal here, and Qwen3-1.7B is about
equal, because each Metal product waits for its own round trip.

### Four-bit Qwen3-4B

`ebo chat` on the MLX four-bit Qwen3-4B checkpoint with a 17-token prompt,
greedy replies and a load average of 6 to 7:

| Build | First token s | Tokens/s | Process memory |
|---|---:|---:|---:|
| Scalar kernel, codes copied | 14.8 | 4.2 | not measured |
| Grouped kernel, codes copied | 14.0–15.8 | 3.4–4.0 | 1.4–2.0 GB |
| Grouped kernel, codes in place | 3.2 | 5.4 | 84–141 MB |

These are single runs, except the last row, which has two. Process memory
excludes the mapped file. The first token includes copying the weights where
they are copied. In a kernel test with a 32,768 × 2,560 matrix, the grouped
kernel took about 0.5 ms for one row and 15 ms for 64, against 0.9 and 57 ms.
CPU and Metal chose the same three tokens, and their logits for five prompt
rows differed by at most 0.00015.

## What to fix first

*This section describes the version measured on 22 December.*

**Keep weights on device and reuse them.** On this short prompt, cached GPT-2 generated 17.92 tokens/s on Ebo CPU and 4.45 on Ebo Metal. MLX Metal reached 230.42. Ebo [allocates shared buffers and synchronizes every product](../crates/ebo-runtime/src/neural/device/metal.rs). The GPT-2 path recorded 338 submissions per token, including the device probe, 48 block projections, the output projection and 288 attention products. Qwen recorded 1,094 submissions and 6.89 GB of input copies per token. Shared physical memory does not eliminate explicit buffer copies. Test persistent native-format buffers, measure bytes uploaded after prefill, and batch heads before investing in new algebraic fusions.

**Optimize projection kernels and vocabulary selection.** [CPU projection](../crates/ebo-runtime/src/program/transformer.rs) reads each weight row and performs scalar-order dot products. On cached GPT-2 it spent 36.81 of 55.82 ms in the output projection. On cached Qwen the 197 projections dominated, including materializing the weights on Metal. A small reused BF16 projection was 1.73× slower than its FP32 counterpart on Ebo Metal. The CPU difference was only 5%. Compare Accelerate or SIMD against the reference CPU path and prepacked buffers against the current Metal path. For generation with no full-logit observer, project only the final hidden row during prefill. This last optimization does not help a cached one-row step.

**Int8 needs a device kernel.** Ebo's block projections read signed bytes and accumulate into FP32 on CPU. GPT-2 CPU decode went from 55.82 to 111.07 ms despite a smaller file. Qwen benefited on this machine, but the comparison is sensitive to working set and load. The compressed Qwen checkpoint totals 2.66 GB including its unchanged output shard, versus 4.06 GB originally. Grouped or tiled implementations should be checked against the same quantized bytes and scales. The peer formats are not interchangeable.

**Keep the cache and measure fusion independently.** Caching sped up GPT-2 CPU decode 4.88× and Qwen CPU 2.36× in separate runs. It did not reliably speed up GPT-2 Metal at this length. Changing the planner switch in one loaded GPT-2 process moved median latency by about 1%. The Qwen negative control below showed a large outlier with identical plans. The separate-run 7.23 s CPU median fell to 2.01 s in the paired run with planning enabled. A single fixed slowdown factor for Qwen would be misleading. The paired process recorded 859,830 page faults across startup and all trials. This suggests checking residency, but does not measure how much time any one token lost to faults.

Across the full matrix, **576/576** top-1 comparisons agreed, including the reference itself. Only eight distinct input prefixes were tested. [Reproduction instructions](../conformance/decoder-benchmark.md) describe the data and timers. Extend to multiple prompts and longer contexts before choosing production defaults.

## How to read these timings

One warm-up and three timed repetitions per configuration. Each starts with the five IDs for “The capital of France is” and predicts the next token. Three fixed continuations then extend the sequence one ID at a time. Every engine receives identical inputs for a given model even if its output changes. The warm prompt column is median time to first greedy prediction with weights loaded. Decode is median ms over nine positions, with observed minimum and maximum. Tokens/s is 1,000 divided by median decode time. Values exclude tokenizer and startup. There is no batching or sustained throughput claim. Top-1 agreement is a smoke test on four positions repeated three times.

Ebo computes in FP32 from GPT-2 FP32 or Qwen BF16 snapshot weights. The two peers request FP32 parameters, and PyTorch uses four intra-op threads. Metal includes host work and synchronization. Int8 compresses block projections only. PyTorch and Ebo use symmetric per-output-channel weights, MLX uses groups of 64 with affine quantization. Ebo runs Int8 projections on CPU even with Metal selected. Ebo plain disables fusion and tile search, while peer eager substitutes explicit attention for the default SDPA path. These controls have different scopes.

The trials ran serially, but the computer was shared. In particular another Ebo process was active during some Qwen trials. First access to mapped weights, compression and system load can all influence timings. No per-process page-fault attribution was established. Treat large ranges as a warning against exact speedup claims. The paired diagnostic is more useful for fusion than ratios of separate runs.

## GPT2

| Runtime | Device | Mode | Warm prompt ms | Decode ms | Min–max ms | Tokens/s | Top-1 |
|---|---|---|---:|---:|---:|---:|---:|
| ebo | cpu | full | 205.32 | 272.43 | 232.85–310.95 | 3.671 | 12/12 |
| ebo | cpu | cache | 202.18 | 55.82 | 55.05–61.45 | 17.916 | 12/12 |
| ebo | cpu | cache-plain | 201.53 | 55.87 | 55.48–57.95 | 17.899 | 12/12 |
| ebo | cpu | int8-cache | 514.81 | 111.07 | 110.65–112.35 | 9.004 | 12/12 |
| ebo | metal | full | 182.09 | 198.64 | 187.61–225.94 | 5.034 | 12/12 |
| ebo | metal | cache | 373.59 | 224.50 | 177.81–745.20 | 4.454 | 12/12 |
| ebo | metal | cache-plain | 254.20 | 265.42 | 180.16–348.69 | 3.768 | 12/12 |
| ebo | metal | int8-cache | 497.71 | 170.83 | 154.28–207.89 | 5.854 | 12/12 |
| torch | cpu | full | 27.60 | 27.06 | 24.81–30.31 | 36.952 | 12/12 |
| torch | cpu | cache | 24.50 | 19.35 | 18.12–24.09 | 51.669 | 12/12 |
| torch | cpu | cache-eager | 27.81 | 22.69 | 19.16–31.83 | 44.074 | 12/12 |
| torch | cpu | cache-int8 | 22.76 | 9.53 | 8.35–10.38 | 104.890 | 12/12 |
| torch | metal | full | 7.31 | 7.06 | 6.47–11.12 | 141.715 | 12/12 |
| torch | metal | cache | 10.38 | 7.91 | 7.27–8.79 | 126.380 | 12/12 |
| torch | metal | cache-eager | 7.92 | 7.75 | 7.29–8.33 | 129.093 | 12/12 |
| torch | metal | cache-int8 | 5.82 | 4.69 | 4.53–5.19 | 213.256 | 12/12 |
| mlx | cpu | full | 23.11 | 24.04 | 22.38–28.74 | 41.602 | 12/12 |
| mlx | cpu | cache | 23.72 | 16.55 | 15.94–17.88 | 60.418 | 12/12 |
| mlx | cpu | cache-eager | 22.11 | 16.39 | 15.55–19.66 | 61.019 | 12/12 |
| mlx | cpu | cache-int8 | 75.10 | 18.46 | 18.06–18.79 | 54.164 | 12/12 |
| mlx | metal | full | 5.75 | 5.84 | 5.65–6.49 | 171.338 | 12/12 |
| mlx | metal | cache | 6.79 | 4.34 | 4.06–4.86 | 230.417 | 12/12 |
| mlx | metal | cache-eager | 6.72 | 4.78 | 4.45–5.83 | 209.212 | 12/12 |
| mlx | metal | cache-int8 | 4.37 | 2.96 | 2.51–3.48 | 338.185 | 12/12 |

## QWEN3

| Runtime | Device | Mode | Warm prompt ms | Decode ms | Min–max ms | Tokens/s | Top-1 |
|---|---|---|---:|---:|---:|---:|---:|
| ebo | cpu | full | 13243.56 | 17030.00 | 12774.29–20642.90 | 0.059 | 12/12 |
| ebo | cpu | cache | 11034.36 | 7226.14 | 1957.85–8326.95 | 0.138 | 12/12 |
| ebo | cpu | cache-plain | 7706.30 | 1813.04 | 1750.34–2641.15 | 0.552 | 12/12 |
| ebo | cpu | int8-cache | 7700.99 | 1575.48 | 1553.76–1669.63 | 0.635 | 12/12 |
| ebo | metal | full | 9713.96 | 9295.98 | 7593.82–10569.82 | 0.108 | 12/12 |
| ebo | metal | cache | 6700.88 | 6714.70 | 5762.32–8427.59 | 0.149 | 12/12 |
| ebo | metal | cache-plain | 11179.21 | 10506.78 | 6792.26–12020.02 | 0.095 | 12/12 |
| ebo | metal | int8-cache | 6977.05 | 1986.44 | 1894.08–3248.40 | 0.503 | 12/12 |
| torch | cpu | full | 2917.08 | 2048.55 | 719.87–4715.73 | 0.488 | 12/12 |
| torch | cpu | cache | 1007.14 | 232.10 | 156.19–3179.76 | 4.309 | 12/12 |
| torch | cpu | cache-eager | 441.80 | 783.12 | 188.96–3949.78 | 1.277 | 12/12 |
| torch | cpu | cache-int8 | 278.42 | 72.91 | 68.26–74.80 | 13.716 | 12/12 |
| torch | metal | full | 61.79 | 69.26 | 62.37–76.70 | 14.438 | 12/12 |
| torch | metal | cache | 62.78 | 55.70 | 53.73–60.24 | 17.953 | 12/12 |
| torch | metal | cache-eager | 56.50 | 55.70 | 54.38–60.85 | 17.954 | 12/12 |
| torch | metal | cache-int8 | 35.72 | 29.21 | 26.64–34.97 | 34.241 | 12/12 |
| mlx | cpu | full | 565.67 | 694.13 | 424.01–3340.15 | 1.441 | 12/12 |
| mlx | cpu | cache | 425.78 | 216.77 | 149.13–2519.81 | 4.613 | 12/12 |
| mlx | cpu | cache-eager | 546.46 | 187.42 | 151.87–1348.14 | 5.336 | 12/12 |
| mlx | cpu | cache-int8 | 1164.50 | 253.73 | 251.88–259.94 | 3.941 | 12/12 |
| mlx | metal | full | 55.21 | 55.76 | 55.05–56.51 | 17.934 | 12/12 |
| mlx | metal | cache | 56.76 | 44.22 | 42.42–45.37 | 22.616 | 12/12 |
| mlx | metal | cache-eager | 59.30 | 46.85 | 44.70–57.25 | 21.347 | 12/12 |
| mlx | metal | cache-int8 | 24.78 | 19.75 | 18.98–23.16 | 50.638 | 12/12 |

## Ebo cached decode profile

Medians over nine tokens. CPU projections include matrix operations and conversion. For GPT-2 the project timer covers only the vocabulary projection. The 48 addmm calls have separate timers. For Qwen it includes all 197 projections. Read, project, attention, upload and wait are inclusive, so columns must not be summed. Upload bytes count input payloads copied into Metal buffers, not measured external DRAM traffic. Wait includes synchronization and readback.

| Model | Device | Project ms | Read ms | Cached attention ms | Submissions | Input MB | Upload ms | Wait ms |
|---|---|---:|---:|---:|---:|---:|---:|---:|
|gpt2|cpu|36.81|8.90|0.10|0|0.00|0.00|0.00|
|gpt2|metal|26.72|18.08|72.89|338|494.95|58.14|133.56|
|qwen3|cpu|7194.33|3.29|1.31|0|0.00|0.00|0.00|
|qwen3|metal|6367.65|4511.38|346.69|1094|6887.33|1386.78|957.05|

## Same-process fusion check

One warm-up then three pairs with the middle pair reversed. All six trials use one loaded checkpoint and fresh KV caches. The columns show median decode ms. At these lengths the Qwen cached program does not use the two eligible fusions and chooses identical tile sizes. This is a negative control.

| Case | Planner on | Planner off | All six trial medians in order |
|---|---:|---:|---|
| gpt2-cpu | 54.65 | 55.31 | 54.21, 55.15, 56.13, 54.65, 54.73, 55.31 |
| gpt2-metal | 157.56 | 158.94 | 157.43, 158.94, 154.20, 153.59, 162.34, 162.70 |
| qwen3-cpu | 2014.14 | 2084.96 | 1791.11, 2084.96, 1854.08, 2014.14, 7051.45, 2309.63 |

## Projection control

One real 2048 × 2048 Qwen query matrix, 32 successive applications per step. Median first-step wall time divided by 32 includes dispatch and a small fraction of host overhead. All four variants selected the same final index. This tests a small reused matrix, not full-model throughput.

| Storage and device | ms per application |
|---|---:|
| bf16-cpu | 4.301 |
| bf16-metal | 5.140 |
| fp32-cpu | 4.113 |
| fp32-metal | 2.967 |
