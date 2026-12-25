# Follow a decoder from IDs to scores

A decoder reads the tokens it has so far and predicts what could come next. Before dealing with a tokenizer or a large checkpoint, try four possible IDs and a model small enough to read on one screen.

## Generate a repeating pattern

```ebo
{ iterate } = std::prelude.
decoder = src::"./transformers/greedy.ebo".
start = [0, 1].
next = decoder::step(start, 0).
longer = iterate(start, 6, decoder::step).
```

The next list is `[0, 1, 2]`. The longer one is `[0, 1, 2, 3, 0, 1, 2, 3]`. The [complete model](playground.html#transformers/greedy.ebo) uses illustrative weights chosen to make this easy to follow. Each step takes the highest score at the last position, appends its index and reads the growing list again.

**Try a change.** Replace six steps with zero. `iterate` returns its starting value. The separate calculation of `next` still makes one prediction.

<!--visual:predict-->

## Keep the future out

```ebo
scores = Float32[[0, 0], [0, 0]].
free = toList(softmax(scores)).
causal = toList(softmax(causalMask(scores))).
```

The first result splits both rows equally. The second gives the first row `[1, 0]`. A mask hides the second position from the first. The second position still sees both. [Watch this happen inside a matrix product](playground.html#ref/heads).

Now give the model four numbers. Read the fractions across a row as weights for the inputs at the top. Before you change the last number, predict how many outputs will move.

<!--visual:mask-->

## Compare two architectures

The browser runs the same Ebo source as the checkpoint examples using tiny, **untrained** inputs. Both baseline checkpoints have one layer, two query heads and a four-token vocabulary. The numbers show how information flows. They cannot produce meaningful prose.

- [GPT-2](playground.html#transformers/gpt2.ebo) adds a vector for each position. Its output projection reuses the input embedding table.
- [Qwen3](playground.html#transformers/qwen3.ebo) rotates coordinates to represent position. Two query heads share a key and value head in this example. The output projection has its own weights.

Under **Token scores**, choose position 1. The input so far is `[0]`. Choose position 3 to see the prediction after `[0, 1, 2]`. Each position has four scores, one per possible next ID. GPT-2 picks ID 0 at the last position. Qwen3 picks ID 3.

The **Logit** column gives raw scores. The largest wins when decoding greedily. A logit can be negative or greater than one. For comparison, the playground applies `softmax` at temperature 1 to display each ID’s probability. The bars show the distribution you could sample from. Greedy decoding always picks a maximum.

**Try a change.** Open **Project files** and change the last token in the JSON from 2 to 3. Run again. The first two positions keep their scores. Only the third changes. To compare all twelve numbers side by side, expand **Structured result** and read `preview` in groups of four.

## Read packed four-bit weights

[Run the four-bit Qwen3 example](playground.html#transformers/qwen3-affine.ebo). Open **Project files** and select `transformers/qwen3-affine.json`. Each projection contains packed words, scales and offsets. The input width is 64 to fit a complete group. Four query heads share two key/value heads. The model has different illustrative weights from the baseline, so comparing its scores with the baseline would mix two changes.

Change the last ID from 2 to 3. The score for ID 3 moves from about 0.294 to 0.938. See [the packing calculation](affine.html) or [update an adapter with a label](playground.html#transformers/adapter-feedback.ebo). The feedback demo substitutes a two-class scoring head to make the effect of one label visible.

## Look inside a block

Open the [mini GPT-2 program](playground.html#transformers/gpt2.ebo) with its original inputs. Use **Run a stage** above the editor to follow position 3 through the model. Each button runs a real named definition. You can also type its name into **Binding**.

| Stage | What position 3 contains | First number |
| --- | --- | --- |
| `embedded` | A lookup for token 2 plus a vector for its position. | −0.375 |
| `stack` | The result after attention and the feed-forward layer have updated the input. | −0.537 |
| `hidden` | The normalized vector the output projection will read. | −0.754 |
| `logits` | One score per candidate. The first number now belongs to token 0. | 0.929 |

The numbers in the first three rows are **features**. A large feature at index 3 does not tell you to emit ID 3. The output projection combines all four features to get each token score. This example happens to have four features and four IDs. A larger model may have thousands of features and a much larger vocabulary.

**Try a change.** In **Project files**, change the first token to 3 and leave the last two alone. At position 3, `embedded` stays fixed. The first change appears in `stack`, where attention can see the earlier token. Contrast this with changing the last token and examining the first position.

## Choose the next ID

```ebo
scores = Float32[0, 0, 0, 0].
best = argmax(scores).
draw = sampleToken(scores, 1, 2, 1, 0).
narrow = sampleToken(scores, 1, 2, 0.5, 0).
```

All four IDs tie. `argmax` takes the first, ID 0. The second call keeps the top two at temperature 1. Each has probability 0.5. With seed 0 the draw gives ID 1. The third call cuts off the list as soon as the cumulative probability reaches 0.5. Only ID 0 remains.

**Try a change.** Set the first argument after `scores` in `draw` to zero. Temperature zero selects the highest score directly. [Explore replay with a fixed seed](playground.html#ref/sampling).

In the diagram, the first row shows the IDs left after the top-k limit. The second shows how the probability is divided after applying top-p. Both filters run before drawing a token.

<!--visual:draw-->

## Reuse a prefix

Run [cached GPT-2](playground.html#transformers/gpt2-cached.ebo) or [cached Qwen3](playground.html#transformers/qwen3-cached.ebo). The first two tokens fill the cache with attention keys and values. The final token enters separately with its original position, 2. Only that position’s scores come back. Compare them with the last row of the full example.

### What goes in the KV cache?

Each new **query** compares itself with earlier **keys** to decide how much of each **value** to use. The next token supplies its own query, but it can reuse the earlier keys and values. That’s what **KV** stands for.

For example, the tiny GPT-2 model has two heads with two numbers per key and two per value. One layer stores `2 × (2 + 2) = 8` numbers per token. The three-token prompt needs 24 Float32 values, or 96 bytes of raw cache data. The mini Qwen3 model shares one key and value head across both query heads, so it needs half as many. These counts exclude memory for the model, temporary calculations and the cache container.

The cache belongs to one run. A change in the earlier tokens or the weights could change every saved value. A new request starts fresh. The [native examples](#incremental-generation) show how to reuse the cache while generating a longer sequence.

## Trade precision for storage

Open [Int8 GPT-2](playground.html#transformers/gpt2-int8.ebo). Ebo takes a row of original projection weights and represents each with one signed byte. The row shares one Float32 scale. For a row of 100 Float32 weights this takes 104 bytes instead of 400, before file metadata. Embeddings and normalization parameters keep their original precision.

Rounding can affect a decision. In [Int8 Qwen3](playground.html#transformers/qwen3-int8.ebo), ID 3 wins with about 0.311986. The [cached Float32 version](playground.html#transformers/qwen3-cached.ebo) gives it about 0.311835. Both round to 0.312 in the table. Expand **Structured result** to see the difference. The same winner here says little about another prompt.

## Bring real weights

The [native checkpoint instructions](#generate-text-with-local-weights) use local files and a compatible vocabulary. Start with a short prompt and change one thing at a time.

| Question | Where to look |
| --- | --- |
| Can I save all the first-pass scores? | [`--logits FILE`](#generate-text-with-local-weights) writes a new SafeTensors file. It contains one row per prompt token, even if you generate several more IDs. |
| Can I reuse previous tokens? | Match a cached program with [`--kv-cache`](#incremental-generation). The plain programs evaluate the whole prefix. |
| What did the compiler combine? | [`--plan`](#execution-plans) counts operations. Compare with `--no-fusion` to separate the mask and softmax steps. |
| Can my Mac run it? | [`--device metal`](#metal-matrix-products) sends selected matrix operations to Metal. Normalization and token handling stay on the CPU. |
| Can I shrink the checkpoint? | [`ebo model quantize`](#weight-only-int8) converts compatible, single-file weights. Use the matching Int8 program. |
| Can I repeat a draw? | Keep [temperature, top-k, top-p and seed](#sampling) together with the model, input and numerical settings. |

The playground uses the CPU in your browser. Measuring it tells you little about a full checkpoint or a Metal run. See [how Ebo represents bytes](binary.html) and [why numerical policy matters](why-models.html).

## Load affine weights and shards

One UInt32 word stores eight four-bit codes. A group of 32 uses four words. A group of 64 uses eight. Every group has its own scale and offset. Select the group size from the checkpoint configuration. Mixing the two layouts changes which numbers share a scale.

```ebo
...std::prelude.
...std::nn::prelude.
{ Int4 } = std::types.
w: Float32[1, 32] = [map(i => 2, arange(32))].
q = quantize(w, Int4, groupSize: 32).
x: Float32[32] = map(i => 1, arange(32)).
result = [shapeOf(q::codes), toList(linear(x, q))].
```

Expect four words and a score of 64. Change all three widths and the group size to 64. The score doubles.

For an existing local checkpoint, put the standalone program beside the index file. The native CLI checks the weight map and retains separate, file-backed snapshots. Allow temporary disk space for the shards. Package locks and remote fetching do not expand shard indexes.

```text
{ quantizedWeight } = std::nn.
w = src::"./model.safetensors.index.json".
q = quantizedWeight(w::"proj.weight", w::"proj.scales",
    offsets: w::"proj.biases", groupSize: 32).
```

Native `ebo model generate` and `ebo chat` default to Auto: they use Metal where available or report a CPU fallback. Pin `--device cpu` for comparable benchmarks.

## Talk to a local model

`ebo chat` keeps a model loaded and prints each reply as it is written. Set `QWEN` to a Qwen3 checkpoint directory on your computer.

```sh
target/release/ebo chat "$QWEN"
target/release/ebo chat "$QWEN" --system "Answer in one sentence."
echo "What is a KV cache?" | target/release/ebo chat "$QWEN" --stats
```

Each line you type is one message. `/reset` starts over and `/exit` quits. The model keeps its attention history between messages, so it rereads little of the conversation each time. Add `--temperature 0` for the most likely reply every time, or `--seed` to repeat a sampled one. Add `--choices '["yes", "no"]'` to accept only [those replies](#allowed-choices), or `--record` for [a JSON object](#records-of-allowed-values) with allowed values in each field. The [technical notes](#chat) cover other architectures, memory use and context length.

## Reuse a common prefix

Run `ebo model branch integration/investigation/branch.ebo integration/investigation/tree.json` from the repository. Both children reuse the two tokens of their parent. Compare their answers with the two fresh runs at the end. The children share attention history until they append new keys. Their recurrent state travels in `carry` and `nextState`. A new invocation starts empty.

## Attend to a suffix

```ebo
...std::nn::prelude.
q = Float32[[[0], [0]]].
k = Float32[[[1], [2], [3], [4]]].
answer = toList(causalAttention(q, k, k)).
```

Two queries aligned to the end of four keys see three and four values respectively. Their means are 2 and 2.5. A numerical array may be as large as the memory limit allows, one cell for each 8 bytes of it. Use `ebo --memory-limit 32G run FILE` to raise the limit, or `ebo --tensor-cells N run FILE` to cap arrays below it.

## Ask a question about a PDF

Build the native CLI with `cargo build --release --locked -p ebo-cli`. Set `MODEL` to a local tied-embedding Qwen3-4B affine Q4 group-64 checkpoint directory and `PDF` to a searchable source PDF.

```sh
target/release/ebo model investigate integration/investigation/apprentice.ebo "$MODEL" "$PDF" \
  "What minimum porch area qualifies for the main entrance option?" --metal
```

Omit `--metal` for CPU execution. The Rust host extracts text and presents a window-by-term index to Ebo. The policy opens up to three windows from distinct pages and includes preceding context (the optional `lead` cites the previous page). The Ebo decoder consumes the resulting chat prompt in chunks of 32 tokens sharing one KV cache. Rather than generating prose, it scores the available letter tokens and X for abstention.

Inspect `opened` even when the model selects an answer. `evidence` gives the exact text, one-based page and half-open UTF-8 byte range in the extracted page. An unrelated provision can use the same terms. A selected passage needs independent review. See [the native commands](cli.html) to inspect extraction and tokenization separately.
