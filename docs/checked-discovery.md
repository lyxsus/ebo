# Discover and check a representation

A summary that answers a question today can fail after one deletion. M10
makes the edit policy an input, synthesizes a summary for a small consumer,
and produces either a certificate, a counterexample or a residual. A
successful search grants no capabilities. No optimizer switches on globally.

Build in the Ebo checkout with `cargo build --locked`. These examples
need no model, network, Python runtime or external service.

```sh
bin=target/debug/ebo
$bin run --checked --select separated examples/compiler/observations.ebo
$bin run --checked --select rechecked examples/compiler/observations.ebo
$bin run --checked --select plan examples/compiler/rank.ebo
$bin run --checked --select partial examples/compiler/contract.ebo
$bin run --checked --select summary examples/neural/shared-choice.ebo
$bin run --checked --select summary examples/neural/attention.ebo
$bin run --checked --select comparison examples/neural/top-two.ebo
```

By default the terminal shows the result, separating edit or fallback.
Add `--json` for complete matrices, counterexamples and replay policies.
For example, `--select partial` shows 256 correct predictions and 39 inputs
that still require the original query. A discovery report is data.
The evaluator accepts only a live count plan in `runPlan`, `expectPlan` and `distinguish`.
The other searches audit proposals without changing ordinary evaluation.

## What will the caller do next?

From [the count example](../examples/compiler/observations.ebo), with
`keys = [west, lab, east, north]` in the declared default vocabulary.

```text
employers(g) = count(objects(g, bo, employer)) <= 1.
editable = discover(employers, keys, view: "owlSameAs",
                    sameAs: [[west, lab]], edits: "mutable").
one = graph { bo employer west. }.
both = graph { bo { employer west, lab }. }.
separated = distinguish(editable, one, both).
dropWest = [["remove", west]].
rechecked = [runPlan(editable, one, dropWest), runPlan(editable, both, dropWest)].
```

Before the edit both graphs entail two names. Remove `west` from their
assertions. The first graph now has no employer. The second still asserts
`lab`, which entails `west` as well. The two answers are `[true, false]`.
A deletion against the materialized closure would have lost this distinction.
[Replacement](../examples/compiler/replacement.ebo) compares a handwritten
insertion witness with the shortest edit that `distinguish` finds itself.

| Observation | Snapshot | Insertions | Insertions and deletions |
| --- | --- | --- | --- |
| Asserted | 2 / 1 / 1 | 6 / 3 / 5 | 16 / 4 / 15 |
| Either alias entails both | 2 / 1 / 1 | 4 / 2 / 3 | 16 / 4 / 15 |
| Alias class counted once | 2 / 1 / 1 | 5 / 3 / 4 | 16 / 4 / 15 |

The numbers in each cell give reachable deterministic states, bits for a
fixed-width state ID, then exact scalar coordinates for arbitrary normalized
mixtures under a linear encoder. A scalar can be an exact rational of
unbounded bit length. The number of coordinates does not predict wire bytes.

- The consumer must be a resolved unary function comparing `count(s)`
  or `count(objects(g, subject, predicate))` with a numeric literal.
  Only fixed IRI subjects and predicates are accepted. Builtin shadowing,
  additional contracts and unsupported consumers produce a `C001` diagnostic.
  The reference interpreter evaluates the predicate once per cardinality.
- Provide one to six distinct IRIs. `edits` is required and is one of
  `"snapshot"`, `"insert"` or `"mutable"`. An update is an ordered pair
  `["add", iri]` or `["remove", iri]`. Set updates are idempotent.
  Supply a list of asserted keys, or for the graph consumer a default graph
  containing just this relation. Unknown keys and forbidden edits fail.
- `view` defaults to `"asserted"`. `"owlSameAs"` implements the object
  substitution fragment of OWL RL on a fixed list of IRI equivalences.
  `"alias"` observes one representative per equivalence class. Both use
  transitive closure and keep distinct assertion bits. The subject and
  predicate are fixed. Other ontology axioms, editable aliases, source
  occurrences and full SHACL reports are outside the certificate.
- `budget` limits nonconstant independent rows, default 64. On exhaustion
  `runPlan` keeps the assertions, performs the same authorized edit algebra
  in memory and applies the original cardinality test. `distinguish`
  returns a residual. It never declares equivalence from a failed search.

### Run the affine decoder

```text
expected = expectPlan(editable, [[one, 1/3], [both, 2/3]], dropWest).
```

The result is exactly `1/3`. Each component has an assertion list or graph
and a nonnegative rational weight. Supply 1..256 entries summing to one
and at most 256 common edits. The evaluator encodes the distribution once,
updates its linear coordinates for each edit, then decodes the probability.
The residual path applies the edits directly to each component. Neither
path infers independence from marginal probabilities.

### When the two sizes diverge

[Rank](../examples/compiler/rank.ebo) changes the question to exactly
three materialized names. The alias groups have sizes 3, 2 and 1. Let
`A`, `B` and `C` indicate whether each group contains an assertion. The
predicate accepts either the first group alone or the last two together.

```text
A(1-B)(1-C) + (1-A)BC = A - AB - AC + BC
```

The three-way term cancels. Substituting a public edit into a polynomial
cannot introduce a third group. Of 64 assertion monomials, 21 touch all
three groups, since there are `7 × 3 × 1` choices of nonempty subsets.
That leaves at most 43, including the constant. The checked minor has
rank 43, giving exactly **42 linear coordinates** for mixtures.

The deterministic code still has **64 states**. Every assertion can be
isolated by public edits. Clear the other assertions in its group and
set the other groups so toggling this assertion changes the answer.
For a member of A, clear B and C. For a member of B or C, clear A and
activate the other small group.

The two example mixtures have identical probabilities for every individual
assertion. One always has exactly three materialized names. The other
never does. Removing `f` changes these probabilities to `1/2` and `0`.

### How to replay the certificate

The [Rust implementation](../crates/ebo-runtime/src/discovery/counts.rs)
represents observations as multilinear polynomials. Column `j` names a
monomial over the assertions whose bits occur in `j`. The constant has mask
zero. A limit of six IRIs bounds the dense coefficient vector at 64 terms.
It builds the predicate by dynamic programming on alias groups and count.
An edit substitutes zero or one for a variable. The implementation closes a
rational basis under these substitutions breadth first, retaining the original
observations alongside their elimination coefficients.

1. Evaluate each `linear.basis` row on a mask by summing the coefficients
   whose monomial masks are subsets. The first result is always one.
2. Check each other row against its `origins` edit word and the original
   consumer. The disclosed `minor` gives independent coefficient columns.
3. Multiply by `decoder` for the observation and `updates[i]` for the
   next coordinates after `operations[i]`. Recheck those equalities as
   polynomial identities. They also hold after averaging over mixtures.
4. For deterministic inputs, drop the constant and look up `classes.code`.
   The transition table acts on these class IDs. Equal residual functions
   share a branch while building the classes. If two masks differ,
   `distinguish` returns the first separating origin. Any skipped row was
   a combination of rows at most as deep, so no shorter word can separate
   them. An empty edit list means the current answers already differ.

[The independent comparison](../conformance/compare_discovery.py) enumerates
the four-key reference domain and checks every update as well as the M4
materialized and canonical views. [The Rust tests](../crates/ebo-runtime/tests/discovery.rs)
search the graph of pairs directly for a shortest word.

## What does a reviewer query reveal?

[contract.ebo](../examples/compiler/contract.ebo) passes a linked pattern,
snapshot and selected public key to `discoverQuery`. The finite profile
accepts positive leaves without promises, joins, union and projection under
`none` or `subclass`. Select a key present on the maximal graph. The audit
caps the graph at 128 distinct assertions and the reachable support at eight
assertion bits. It follows alternative rule firings and keeps occurrence
origins on each triple. All other triples and the inference profile stay fixed.
The report lists the exact bit order and source revision.

The finite reference rebuilds all subsets of those assertions. It checks
monotonicity on every one-bit extension. The learner sees only Boolean
answers to the masks it requests. It tries the greatest undecided mask
first and removes bits from low to high after a positive answer. The
question budget limits that learner, independently of the exhaustive audit.

| Questions | Correct predictions | Unresolved by the evidence |
| ---: | ---: | ---: |
| 15 | 256 / 256 | 39 |
| 20 | 256 / 256 | 0 |

Each positive mask establishes its supersets and each negative mask rules
out its subsets. The two minimal positives and eight maximal negatives
cover every mask after 20 questions. A learner with 15 questions still
needs the original query on the 39 unresolved masks. The reference checks
seven accepting masks. Two further checks expose the observation boundary.

- Joining the projected pattern to itself preserves membership. On mask
  255 it gives four private assignments instead of two.
- Set each fact probability independently to one half. The exact probability
  is 7/256. A clipped sum of ReLU conjunctions from the minimal positives
  gives zero. Boolean agreement supplies no derivative guarantee.

### Which facts should the client request?

`rounds: [1, 2, 8]` asks for three separate policies. In this example they
cost 8, 7/2 and 261/128 reads on average. All cost eight in the worst case.
The search assumes independent fair bits, unit read cost and a fixed graph.
Dynamic programming minimizes total reads across compatible masks. A node
identifies known positions, their values and the remaining round count.
Read its batch simultaneously and repeat until a Boolean leaf. The verifier
replays every path against direct answers. No remote host is contacted.
A separate [test](../crates/ebo-runtime/src/discovery/protocol.rs)
tries every legal nonempty batch without pruning on three-bit inputs.
The two optimizers agree on cost or impossibility across 256 truth tables,
eight read masks and three round bounds.

- `readable` is a bit mask of legal reads for this model. An impossible
  request includes two indistinguishable masks with different answers.
- `budget` limits candidate batches per round bound, default 1,000,000.
  Exhaustion returns a residual. Up to eight round bounds in 1..8 are allowed.
  `questions` defaults to 256 and only controls the separate learner.
- `checkCut` checks proposed erasure on up to 256 feasible
  `[left, right, answer]` rows. For correlated equal bits each sender can
  omit its bit if the other sends. Omitting both loses the answer.
- `checkRetry(pendingPossible, atomicReceipt)` models a non-idempotent
  increment, an empty status lookup and one successful retry. The lookup
  cannot distinguish a lost original from a delayed one. A stable intent
  with atomic completion prevents double application in this finite model.
  It proves no liveness property.

## What can a neural message omit?

### Shared draws

`discoverChoice(twice, 2)` follows the resolved curried consumer
`twice(f)(x) = f(f(x))`. It accepts one to 16 nested uses of the same
finite function on two to four symbols. Output zero follows by normalization.
The function budget defaults to 256. The search enumerates deterministic
functions and extends the one-call basis with the requested outcome rows.
It never reads the example's `extra` declaration.

In [shared-choice.ebo](../examples/neural/shared-choice.ebo), one
additional row `[0,0,0,1]` suffices. A null direction of the old basis
supplies two mixtures with equal one-call marginals and different
two-call answers. The dimensions rise from 2 to 3, 6 to 12 and 12 to 24
for alphabets of 2, 3 and 4. The decoder covers arbitrary normalized
mixtures over each alphabet and excludes independent resampling.

### Pooled attention

[attention.ebo](../examples/neural/attention.ebo) identifies the consumer
by the resolved expression `dot(map(exp,s),v) / sum(map(exp,s))`. The search
receives the local mean `m`, means `p` and `q` after appending a unit-weight
token of value zero or one, and constants zero and one. These probes and a
two-coordinate message are supplied priors. The normalizer is absent from
the feature grammar.

`depth` counts binary arithmetic operations per feature, at most three.
`budget` defaults to 20,000 candidate expressions. The enumerator keeps
one expression per behavior on six singletons and their 36 ordered pairs.
It tries arithmetic, min, max and either projection for each scalar merge,
then one arithmetic operation as decoder. A short search may miss a
valid encoding. Depth two returns a residual on this example.

The separate checker writes `N = sum(w*v)` and `Z = sum(w)` with positive
weights. Substitute `p = N/(Z+1)` and `q = (N+1)/(Z+1)`. Check intermediate
division guards and polynomial identities. The discovered coordinates
reduce to `N` and `Z` up to a common nonzero scale. They add over disjoint
pools and their ratio returns the mean. The report includes a collision
for a mean-only message. The token IDs in `meanOnlyCollision` index
`search.tokens`, an array of `[weight, value]` pairs. The checker prefers
a positive common scale when both signs have proofs. An implementation can carry the mean and one
extra scalar per nonempty pool.

This certificate covers exact forward means for one fixed head and query.
It excludes finite precision, altered masks, overlap, backward state, empty
pools and changed queries. Use the [M8 numerical contracts](neural.md)
before using a physical kernel. No probe is sent during ordinary execution.

### Top two

[top-two.ebo](../examples/neural/top-two.ebo) passes the actual shards to
`discoverTop`. The two alternatives have identical scores and local means
yet produce global means 1/2 and 0. Every repair that adds only score
information fails on this pair.

The search tries 36 layouts, retaining zero to two leading items and
subsets of global ordinal, score and value. A second grammar permits
requesting winning values by ordinal. The independent order argument
requires every discarded item to have two better local items under the
same stable ordering. The two surviving layouts are frozen before checking
1,093 allocations of zero through six items to three shards, including
ties and empty shards. With fewer than two total items the ordinary
consumer reports insufficient input. The audit checks that the merger
also returns too few items to decode. The independent comparison reconstructs
the selected packet formats, tries all six receive orders for each allocation
and recomputes the byte totals.

| Protocol | Modeled bytes over these allocations |
| --- | ---: |
| Send every item | 144,360 |
| Send two local winners with values | 115,992 |
| Send keys and scores, then request winning values | 112,224 |

This fixed-width model uses eight bytes per field including each requested
ordinal and returned value. It excludes framing, routing, latency and sender
storage. The two-round protocol requires a stable mapping back to the same
input revision. The search limit is `budget: 36` by default. The two input
alternatives must each contain two or more items. Total input is bounded
at 4,096 items. General message synthesis remains open.

## Compare a pinned operation with TransDisco

The [G30 workbench](https://app.notion.com/p/43bdd1ceb9408131b898d6269a467c42)
has a pure reference operation for a synthetic ordinary lot. Its Python
`calculate` evaluates an exact algebra program and checks the result against
a compiled fixed-weight network. The [Ebo expression](../examples/compiler/footprint.ebo)
quotes the same forward computation as an inert function.

```text
footprint(area: Int, cap: Int) = if(2 * area <= 5 * cap, 2 * area / 5, cap).
portable = encode(footprint).
```

The [host pin](../examples/compiler/footprint.json) fixes the expression
bytes by SHA-256, the reference revision and its Ebo gitlink at M9
(`284f087`). The Rust reader supplies only exact scalar evaluation. Both
inputs are whole square metres in 1..99,999 and the result is a rational in
square metres. The reference exposes no backward operator. The comparison
refuses gradient requests, other units, changed revisions, invalid domains
and extra fields. It never loads a model, evaluates a research proposal,
writes the parent repository or changes the reference implementation.

To try a local transcript from the Ebo root, run the following commands.

```sh
cargo build --locked
python3 - <<'PY'
import json
from pathlib import Path
pin = json.loads(Path("examples/compiler/footprint.json").read_text())
cases = [{"inputs": [624, 250], "output": "1248/5"}]
Path("target/claims.json").write_text(json.dumps({"contract": pin, "cases": cases}))
PY
target/debug/ebo data exchange compare examples/compiler/footprint.json \
    target/claims.json examples/compiler/footprint.ebo
```

`compare` takes 1..256 distinct input tuples and canonical rational strings.
Each file is bounded at 1 MiB. The exit code is 0 on agreement, 1 on a
well-formed mismatch and 2 on invalid input. For a mismatch, try `"250"`
in place of `"1248/5"`. The report includes the transcript digest and each
reduction step. The pin checks which operation the transcript claims.
Authenticating its producer requires a separate trusted channel.

To compare the actual implementation, use the TransDisco checkout
containing the pinned commit and its Python environment. Adjust the paths
for a separate checkout. The optional `--baseline` accepts a previously
built binary from the pinned revision and separately invokes the
portable graph with it. This historical receiver uses the original
vocabulary. The adapter obtains its prefix from the gitlink at the
pinned commit and translates the emitted fixture's vocabulary IRIs
for that receiver alone. It checks that the translation reverses
byte for byte. The current runtime always uses the Ebo vocabulary.

```sh
../.venv/bin/python -I -B conformance/compare_adapter.py target/debug/ebo ..
```

The [comparison](../conformance/compare_adapter.py) checks the parent
gitlink and imported project files against the recorded revision before
calling the original operation on 52 inputs. One deliberate altered claim
must be detected. This is a local compatibility check. TransDisco retains
its research protocols, identifiers, measurements and implementation.
Ebo owns the typed expression, interpreter and comparison format.
