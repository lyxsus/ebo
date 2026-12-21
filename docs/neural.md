# Neural messages

M8 connects ordinary RDFx expressions to one bounded CPU model and a
versioned, two-way tensor transport. The executable example has four reviewers,
two features, one score per reviewer and three trainable parameters including
the bias. A local process can be the other endpoint. No network service,
device runtime or model download is required.

## Start with one source file

Run these commands in the RDFx checkout.

```sh
cargo build --locked
rdfx=target/debug/rdfx
model=examples/neural/scorer.json
frame=examples/neural/frame.rdfx
program=examples/neural/messages.rdfx
route=https://example.org/review/backward7
incoming=examples/neural/incoming.json

"$rdfx" run --checked --select input "$program"
"$rdfx" run --checked --model "$model" --select scores "$program"
"$rdfx" run --checked --model "$model" --allow-backward "$route" "$program"
```

[The source](../examples/neural/messages.rdfx) uses the same evaluator, graph
loader and [keyed vectors](planning.md) as a query.

```text
input = frame(load("./frame.rdfx")).
prediction = scoreFrame(input).
scores = values(prediction).
incoming = keyed(keys(prediction), [1, 2, 3, 4]).
back = framePullback(input, incoming).
dx = values(featureGradients(back)).
dw = values(parameterGradients(back)).
```

`frame` decodes an inert dataset. The host supplies
[the scorer and expected input contract](../examples/neural/scorer.json)
independently. `scoreFrame` checks that contract before multiplication.
`keys(prediction)` binds the ordered axis to the full score receipt, including
the original inputs, model weights and draw. Keys copied from an unrelated
prediction or from `input` fail, even if the labels agree. The source
interpreter evaluates the full pointwise reference. The transport also
tests a plan that shares evaluations.

| Reviewer | Input | Score | Incoming | Feature gradient |
| --- | --- | --- | --- | --- |
| Bo | 1, 2 | 5 | 1 | 1, 2 |
| Cy | 1, 1 | 3 | 2 | 2, 4 |
| Di | 1, 1 | 3 | 3 | 3, 6 |
| Eli | 1, 1 | 3 | 4 | 4, 8 |

The weight gradients are 10 and 11. The bias gradient is 10. Feature
gradients refer to the real inputs **after** conversion to the model dtype.
The transport does not differentiate integer storage or a rounding operation.

The return path in [frame.rdfx](../examples/neural/frame.rdfx) names one
route, feature space and forward frame. A separate host grant for that exact
route permits a reverse pass including both feature and parameter gradients.
`--model` and `--allow-backward` are capabilities for the executing program
including its imports. Grant them only to code allowed to see those results.
Rust embedders install them on a fresh `program::Engine` with `with_scorer`.
There is no source-level grant constructor or automatic callback.

## From graph edits to gradients

```sh
"$rdfx" run --checked --json examples/neural/edits.rdfx
cargo test --locked -p rdfx-runtime --test modules graph_edits_reach_the_wire
```

[Edits](../examples/neural/edits.rdfx) imports the [live watches](../examples/queries/live.rdfx)
and the [contraction](../examples/math/contraction.rdfx). It computes a
reviewer-by-topic count matrix on each view. The first matrix exactly
reproduces the readable frame. Removing one topic leaves the same
reviewer-work pairs, yet it changes a model input.

| View | Answer keys | Witnesses | Bo's row | Score | Parameter gradients |
| --- | ---: | ---: | --- | ---: | --- |
| Initial | 7 | 9 | 1, 2 | 5 | 10, 11, 10 |
| Remove logic from b1 | 7 | 8 | 1, 1 | 3 | 10, 10, 10 |
| Also remove graphs | 6 | 7 | 0, 1 | 2 | 9, 10, 10 |

The [Rust host test](../crates/rdfx-runtime/tests/modules.rs) takes the
watches and tables from this program and sends them through a two-way
session. The [Python peer](../conformance/compare_neural.py) independently
transmits the same three tables to a Rust process.

For a trusted host, `model.features_from_counts(snapshot_iri, view, counts)`
accepts Natural matrices with ordered RDF keys on **that view** and an
Int32 input contract. It checks both axes, fills absent cells with zero
and refuses overflow. A matching label alone cannot substitute for the
view. The host selects the query and assigns a public snapshot IRI to the
view. It must refresh that mapping on each edit. The adapter checks the
assigned IRI against the contract. It cannot prove that the host chose
the intended query or published the correct mapping.

## Forward and reverse transport

```sh
"$rdfx" neural pack "$frame" | "$rdfx" neural inspect
"$rdfx" neural pack "$frame" | "$rdfx" neural serve "$model" | "$rdfx" neural inspect
"$rdfx" neural run "$model" "$frame" --allow-backward "$route" --incoming "$incoming"
"$rdfx" neural exchange "$model" "$frame" --compact --allow-backward "$route" --incoming "$incoming"
```

`run` passes packets through memory. `exchange` starts a separate `serve`
process with its own contract reader and pipes. The client and worker
compute independently. A forward-only session sends **features → scores**.
With a grant, the client then sends score cotangents. The worker returns
feature gradients and parameter gradients in that order and ends the session.
Close the writing side after the final request. The worker rejects trailing
data. Check its exit status as well as the packet checksums.

The pointwise operator evaluates `y = gate × activation(bias + w · x)`.
The activation can be identity or tanh. The contract fixes a draw IRI,
choice scope and actual multipliers. No endpoint draws a replacement.
Masked rows have zero output and zero gradients. Shared choices allow
bit-identical active rows to share one computation. Per-row choices keep
each recipient separate, including coincidentally equal multipliers.

[Routing](../examples/neural/routing.rdfx) illustrates the gather map
`[0,1,1,1]`. The reverse operation sums the incoming values at each slot,
yielding `[1,9]`. The shared parameter gradient uses those sums. The feature
gradient keeps each recipient's own incoming value. The worker compares
both against full execution before releasing either gradient. A failure
aborts the request. An authorized forward response can already have been
sent when a backward request fails.

For example, consider two alternating rows A, B, A, B and score cotangents
`[16777216, 1, -16777216, 0]`. In Float32 the full bias accumulation loses
the 1. Grouping equal rows cancels the large terms first, yielding 1.
The [cancellation test](../crates/rdfx-runtime/tests/neural.rs) checks that
the worker returns only the scores and refuses the backward result in
both transfer modes.

## Version 1 wire contract

The [readable fixture](../examples/neural/frame.rdfx) uses
`https://example.org/neural/` for frame properties. The revised fixture
qualifies these fields with `nn::`. Unversioned example data can still be read
as RDF. A neural decoder requires the complete v1 contract. A single default
graph contains one named `nn::Frame`, optional named `nn::GradientRoute`
and RDF collections for dimensions, ordered keys, mask and row values.
The decoder consumes every property and list cell. It rejects unrecognized
fields, other graphs, duplicate keys, cyclic or reused cells, ragged rows
and inconsistent route references. The RDF input cap is 300,000 triples.

[Frame](../crates/rdfx-runtime/src/neural/frame.rs) is a nonempty rank-two
tensor. [Packet](../crates/rdfx-runtime/src/neural/wire.rs) exposes metadata
and payload as separate buffers. The stream format frames them as follows.

| Bytes | Meaning |
| --- | --- |
| 8 | ASCII `RDFXNN1` followed by LF for plain payloads, `RDFXNR1` followed by LF for a row dictionary |
| 4 | Little-endian unsigned JSON byte length, at most 1 MiB |
| 4 | Little-endian unsigned payload byte length, at most 8 MiB |
| variable | UTF-8 JSON metadata |
| variable | Numeric payload |
| 32 | SHA-256 of all preceding bytes in this packet, raw digest |

Metadata uses the `expected` object from the scorer configuration. Required
fields are `version` (1), `role`, `id`, `snapshot`, `query`, `model`,
`revision`, `space`, `draw`, `axes`, `dimensions`, `dtype` and `mask`.
Each axis has distinct ordered absolute IRI keys. All identifiers are
absolute IRIs up to 4,096 bytes. Each axis has 1–65,536 entries. The product
cannot exceed 1,048,576 elements. A mask bit is required per row. `true`
means active. The optional feature `returnPath` contains `id`, `forwardFrame`
and `space`. Replies carry a `parent` digest instead. The scorer reserves
the last parameter coordinate for `urn:rdfx:neural:bias`.

The plain payload is contiguous, row major, little endian. `Int32` is
signed. `Float32` and `Float64` use IEEE binary32 and binary64. Nonfinite
values are refused. Each reply is floating. A receiver validates declared
sizes and the expected header **before allocating the payload**. It then
verifies integrity and decodes numeric values. `Packet::from_buffers` lets
a host provide split buffers, with integrity handled by that host. Checksums
detect corruption. They provide no sender authentication, confidentiality
or global replay protection. Use an authenticated host boundary for peers.

`--compact` chooses the [row dictionary](../crates/rdfx-runtime/src/neural/rows.rs)
only for a strictly smaller payload. With m rows, encode a u32 dictionary
length, m little-endian u16 row indices and the distinct plain rows in
first-occurrence order. Both the order and uniqueness are checked.
The decoder expands every occurrence before evaluating the model. Storage
reuse therefore works even for independent draws. The optimizer has a
separate obligation to justify sharing a computation.

### Reply identities

The packet ID is the checksum in lowercase hex. Logical references use
the **plain** encoding so physical compression cannot change the request.
For interoperable encoding use the [v1 field order](../crates/rdfx-runtime/src/neural/frame.rs),
compact UTF-8 JSON and omit absent optional fields. The model ID hashes the
serialized [model configuration](../crates/rdfx-runtime/src/neural/model.rs)
including parameters and choice multipliers. This is a versioned Rust JSON
profile. Arbitrary JSON encodings need not hash to the same bytes.

- A score's parent hashes the ASCII model ID, a single colon and the plain
  input packet ID. Its row keys and mask stay intact. Its sole column is
  the contract's score key.
- The score cotangent names the plain score packet ID as parent. Feature
  and parameter gradients name the plain cotangent ID as parent.
- Reply IDs use `urn:rdfx:neural:<Role>:<parent>` with `Scores`,
  `Cotangents`, `FeatureGradients` or `ParameterGradients`. The metadata
  role itself is lower camel case. Parameter gradients have one row keyed
  by the score and columns ordered like the input followed by bias.

The [Python peer](../conformance/compare_neural.py) constructs requests,
reads packets, verifies checksums, recreates canonical bytes and supplies
fresh cotangents independently of Rust.

## Attention across disjoint shards

```sh
"$rdfx" run --checked examples/neural/attention.rdfx
"$rdfx" run --checked examples/neural/stable.rdfx
"$rdfx" run --checked examples/neural/rounding.rdfx
"$rdfx" neural attention examples/neural/pool.json
```

Local means of 2 and 8 can combine to 5 or 3.5 depending on the local
mass. For active tokens with logits s and vector values v, each sender
computes a peak p, shifted mass Z and local mean y.

```text
p = max(s)
Z = sum(exp(s - p))
y = sum((exp(s - p) / Z) * v)
```

The message carries `peak`, `shiftedLogMass = log(Z)` and `mean`.
To combine nonempty messages, choose the larger peak P. Use each side's
relative mass `exp((p - P) + shiftedLogMass)` to weight its mean. The merged
peak is P. The merged shifted log mass is the log of the sum of those two
relative masses. Keeping the peak separate preserves the factor of two
that a single absolute Float32 log mass loses at 2²⁴.
[Pool](../examples/neural/pool.json) returns about 0.33333334 in Float32.

[Summaries](../crates/rdfx-runtime/src/neural/attention.rs) carry the fixed
model, revision, graph snapshot, query, head, value space and ordered keys,
mask identity, draw and precision. The decoder checks the expected context.
The host must assign fresh identities when the underlying query, mask or
draw changes. A coverage record lists the shard ID, all token occurrence
keys including masked ones, the active count and a digest of the source
shard. Both shard and token keys must be disjoint. The coverage overhead
grows with token count. Only the numerical summary has constant size for
a fixed value width.

The pool command accepts 1 to 4,096 shards, up to 65,536 token occurrences
and up to 65,536 value keys. Both tokens × width and shards × width must
fit within 1,048,576 entries. Each summary is limited to 16 MiB. Repeating
the serialized context across all senders costs at most 64 MiB under this
profile, including empty shards.

A shard with no active tokens is an identity for the numerical merge and
still claims its coverage. An all-masked pool returns `stats: null` and
refuses a derivative. The pool command encodes and decodes each summary
before a balanced merge. A requested backward pass verifies the sender's
original shard and uses the global statistics. For an incoming vector g
and global softmax probability a of a token, its value gradient is `a g`
and its logit gradient is `a dot(g, v − y)`. Masked gradients are zero.
Two different source shards can have the same forward summary and different
gradients. The local caller supplies the original inputs. No route is followed.

## Expression-level contracts

```sh
"$rdfx" run --checked examples/neural/routing.rdfx
"$rdfx" run --checked examples/neural/backward.rdfx
"$rdfx" run --checked examples/neural/shared-choice.rdfx
"$rdfx" run --checked examples/neural/top-two.rdfx
```

- `map` accepts a lambda, named unary function or partial application.
  `gather` uses zero-based row indices. `scatterAdd` requires one destination
  per incoming scalar and an explicit `size`. A repeated index adds every
  contribution. `sum`, `mean`, `exp`, `log` and `dot` work on the supported
  scalar and list inputs. Mixing Float32 and Float64 requires a cast.
- `gradient(f)` propagates one forward derivative through scalar operations
  in Float64. Exact inputs are converted explicitly for this calculation.
  Unsupported operators, nested differentiation, mixed floating dtypes and
  a maximum with conflicting derivatives at a tie fail. `stopGradient` keeps
  the primal and clears its derivative. `checkTraining(f,g,xs)` compares both
  observations on the supplied probes. It reports the first difference.
  A passing finite check never licenses a general rewrite.
- `uniform` accepts a nonempty finite list with at most 4,096 outcomes.
  `expectation` enumerates the alternatives, preserving repeated draws within
  a lambda. In [shared choice](../examples/neural/shared-choice.rdfx) the
  two one-call means are 1/2. Reusing one function twice gives 0 versus 1/2.
  The average slope of two calls is 1 for a shared identity-or-flip draw
  and 0 for independent draws. Nested `map` and `expectation` calls share
  a budget of 1,048,576 applications per top-level evaluation. A single
  `map` or `gather` result can materialize at most that many leaf values,
  counting an empty list as one position.
- `shard` pairs exact scores with values. `topByScore` sorts descending with
  input order breaking ties. Dropping the pairing breaks the
  [top-two example](../examples/neural/top-two.rdfx). Attention summary laws
  apply only to the stated weighted-mean consumer.

## Proposals and accepted facts

```sh
"$rdfx" neural propose "$model" "$frame" \
    https://example.org/review/bo \
    https://example.org/review/employer \
    https://example.org/review/west
```

The host supplies the candidate predicate and object. The subject must name
an active row. The returned RDFx description uses `rdf::reifies` with a
triple term and includes the raw score, model, revision, frame, snapshot,
query, draw and response digest. A score makes no entailment or calibrated
confidence claim. `propose` in source creates the same inert graph.
[Messages](../examples/neural/messages.rdfx) finds no asserted employer
edge there.

Only a host can accept a proposal. For a journal-backed frame the snapshot
IRI is `urn:rdfx:revision:<journal head ID>`. Use `neural propose` with a
trailing `--json` to inspect the proposal ID and evidence. After an explicit
decision, `neural accept DIR MODEL FRAME SUBJECT PREDICATE OBJECT --approve ID`
recomputes the proposal, checks the exact approved ID and commits one
addition to the default graph under the [journal's stale-base check](exchange.md).
The journal records the proposal digest in the edit name. Preserve the
proposal separately if full evidence is required. The example's `s7` is
deliberately independent of a journal and cannot be accepted into one.
The [CLI test](../crates/rdfx-cli/tests/neural.rs) exercises successful
acceptance, a changed object and a stale replay in a temporary journal.

## Numerical and resource checks

The CPU scorer uses explicit Float32 or Float64 rounding and rejects
nonfinite execution. For each entry the absolute error must be at most
`absolute + relative × |reference|`. Both constants are 10⁻⁵ for Float32
and 10⁻¹² for Float64. These are acceptance thresholds for the tested
models and operations. No universal accuracy or speed guarantee follows.

```sh
cargo build --release --locked
uv run --locked python -m conformance.compare_neural target/release/rdfx
```

The comparison prints bytes, wall-clock latency, buffer capacities and
maximum absolute error for both transports. Latency covers the packet
session including validation, the worker's reference checks and any child
startup. It excludes initial file parsing and the client's final comparison.
Tape bytes count allocated numerical and recipient buffers. The largest
packet counts allocated metadata and payload capacities. Neither measure
includes every temporary allocation. On Linux and macOS the Python driver
also reports the child-process RSS high-water mark across its CLI calls.

| Round trip with gradients | Metadata | Framing | Plain payload | Compact payload | Total reduction |
| --- | ---: | ---: | ---: | ---: | ---: |
| 4 × 2 example | 3,714 | 240 | 108 | 104 | 4 bytes |
| 1,024 × 16, eight distinct feature rows | 81,138 | 240 | 139,332 | 8,888 | 130,444 bytes |

The second synthetic fixture sends 90,266 bytes with the dictionary versus
220,710 plain. Both modes matched the direct computation. Measurements
depend on the chosen key lengths, masks, rows and numeric policy. Dictionary
construction can cost more time or memory than it saves in bytes.

`N001` covers invalid structure, `N002` incompatible contexts, `N003`
numerical failures, `N004` denied operations and `N005` transport errors.
This profile implements finite local inference and first derivatives.
Distributed model scheduling, arbitrary training graphs, accelerator
execution and general automatic representation discovery remain outside M8.
The later [M15 runner](accelerator.md) adds local GPU execution and
immutable parameter updates behind an explicit host choice.
