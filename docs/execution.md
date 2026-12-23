# M12 · Execute a discovered plan

[Query program](../examples/compiler/execute.ebo) · [Delivery script](../examples/compiler/delivery.json) · [Exact pooling](../examples/neural/merge.ebo) · [Independent checks](../conformance/compare_execution.py)

Bo still qualifies for a paper after one of its topic matches disappears.
The membership query may stop after finding one match. A witness count
must distinguish one match from two. A policy decision may also have to
distinguish a missing type, a shortfall, a colleague and an author.

```sh
cargo build --release --locked
bin=target/release/ebo
file=examples/compiler/execute.ebo
$bin run --checked "$file"
$bin run --json --select decide "$file"
$bin proof plan audit "$file" decide ctx
$bin proof plan replay "$file" decide ctx examples/compiler/delivery.json
$bin run --checked examples/neural/merge.ebo
```

## Select the observation

```ebo
pair = compileQuery(ctx, works, [::bo, ::b1], rounds: 8).
support = compileQuery(ctx, works, [::bo, ::b1], observe: "witnesses").
currentPair = execute(pair, one).
present = answer(currentPair).
checked = verifyExecution(pair, one, currentPair).
```

* A query consumes a resolved pattern and a key in public column order.
  The default observation is `"member"`. `"witnesses"` counts the surviving
  proofs for that key. `"decision"` reports acceptance or the selected
  rejection, including the observed count or blocking pattern. None of
  these contracts replaces a request for full proof provenance.
* Automatic discovery follows all supporting assertions of a present
  positive key under `none` or `subclass`. Supply `varying: graph { ... }`
  to include possible additions, exclusions, thresholds or deliberately
  irrelevant assertions. Each distinct variable triple is a bit in graph
  order. The rest of the selected graph is fixed. A variable need not be
  present in the starting view.
* The compiler rebuilds every assignment with the ordinary evaluator.
  It checks every reachable decision node against those answers before
  returning a typed executable. The report records the fixed digest, bit
  mapping, label dictionary, table and batch policy. Search assumes
  independent fair bits, unit read cost and a limit of 1–8 rounds
  (default 2). A read mask with indistinguishable answers gives a concrete
  pair. Running out of search budget gives a residual.
* An incomplete exclusion yields a structured list of missing predicates.
  `answer` refuses to coerce it to false. Unresolved signature promises
  stop compilation. The initial fragment accepts 1–8 varying IRI triples
  and at most 128 asserted IRI triples in the input. Canonical projection
  is outside its contract. The audit command enumerates default graphs.
  Worst-case cost grows exponentially with the number of variable facts.

## Execute, inspect and recover

The local host admits one immutable view. It checks graph name, inference
profile, projection, completeness and the exact fixed set. It stamps
content as well as source identity. These checks scan the snapshot.
Logical read counts cover only the variable facts in requested batches.
They do not estimate elapsed time or physical network traffic.

`execute` in a source file has a full local view. On fixed-set drift,
profile changes, exhausted search or a per-run `limit`, it can use the
ordinary query on that view. The result reports the reason and any
earlier batches. An impossible policy or missing live bit permission
withholds the answer. A restricted host must separately grant reference
access. A failed guard with no reference grant leaves a residual.
`verifyExecution` explicitly requires the view. It replays the receipts,
checks identity and compares the result with fresh evaluation.

In Rust, `QueryPlan::start` creates a session. Polling requests an exact
batch, bound to plan, revision and logical round. The local session
checks incoming data against those bits in its own immutable source.
Duplicate receipts are inert. Late, conflicting and oversized replies
leave progress unchanged. Only completed reads count. A cancellation is
terminal. The API carries no network or write authority.

The CLI script accepts `request`, `timeout`, `retry`, `respond`, `duplicate`,
`stale`, `wrong`, `wide`, `cancel` and `finish`. The last event completes
remaining batches locally. A script may also end while waiting. Access
comes from the launcher through `--readable MASK` and `--allow-reference`.
Use a script containing just `["finish"]` with `--readable 0` to inspect
a refusal. The opt-in language server shows plan size, expected reads,
observed batches and fallback reasons without dispatching a worker.

## Execute the weighted mean

`compilePool(meanOf)` reuses the [M10 search](checked-discovery.md).
The symbolic checker must establish a nonzero common scale for the
weighted numerator and mass. Only then may the runner lower the discovered
expressions to two additive coordinates. `executeWeights` takes a list of
nonempty pools of `[tokenIRI, positiveWeight, value]`. The weights are
exact rationals **after** exponentiation. One call describes one fixed
query and head. Repeated token IDs, nonpositive weights, empty shards and
inexact scalar inputs fail. Limits are 256 shards, 4,096 tokens and the
existing exact arithmetic bound.

The example sends `[6,3]` and `[8,1]`, then returns `14/4 = 7/2`. With
`depth: 0` the search cannot establish the identity and the ordinary
normalized weighted sum runs instead. `verifyWeights` independently sums
normalized contributions and checks the input-bound receipt. Neither
operation certifies floating-point reassociation, reuse under new logits
or a backward pass.

## Reproduce the checks

```sh
cargo test --workspace --locked
uv run --locked --group conformance python -m conformance.compare_execution target/release/ebo
```

The comparison computes membership and witness counts with SPARQL and
uses the independent M11 decision oracle. It verifies that branch choices
depend only on received bits, that batches never overlap and that terminal
prefixes have a single answer. Across 256 assignments per question the
three example plans read 522, 896 and 1,152 bits respectively. The first
allows eight rounds, the others allow two. A separate rational check
covers 72 token partitions.
