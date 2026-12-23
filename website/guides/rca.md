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
