# Native relational acquisition (G33 development)

This bounded Ebo module builds typed RDF observation graphs from complete
observations, identifies a contradictory coarse representation, enumerates a
new relational expression, trains a neural ranking operator inside Ebobo,
independently checks a candidate against a disjoint set of labeled
observations, emits a new Ebo source module and admits a scoped empirical
capability. The native runtime handles graph evaluation, candidate generation,
training, inference, source emission, receipt validation and the library.
No Python model or Python solver is used.

## Reproduce

```sh
ebo test integration/rca/acquisition/tests.ebo
ebo test integration/rca/acquisition-active-tests.ebo
python3 integration/rca/acquisition/experiment.py --ebo ~/.cargo/bin/ebo \
    --output /tmp/ebo-acquisition-fresh --no-arc
```

Omit `--no-arc` on a machine that has the local public ARC training
directories under `~/devel/lyxsus/arc-agi-3/data`. The host harness makes
synthetic fixtures or obtains public training inputs, freezes the manifest,
passes only legal observations to the controller, writes its returned
program text verbatim, and scores final predictions against withdrawn labels.
For the ARC diagnostic, the raw-input adapter is also written in Ebo. No
private ARC evaluation data, paid APIs, or network access is used.

## Module boundaries

- `relations.ebo`: validate complete small graph observations, build typed
  RDF and derive predicate keys from observed graph facts. The grammar contains
  direct/reverse edges, length-two paths, shared outgoing neighbors,
  equality of endpoint attributes, negation, AND, OR and XOR. At most
  twelve primitives; compositions contain at most two leaves.
- `cycle.ebo`: detect coarse aliases, materialize candidate truth values
  from observed graphs, form native tensors, train a 10→6→2 MLP (80
  trainable parameters) with native gradient and AdamW, and rank
  support-consistent hypotheses. Neural ranking cannot authorize a rule.
  Confirmation must be nonconstant and disjoint from discovery observations
  by ID and canonical raw content; replay of a reordered graph is rejected.
  An empirical admission produces source text, graph descriptor, receipt
  IDs and digests, parameter fingerprints, scope and optimizer revision.
  The binary checkpoint is verified on restore. The online arm trains
  from an admitted case's independent evidence, never held scoring labels.
- `ledger.ebo`: build the independent RDF certificate/operator/primitive/
  receipt graph; check links, scope and program text; invoke the registered
  scoped candidate. The harness commits the emitted graph via `ebo db write`,
  then exports the persisted data to TriG. Replaying raw receipts checks the
  empirical certificate; external authority is not inferred from hashes.
- `../acquisition-active.ebo`: build an investigation task from newly
  synthesized hypotheses and an explicitly authorized unlabeled probe pool,
  and reuse the exact native planner in `investigation/engine.ebo`. A separate
  test selects a more expensive distinguishing probe over a cheap useless
  one and consumes a scoped observation receipt. This active adapter is
  tested separately, not part of the measured fixture policy comparison.
- `arc.ebo`: build an observed local pixel graph with an explicit anchor,
  visible neighbor cells, background color and row/column parity relations.
  These are generic predeclared features, not task-specific primitives
  invented by the neural model.

The emitted source program is executed by a separate actual Ebo CLI invocation
on the untouched inputs; the host independently evaluates the resulting
descriptor for parity. On admission, the next state includes a new capability
and changed weights if online learning is enabled. The library is inert
until invoked by scope. It does not grant external effect authority.

## Research boundaries

The candidate primitive grammar and coarse representation were supplied by
the researcher, not discovered from unknown physics. The neural operator is
a small MLP on graph-derived candidate features, not a fully trainable GNN.
Independent verification means disjoint observed fixture receipts, not a
mathematical proof of a rule on every future graph. Finite confirmation can
still admit an incorrect unseen prediction; refusals and false admissions
are separately counted. The `exact` comparison checks all
support-consistent expressions in fixed order, without claiming optimal
generalization (it has a larger verification budget than the other arms).
The measured panel uses fixed disjoint support and validation, not an
adaptive query schedule. This is a native engineering development result,
not closure of the recursive-learning protocol. Neither autonomous discovery
of new primitive operators nor an official ARC result is demonstrated.

## Measured local run (24 December 2026)

A frozen 12-task source panel supplies 49 support-consistent candidate
training examples, including 13 positive independent confirmations. The
native 40-step training loss decreases from 0.71422 to 0.46550 (in-sample).
On ten independently generated held synthetic graph tasks with unseen
predicate keys and relation combinations:

| Policy | Fully correct | Incorrect admission | Refused |
| --- | ---: | ---: | ---: |
| Fixed symbolic order, budget 2 | 7 | 0 | 3 |
| Untrained neural order, budget 2 | 7 | 1 | 2 |
| Trained frozen neural order, budget 2 | 7 | 0 | 3 |
| Online-trained neural order, budget 2 | 7 | 0 | 3 |
| Exhaustive first-passing, larger budget | 9 | 1 | 0 |

Online weights change on each of seven admissions (40→68 optimizer steps).
The seven persisted RDF certificates contain 7 operators, 14 primitive
nodes and 140 receipts. All 147 receipt/operator link checks and seven
raw-evidence replays pass. The native database commit adds 861 RDF quads.
A separately generated native Ebo module, native registry evaluation and
independent scorer agree on all 936 predicted cells across the synthetic
arms, including wrong final predictions.

The public ARC diagnostic contains six ARC-1 and five ARC-2 training
tasks: eight previously used diagnostics plus three new demo-qualified
tasks (only one previously unused ARC-2 task meets the capped selection
criteria). It contains 1,177 demonstration cells and 583 test cells in
12 grids. 332 discovery and 327 verification rows were retained by
groupwise disjoint splitting. All arms refuse ten tasks for lack of a
support-consistent hypothesis; one lacks a nonconstant disjoint split.
Zero complete ARC outputs are solved: this is a negative test of the
declared local relation representation, not evidence for ARC competence.

Eight new native tests and the eight earlier RCA tests pass; nine separate
adversarial controls reject corrupt checkpoint, stale revision, forged
proposal, replay (including reordered graph), invalid source token, wrong
scope, irreducible aliases, and contradictory confirmation. The first
synthetic pilot exercised the same policy with a persistence-export error;
the final run used native database persistence and additional structural
validation without retuning. Its unchanged pinned panel resumed after a
computer session interruption. [Results and pins](results.json).
