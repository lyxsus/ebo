# Bounded research core (RCA development v1.0)

This is an Ebo-language reference implementation of the independently
qualified research primitives. It is **not** a universal game solver, an
ARC-AGI score, automatic skill acquisition, or recursive self-improvement.
No runtime Rust changes are required.

```sh
target/release/ebo check integration/rca/tests.ebo
target/release/ebo test integration/rca/tests.ebo
```

| Module | Contract |
| --- | --- |
| world.ebo | Check disjoint complete pixel partition, reconstruct raster and adjacency, create inert RDF observation/component/relation graph |
| tracking.ebo | Scoped visual track assignment and uncertainty, explicit birth/death hypotheses, absence of a confident match is not proof of disappearance |
| hypotheses.ebo | Competing exact visible-state transitions, qualify prior-context refinement only with two unanimous observations, preserve unknown |
| probes.ebo | Bayesian Beta-Bernoulli partition posterior; expected predictive mutual information and selected action index |
| evidence.ebo | Typed RDF proposals for qualified hypotheses and corroborated/refuted observation receipts |
| planning.ebo | Learn supported translation primitives, compare exact lookup with bounded compositional BFS, verify and amend episode-local contradiction |

The official simulator still runs in the external Python adapter. The
adapter extracts visible components, their event labels and context keys,
and supplies observed positions and an admitted signature; it does not
expose source/hidden state to Ebo. Ebo checks the partition, assigns
visual identities, builds RDF, learns conditional rules from transition
receipts and makes bounded decisions. The Python tracker and planner
in the original research archives remain independent oracles.

## Research parity harness

The files below intentionally require the previously delivered local
research archives, whose private artifact paths are not a public
dependency. Extract the archives into sibling directories as
`arc3-active-v09-20261223`, `arc3-active-v09R-20261223`,
`arc3-active-v09F-20261224`, `arc3-world-v10-20261224` and
`arc3-world-v10F-20261224` (the last composition scripts/receipts are
under the world archive's replicated_composition folder). The original
public SDK downloaded game files are not included; acquire only listed
public games with the documented toolkit and verify their manifests.
Run the scripts in the reference directory's sibling layout using
Python 3.12 and the frozen reference requirements, no paid inference:

```sh
W=/absolute/path/to/arc3-world-v10-20261224
F=/absolute/path/to/arc3-world-v10F-20261224
P=/absolute/path/to/arc3-active-v09-20261223
python integration/rca/compare.py --ebo target/release/ebo \
  --reference "$W" --replication "$F" --output /tmp/rca-parity.json
python integration/rca/compare_tracking.py --ebo target/release/ebo \
  --reference "$W" --output /tmp/rca-tracking.json
python integration/rca/compare_hypotheses.py --ebo target/release/ebo \
  --reference "$W" --output /tmp/rca-hypotheses.json
python integration/rca/compare_probes.py --ebo target/release/ebo \
  --reference "$P" --full --output /tmp/rca-probes.json
python integration/rca/live.py --ebo target/release/ebo \
  --world-reference "$W" --probe-reference "$P" --output /tmp/rca-live.json
```

All programs require bounded local inputs, with no network access or
unrecorded lookahead. The official simulator is never an Ebo runtime
dependency. The current graph constructor is typed RDF proposals, not
persistent writes. Raw pixel masks are represented as JSON-string
literals in RDF to preserve exact positions; adjacency is actual RDF
relation resources with endpoints. The association scores are
heuristics, not proof of actual physical identity. Prediction and
information scores stay floating internally; portable output formats
them as round-trip decimal strings. The retained context/effect
representation is from v0.9; don't imply it is the full v1.0 causal
graph model. Model and planner scopes are narrow and separately tested.

See [technical note](../../docs/rca.md). See the public ARC3
[toolkit](https://docs.arcprize.org/tools/ARC-AGI-Toolkit/local-vs-online)
for local environment acquisition.

## Native relational acquisition

See [acquisition/README.md](acquisition/README.md) for the bounded native
graph → neural ranking → new relational program → independent confirmation
→ RDF capability and checkpoint cycle. The additional regression tests
also connect acquired hypotheses to the existing exact investigation engine.
