# Running Transformer programs in Ebo

The [GPT-2](../examples/transformers/gpt2.ebo) and
[Qwen3](../examples/transformers/qwen3.ebo) programs define the forward pass
from token IDs to vocabulary logits. Run either program directly through
the native Rust CLI. Python is optional for independent comparisons.

## A decoder in one Ebo file

[Greedy decoding](../examples/transformers/greedy.ebo) contains the
embeddings, two attention heads, residual blocks, output projection and
autoregressive loop. Its illustrative weights predict a repeating sequence.

```sh
cargo build --release --locked
target/release/ebo run --checked --select generated examples/transformers/greedy.ebo
```

The output is `[0,1,2,3,0,1,2,3]`. Try changing the initial two token IDs
or the step count in the final fold. No model download is needed.

## Generate text with local weights

Point GPT and QWEN at local snapshot directories. The commands read only
the requested program, config.json, tokenizer.json and SafeTensors weights.
For a sharded checkpoint the host resolves the local weight map in
model.safetensors.index.json. No Python, model server or network is required.

```sh
target/release/ebo generate examples/transformers/gpt2.ebo "$GPT" --prompt "The capital of France is" --steps 3
target/release/ebo generate examples/transformers/qwen3.ebo "$QWEN" --prompt "The capital of France is" --steps 2
target/release/ebo generate examples/transformers/gpt2.ebo "$GPT" '[464,3139,286,4881,318]' --steps 1 --logits target/prompt.safetensors
```

JSON input bypasses the tokenizer. The result always includes the full ID
sequence and the suffix. Text mode also decodes the full sequence, skipping
special tokens. The optional logits file must be new and contains the
first forward pass, shaped `[prompt length, vocabulary size]`.

The native checkpoint host binds the numeric config fields, weights namespace
and token list. It evaluates the program's `logits` and the Ebo expression
`argmax(logits[length(tokens) - 1])`, appends that ID and repeats up to
the requested number of steps or EOS. Ties select the first index. The
context limit comes from max_position_embeddings or n_positions. This host
accepts a single program with no additional imports. The runtime's
1,048,576-element gather limit also applies to embedding lookups, which
limits Qwen3-1.7B to 512 positions per pass. Use `ebo run` for
ordinary Ebo modules, including direct SafeTensors imports.

### Dense CPU operations

* `@` and `matmul(a,b)` contract the inner dimensions of rank-two or
  higher matrices, broadcasting leading axes. `addmm(bias,x,w)` adds a
  broadcast bias. A product with `transpose(w,0,1)` can read FP32 or BF16
  weight rows directly without materializing the transposed weight matrix.
* `+`, `-`, `*`, `/` and `^` broadcast trailing axes. The inference host
  accepts fractional decimal exponents for real scalar powers. Ordinary
  exact scalar programs retain the integer-exponent rule.
* `layerNorm(x,scale,bias,epsilon)` uses population variance.
  `rmsNorm(x,scale,epsilon)` uses the mean square. Both normalize the last
  axis. `gelu` uses erf, `geluNew` uses the tanh approximation and `silu`
  computes the sigmoid gate.
* `rope(x,base,offset)` rotates matching pairs across the two halves of
  each head. `causalAttention(q,k,v)` accepts matching
  `[...,heads,tokens,features]` inputs. It scales by the inverse square
  root of head width, masks future keys and applies stable row softmax.
  For grouped-query attention the Qwen3 example spells out the same steps
  with `repeatAxis` for the smaller key and value head sets.
* Dense operations compute in FP32. Numeric inputs can use Float16,
  BFloat16, Float32 or Float64. Explicit `float32` converts integer
  vectors and tensors. Empty feature axes and nonfinite arithmetic outputs fail. The causal mask
  uses negative infinity above the diagonal before softmax.
  The reference path recomputes the full prefix. Use short sequences
  and allow temporary disk space for immutable checkpoint snapshots.
  There is no KV cache or accelerator backend for these dense operators.

### Incremental generation

Use `ebo generate examples/transformers/gpt2-cached.ebo "$GPT" --prompt "Hello" --steps 4 --kv-cache`
or `qwen3-cached.ebo` with its own checkpoint. After prefill, only the newest
token is evaluated. The host supplies absolute `position` and a fresh request
cache. Call `cachedAttention(q,k,v,i)` once per layer in zero-based order.
Queries use [heads, tokens, width]. K and V can have fewer heads when the
query count is divisible by their count. The cache retains FP32 keys and
values and resets between requests. Full-prefix examples remain independent.

### Metal matrix products

On macOS put `--device metal` after `--steps N`. Matrix products, projections,
and the score and value products inside attention run on Metal, with CPU
softmax, normalization and token handling. Device or dispatch failure stops
generation. Transfers are synchronous and can dominate short sequences.
The default is CPU. No speedup is assumed.

### Weight-only Int8

Convert a single GPT-2 or Qwen3 SafeTensors file into a new snapshot.
The converter preserves embeddings, output head and normalization parameters.
Projection weights use symmetric signed bytes in [output, input] order
with one positive FP32 scale per output row. `int8Linear(x, w, scales)`
reads the bytes directly on CPU and accumulates in FP32. Quantization is
lossy and can change generated tokens. Conversion currently needs memory
for the source, converted tensors and output archive.

```sh
out=$(mktemp -d target/int8.XXXXXX)
cp "$GPT/config.json" "$GPT/tokenizer.json" "$out/"
target/release/ebo quantize "$GPT/model.safetensors" "$out/model.safetensors"
target/release/ebo generate examples/transformers/gpt2-int8.ebo "$out" --prompt "Hello" --steps 3 --kv-cache
```

For a single-file Qwen3 snapshot use the same procedure with `qwen3-int8.ebo`.
Sharded index rewriting is unsupported.

### Sampling

With no sampling flags generation is greedy. Add e.g.
`--temperature 0.8 --top-k 40 --top-p 0.95 --seed 7`. Any sampling flag
enables `sampleToken(logits, temperature, k, p, seed)`. Defaults in sampling
mode are 1, 0 (unlimited), 1 and 0. Temperature zero selects the lowest
maximizing ID. Otherwise rank by descending logit, break ties by ascending ID,
retain top k, apply temperature softmax, retain the smallest prefix reaching
p, and renormalize. A SplitMix64 draw uses seed plus the generation step.
Identical inputs replay deterministically. Device rounding can change logits.

### Execution plans

`--plan` reports counts of selected dense operations across generation steps.
`--no-fusion` keeps the separate mask and softmax, the general broadcast
bias path and full per-head score matrices for comparison. The runtime
recognizes unshadowed `softmax(causalMask(x))` calls and rank-two
`addmm` with a row bias. On CPU it enumerates query tile sizes for cached
attention. It minimizes the number of tiles fitting a 32 KiB score buffer
target, then scratch size, allowing at least one row. Metal keeps a whole
head per dispatch pair. These are local choices using shapes and the requested
device. They do not estimate device latency or change accumulation order.

## Python reference runner

The [Python tensor runner](../tensor_run.py) parses the same model source
with Ebo's Python grammar and executes it using PyTorch CPU operators.

From the Ebo checkout with Python 3.12 and uv, set GPT and QWEN to local
snapshot directories. Each needs config.json, tokenizer.json and either
model.safetensors or model.safetensors.index.json and its shards.

```sh
hub="${HF_HUB_CACHE:-$HOME/.cache/huggingface/hub}"
GPT="$hub/models--gpt2/snapshots/607a30d783dfa663caf39e06633721c8d4cfcd7e"
QWEN="$hub/models--Qwen--Qwen3-1.7B/snapshots/70d244cc86ccca08cf5af4e1e306ecf908b1ad5e"
uv run --locked --group inference python tensor_run.py examples/transformers/gpt2.ebo "$GPT" "The capital of France is" --steps 3
uv run --locked --group inference python tensor_run.py examples/transformers/qwen3.ebo "$QWEN" "The capital of France is" --steps 2
```

The host tokenizes raw text without a chat template, greedily selects
the last position's top token and stops on EOS or the step limit.
It recomputes the whole prefix each step. Use short prompts. Attention
storage grows quadratically, and logits cover every position. There is no
batching, padding, KV cache, training, quantization or GPU dispatch.
The runner reads local files and converts requested tensors to FP32.
Only use trusted programs and checkpoints. There is no resource sandbox.

## Change the architecture

The host binds `tokens`, `config` and `weights`. A lookup such as
`weights::(cat("h.", i, ".ln_1.weight"))` selects a checkpoint tensor.
Global expressions are computed once per forward pass. Functions take
positional arguments by value. `fold(x, n, f)` applies `f(x, i)` for
zero-based indices up to n exclusive. The program chooses the layer count,
functions, parameter sharing, projections, normalizations, residual paths,
head layout, attention equations, positions and output head. The runner
implements dense matrix multiplication with `@` and elementwise arithmetic
with broadcasting. See OPS in tensor_run.py for the primitive operations.

To remove attention's contribution, copy a program and replace
`finish(x + mix(` with `finish(x + 0 * mix(`. Run the copy with the same
prompt and weights. The test below checks that this edit changes logits.
For intermediate values use `Program.run(ids, weights, weights.config, select="stack")`
within a Checkpoint context.

The examples target the two layouts above. GPT-2 expects unprefixed keys
and tied output embeddings. Qwen3 expects a stored lm_head.weight, unscaled
RoPE with top-level rope_theta, bias-free projections and full attention.
Check the configuration before adapting another checkpoint. The host does
not infer architectural variants or enforce their context limits.

## Reproduce the comparisons

To compare the native binary directly with an eager Transformers model,
use the local snapshot directories above. These commands check every
prompt logit, each position's top ID and the greedy continuation.

```sh
cargo test --locked -p ebo-cli --test transformer
uv run --locked --group parity python -m conformance.compare_native_decoder target/release/ebo examples/transformers/gpt2.ebo "$GPT" --steps 3
uv run --locked --group parity python -m conformance.compare_native_decoder target/release/ebo examples/transformers/qwen3.ebo "$QWEN" --steps 2
```

For the five-token prompt `The capital of France is` on the snapshots
above, the native CLI and eager FP32 reference agreed on the highest
logit at all five positions for each checkpoint and every continuation ID.
The largest absolute differences across all prompt logits were 0.000168
for GPT-2 (251,285 logits) and 0.000052 for Qwen3-1.7B (759,680 logits).
GPT-2 continued with IDs `[262,3139,286]` and Qwen3 with `[12095,13]`.
These are short CPU checks. The comparison uses absolute tolerance 0.002
and relative tolerance 0.0001.

### Python runner checks

```sh
uv run --locked --group parity python -m conformance.check_transformers
uv run --locked --group parity python verify_transformer.py examples/transformers/gpt2.ebo "$GPT"
uv run --locked --group parity python verify_transformer.py examples/transformers/qwen3.ebo "$QWEN"
```

The first command builds two small seeded models locally, checks logits
against eager Transformers, changes a future token and tests the attention
edit. The other commands load the pretrained reference separately. Allow
memory for its full FP32 weights. Each comparison checks every block input,
the final normalized state and every vocabulary logit at every position,
with absolute tolerance 0.0001, relative tolerance 0.00001 and exact top-1
agreement. These tests share PyTorch kernels and check architecture wiring.

On the snapshots above with PyTorch 2.15.0, Transformers 5.27.0 and four
CPU threads, sequences of lengths 1, 4 and 9 gave the following results.

| Model | States per input | Maximum absolute state error | Maximum absolute logit error | Top-1 matches |
|---|---:|---:|---:|---:|
| GPT-2 | 13 | 0 | 0 | 14/14 |
| Qwen3-1.7B | 29 | 0 | 0 | 14/14 |

These are short forward-pass checks. Other lengths, precisions and
backends can produce different rounding.
