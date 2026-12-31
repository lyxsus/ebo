# Running Transformer programs in Ebo

The [GPT-2](../examples/transformers/gpt2.ebo) and
[Qwen3](../examples/transformers/qwen3.ebo) programs define the forward pass
from token IDs to vocabulary logits. Run either program directly through
the native Rust CLI. The optional MLX backend uses the native C++ API.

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

### Choosing the KV representation

On Linux x86-64 with AVX2 and AVX-512F, exact CPU cached generation
and native CPU chat use pages by default for declared grouped-query
layouts. The checkpoint must give a positive `num_key_value_heads`
strictly smaller than and dividing `num_attention_heads`. Single-owner
multi-head attention and unspecified layouts keep contiguous storage
because their tail latency is unqualified. A configured prefix directory
also opts into pages on exact CPUs.

On that same CPU path model branches use pages by default. Small branch
trees with fewer than 128 input tokens summed across all steps stay
contiguous to limit page overhead. The cutoff is a conservative policy
based on the short-tree measurements. Other CPU families keep contiguous
storage unless explicitly opted in.

`EBO_KV_BACKEND=contiguous` restores the previous implementation for the
native cached CLI paths, including `model branch`. Unset the variable to
return to automatic selection. Neither choice turns a full-prefix graph
into a cached graph. Keep using `--kv-cache` and a program that calls
`cachedAttention` for incremental generation.

`EBO_KV_BACKEND=paged` requests exact ordered CPU attention explicitly.
It rejects device-backed attention and relaxed products. It does not
select a device. Use `--device cpu` with generation or chat. Metal and
MLX retain their own implementations. The uncached programs and the
investigation policy path are unchanged.

Pages hold 32 positions of FP32 keys and values per layer. A fork shares
its full pages and detaches the live part of a shared tail on append.
The CPU kernel visits only visible tokens, accumulates products and
softmax sums in reference order and keeps at most 4,096 scores per row.
It recomputes later scores. A short sequence can waste up to 31 positions
of payload per layer. A single token and an almost full page cost the same.

Set `EBO_KV_STATS=1` to print one JSON record prefixed with `ebo_kv` on
standard error. Check the selected backend **and** nonzero `layers` for
actual paged work. `--plan` also records `attention/paged`. The counters
measure layer calls, live and peak allocated page payload, and bytes
copied on tail detach. They exclude new tokens, tables, weights, allocator
overhead, scratch and process RSS. No token IDs appear in these counters.

`EBO_KV_BYTES` sets a positive decimal byte cap for page payload, shared
across all roots and forks of one command. It is an opt-in to pages in
automatic mode on an exact CPU. The default limit follows the process
heap setting. A full page costs `8 * 32 * kvHeads * headWidth` bytes per
layer. A live parent and a child with different tails pay separately.
The normal Ebo heap and tensor limits still apply. A refusal aborts the
request. There is no unbudgeted retry.

Embedders can share one `ebo_runtime::program::KvBudget` across workers,
create independent roots with `budget.cache()` and clone histories within
a worker. `KvCache::default()` stays contiguous. Pass a clone to
`begin_decode` for speculative work. Accept only a successfully finished
handle after the enclosing read scope succeeds. On a failed or cancelled
evaluation drop the engine and the unpublished result, retaining the old
handle for retry. Reservation is per allocation. Two competing requests
can both run partway before one fails. This does not recover a process
killed by its allocator or by the OS.

### Optional local prefix recovery

No prefix is written by default. For repeated, deterministic CPU
`model generate` jobs on Unix, use one dedicated private directory and a
separate, persistent secret per trust domain. All ancestors must also be
trusted. Use a local filesystem supporting locks, atomic creation and
directory sync. A profile names the trusted workload and its invalidation
epoch. Anyone with the key and directory can read or forge that profile's
history. Keep different users and different trust domains separate.

Create the directory and secret **once** in a private location. This
example uses a fresh parent and prints only its location.

```sh
umask 077
home=$(mktemp -d "$HOME/ebo-kv.XXXXXXXX") || exit 1
home=$(cd "$home" && pwd -P) || exit 1
mkdir -m 700 "$home/pages" || exit 1
head -c 32 /dev/urandom > "$home/secret" || exit 1
printf '%s\n' "$home"
```

For subsequent jobs set `home` to that canonical absolute path. Reuse
the same 32 raw key bytes with owner-only permissions.

```sh
export EBO_KV_PREFIX_DIR="$home/pages" EBO_KV_KEY_FILE="$home/secret"
export EBO_KV_PROFILE=public-demo-v1 EBO_KV_DISK_BYTES=536870912
EBO_KV_STATS=1 EBO_KV_BACKEND=paged target/release/ebo model generate \
  examples/transformers/gpt2-cached.ebo "$GPT" '[464,3139,286,4881,318]' \
  --steps 2 --device cpu --kv-cache --prefill-chunk 4 --plan
```

Only the first complete non-predicting chunk starting at position zero
is reused. The prompt must exceed the chunk width. Sampling, constraints
and traces bypass reuse. A hit can skip that first pass. With `--logits`
the first chunk is evaluated too, so every requested row is exported.
Allow room for two histories in that case. Restoration still requires
opening the checkpoint and hashing the executable and loaded tensors.
On small jobs this overhead can exceed the saved computation.

The keyed filename binds the runtime, linked modules, configuration,
tokenizer, weights, fusion mode, profile and exact prefix IDs. The file
contains authenticated encrypted records with a fresh file key, using
the lossless Ebo block codec when smaller. Only live rows are serialized.
File count, sizes, timing and repeated use remain visible. Ordinary CLI
arguments, output, logs and logit files have their usual privacy risks.

The disk quota defaults to 512 MiB of file lengths. It includes abandoned
temporary files. A record is limited to 16 MiB before compression. Writers
lock the directory for quota admission and publication, sync a private
temporary file, publish without replacing an existing file and sync the
directory. Readers reject invalid, torn or trailing records. Failed writes
do not authorize a partial read. There is no automatic eviction or cleanup.

Rotate the profile to invalidate entries, or rotate the key for a new
trust domain. Old files still consume quota. Stop writers before clearing
an exclusively dedicated directory. Restore a known good matching file
or remove damaged entries and regenerate from the prompt. Unset
`EBO_KV_PREFIX_DIR` to disable disk access. Use
`EBO_KV_BACKEND=contiguous` to bypass both pages and disk immediately.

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

### Automatic backend selection on Apple Silicon

On Apple Silicon, Cargo builds MLX support into `ebo` when it finds MLX
and nlohmann/json headers and the MLX library. The build uses a C++20
compiler. With Homebrew install `mlx` and `nlohmann-json`. Set `MLX_PREFIX`
for a prefix outside `/opt/homebrew`. Set `EBO_MLX=1` at build time to
require those dependencies or `EBO_MLX=0` to omit MLX. At runtime only
the CLI and the installed MLX library are needed for MLX inference.

```sh
cargo build --release --locked -p ebo-cli --bin ebo
target/release/ebo model generate examples/transformers/qwen3-cached.ebo "$QWEN" '[785,6722,315,9625,374]' --steps 5
target/release/ebo model generate examples/transformers/qwen3-cached-4bit.ebo "$QWEN4" '[785,6722,315,9625,374]' --steps 5
target/release/ebo chat "$QWEN4" --stats
```

Both commands default to `--device auto`. After linking the decoder, Ebo
tries its in-process MLX backend for compatible programs. It checks the
weakly linked MLX library, GPU access, memory budget and checkpoint.
If MLX is unavailable, Ebo tries native Metal and then CPU. Explicit
`--device mlx`, `--device metal` and `--device cpu` are strict. Once the
first pass starts, execution errors stop the command. The generation JSON
reports `requestedDevice`, `device` and `fallback`. Chat prints fallback
reasons to stderr and includes the active device in `--stats`.

Automatic MLX selection estimates checkpoint file bytes, two copies of
the FP32 KV cache for the requested context, prompt workspace and 512 MiB
of headroom. It uses the smaller of 40% of physical memory and the MLX
memory limit, and skips MLX on a critical macOS pressure signal when
available. Set `EBO_MLX_MAX_MIB` to lower this budget for auto selection.
This heuristic cannot guarantee physical residency. Explicit MLX bypasses
the heuristic. BF16 rounding can change predictions between devices.

Use your own local program in place of either example. The [Rust translator](../crates/ebo-cli/src/system/model/mlx/lower.rs)
starts at the linked `logits` definition. It inlines first-order calls,
shares arguments and global bindings, resolves numeric config and static
weight keys, and expands `iterate` with a static count and local step
function. Ebo passes the graph once to the [C++ bridge](../crates/ebo-cli/mlx/bridge.cpp).
The [Rust session](../crates/ebo-cli/src/system/model/mlx/native.rs) calls
MLX through a C ABI with direct buffers for token IDs and logits.
It keeps weights and attention history resident, rewinding the cache to the
shared prefix on chat turns. It returns a greedy ID or the final logit row
for Ebo's seeded sampler.
Ebo manages prompts, tokenization, chunks and stopping. Use `--logits` to
export prompt rows, including chunked prefill.

Supported expressions include scalar arithmetic, shape lists, indexing,
matrix products, addmm, gather with tokens or arange, transpose, reshape,
chunk, concatLast, repeatAxis, meanLast, layerNorm, activations, softmax,
causalMask and cachedAttention. Auto detects cachedAttention in lowered
graphs. Use `--kv-cache` for explicit MLX with cached attention and for
`--prefill-chunk`. Each cache layer needs a distinct integer key.
The output must be a Float32 matrix with one row per input token and one
column per vocabulary entry. The compiler limits expansion to 4,096
iterations per loop, 100,000 expression visits and depth 128.

Dense BF16 checkpoint matrices stay BF16. For a projection with a BF16
right operand the backend rounds the input to BF16, multiplies and widens
the result to FP32. Norm vectors, gathered rows and decoder logits use
FP32. The CLI precision field describes the output. Native Ebo can use
FP32 arithmetic with the same BF16 weights, so results can differ.

For affine 4-bit checkpoints, the [packed decoder](../examples/transformers/qwen3-cached-4bit.ebo)
binds UInt32 codes, scales and offsets with `quantizedWeight` and
`groupSize: 64`. Each group uses eight UInt32 words. The MLX backend
executes `linear` with quantized_matmul. A packed `gather` selects the
requested rows before dequantizing. Tied output heads share all three
embedding arrays when the checkpoint omits the head. Use the same program
on CPU and Metal. The more general affine policy program uses nested
blocks outside the MLX translator's subset.

Auto uses native CPU or Metal for unsupported language constructs,
constraints, traces, planning and disabling fusion.
Cache growth concatenates keys and values.

See the [comparison protocol](../conformance/decoder-benchmark.md#mlx-generation-comparison) and [measured results](mlx-generation.md).

### Metal matrix products

On macOS put `--device metal` after `--steps N`. Matrix products and projections
run on Metal, with CPU softmax, normalization and token handling. Device or
dispatch failure stops generation. `--device cpu` skips the GPU probe.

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
[affine](../examples/transformers/qwen3-affine.ebo) program. MLX uses the
[first-order packed decoder](../examples/transformers/qwen3-cached-4bit.ebo)
for bundled four-bit chat. For another
architecture pass `--program FILE` with a cached decoder that binds `hidden`
and `logits`.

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

## Local reference checkpoints

Use local snapshot directories for pretrained comparisons. Each needs
config.json, tokenizer.json and either model.safetensors or
model.safetensors.index.json and its shards. The CLI runs the forward
pass directly. Only the optional eager comparison uses Transformers.

```sh
hub="${HF_HUB_CACHE:-$HOME/.cache/huggingface/hub}"
GPT="$hub/models--gpt2/snapshots/607a30d783dfa663caf39e06633721c8d4cfcd7e"
QWEN="$hub/models--Qwen--Qwen3-1.7B/snapshots/70d244cc86ccca08cf5af4e1e306ecf908b1ad5e"
```

The host tokenizes raw text without a chat template, greedily selects
the last position's top token and stops on EOS or the step limit.
Only use trusted programs and checkpoints.

## Change the architecture

The host binds `tokens`, `config` and `weights`. A lookup such as
`weights::(format("h.", i, ".ln_1.weight"))` selects a checkpoint tensor.
Global expressions are computed once per forward pass. Functions take
positional arguments by value. `iterate(x, n, f)` applies `f(x, i)` for
zero-based indices up to n exclusive. The program chooses the layer count,
functions, parameter sharing, projections, normalizations, residual paths,
head layout, attention equations, positions and output head. The runner
implements dense matrix multiplication with `@` and elementwise arithmetic
with broadcasting.

To remove attention's contribution, copy a program and replace
`finish(x + mix(` with `finish(x + 0 * mix(`. Run the copy with the same
prompt and weights. The test below checks that this edit changes logits.
Use [native traces](#inspect-native-hidden-states) to inspect intermediate states.

The examples target the two layouts above. GPT-2 expects unprefixed keys
and tied output embeddings. Qwen3 expects a stored lm_head.weight, unscaled
RoPE with top-level rope_theta, bias-free projections and full attention.
Check the configuration before adapting another checkpoint. The host does
not infer architectural variants.

## Reproduce the comparisons

To compare the native binary directly with an eager Transformers model,
use the local snapshot directories above. These commands check every
prompt logit, each position's top ID and the greedy continuation.

```sh
cargo test --locked -p ebo-cli --test transformer
uv run --locked --group parity sh conformance/process/decoder.sh target/release/ebo examples/transformers/gpt2.ebo "$GPT" --steps 3
uv run --locked --group parity sh conformance/process/decoder.sh target/release/ebo examples/transformers/qwen3.ebo "$QWEN" --steps 2
```

For the five-token prompt `The capital of France is` on the snapshots
above, the native CLI and eager FP32 reference agreed on the highest
logit at all five positions for each checkpoint and every continuation ID.
The largest absolute differences across all prompt logits were 0.000168
for GPT-2 (251,285 logits) and 0.000052 for Qwen3-1.7B (759,680 logits).
GPT-2 continued with IDs `[262,3139,286]` and Qwen3 with `[12095,13]`.
These are short CPU checks. The comparison uses absolute tolerance 0.002
and relative tolerance 0.0001.

### Offline regression checks

```sh
cargo run --locked --manifest-path conformance/oracle/Cargo.toml -- target/release/ebo transformers
```

This uses two small [seeded checkpoints](../conformance/oracle/README.md)
and frozen eager outputs. It checks every prompt logit and hidden state,
exact top IDs, the effect of changing a future token, the attention edit
and refusal of a fractional reshape dimension. No pretrained weights
or Python installation are required.

For a local pretrained model, the decoder commands above run the prompt and
three additional ID traces of lengths 1, 4 and 9. Use `--prompt-only` or
`--ids-only` to restrict the run. The ID checks also work without a tokenizer.
Each check covers every
block input, the final normalized state and every vocabulary logit.
The historical same-kernel comparison used absolute tolerance 0.0001 and
relative tolerance 0.00001. Pass `--strict` to the decoder script to apply
those bounds to the three ID traces. Native accumulation can exceed the
same-kernel bounds. The table below records the historical Python runs.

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
