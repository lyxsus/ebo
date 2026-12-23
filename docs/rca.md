# A bounded research core in Ebo

A system that receives an incomplete task must learn which observations
matter before it can choose a solution. The RCA development prototype
separates observation, hypothesis, probe choice, composition, and checking.
This is a small executable core, not an autonomous researcher with general
reasoning or an official ARC-AGI solver.

[Run the implementation](../integration/rca/README.md).

## Representation and authority

A visible scene supplies component masks and color, an explicitly uncertain
track correspondence, and spatial context. The Ebo program checks the full
disjoint pixel partition, reconstructs all colors and obtains adjacency.
Typed shape constructors create inert RDF observation, component and
adjacency proposals. Component masks reconstruct the exact raster; they are
stored as JSON-string literals. A relation points to two component resources.
The external host chooses the observation identity and remains responsible
for acquiring data and executing a permitted action.

Tracking assigns episode-scoped IDs by same-mask continuity and mutual
unique association preference. A plausible alternative prevents identity
commitment. It records unresolved alternatives rather than turning a
different shape into a claimed physical birth or death. The causal model
preserves incompatible successors and scores a refinement only with
unanimous prior support; a conflicting snapshot is not proof of a hidden
cause.

## Transfer, probe choice and composition

The policy learns a Bayesian mixture over observable context partitions
with independent Beta(1/2,1/2) binary effects. A query is a candidate later
observable action-effect pair. The acquisition objective is mean predictive
mutual information between a probe and these query outcomes: joint
probabilities integrate the partition posterior and shared Beta parameters.
It is not merely outcome entropy. A fixed tie policy can prefer novel
contexts within a budget.

The planner learns scoped translations from observed nonzero displacement
with at least three supports and two-thirds agreement. It tries direct
observed edges first; composition extends the frontier with qualified
translation rules. Every inferred edge remains a proposal. On a real
counterexample a local override records the falsification and the planner
reconsiders within the remaining budget. Nothing here proves that arbitrary
actions can be modeled as translations.

```sh
target/release/ebo test integration/rca/tests.ebo
target/release/ebo apply integration/rca/planning.ebo plan \
  '[{"direct":[],"rules":[{"action":"R","delta":[1,0]},{"action":"D","delta":[0,1]}]},[],[1,1],[3,2],["R","D"],2,2,true,4]'
```

The example produces a bounded path using both of the supplied translation
hypotheses. The actual simulator integration must observe after each action.
The conformance script acquires rules from prior position transitions rather
than inserting the expected rules, then compares actual generated plans.

## Boundaries of the first port

Policy and bounded planner are Ebo, but the official ARC3 SDK adapter,
pixel segmentation, observed signature admission and event/context
extraction are still Python. The Ebo tracker is a visual association
heuristic with explicit uncertainty, not latent causal identity. The
research protocol's statistical outcome is development evidence; not
proof of general usefulness, cross-domain transfer or official game
victory. Detailed independent Python parity scripts are linked above.
Keep the Python reference and executable evidence when changing the Ebo
core, so differences can be identified rather than concealed.

## Measured native parity

The first Mac-local port used the existing release CLI without a new
runtime build. Eight executable Ebo tests pass; duplicate or missing
pixel coverage and duplicate hypothesis families are rejected. The
private Python reference receipts were evaluated by Ebo:

- All 1,197 observed pixel partitions and their adjacency relations match.
  Twelve full RDF graphs are constructed and their component facts checked.
- 153 chronological or event-targeted tracking steps match (7,345 visual
  correspondences, 37 birth and 38 death hypotheses, 29 unresolved new
  associations).
- Across six admitted worlds, all 18 translation rules and 193 direct
  edges match. The two implementations agree on 181 bounded plan
  requests (104 initial) and two actual contradiction-driven replans.
- 4,971 held history observations across 50 game/seed pairs match;
  231 repeated keys, exact and refined forecasts 212 correct; this
  is parity for a negative hidden-state-learning result, not proof
  of a latent state learner.
- Full predictive-information scoring on 12 real public scene panels:
  462 candidate actions, 3,696 event probabilities; maximum binary64
  discrepancy 1.12e-16 and IG discrepancy 1.24e-16. Ebo fits the posterior
  from observed event records, not Python-produced probabilities.
- A live external SDK replay where native Ebo chooses and executes the
  plan independently reaches the same 12 of 27 previously unseen
  object-position goals as the Python reference, using the same actions.
  Targets are externally specified, not the hidden goals of ARC games.

- Ebo selected 40 live predictive-information probes across two public
  environments, with the official SDK executing each action. Every
  chosen action and observable event replayed. A typed RDF graph of
  the 52 observed native challenge transitions contains 51 corroborated
  predictions and one explicit refutation.
