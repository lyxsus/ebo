# Discover and verify inference rules

```sh
cargo build --locked
target/debug/rdfx run --checked --json examples/logic/discovery.rdfx
target/debug/rdfx run --select plan examples/logic/discovery.rdfx
cargo test --locked -p rdfx-runtime --test rule_discovery
```

[The example](../examples/logic/discovery.rdfx) supplies a base theory,
training graph and four path templates. One predicate labels positive pairs.
Every training edge has a perfectly correlated distractor. Names change in
the held graph and the distractor predicates now point to a false answer.

## Search and replay

`discoverRules(policy, view, label, templates, budget: 1000000)` accepts
an assertion-only snapshot. It separates all triples using the label
predicate before matching the templates. Each template is an ordinary
clause with a fixed output predicate and at least one variable predicate.
The head endpoints must match a labelled pair. Each successful assignment
to predicate variables proposes a specialization. Other variables stay
universally quantified. The same variable in multiple positions must take
the same value. Templates can include non-path joins and named constants.

`ruleResults(search)` is a list of judgments. `claimOf(judgment)` selects the
candidate. `proveRule(policy, candidate)` checks a single candidate without
training data. `verifyRule(policy, candidate, judgment)` independently checks
the exact theory, expected clause and positive proof. `reflect(judgment)`
returns an inert graph of the claim, status and proof links. All syntax uses
ordinary calls and list values.

| Judgment | Interpretation |
| --- | --- |
| proved | M16 replayed a derivation from the proposed premises with distinct rigid slots. |
| counterexample | The finite least model of those premises under the base theory omitted the proposed head. Fresh symbols are tagged separately from IRIs. |
| exhausted | The search budget ran out. This establishes neither truth nor falsity. |

The displayed model includes up to 64 rows, the exact premises, model size,
missing fact and a truncation flag. Counterexamples are search diagnostics.
Only positive replay grants use as a shortcut. Discovery accepts at most
32 templates and 256 proposals, with a shared probe budget and the
[ordinary fact and support limits](logic.md). Hard structural limits give
diagnostics. `complete` refers only to the chosen finite search.

## Execution

`extend(policy, judgment)` requires a verified theorem. With a discovery
report, `extend(policy, search)` admits only proved clauses and removes
duplicates up to slot renaming. The result is a separate membership plan.
The base theory stays unchanged and runs even when search found nothing.

`derive(view, plan)` uses these shortcuts during forward search. Each
application expands into a proof over the original theory. The engine
checks that concrete instance, shares intermediate nodes and checks the
resulting DAG against the original assertions and rules. No shortcut
number survives in the final explanations. The expansion budget is
131,072 steps and the expanded DAG must fit the normal fact and support
limits. Verify with `verifyEvidence(view, originalTheory, goal, proof)`.

The plan promises set membership. It can change proof choice, alternative
multiplicity, scheduling, and whether a fixed execution budget suffices.
Use the original policy for the original first-round evidence contract.
No time or cost advantage is assumed.

## Tests and boundaries

The example finds 30 candidates. Four have proofs, one of those is already
a base rule. The three new shortcuts reduce the example's productive rounds
from five to four but increase search probes from 96 to 309. The measurement
counts index lookups and candidate inspections only.

[Tests](../crates/rdfx-runtime/tests/rule_discovery.rs) cover 64 directed
graphs on three classes and four additional graphs. The first application
round produces 68 of 158 expected membership pairs with the original policy
and 157 with the plan. Closure recovers all 158. Every explanation replays
against the base policy. A separate reviewer join exercises shared subject,
topic and predicate slots. No example grants new axioms, imports, host
access or a general strategy for inventing the template grammar.
