# Atlas · reviewer ranking in Ebo

Start with [main.ebo](main.ebo) and [lib.ebo](lib.ebo). The program reads
asserted RDF, infers classes, checks eligibility, trains a tiny network,
ranks two reviewers and produces a local card replay. The second program
[loads the trained model](../atlas-consumer/main.ebo) through the public
package API. Every name in these programs resolves in the repository.

**Question to try.** Bo loses one piece of evidence. Should the score change?
Compare that edit with learning that Eli currently has no open reviews. The
same two people qualify in both cases. Only the second edit changes the
numerical inputs.

## Run from a clean checkout

Run the shell examples from the Ebo repository root with stable Rust.
Cargo needs a local dependency cache or network access for the initial build.
The Ebo application itself runs disconnected. Both lockfiles are included.
The first fetch verifies the vendored dependency and populates a local cache.

```sh
cargo build --locked -p ebo-cli --bin ebo
ebo=target/debug/ebo
app=integration/atlas/main.ebo
consumer=integration/atlas-consumer/main.ebo
"$ebo" package fetch --locked --offline "$app"
"$ebo" check --locked --offline "$app"
"$ebo" run --checked --locked --offline --select winner "$app"
"$ebo" run --checked --locked --offline --json "$app" > target/atlas.json
```

The winner is `["https://atlas.example/bo"]`. The JSON contains detailed
proofs. For smaller outputs, replace `winner` with `losses`, `observed`,
`predictions`, `profiles`, `strictWins`, `controls::numeric` or
`alternatives::empty`. The full run includes the three top-level explanations
under `observations`. Selecting a single binding leaves those expressions idle.

## Follow the evidence

| Source | What it establishes |
| --- | --- |
| [Research](data/research.ebo) | 76 asserted triples, four blank nodes and a separate unasserted hypothesis. The subclass profile finds five researchers, including Bo through Fellow and Di through Professor. Three have a direct Researcher assertion. |
| [Schema](knowledge/schema.ebo) | Graph-bound people, employers, addresses and derived papers. The publication relation preserves the author and the paper before traversing topics. |
| [Eligibility](knowledge/eligibility.ebo) | Join opt-in, typed pool, papers and submission topics on shared variables. Project to reviewer and work, then count distinct works. Cy has two matching topics on one work. |
| [Review policy 1.2.0](vendor/policy/lib.ebo) | Exclude the submission author and colleagues who share an employer with an author. Di shares Ada's lab. Negative decisions require complete author and employer predicates. |
| [History](data/history.ebo) | Four independent training examples with their own graph-bound IDs. Only the label tensor reads `outcome`. |
| [Features](neural/features.ebo) | Count distinct authored topics for breadth. Read open reviews for workload. Fit a fallback of 2 from the training maximum. Only a proven absence of workload receives that value. |
| [Cards](ui/cards.ebo) | Preserve key, eligibility proof, paper witnesses, affiliation, feature paths, policy revision, observed mask and score. An imputed workload stays outside the RDF graph. |

```sh
"$ebo" data extract --format ntriples integration/atlas/data/research.ebo > target/atlas.nt
"$ebo" run --checked --locked --offline --select controls::authorReason "$app"
"$ebo" run --checked --locked --offline --select stale "$app"
```

`data extract` reads only the asserted dataset. The author control gives Ada two
matching works and opts her in. She still fails the policy. A graph without
the required completeness claims cannot authorize shortlisting.

## What gets trained

[The model](neural/model.ebo) uses Float64 CPU tensors with semantic axes.
The inputs are `[[2,0],[2,1],[1,1],[1,2]]` in history order. The labels
are `[[1],[1],[-1],[-1]]`. The first weight matrix is the 2×2 identity
and the second is a 2×1 zero column. There are no biases. The loss is the
mean of squared errors for `silu(X @ W1) @ W2`. The example takes two
full-batch SGD steps with rate `1 / 4`, no momentum and no regularization.

| Step | MSE | Bo, [2, 1] | Eli, [2, 2] |
| ---: | ---: | ---: | ---: |
| 0 | 1.000000000 | 0.000000 | 0.000000 |
| 1 | 0.623628164 | 0.292868 | 0.065945 |
| 2 | 0.406894246 | 0.318113 | −0.171884 |

[Training](neural/training.ebo) checks the model and optimizer interfaces.
`first::weights` and `second::weights` retain their names through automatic
differentiation, updates, checkpoints and export. `stepTwo` resumes step one.
`trained` runs both steps uninterrupted. The controls also compare a nested
list representation and a different optimizer with its own resume path.

`Config::missing` is the **expected** serving default. The training maximum
supplies the actual value. `require` rejects disagreement before training.
[The pipeline](neural/pipeline.ebo) also rejects a changed default on reload.
Unknown, unavailable, denied and invalid cells cannot use a fallback.

## Export and use the public API

```sh
"$ebo" model inspect --locked --offline "$app" artifact
"$ebo" model export --locked --offline "$app" artifact > integration/atlas-consumer/trained.ebo
"$ebo" package fetch --locked --offline "$consumer"
"$ebo" run --checked --locked --offline --select scores "$consumer"
"$ebo" run --checked --locked --offline --select winner "$consumer"
"$ebo" run --checked --locked --offline --select alternate "$consumer"
```

The generated module holds one public byte string and is ignored by Git.
It contains 48 bytes of weights plus the name and axis layout, feature and
preprocessing contract, training provenance and integrity check. The consumer
supplies the trusted local code and expected contract. An integrity check alone
cannot establish authorship. Optimizer moments belong to `trainingCheckpoint`.
A live namespace, its captured graph and grants remain local.

The [consumer](../atlas-consumer/main.ebo) opens
`...packages::atlas::{train, rank, best}.` without calling `train`.
It gets the same scores and Bo. Its own `eligible` cannot shadow the library's
private policy. `rankWith` deliberately accepts a replacement relation. The
illustrative east-employer filter selects Cy. This alternate policy is only
a lexical-scoping control.

## Inspect seven revisions

```sh
"$ebo" app ui replay --html --locked --offline "$app" timeline https://atlas.example/q https://atlas.example/bo > target/atlas.html
"$ebo" app ui replay --locked --offline "$app" timeline https://atlas.example/q https://atlas.example/bo > target/atlas-replay.json
"$ebo" run --reference --checked --locked --offline --json --select timeline "$app" > target/atlas-direct.json
```

Open `target/atlas.html` locally. Step with the arrows or the slider. Select
Bo or Eli and inspect the evidence. The viewer is read-only. The replay
compares the keyed display with a fresh render and an independent direct
evaluation at every step. The two final cases are separate branches.

| Step | Snapshot | Reviewer–work keys | Topic witnesses | Leaders | Predictor calls |
| ---: | --- | ---: | ---: | --- | ---: |
| 1 | Original | 7 | 9 | Bo | 1 |
| 2 | Remove b1 logic | 7 | 8 | Bo | 0 |
| 3 | Restore b1 logic | 7 | 9 | Bo | 0 |
| 4 | Original plus Eli workload 0 | 7 | 9 | Eli at 0.672918 | 1 |
| 5 | Original plus Eli workload 1 | 7 | 9 | Bo and Eli at 0.318113 | 1 |
| 6 | Original without b2 logic | 6 | 8 | Eli | 1 |
| 7 | Step 2 without b1 graphs | 6 | 7 | Eli | 0 |

The call column comes from a cold `--select timeline`. Other selections in
the same evaluation can warm the cache. The compiler recognizes a closed
row-preserving function using local right-hand matrices and elementwise
operators. The reuse key includes the model, typed input bytes, ordered
keys, numerical policy and context. A hit reattaches numbers to the current
row axis. Membership and proofs are obtained for the new snapshot. Step 4
is the counterexample to caching by candidate IDs alone. There are four
predictor calls versus seven in the direct path. This counts calls only.
The total runtime also includes graph evaluation, hashing and checking.

`best` returns every maximizing IRI, ordered by key on exact ties, and
`[]` on an empty set. No rank is released for unresolved scores. Membership
proofs explain eligibility. The feature evidence and workload interventions
show how these scores changed under specified inputs. The four rows are a
synthetic semantics test. They establish no real-world predictive quality
or causal effect.

## Interact with a local host

```sh
"$ebo" app ui play --locked --offline "$app" timeline --permit bo --permit eli < integration/atlas/demo.jsonl > target/atlas-actions.jsonl
```

Omit the redirections for an interactive JSON-lines session.
[The script](demo.jsonl) selects and focuses Bo, previews an intent and moves
past a rerank. Delivery fails once Bo loses eligibility. An unapproved intent
is refused. Two deliveries for `eli` yield the same receipt. Cancellation
after delivery cannot undo it. Permissions are host arguments tied to intent
IDs. The local host keeps an in-memory ledger for the current session.
It sends no invitations.

## Resolve an unknown cell

`pending` declares the workload complete for Bo alone. His cell is usable
immediately. Asking for the ranking requires Eli's workload. The shell below
uses Python's standard library only to copy the pending ID into a reply.
Run the setup above first. Each checkpoint path must be new.

```sh
trial=$(mktemp -d target/atlas-session.XXXXXX)
"$ebo" app session start --locked --offline "$app" pending::decision atlas "$trial/start" > "$trial/request.json"
python3 - "$trial" <<'PY'
import json, pathlib, sys
d = pathlib.Path(sys.argv[1])
request = json.loads((d / "request.json").read_text())["pending"]
print(request["channel"], request["payload"])
for n in range(3):
    (d / f"reply{n}").write_text(json.dumps({"id": request["id"], "value": n}))
PY
for n in 0 1 2
do
    "$ebo" app session resume --locked --offline "$app" "$trial/start" "$trial/reply$n" "$trial/end$n" --permit workload > "$trial/answer$n"
    "$ebo" app session replay --locked --offline "$app" "$trial/end$n" > "$trial/replay$n"
    cmp "$trial/answer$n" "$trial/replay$n"
done
```

Over exactly these three completions Eli wins strictly only at 0. Workload 1
ties, and 2 leaves Bo ahead. One bit can answer that strict comparison
on this domain. Reconstructing both scores requires more information.
Supplying a reply requires a matching request, type, source revision and
live grant. The reply is evidence for a cell and never inserts an RDF fact.

### Ask for less information

The private `ask(goal)` function in [main.ebo](main.ebo) runs the trained
model over three explicit completions and checks which answers can share
a reply. The domain `{0, 1, 2}` is an assumption of this fixture. The two
available questions ask whether workload is zero or request its value.
The host must honor the domain and supply evidence for this revision.

| Goal | Workload 0 | Workload 1 | Workload 2 | Request |
| --- | --- | --- | --- | --- |
| `pending::noLeader` | false | false | false | None |
| `pending::strictlyAhead` | true | false | false | `workloadIsZero`, Bool |
| `pending::tied` | false | true | false | `workload`, Float64 |

A Boolean reply distinguishes zero from the other two values. It settles
the strict comparison. It leaves two different possible answers for a
tie. The fallback uses the existing exact session. Adding a different
question, such as “Is workload one?”, could change the cost. This example
counts replies and their value types. Request IDs, payloads, replay data
and protocol overhead are still required. No extra graph facts are added.

```sh
"$ebo" run --checked --locked --offline --select pending::noLeader "$app"
trial=$(mktemp -d target/atlas-goals.XXXXXX)
for goal in strictlyAhead tied
do
    "$ebo" app session start --locked --offline "$app" "pending::$goal" demo "$trial/$goal" > "$trial/$goal.json"
done
python3 - "$trial" <<'PY'
import json, pathlib, sys
d = pathlib.Path(sys.argv[1])
for goal in ("strictlyAhead", "tied"):
    q = json.loads((d / (goal + ".json")).read_text())["pending"]
    print(goal, q["channel"], q["contract"])
    if goal == "strictlyAhead":
        (d / "reply").write_text(json.dumps({"id": q["id"], "value": True}))
PY
"$ebo" app session resume --locked --offline "$app" "$trial/strictlyAhead" "$trial/reply" "$trial/complete" --permit workloadIsZero > "$trial/result"
"$ebo" app session replay --locked --offline "$app" "$trial/complete" > "$trial/check"
cmp "$trial/result" "$trial/check"
```

## Reproduce the checks

```sh
cargo test --locked -p ebo-cli --test atlas
uv run --locked --isolated python -m conformance.compare_atlas "$ebo"
```

Use uv for the project Python (3.12 or later). [The oracle](../../conformance/compare_atlas.py) uses independent scalar
arithmetic, handwritten derivatives and a separate fixture. It compares 69
numbers at absolute tolerance 1e-12, plus exact keys, topic counts, observed
masks, winners and direct versus optimized frames. It independently
groups workloads by the available replies and checks all five replies
across the two sessions that require observations. The CLI tests copy only
source, locks and the script, bootstrap offline and repeat from another
directory. They also break the history file after export, change a policy,
corrupt the payload and supply incompatible contracts.

## Reading the source

- `subjects(kb, pattern)` keeps graph context on single-column results.
  `match` retains projected rows and their proof groups. `std::rdf::project`
  avoids ambiguity with the project root. `src` selects a sibling module.
- `Float64?[rows, features]` marks optional **cells**. The strict label
  projection, optional workload projection and computed columns all use
  [the same alignment rules](../../docs/keyed-features.md).
- `(apply: Tensor -> Tensor)` checks the callable surface. A trained value
  accepts a prepared tensor. Its `rank` method accepts people and prepares
  features. A bare parameter record needs `bind` before ranking.
- The explicit rational `1 / 4` supplies the optimizer rate. Parameter
  shapes and keyed axes are checked when tensors are built and used.
  Static signature checks cover a closed fragment. Semantic compatibility
  is checked independently by the model descriptor and reference tests.
- The Ebo code constructs screens and requests. Rust supplies the generic
  local renderer, observation journal and host. No package import grants
  permission to deliver an intent.
