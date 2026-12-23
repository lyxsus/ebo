# Investigate an unknown world

An observation is not a rule. A rule is a hypothesis until another
observation supports its expected consequence.

Ebo's bounded research core separates five operations:

1. Reconstruct a visible component graph from a complete pixel partition,
   and record uncertain object associations.
2. Keep competing successor hypotheses with their evidence.
3. Rank actions by expected improvement to later observable predictions.
4. Compose supported translation rules into a bounded proposed plan.
5. Execute through an authorized host and record a contradictory result
   before replanning.

The current implementation supports small observable graph goals. If the
agent sees identical frames and actions but different outcomes, it must
retain the contradiction, rather than pretending it knows the hidden state.
The official public ARC-3 environment is external; the local adapter
supplies only observable frames and candidate actions.

## Run a small plan

```sh
target/release/ebo test integration/rca/tests.ebo
```

[Implementation and reproduction commands](https://github.com/lyxsus/ebo/tree/main/integration/rca).
The tests cover complete masks and RDF relations, object translation and
ambiguous identity, hypothesis refinement/refusal, Bayesian probe scoring,
and a composed path after a blocked predicted move.

Two observed translation laws may combine into a plan without the whole
path ever appearing in the learner's observations. Verification is still
a separate operation: a wall or changed context can falsify the proposed
next position. The event queries guide exploration but do not solve unknown
game goals by themselves.

[Read the engineering note](rca.html#notes) and
[see how evidence is represented](proofs.html). This is not an ARC-AGI
leaderboard entry or a demonstration of recursive self-improvement.

## One policy, different sources of evidence

The next development controller separates the investigation cycle from
its domain:

```txt
Task + hypotheses → choose legal experiment → observe
                          ↑                      ↓
             stop or propose again ← update / refute
```

A document reader, a simulated user interaction and an ARC-3 environment
provide observations through the same boundary. The native Ebo controller
evaluates alternative actions by their expected decision loss plus cost,
including the value of actions that unlock later evidence. It stops when
all surviving hypotheses imply the same answer, or explicitly refuses
when the available evidence and budget do not justify a decision.

The finite catalog is provided to the controller, not discovered by it;
the external host controls which observations are actually obtained.
The independent public-fixture checker can be run with the release CLI:

```sh
python3 integration/rca/investigation/verify_public.py \
  --ebo target/release/ebo \
  --engine integration/rca/investigation/engine.ebo \
  --out /tmp/ebo-public-investigation.json
```

[Shared controller and development adapters](https://github.com/lyxsus/ebo/tree/main/integration/rca/investigation).

The first verification used 320 public exact-reference trajectories and
82 domain episodes: 32 synthetic rule tasks plus two expected refusals,
eight simulated intent worlds plus a goal revision and refusal, and
38 admitted real ARC-3 game/seed observations (12 cases requiring complex
actions excluded). Each episode produced a linked RDF evidence graph;
all 194 observation receipts passed link and count checks. The ARC task
was to identify the first simple action causing a visible change, not
to solve the game's hidden objective.

## Acquire a new relational capability

```txt
raw observed RDF graph → discover contradiction → enumerate relations
                                    ↓
    independent receipts ← neural proposal ranker (native Ebo training)
                ↓
       verify → generated Ebo source + RDF capability + new weights
```

The [native acquisition experiment](https://github.com/lyxsus/ebo/tree/main/integration/rca/acquisition)
builds small RDF observation graphs, composes graph relations and trains an
80-parameter ranker within Ebobo. A separate exact checker refuses
unresolved proposals and admits only a scoped empirical capability after
disjoint evidence. A newly emitted Ebo module is executable by the CLI; the
certificate graph and optimizer checkpoint record the resulting revision.
The detector and ranker do not themselves grant permission to act.

```sh
target/release/ebo test integration/rca/acquisition/tests.ebo
target/release/ebo test integration/rca/acquisition-active-tests.ebo
```

The grammar is deliberately bounded, and a finite successful confirmation
is not a universal correctness proof. This qualifies the native cycle, not
an unrestricted self-improving investigator.

In the first measured native run, 7 of 10 held synthetic tasks were
fully correct for both the learned and fixed-order controller at the same
two-candidate budget. Online native training admitted seven scoped
capabilities and persisted 140 linked receipts. The public ARC diagnostic
(11 training tasks) produced no solved output, so this is engineering
qualification, not a demonstration of improved reasoning.
