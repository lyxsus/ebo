# Interactive views

A reviewer can keep a place on the shortlist while the evidence for that
place changes. The local inspector lets you follow one key, check the
supporting RDF, and replay the host's decisions.

## Exercise an Ebo application

[Atlas](../integration/atlas/README.md#inspect-seven-revisions) constructs
seven frames in Ebo. Follow Bo's key through an evidence-only edit, a
rerank and a policy change. `app ui replay` compares each keyed view with a
fresh render and a direct evaluation. `app ui replay --html` emits a local
read-only viewer. Use [`app ui play`](../integration/atlas/README.md#interact-with-a-local-host)
for an interactive JSON-lines host. The [script](../integration/atlas/demo.jsonl)
uses stable keys and intent IDs. Only host-approved IDs can receive a local
receipt. Reranking preserves focus by key, loss of eligibility blocks a
pending action and replaying a delivered ID returns the original receipt.
The ledger lasts for the session. The host has no invitation transport.

## Follow a key

Run from the Ebo checkout. Open the generated file locally. Omit `--html`
to get machine-readable JSON on stdout. The HTML is self-contained and
embeds the data it displays, including source locations. Treat it as a
copy of those inputs.

```sh
cargo build --locked
bin=target/debug/ebo
ns=https://example.org/review
$bin app ui replay --html examples/queries/live.ebo history "$ns/bo" "$ns/b1" > target/witnesses.html
$bin app ui inspect --html examples/ui/cards.ebo "$ns/first" "$ns/second" > target/cards.html
$bin app ui inspect --html examples/ui/hypotheses.ebo > target/hypotheses.html
```

Use the arrows or slider to move. Click a row to inspect it. The keyboard
focus and inspected key in the browser are local to the reader. The
recorded host selection can be inspected independently. Stepping backwards
only navigates history.

| [Live watch](../examples/queries/live.ebo) | Rows | Witnesses | Bo / b1 |
| --- | ---: | ---: | --- |
| Initial | 7 | 9 | Selected and focused |
| Remove logic from b1 | 7 | 8 | Same handle, now supported by graphs alone |
| Remove graphs from b1 | 6 | 7 | Removed, focus and selection cleared |
| Restore both topics | 7 | 9 | Fresh handle, no automatic selection |

The [card dataset](../examples/ui/cards.ebo) describes two occurrences
of the same logical key. Rank changes from 2 to 1 and score from 0.72 to
0.81. The handle stays the same. Supply the named graphs in chronological
order because RDF does not order them. The inspector reads the example
vocabularies, checks that each select action refers to its own card, and
initially selects the first card. It never invokes an action. The
[hypothesis dataset](../examples/ui/hypotheses.ebo) contains a quoted
employer edge. The inspector lists any graphs actually asserting the edge.
Here the list is empty. [Accepting a journal-backed neural proposal](neural.md#proposals-and-accepted-facts)
is a separate host operation.

## Follow a live policy

The [M11 walkthrough](live.md) uses `cards(watchedPolicy, ::q)` and
`rankCards(cards, watchedFeatures, [graphs, logic])`. The policy and
feature watches must refer to the same tracked view. The host can supply
`--live-ranker` to bind the current eligible subset of the original model
axis. The inspector shows input counts, work reuse and rejected reviewers.
The [combined action trace](live.md#recheck-a-click-against-the-journal)
uses that same scorer and still requires independent grants.

## Build a view in Ebo

```sh
$bin run --checked examples/ui/review.ebo
$bin run --checked examples/ui/assignment.ebo
$bin app ui replay --html examples/ui/assignment.ebo history --model examples/ui/ranker.json "$ns/q" "$ns/eli" > target/assignment.html
```

[Review](../examples/ui/review.ebo) models the two-work threshold.
[Assignment](../examples/ui/assignment.ebo) additionally checks opt-in,
class membership, authorship and employer conflicts.

```text
allowed = policy::eligible(::q, 2).
features = pattern(?r, ?t) { ?w { author ?r; topic ?t }. }.
shortlist(s) = rankCards(cards(s, allowed, ::q), features, [::graphs, ::logic]).
viewNow = shortlist(ctx).
trial = remove(ctx, graph { b2 topic logic. }).
viewNext = shortlist(trial).
changes = diffByKey(viewNow, viewNext).
```

- `cards(snapshot, pattern, scope)` evaluates a one-column policy. It
  requires named IRI keys, established promises and complete exclusion
  evidence. The key is `[scope, subject]`. `why` and `whyNot` inspect
  the original result, including excluded reviewers.
- `selectCard(cards, [q, bo])` creates an inert selection. `recheck(selection,
  snapshot)` evaluates the original policy on the supplied view. Even an
  eligible stale selection requires a new preview. Here removing **logic
  from b2** leaves two topic witnesses on **one** work. Bo is ineligible.
- `diff(rows, rows)` compares projections with identical columns.
  `diffByKey(cards, cards)` reports added, removed, kept, moved, rescored
  and evidence-changed keys. Those last three categories can overlap.
  Proof revisions cover bindings, groups, displayed grounded derivations
  and source occurrences. A proof digest is an invalidation aid. The
  original query and [M6 support graph](exchange.md) remain available for
  explanations and retraction checks.
- `rankCards(cards, features, keys)` lowers the feature pattern over the
  eligible subjects only. The [example model](../examples/ui/ranker.json)
  has weights 1 and −1. Bo's row [1, 2] scores −1 and Eli's [1, 1]
  scores 0. Cy has one work. Di shares an employer with Ada. Neither
  enters the model. Only Eli remains after the edit.

A missing optional scorer gives deterministic key order. A valid model
with an incompatible snapshot, mask, key sequence, shape or feature
contract also falls back with a reason and clears all scores. An explicitly
supplied unreadable or malformed model is a host configuration error.
Scores break ties by logical key. The feature query and the meaning of
its axes are chosen by the host and program. The ranker cannot insert
new cards.

The public snapshot label hashes sorted visible fact terms, graph name,
inference profile and completeness declarations. Use the base from the
unranked render when preparing the model contract. The label describes
the visible projection. It does not identify an edit history or certify
blank-node isomorphism. A reply must also match the original M8 input
receipt and the exact local view and policy instance. The full journal
revision is the base for writes.

## Replay a local action

```sh
$bin app ui trace --html examples/review.ttl examples/ui/assignment.ebo allowed examples/ui/trace.json --permit stale --permit one --permit two > target/actions.html
```

[The script](../examples/ui/trace.json) runs in a fresh temporary journal.
It declares a query, predicate, complete predicates and up to 256 commands.
`edit` simulates an outside change in this temporary copy. The host uses
the subclass profile and the named policy export. This command does not
modify the source graph or any persistent user store.

| Command | Observation |
| --- | --- |
| `focus`, `select` | Update separate keyed state |
| `preview` | Check eligibility, record a logical ID, base, key and proposed addition |
| `dispatch` | Create a distinct attempt ID, with no graph effect |
| `cancel` | Prevent dispatch. An in-flight attempt may still commit |
| `deliver` | Check a live grant and current policy or replay an existing receipt |
| `respond` | Deliver the outcome to the client, clearing only its own pending ID |
| `edit` | Apply local Ebo removal and/or addition against the current head |

A `--permit ID` argument simulates a host decision for that preview in the
private trace. Omit all permits to see denial. The script cannot grant
itself permission. An actual embedder must review the full intent and
supply a separate `Grant::approve` for that exact proposal. The host
controls policy changes and revocation. Serialized intent fields carry no
authority.

[Policy::deliver](../crates/ebo-runtime/src/interactive/actions.rs)
checks the live approval, consults the journal for prior completion and
re-evaluates eligibility against the head for a new write. A stale base
fails even when eligibility survives. The writer rechecks the head under
the journal lock. A concurrent identical retry can recover the committed
receipt. A different proposal using a completed ID fails. Keep IDs unique
within each journal.

The first delivery of `one` and its retry share one receipt. The delayed
response arrives while `two` is pending. The independent action `two`
has the same RDF addition and a new base and receipt. The graph contains
one assignment and its history contains both sources. A timeout or missing
receipt alone cannot establish cancellation.

**Persistence.** Ordinary records retain `ebo-journal/1`. A completion
uses `ebo-journal/2` with a typed intent change containing ID, request
digest and edit in the same atomically published record. New readers accept
mixed histories. Older readers stop at the first v2 record. Preview and
delivery queues are in memory. Only successful writes and receipts survive
restart. The [local journal assumptions](exchange.md#journal-and-recovery)
apply. There is no distributed delivery or rollback guarantee.

## Verify

```sh
cargo test --workspace --locked
uv run --locked python -m unittest -v
uv run --locked --group conformance python -m conformance.compare_interactive target/debug/ebo
```

The [independent check](../conformance/compare_interactive.py) walks the
six-bit edit cube and returns to its start. It computes 65 fresh SPARQL
answers and compares both the positive watch and the eligible reviewer
projection at every step. Rust tests also race four deliveries, reopen the
journal, check changed policy and patch rejection, and test late rank replies.
These checks cover the deterministic local profile.

## What does a set have to remember?

The [finite contract check](../conformance/check_view_contracts.py) gives
two keys, a and b, two possible supporting assertions each. It enumerates
all 65 arrival histories without repeating an assertion. Grouping histories
by what a consumer can distinguish gives different numbers of states.

| Consumer observation | Distinguishable states |
| --- | ---: |
| Size only | 3 |
| Membership, size and enumeration in canonical key order | 4 |
| Enumeration in order of first arrival | 5 |
| Per-key multiplicities | 9 |
| Membership after any subset of named assertions is deleted | 16 |

A two-bit bitmap suffices for current membership. Even counts fail for
named removal. Histories `[a1]` and `[a2]` agree on the count of a.
Delete a1 and only the second history still contains a. A keyed index
retaining the supports or a residual query over the original snapshot can
answer the follow-up. A predicted positive can shortcut a lookup only
when the proposed witness is verified for this key in the current view.
A failed certificate falls back to the index. Without coverage, missing
evidence leaves membership undecided.

This toy check fixes the observations and tests the candidate decoders.
It does not discover an unrestricted implementation, measure a neural
advantage or define a new language primitive.
