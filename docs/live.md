# M11 · Live eligibility, evidence and ranking

[Source](../examples/ui/live.ebo) · [Policy](../examples/queries/shortlist.ebo) · [Scripted actions](../examples/ui/live-trace.json) · [Independent comparison](../conformance/compare_live.py)

Bo has two qualifying papers. Two requested topics match the first
paper. Remove one topic and Bo still qualifies with different evidence.
Remove the other and Bo has one paper left. A ranking model may reorder
eligible reviewers. Only the policy determines who qualifies.

## Run the example

Use the Ebo repository root. No server, downloads or model training are
required once the locked Rust dependencies are present.

```sh
cargo build --release --locked
bin=target/release/ebo
program=examples/ui/live.ebo
model=examples/ui/ranker.json
ns=https://example.org/review
$bin run --checked --select history --live-ranker "$model" "$program"
$bin run --checked --select w2 --json "$program"
$bin app ui replay --html "$program" history --live-ranker "$model" "$ns/q" "$ns/bo" > target/shortlist.html
```

Open `target/shortlist.html` and step forward. Click a reviewer under
**Outside the shortlist** to inspect a rejection. Expand **Supporting
evidence** for the full bindings, source occurrences and rule steps.
The inspector is read-only. The HTML contains a copy of the displayed facts
and their source locations. Dropping `--html` writes a JSON replay with
concise reasons. The recorded selection and the row being inspected are
independent.

For [scoring receipts](accelerator.md), put `--device auto` immediately
after `--live-ranker "$model"`. The inspector distinguishes a Metal batch,
a CPU fallback and a frame where all remaining scores were reused.

| Step | Graph edit | Order and scores | Bo's decision | Rows evaluated / reused |
| --- | --- | --- | --- | --- |
| 0 | Load | Eli 0, Bo −1 | b1 matches graphs and logic, b2 matches logic | 2 / 0 |
| 1 | Remove logic on b1 | Bo 0, Eli 0 | Two papers, one fewer topic witness | 1 / 1 |
| 2 | Remove graphs on b1 | Eli 0 | Only b2 qualifies | 0 / 1 |
| 3 | Restore both topics | Eli 0, Bo −1 | Two papers again | 1 / 1 |
| 4 | Add Bo's job at lab | Eli 0 | Bo and Ada share lab | 0 / 1 |
| 5 | Remove that job | Eli 0, Bo −1 | Two papers and no conflict | 1 / 1 |

The table counts pointwise scorer work during ordinary updates. Replay
also runs an independent full forward pass as a check. Bo retains the
same handle, focus and selection at step 1. Step 2 removes the handle.
Returning to the roster creates a new handle and leaves selection empty.
Cy has just one paper. Di shares Ada's employer. Neither is scored.

## Express the policy once

The [query library](../examples/queries/library.ebo) exposes `pool(p)`
for opted-in researchers and `works(p)` for matching reviewer–paper pairs.
It keeps the topic in the underlying evidence. The [policy
module](../examples/queries/shortlist.ebo) defines the following expressions.

```text
enough(p, n) = atLeast(lib::works(p), n, by: ?r, distinct: ?w).
pub eligible(p, n) = (lib::pool(p) & enough(p, n)) - colleague(p) - authorOf(p).
```

A shared employer with any author is a blocker. Authorship itself is a
second blocker. A positive conflict is decisive even if another check
lacks complete data. For an otherwise eligible reviewer, absence of a
conflict requires complete author and employer information. The caller
is responsible for that assertion about the selected graph and profile.

The ordinary `match` plan also works in a watch. In the same directory as
the [example](../examples/ui/live.ebo), a single edit can be written as

```text
...std::rdf::prelude.
...std::ui::prelude.
:: = <https://example.org/review/>.
policy = src::"../queries/shortlist.ebo".
s = snapshot(load("../review.ttl"), infer: subclass, incremental: true,
             complete: [::author, ::employer]).
allowed = policy::eligible(::q, 2).
w = watch(s, allowed).
next = remove(s, graph { b1 topic logic. }).
changed = advance(w, next).
why(changed, r: ::bo).
whyNot(changed, r: ::cy).
verifyWatch(changed).
```

- `watch(snapshot, pattern, by: ?r)` records answers and counts public keys per
  group. Omit `by` to count the roster. The `by` on `atLeast` separately
  controls the membership test and counts distinct values of `?w`.
- `advance(w, next)` leaves both earlier inputs immutable. Use the same
  graph name and inference profile. A changed completeness declaration
  rechecks every existing policy group. In Rust, pass another tracked view
  with the revised declarations.
- `why(w, r: ::bo)` and `whyNot(w, r: ::cy)` accept a watch or card set.
  When a watch has no materialized rows, a direct explanation only resolves
  its requested key. `current(w)` explicitly requests all rows. One
  top-level witness can contain a group with several works and several
  witnesses per work.
- `--checked` withholds an unresolved roster with P004. A selected
  explanation can still establish a local failure such as a one-paper
  shortfall. Use `--select` on a binding containing that explanation.
  `whyNot(current(w), ...)` requests the roster first. Unchecked JSON
  permits diagnosis and returns a failing exit status on unresolved output.
  Signature promises remain mandatory in checked execution (E004).
  `cards` refuses incomplete or unproved policy output (U001).
- The CLI type checker and language server report J001 for a statically
  untracked or canonicalized view. Unknown arguments are checked at
  execution. With [open document access](../editors/vscode/README.md#inspect-graph-evidence),
  hovers show watch work, rejection evidence and bounded source links.

## Read the update counters

`--json` keeps the watch summary small. Request `why` or `whyNot` for the
full proof. A positive answer can keep its key and change evidence. A
negative answer can keep its status and change its blocker or witnesses.

| Field | Meaning |
| --- | --- |
| `added`, `removed` | Logical answer keys entering or leaving |
| `evidenceChanged` | Surviving keys with changed witnesses or supporting derivations, including alternative supports |
| `reasonChanged` | Explicit rejections added, removed or invalidated, including changes of support |
| `rejected`, `incomplete`, `unproven` | Concise negative results and outstanding obligations |
| `maintenance.strategy` | `positive`, `partitioned` or `reference` |
| `maintenance.partition` | Public columns carried through every policy operator |
| `maintenance.evaluated`, `maintenance.reused` | Updated and retained policy partitions, including blocker-only groups |
| `maintenance.reusedDelta` | Reused an exact snapshot comparison or advanced to the identical view |
| `maintenance.fallback` | Why an ordinary evaluation was needed, or null |
| `rankerInput`, `rankWork` in replay | Current keyed model input and numbers of rows evaluated and reused |

The reviewer example has five partitions, including Ada, who is indexed
as an author. Every edit in the six-step replay reevaluates one partition
and keeps four. The displayed proof revision tracks the derivation shown.
A watch can also signal new support for an unchanged displayed derivation.

## Rank only the permitted rows

```text
features = pattern(?r, ?t) { ?w { author ?r; topic ?t }. }.
f = watch(s, features).
ranked = rankCards(cards(w, ::q), f, [::graphs, ::logic]).
```

Pass the same snapshot instance to both watches. Two equal graphs loaded
separately have independent histories. A mismatched feature watch is an
error. Advance both watches to the same next instance. The supported
feature pattern has two public axes and two edges meeting on one hidden
key. It counts matching private bindings on the ordered topic axis for
each eligible reviewer. The [model](../examples/ui/ranker.json) computes
graphs minus logic, with ties resolved by logical key.

- Omitting a model yields key order. `--model` requires its pinned
  snapshot, key order and feature contract. A stale contract clears scores.
- `--live-ranker` explicitly allows the local host to bind the current
  snapshot and a subset of its original reviewer keys. It fixes the query,
  ordered feature axis, weights, revision, feature space and shared draw.
  Any reviewer outside the allowlist puts the **whole roster** in key
  order with scores cleared. An empty roster needs no forward pass.
- Only unmasked Int32 counts with a shared draw and no backward route are
  supported. Invalid live configurations fail at load. Under this frozen
  pointwise contract, the host can reuse a score for the same reviewer with
  bitwise-identical inputs in the last successful watched batch. It builds
  a fresh response for the current request. Old response packets are never
  rebound. The cache is local to one host and cannot train the model.

## Recheck a click against the journal

```sh
$bin app ui trace --html examples/review.ttl "$program" allowed examples/ui/live-trace.json \
  --live-ranker "$model" --features features \
  --permit first --permit second --permit third --permit fourth > target/live-actions.html
```

The [26-step script](../examples/ui/live-trace.json) uses a private
temporary journal. `--features` identifies the exported pattern and
the host model supplies the topic axis. The journal revision is the base
for writes. The ranker sees a snapshot of the visible facts. These
identities serve different purposes. JSON stores proofs or summaries once
per revision and links steps by sequence number.

The first preview becomes stale after a rerank. The second loses a paper.
The third encounters the employer conflict. The first three deliveries
are refused even with grants. The fourth assigns Eli. A retry returns
the receipt from that same commit. Remove the permits to exercise denial.
The script and scores cannot grant authority.

For an existing [assertion journal](exchange.md#journal-and-recovery),
replay the policy without a UI. Repeat `--complete` once per predicate.

```sh
db=$(mktemp -d)
$bin db commit --journal "$db" 0 examples/review.ttl
$bin db watch "$db" "$program" allowed --infer subclass \
  --complete "$ns/author" --complete "$ns/employer" --verify
```

## Verify and measure

```sh
cargo test --workspace --locked
uv run --locked --group conformance python -m conformance.compare_live target/release/ebo
cargo run --release --locked -p ebo-runtime --example live_policy
```

`verifyWatch` rebuilds saturation and uses ordinary pattern evaluation.
It compares support graphs, projected keys, grouping counts, hidden
assignments, grounded positive and negative proofs, and obligations.
`app ui replay` also checks the independent two-edge lowering, full model
output and reconciled render. The [independent
fixture](../conformance/compare_live.py) uses SPARQL, explicit sets and a
separate score calculation. Its finite coverage is described in the
[acceptance checks](../conformance/README.md#m11-acceptance).

The [Rust cost probe](../crates/ebo-runtime/examples/live_policy.rs)
uses 8, 64 and 512 synthetic reviewers. Each has two papers. One edit
removes one of the first reviewer's redundant topics. The probe reports
median microseconds over nine repetitions after warmup. It separates
watch construction, snapshot revision, advancing both watches, expanding
both proof sets and evaluating both plans from scratch on the revised
view. Parsing, verification, destruction of the returned values, scoring
and display are outside those intervals. Compare the same requested
output. Advancing indexes alone does less work than returning all proofs.

## Limits

The [implementation](architecture.md#m11-live-policies) uses fixed predicates
and finite plans. Patterns with signature hints use a disclosed reference
evaluation. No common partition column means one global group. Copying
indexes, comparing snapshots and traversing supports can still take
linear time. Highly connected changes can affect every reviewer. The
partitioned plan charges at most 1,048,576 expanded proof steps across
its operators and partitions. It fails on exhaustion. The M10 positive
discovery learner remains limited to its own contract. Adding a fact can
exclude a reviewer, so a positive-only rule would be unsound here.
