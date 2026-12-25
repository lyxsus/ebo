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

The output is `[0, 1, 2, 3, 0, 1, 2, 3]`. Try changing the initial two token IDs
or the step count in the final `iterate`. No model download is needed.

## Generate text with local weights

Point GPT and QWEN at local snapshot directories. The commands read only
the requested program, config.json, tokenizer.json and SafeTensors weights.
For a sharded checkpoint the host resolves the local weight map in
model.safetensors.index.json. No Python, model server or network is required.

```sh
target/release/ebo model generate examples/transformers/gpt2.ebo "$GPT" --prompt "The capital of France is" --steps 3
target/release/ebo model generate examples/transformers/qwen3.ebo "$QWEN" --prompt "The capital of France is" --steps 2
target/release/ebo model generate examples/transformers/gpt2.ebo "$GPT" '[464,3139,286,4881,318]' --steps 1 --logits target/prompt.safetensors
```

JSON input bypasses the tokenizer. The result always includes the full ID
sequence and the suffix. Text mode also decodes the full sequence, skipping
special tokens. The optional logits file must be new and contains the
first forward pass, shaped `[prompt length, vocabulary size]`.

The native checkpoint host binds the numeric config fields, weights namespace
and token list. It evaluates the program's `logits` and the Ebo expression
`argmax(logits[count(tokens) - 1])`, appends that ID and repeats up to
the requested number of steps or EOS. Ties select the first index. The
context limit comes from max_position_embeddings or n_positions. This host
accepts a single program with no additional imports. Embedding
lookups, like other dense gathers, may be as large as the memory limit
allows. Use `ebo run` for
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
  BFloat16, Float32 or Float64. Explicit `toFloat32` converts integer
  vectors and tensors. Empty feature axes and nonfinite arithmetic outputs fail. The causal mask
  uses negative infinity above the diagonal before softmax.
  The reference path recomputes the full prefix. Use short sequences
  and allow temporary disk space for immutable checkpoint snapshots.
  There is no KV cache or accelerator backend for these dense operators.

### Incremental generation

Use `ebo model generate examples/transformers/gpt2-cached.ebo "$GPT" --prompt "Hello" --steps 4 --kv-cache`
or `qwen3-cached.ebo` with its own checkpoint. After prefill, only the newest
token is evaluated. The host supplies absolute `position` and a fresh request
cache. Call `cachedAttention(q,k,v,i)` once per layer in zero-based order.
Queries use [heads, tokens, width]. K and V can have fewer heads when the
query count is divisible by their count. The cache retains FP32 keys and
values and resets between requests. Full-prefix examples remain independent.

### Four-bit Qwen3 and chunked prefill

The [affine Qwen3 program](../examples/transformers/qwen3-affine.ebo)
uses the existing UInt32 codes, scales and biases in an MLX
[group-64 checkpoint](affine.md). Set `QWEN4` to the local directory.
The executable reads the archive directly and needs no MLX installation.

```sh
target/release/ebo model generate examples/transformers/qwen3-affine.ebo "$QWEN4" \
  --prompt "The capital of France is Paris. The capital of Germany is" \
  --steps 2 --kv-cache --prefill-chunk 4 --device cpu --plan
```

The input, attention projections, feed-forward layers and output matrix
use the four-bit format. Normalization weights stay floating point.
The host honors `tie_word_embeddings` by sharing all three output tensors
when the output weight is absent. Declared quantization metadata must
agree with affine mode, 4 bits and group size 64. Other architectures
need their own Ebo forward passes even when they share the storage format.

`--prefill-chunk N` splits the prompt into consecutive blocks of at most
N tokens and requires `--kv-cache`. Choose a model whose cached attention
and absolute positions implement causal prefix semantics. One prefill
pass remains the default. A chunk feeds each layer's cache. Only the
last chunk samples a token or tests EOS. The same model handles stay
live across all passes. `--plan` reports the prefill count, packed products,
new handles, reuses and uploads. The per-decode handle cache reserves up
to 4 GiB for validated group metadata and possible device copies, with a
512-entry limit. The archive and KV storage are separate.

Chunk size 4 keeps the 151,936-way vocabulary projection of Qwen3-4B
within the packed work limit. `--logits FILE` concatenates prompt outputs
in original order, with up to 67,108,864 elements across chunks. Leave
it off to discard intermediate logits. `--trace` requires a single prefill
pass because an arbitrary Ebo loop state may lack a token axis. Input
chunking bounds working activations. KV storage grows with the context.

### Scoring selected tokens across observations

The same file exports `decoder(w,cfg)` for [resident programs](sessions.md#resident-execution).
Supply the archive namespace and a record of six numeric config fields
`num_attention_heads`, `num_key_value_heads`, `head_dim`, `rms_norm_eps`,
`num_hidden_layers` and `rope_theta`. The host retains authority over
tokenization and which new observation to supply.

```ebo
net = src::"./qwen3-affine.ebo"::decoder(src::"./model.safetensors", settings).
table = net::readout(letterIds).
first = toList(observe("tokens",Int64[4])).
scores = net::scores(first,table,(enabled:false)).
second = toList(observe("next",Int64[5],toList(scores))).
answer = toList(net::scores(second,table,adapter)).
```

`readout` gathers only the selected rows of the input embedding. This
matches a policy that uses those rows as its output matrix. A checkpoint
with an independent LM head can have different vocabulary logits.
`scores` runs full causal attention over the supplied prefix and scores
the final position. It reuses the packed handles and readout. Each
observation may supply a different context, so the policy recomputes
hidden states. Append-only `model generate --kv-cache` retains the key and value
tensors. An enabled adapter has the record shape
`(enabled:true, q:[Aq,Bq], v:[Av,Bv], scale:8)`. It affects query and
value projections in the last layer. The [executable comparison](../conformance/compare_resident_decoder.py)
constructs the settings, exact token contracts and both adapter matrices
per projection, then checks two trajectories against independent scores.

[Online adapter feedback](../examples/transformers/adapter-feedback.ebo)
uses `net::prepare(ids,table)` to hold the first layers' output across
a label observation. Calling its `scores` method with new parameters
reuses those states. A label is the zero-based index into the selected
readout. Resolve it before tracing the loss. The module differentiates
cross-entropy with respect to `[Aq,Bq,Av,Bv]`, applies one SGD step and
returns the gradients, new parameters and new scores. For this architecture
the label triggers seven forward and four reverse packed products to
compute the derivatives, then seven more for the new scores. The prefix
remains fixed. Changing the prompt or any earlier layer needs a fresh
preparation.

### Metal matrix products

On macOS put `--device metal` after `--steps N`. Matrix products and projections
run on Metal, with CPU softmax, normalization and token handling. Device or
dispatch failure stops generation. The default for `model generate` and `chat` is Auto: try Metal before loading and use the CPU if unavailable, recording the fallback. `--device cpu` skips the probe and `--device metal` refuses if unavailable.

FP32 and BF16 checkpoint matrices stay in the private file mapping, and Metal
reads them there. No weight is copied after the snapshot, and the mapping adds
no allocation of the checkpoint's size. Only activations move per product.
Four-bit codes are read in place too. Some files, such as the published GPT-2
one, have a header length that puts every tensor at an odd address. The private
copy of a `.safetensors` file is shifted by up to seven bytes to align them. A
matrix that is still at an offset Metal cannot address is uploaded once and
reused. These uploads share the 4 GiB budget of the handle cache. A tensor computed by the program is still copied for each product.
`--plan` does not count these products. The device adds each row in four or
sixteen partial totals, so its logits can differ from the scalar CPU order in
the last bits.

The score and value products inside cached attention run on Metal only from
about two million multiply-adds per head. Below that one round trip costs more
than the work, so decode steps compute attention on CPU.

### Chat

`ebo chat` holds a conversation with a local checkpoint and prints each reply
as it is generated.

```sh
target/release/ebo chat "$QWEN"
target/release/ebo chat "$QWEN" --system "Answer in one sentence." --think
echo "What is a KV cache?" | target/release/ebo chat "$QWEN" --stats
```

The model loads once and stays loaded. Each line is one message. `/reset`
clears the conversation, and `/exit` or Ctrl-D quits. Input can also come from
a pipe, one message per line.

The checkpoint supplies its chat template, stop tokens and sampling defaults.
`--temperature 0` selects greedy replies and `--seed` makes sampled ones
repeatable. Qwen3 checkpoints, dense or in MLX four-bit form, use the bundled
[dense](../examples/transformers/qwen3-cached.ebo) or
[affine](../examples/transformers/qwen3-affine.ebo) program. For another
architecture pass `--program FILE` with a cached decoder that binds `hidden`
and `logits`. Metal is the default device on macOS.

One KV cache spans the conversation. When the template rewrites an earlier
turn, as Qwen3 does by dropping its reasoning, the host keeps the shared token
prefix and evaluates the rest again. Prompts are evaluated in blocks of 64
tokens. Only the final token goes through the vocabulary projection.
`--context N` bounds the conversation (4,096 tokens by default) and with it the
cache, which takes about 229 KB per token for Qwen3-1.7B.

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
target/release/ebo model quantize "$GPT/model.safetensors" "$out/model.safetensors"
target/release/ebo model generate examples/transformers/gpt2-int8.ebo "$out" --prompt "Hello" --steps 3 --kv-cache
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

### Allowed choices

`--choices` limits the output to a finite set of answers, such as labels or
document IDs. It takes a JSON array, inline or from `@FILE`. The report's
`choice` field holds the selected value.

```sh
target/release/ebo model generate examples/transformers/qwen3-cached.ebo "$QWEN" \
    --prompt "The capital of France is" --steps 8 --kv-cache \
    --choices '[" Paris", " London", " New York"]'
echo "Is a KV cache a kind of memory?" | target/release/ebo chat "$QWEN" --choices '["yes", "no"]'
```

With `--prompt` and in `ebo chat` the choices are strings. A string that
continues a prompt usually needs its leading space. With JSON token IDs each
choice is an array of IDs. The host encodes each string once, separately from
the prompt, and permits only that token sequence.

At each step the host gives the program the IDs that extend a remaining
choice. The selection is `eboAllowed[argmax(row[eboAllowed])]`, or the same
with `sampleToken`, where `row` holds the last position's logits. Other IDs
cannot be selected whatever their scores, and top-k and top-p count only
allowed ones. A stop token is allowed only when a choice is complete and a
longer one begins with it. Tokens without an alternative skip the forward pass.

Generation refuses empty, repeated or out-of-vocabulary choices, strings the
tokenizer cannot reproduce, choices containing a stop token, and a `--steps`
or `--max-tokens` limit too small for the longest choice. `--choices` cannot
be combined with `--think`. The result is always one of the choices, even
when none is right. Include one such as `"unknown"` to let the model decline.
Tokens are scored one at a time, so the result need not be the choice with
the highest total probability.

### Records of allowed values

`--record` generates a JSON object. It takes the field names with the values
each one allows, and works in both commands. The report's `record` field holds
the object.

```sh
echo "Doc doc-1: The mill closed in 1987. Doc doc-17: The mill opened in 1902.
Which document says when the mill opened?" | tr '\n' ' ' |
    target/release/ebo chat "$QWEN" --temperature 0 \
    --record '{"source": ["doc-1", "doc-17", null], "verdict": ["supported", "unsupported"]}'
```

Fields are generated in the order written, so a later one can depend on what
the model chose earlier. The allowed values themselves do not change with
earlier choices. The object is spaced as `{"source": "doc-1"}`. In a test on
Qwen3-0.6B, leaving out the space made the model pick `null` over a quoted ID. Values can be strings, integers, booleans and null. The braces,
names and punctuation are fixed text and the model is only consulted between
values. The host finally parses the generated text and refuses it unless it
equals the selected values. Repeated field names, repeated values within a
field and empty value lists are refused.

A valid record says nothing about whether its claims are true. An ID from the
list exists, but the document may not support the verdict.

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

Nested arithmetic such as `a * b + c` runs in one pass over blocks of 512
elements, without an array for each step. `--plan` counts these passes as
`array-steps`. Every step still rounds to its dtype and must stay finite.
A failure reruns the separate steps, so the diagnostic is the same.
`--no-fusion` always runs them separately. Keyed axes, automatic
differentiation and calls inside a right operand keep separate steps.

CPU products use vector instructions and several threads. Each output still
adds its terms from left to right, without fused multiply-add, so the bits do
not depend on the vector width or thread count. Set `RAYON_NUM_THREADS` to
use fewer threads.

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
`weights::(format("h.", i, ".ln_1.weight"))` selects a checkpoint tensor.
Global expressions are computed once per forward pass. Functions take
positional arguments by value. `iterate(x, n, f)` applies `f(x, i)` for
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

## Inspect native hidden states

Use `--trace FILE` instead of `--logits FILE` to record the first forward
pass. The new SafeTensors file contains logits, each dense loop input in
execution order and the final `hidden` binding. For the supplied programs,
`state.0` is the embedding stream, `state.1` is the second block's input
and the last state follows final normalization. Programs with extra dense
folds also record their inputs. Tracing retains these tensors until export.

To reproduce the short native check, run this shell function from Ebo
with the checkpoint directories defined above. Use a fresh output directory.

```sh
out=$(mktemp -d target/trace.XXXXXX)
trace_decoder() {
    for ids in '[42]' '[15496,11,995,0]' '[1,31,31,0,2026,13,8,345,19]'; do
        target/release/ebo model generate "examples/transformers/$1.ebo" "$2" "$ids" --steps 1 \
            --trace "$out/$1-$ids.safetensors" > "$out/$1-$ids.json" || return 1
    done
    target/release/ebo model generate "examples/transformers/$1.ebo" "$2" \
        --prompt "The capital of France is" --steps 2 \
        --trace "$out/$1-prompt.safetensors" > "$out/$1-prompt.json"
}
trace_decoder gpt2 "$GPT"
trace_decoder qwen3 "$QWEN"
```

Only the independent reference step needs Python. Keep the filenames above
so the verifier can recover the expected token IDs from the case name.

```sh
uv run --locked --group parity python conformance/verify_native_trace.py "$GPT" "$out"/gpt2-*.safetensors
uv run --locked --group parity python conformance/verify_native_trace.py "$QWEN" "$out"/qwen3-*.safetensors
```

The verifier checks all recorded FP32 elements with absolute tolerance
0.002 and relative tolerance 0.0001. It requires exact agreement on each
position's argmax and every generated ID. Extra decoding steps have only
their greedy decisions checked. Native accumulation order can differ from
the eager PyTorch kernels.

Native CPU check on the four cases above with PyTorch 2.15.0 and
Transformers 5.27.0 in eager FP32 mode, without KV caching. Qwen3's
embedding gather preserves BF16, so the verifier widens that state to
FP32 before comparison. All state and logit checks passed.

| Model | States per case | Maximum absolute state error | Maximum absolute logit error | Top-1 matches | Generated IDs matched |
|---|---:|---:|---:|---:|---:|
| GPT-2 | 13 | 0.000732422 | 0.000167847 | 19/19 | 5/5 |
| Qwen3-1.7B | 29 | 0.005859375 | 0.000113488 | 19/19 | 5/5 |

The elementwise limit is 0.002 plus 0.0001 times the absolute reference
value. Large activations can therefore pass with absolute errors above 0.002.
