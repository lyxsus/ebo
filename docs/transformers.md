# Running Transformer programs in Ebo

The [GPT-2](../examples/transformers/gpt2.ebo) and
[Qwen3](../examples/transformers/qwen3.ebo) programs define the forward pass
from token IDs to vocabulary logits. Both use the same [tensor runner](../tensor_run.py).
It parses the source with Ebo's Python grammar and evaluates a subset of
expressions using PyTorch CPU operators. The native CLI can parse these
programs with `ebo check`. Use the Python runner for execution.

## Generate text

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
