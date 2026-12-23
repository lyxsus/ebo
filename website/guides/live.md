# Rank only the people who qualify

Bo loses a matching topic and moves **up** the list. Then a second correction removes Bo entirely. Follow those changes to see where an eligibility rule ends and a ranking model begins.

## Two questions about the same papers

The program committee requires two distinct relevant works, an opt-in and evidence of Researcher membership. It excludes authors and their colleagues. [Inspect the policy](review.html) first if you want to know why Cy and Di are absent.

The example ranker subtracts logic matches from graphs matches. This deliberately simple choice makes the effects visible. Bo’s papers initially give one graphs match and two logic matches, so the score is −1. Eli has one of each and scores 0.

## Six revisions

<!--visual:rank-->

| Revision | Change | Bo | Eli |
| --- | --- | --- | --- |
| 0 | Original | Eligible, −1 | Eligible, 0 |
| 1 | Remove logic from b1 | Eligible, 0 | Eligible, 0 |
| 2 | Also remove graphs from b1 | Too few works | Eligible, 0 |
| 3 | Restore both topics | Eligible, −1 | Eligible, 0 |
| 4 | Add the author’s employer to Bo | Conflict | Eligible, 0 |
| 5 | Remove that employer | Eligible, −1 | Eligible, 0 |

Move between the first two states. The same people qualify. Bo now ties Eli and the key breaks the tie. The next edit changes the roster itself. At revision four the conflict wins regardless of the score.

## Run one revision

```ebo program rank
...std::rdf::prelude.
...std::ui::prelude.
:: = <https://example.org/review/>.
policy = src::"./queries/shortlist.ebo".
view = snapshot(load("./review.ttl"), infer: subclass,
                incremental: true, complete: [::author, ::employer]).
eligible = watch(view, policy::eligible(::q, 2)).
features = pattern(?r, ?t) { ?w { author ?r; topic ?t }. }.
counts = watch(view, features).
first = rankCards(cards(eligible, ::q), counts, [::graphs, ::logic]).
```

Look at `first` for Eli followed by Bo. Both watches read the same view. The model receives only the eligible keys. In the [full example](playground.html#ui/live.ebo), select **None** under Example model. The roster stays intact and falls back to key order.

## Follow the cost of an edit

The [full program](playground.html#ui/live.ebo) names snapshots `s0` through `s5`, eligibility watches `w0` through `w5` and feature watches `f0` through `f5`. Read `history` for each ranking. At the first edit only Bo’s features change. Eli’s score can be reused.

A model reply belongs to particular keys and a revision. Using a score from the wrong view could make a correct eligibility decision look like a new prediction. Read the [ranking contract](#rank-only-the-permitted-rows) or see [why model inputs carry names](why-models.html).

## Try a larger change

[Compare three execution routes](playground.html#compiler/pipeline.ebo) for Bo on the first three snapshots. Each must report two acceptances and then a shortfall. The ranking model has no vote in that decision.

## Local transactional inventory

[Inventory](https://github.com/lyxsus/ebo/blob/main/integration/general/inventory.ebo) exports `initial()`, `update(state, event)` and `view(state)`. Run these commands from the checkout using a fresh state directory.

```sh
ebo app state integration/general/inventory.ebo inventory-data '{"id":"a","base":0,"event":3}'
ebo app state integration/general/inventory.ebo inventory-data
ebo app serve integration/general/inventory.ebo inventory-data 8080
```

The first order leaves seven units. A retry with the same ID and payload returns the original receipt. A stale base or reused ID with changed input fails. Negative inventory is rejected before publishing the new state. Read `GET /` or use `POST /` with `Content-Type: application/json` and the same JSON envelope. Only local clients are supported. No authentication is provided. Run on a trusted machine.

One process holds the store lock. Each committed revision is a complete JSON snapshot including its input and derived view. A temporary file is synced before atomic publication. Restart reads the revision history, which must match the module digests. Retain all revisions. This design targets small applications with a single writer.

## Transfer between two accounts

Each account in `integration/general/accounts.ebo` starts with ten units on first use. The host applies every change in order to a private copy. The last step publishes one revision for all accounts under the same directory lock. An overdraft aborts the whole request.

```sh
ebo app transaction integration/general/accounts.ebo balances '{"id":"transfer","base":0,"event":[{"store":"Ada","event":-3},{"store":"Bo","event":3}]}'
ebo app subscribe balances 1
ebo app subscribe balances 2 --follow
```

Revision 1 shows Ada with 7 and Bo with 13. Repeat the identical request to replay its receipt. Use the next revision as the inclusive cursor when reconnecting. The local subscriber reads published JSON snapshots and polls every 100 ms with `--follow`. Keep the directory private. Each snapshot contains every balance. Transactions cannot span independent directories or external services.

## Call Ebo from C

Build `cargo build --locked -p ebo-cli --lib` and link against `ebo_ffi` with `include/ebo.h`. The complete host in `integration/general/embed.c` doubles 21. Pass a standalone program, entry name and JSON argument array as UTF-8 strings. Version one returns an owned JSON object with one key, `ok` or `error`. Call `ebo_free_v1` exactly once per result. Use trusted programs in process. This entry point supplies no module loader or live capabilities.

## Query a materialized result

Run `ebo test integration/platform/m45.ebo`. The first task has two tags. Projecting away the tag gives one task with two witnesses. Removing one tag changes evidence. Removing the last tag removes a task from the answer.

`std::collections::materializeCounts(w, ::openTasks)` emits a separate default graph from the watch’s current group index. Group by one IRI. Only represented groups produce triples. The count is revision-relative and carries no claim about unobserved tasks. The operator refuses unresolved watch obligations.

`std::collections::watchChanges(w)` exposes the revision, evaluation strategy, added and removed keys, proof changes, reason changes and witness totals for the last transition. Use `current(w)` and `why` to inspect a surviving key. The watch maintains the index. Emitting a graph walks the represented groups.

## Maintain keyed computations

```sh
ebo inspect maintain integration/platform/m45.ebo remaining --verify < integration/platform/changes.jsonl
ebo device accelerate integration/platform/m47.ebo work,work,revised --device metal
```

Each JSON line maps IRIs to complete argument arrays. The host reuses a result when the key and all inputs survive. Removing a key drops its cache. The second frame recomputes Ada’s result while the total stays five. Include shared inputs in every dependent row or pass the whole collection as a single input. This works at function-call granularity for deterministic offline expressions. `--verify` also evaluates each row from scratch.

Comma-separated device entries share one Metal session. The two input buffers stay allocated across equal-sized revisions. `inputWrites` counts 32-bit input words written, excluding outputs and control buffers. This example writes 12, then zero, then one. Each dispatch checks the full matrix against the keyed CPU plan.
