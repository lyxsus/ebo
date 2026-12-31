# Linked inference on the Ebo examples

The paired run covered the same 183 locally linkable entry files. Their
source hashes, binding IDs and call indices matched across runs. There
were 26,187 syntax occurrences. Imported definitions count once per linked
entry that includes them. Eight invalid fixtures and `queries/remote.ebo`
did not link locally in either run. The analysis inspected the programs
without executing their bodies.

This matched set includes two local transformer sources that differ from
the repository at `6b855f2`. The tracked tree has 182 locally linkable
programs. `transformers/qwen3-cached-4bit.ebo` was additional, and
`transformers/qwen3-affine.ebo` had local changes. Both sides used the
same contents. Their entry digests are listed below so that a fresh
checkout can be distinguished from this run.

A separate build from the staged sources inferred 1,704 of 2,220
schemes on the 182 tracked entries. Running that binary against the
183-entry workspace reproduced the full fourth-pass JSON byte for byte.

| File in `examples/transformers` | SHA-256 |
|---|---|
| `qwen3-cached-4bit.ebo` | `e0eca09b61edd41ad8eaca1cc9e240dcbcbe2a6ce5ef1fac8185ace5dfebf091` |
| `qwen3-affine.ebo` | `ef8d6117a173aeefa8f3728d3bab326ce38cbad90e2f26c4864c96b114934c23` |

| Evidence | Original | First pass | Second pass | Third pass | Fourth pass |
|---|---:|---:|---:|---:|---:|
| Inferred schemes | 118 | 857 | 1,147 | 1,309 | 1,710 |
| Unknown schemes | 2,138 | 1,399 | 1,109 | 947 | 546 |
| Calls with no known effect | 170 | 2,056 | 2,350 | 2,387 | 2,414 |
| Calls with possible effects and no unresolved sites | 39 | 411 | 469 | 519 | 527 |
| Calls with both possible and unresolved effects | 484 | 123 | 67 | 17 | 9 |
| Calls with only unresolved effects | 2,286 | 389 | 93 | 56 | 29 |

## Fourth pass

The fourth pass inferred **401 additional schemes** across 87 entries
and **971 additional call results** across 130 entries. All 1,309 previously
inferred bindings and 1,118 previously typed calls kept their inferred
status. We compared all 5,235 sites, including those that stayed unknown.
Of 163 entries with bindings, 66 now have schemes for every binding, up
from 38. Of 157 entries with calls, 64 now have types for every call, up
from ten. The remaining entry files still participate in the syntax and
linkage checks.

| Cumulative checkpoint | Inferred bindings | Typed calls | Unknown effects | Mixed effects |
|---|---:|---:|---:|---:|
| Third pass reproduced | 1,309 | 1,118 | 56 | 17 |
| Open records and selections | 1,322 | 1,122 | 56 | 17 |
| Invocation contexts | 1,322 | 1,122 | 35 | 10 |
| Type arguments, dependent shapes and query fields | 1,354 | 1,156 | 35 | 10 |
| Derivatives, matrix operations and parameter trees | 1,420 | 1,262 | 35 | 10 |
| Supplied inputs, RDF terms and closures | 1,516 | 1,366 | 29 | 9 |
| Finite alternatives, maps and key evidence | 1,557 | 1,439 | 29 | 9 |
| Isolated call results | 1,557 | 1,801 | 29 | 9 |
| Domain constraints, observations and explanations | 1,583 | 1,965 | 29 | 9 |
| Lexical frames and positional collections | 1,660 | 2,016 | 29 | 9 |
| Kind tests, numeric operators and iteration | 1,694 | 2,048 | 29 | 9 |
| Matrix factors, reductions and classification | 1,710 | 2,089 | 29 | 9 |

These are sequential measurements on the same corpus. The changes interact.
The [rules](semantic-rules.ebo) derive obligations and supply contracts.
Rust instantiates and solves them for each application. The
[query guide](semantic.md#editing-semantic-inference-in-ebo) shows how to
replay a derivation.

As a control, we ran the ordinary `analyze` and `analyze_types` entry
points with the before and after analyzers on the same sources. Each
mode agreed on all 2,256 binding kinds, 408 deferred checks, 17 host
calls and four diagnostics. The detailed mode also agreed on all 1,514
signature results, including failures. These gains apply to semantic
reflection. The control covers only these 183 entries.

### Ebo replay and repeatability

For each entry, we stripped the conclusions of all three Ebo theories
and reran the rules offline. The replay matched all 6,103 published
conclusions. No Ebo program body from the corpus ran during this check.

| Rule export | Matching conclusions | Entries with conclusions |
|---|---:|---:|
| `constraints()` | 4,783 | 147 |
| `propagation()` | 1,197 | 44 |
| `effectBindings()` | 123 | 8 |

These results compare the declarative derivations to the published
graph. They rely on the same linked premises and do not independently
validate the native solver. The propagation count includes reporting
subjects such as functions, blocks and calls. It therefore exceeds the
number of links on calls alone.

Two reflections of each linked entry also produced the same 521,116
triple rows in the same order. The test for nested captures originally
found a difference in the order of the premises. Reflection now visits
references in source order. The JSON audit separately sorts each
predicate's values so that fact comparisons are independent of order.

### How to read the gains

* In [columns.ebo](../examples/features/columns.ebo), `age` has scheme
  `((age: T0, ...R1)) -> T0`. The same field variable occurs in the
  input and result. The rule for `publications` also constrains the
  `paper` field to inputs accepted by `count`. The result distinguishes
  a pending path from a settled count.
* In [overview.ebo](../examples/names/overview.ebo), `calculate` has scheme
  `((add: (T0, T1) -> T2, ...R3), T0, T1) -> T2`. Calling it with a
  particular library object can identify the method. The declaration
  leaves the effect of a caller-supplied `add` open.
* In [shared-choice.ebo](../examples/neural/shared-choice.ebo), both
  `sharedSlope` and `freshSlope` have type `Float`. Multiple uses of
  one draw share a choice. A nested draw has a new binding. Specializing
  calls with known distributions clears eight unresolved effect summaries
  while the higher-order definitions still admit other arguments.
* In [causal.ebo](../examples/training/causal.ebo), `project` requires two
  compatible adapter matrices. The solver retains their positions through
  the outer list, optimizer state and derivative. With those actual inputs
  `test` has type `List(Float)`. The generic `loss(p)` still lacks enough
  evidence about the nested input. A separate CPU run returned four losses
  of approximately 1.97515, 0.07971, 1.99111 and 0.11560.

Of the 401 gains, 372 record a native result contract. Of the 2,089 typed
calls, 400 have a `localResult` from checking that call in its lexical
environment after the enclosing analysis failed. These local results
cannot settle the enclosing scheme. The graph also contains 25
`conditionalScheme` links on unknown bindings. They are excluded from
the 1,710 inferred schemes. Inferred schemes can have residual value
checks. For example, 277 inferred bindings carry a `deferredCheck`.

Eighteen previous signatures changed. Two `member` functions in
[names](../examples/names/shadow.ebo) now keep their heterogeneous list
positions. Four optimizer and proof signatures gained input constraints.
Twelve signatures retain a possible pending path in an observation or
count where the enclosing value is unavailable. These include
`employed` in [open.ebo](../examples/paths/open.ebo) and eight `n`
bindings in transformer examples.

### Dispatch and effects

The fourth pass resolved six more targets, giving 2,958 complete sets,
three open sets and 18 calls without an identified target. All 2,959
previous target links and all 186 callback links survived. The new graph
has 129 `callContext` edges including nested invocations. The Ebo rules
link 26 specialized callback contexts to the supplying argument. Contexts
without a matching enclosing frame cannot borrow a sibling's argument.

| Prior effect status | No known effect | Possible | Mixed | Unknown |
|---|---:|---:|---:|---:|
| No known effect | 2,387 | 0 | 0 | 0 |
| Possible | 0 | 519 | 0 | 0 |
| Mixed | 1 | 7 | 9 | 0 |
| Unknown | 26 | 1 | 0 | 29 |

Call links to unresolved sites fell from 102 to 56. Possible-effect links
changed from 638 to 631. The two changes in positive evidence matter.

* In [certain.ebo](../examples/queries/certain.ebo), five calls lost the
  possible remote request at call 76. In [review.ebo](../examples/ui/review.ebo),
  three lost the request at call 31. The specialized query sources are
  local snapshots, including one updated with `remove`. Seven calls
  still carry the original file read. Call 76 itself consumes a supplied
  snapshot inside `map` and now has `NoKnownEffect`. The generic
  `qualifies(s)` query stays open.
* In [team.ebo](../examples/paths/team.ebo), `Employee(id: ::cy, name: "Cy")`
  resolves to the `propose` operation. Its result type is `Graph` and it
  gains one possible effect. A lexically shadowed name does not qualify.

The remaining 29 wholly unknown calls all have `effectParameter` evidence.
A parameter can be the receiver of a computed member, or a callback
reached through another function. For example, the program supplies no
implementation of `net` in
[adapter-feedback.ebo](../examples/transformers/adapter-feedback.ebo).
The effects of `net::prepare` and the resulting `scores` method propagate
to nine wholly unknown calls and two mixed calls. The other seven mixed
calls include unresolved runtime values and the generic query source.
Ten entries still have at least one unresolved effect site, down from 15.
`NoKnownEffect` means the analysis found no modeled effect in that context.

### Remaining type uncertainty

| First blocker on an unknown binding | Count |
|---|---:|
| Supplied weights, configuration or tokens | 124 |
| Operation or expression outside the supported fragment | 187 |
| Unresolved operand, shape, index or dependency | 177 |
| Other failures including incompatible types and unsupported annotations | 58 |

A binding can have more than one blocker. The first error accounts for
each binding once. There are 65 first failures on `weights`, 55 on
`config` and four on `tokens`. Across all dependencies, 175 bindings
rely on supplied inputs, including 23 whose successful result type is
known anyway. Guessing an input schema would hide these distinctions.
The largest remaining unsupported expression group is 17 lookups.

Of 2,979 calls, 890 still have no inferred result. The graph separates
constructor types, actual dimensions and residual obligations. Across
all subjects it records 712 resolved size constraints and 775 unresolved
ones. These counts are independent of the binding totals. The dependent
fragment is bounded and does not prove arbitrary program equivalence
or successful execution.

## Third pass

All 1,147 previous signatures, 638 possible-effect links, 2,947 target
links and 182 callback links survived. The final graph added
12 target links and four callback links. The number of links from calls
to unresolved effect sites fell from 212 to 102. Of the 162 new schemes,
154 use a native contract and eight come from checking numeric lists
against dense annotations. These schemes describe successful return
types. Dimensions, runtime checks and execution success remain separate.

| Change | New schemes | Unknown schemes | Wholly unknown effects | Mixed effects |
|---|---:|---:|---:|---:|
| Native result and callback contracts | 78 | 1,031 | 86 | 24 |
| Operators, query answers, relationships and handlers | 34 | 997 | 71 | 24 |
| Observations, dense annotations and partial calls | 17 | 980 | 67 | 24 |
| Arity constraints, returned functions and finite choices | 18 | 962 | 59 | 24 |
| Checked graph outputs and literal tensor dtypes | 6 | 956 | 56 | 24 |
| Tensor operations, candidate results and scoring callbacks | 9 | 947 | 56 | 17 |

In [execute.ebo](../examples/compiler/execute.ebo), `answer(execute(pair, one))`
has type `Bool`. The plan behind `answer(execute(support, ctx))` requests
witnesses and gives `Int`. The rule follows immutable aliases. A computed
option leaves the answer unresolved. In [fit.ebo](../examples/training/fit.ebo),
the two-argument form of `adamw` constrains the state to `Optimizer`.
The one-argument constructor accepts different parameter structures.

In [shared-choice.ebo](../examples/neural/shared-choice.ebo), the inline
callback in `freshSlope` draws from a literal distribution through an alias.
Its two possible callees are known even though selection is dynamic.
In `first(d)` the caller supplies the distribution, so the call stays open.
The analyzer also follows explicit handlers of `caseOf` and the scorer of
`keyedScores`. The child engine of `invokeGraph` denies external reads and
has no observation session. Arguments are still evaluated by the parent.

### Remaining uncertainty

Of 947 unknown schemes, 694 first encounter an unsupported expression.
The largest groups are computed lookups (84), `unique` (56), `count` (29)
and `sum` (25). These counts describe the first blocker for each binding,
including dependencies. For example, the decoder reads settings through
`cfg::("head_dim")` without declaring the structure of `cfg`. Knowing that
`count` returns an integer also leaves the domain of `count(xs)` unresolved.
Further progress requires tracking fields, traversal cardinalities and
overloaded input constraints across calls.

The 56 wholly unknown calls comprise 31 that inherit uncertainty, 11
caller-supplied functions, nine computed members, two other runtime
values, two opaque `candidates` calls and one unresolved feature projection.
`candidates` can force module members. Dispatch across all calls has
2,952 complete sets, three open sets and 24 without an identified target.
The 17 mixed calls retain both possible effects and unresolved sites.
`NoKnownEffect` is a static summary, never a guarantee of purity.

## Migration to declarative Ebo rules

The [embedded Ebo module](semantic-rules.ebo) supplies native contracts
and positive propagation clauses. See the [editing and replay guide](semantic.md#editing-semantic-inference-in-ebo).
The migration repeated the second pass on matching entry digests and all
5,235 binding and call IDs. No signature, type status, target status,
target candidate, callback candidate, effect status, possible effect or
unresolved effect site changed. The solver now records the dependency on
`project` for 31 schemes. At 34 sites it now names the operation that
could not resolve or accept its input.

This comparison tests preservation of the previous results. It does not
establish that the native contracts describe every runtime behavior.

## Second pass

The first pass audit reproduced byte for byte before changing the solver.
Matching by entry path, source digest and site ID gave 2,256 bindings and
2,979 calls on each side. All 857 existing signatures were unchanged.
All 636 previously recorded links from calls to possible effect sites survived.

### Type schemes

Of 290 new schemes, 245 record a native successful-result contract. The
other 45 use structural evidence alone. The first blockers resolved include
50 rule sites, 34 index expressions and 14 sites blocked by `atLeast`.
A blocker can occur inside a referenced function, so several callers can
benefit from a single change.

* [shortlist.ebo](../examples/queries/shortlist.ebo) now gives
  `enough(p,n)` the scheme `(Term, Int) -> Pattern`. The linked pattern
  constrains the captured term. The runtime threshold requires an integer.
  Positivity and column membership still require value checks.
* [compiler.ebo](../examples/logic/compiler.ebo) uses triple templates
  containing both IRIs and logical variables. The scheme for `wire` is
  `(RulePart, RulePart) -> Clause`. Here `RulePart` denotes either an IRI
  or a bare logical variable, matching the rule evaluator.
* [products.ebo](../examples/scopes/products.ebo) projects `tagged::{x,y}`
  to `(x: Int, y: Int)`. Projecting a module instead selects a namespace.
* Dense types retain their element dtype through operations such as
  reshape. `DenseTensor(Float64)` leaves dimensions and axis constraints
  to the written syntax and runtime checks.

Of the 1,109 unknown schemes, 843 first encounter unsupported constructs.
The leading blockers include lookups (74), `unique` (56), binary expressions
(41), `count` (29) and unresolved tensor inputs (29). In particular, a
traversal can yield a scalar, a list, a projected record or an unresolved
path. A single fixed result type for `unique` would hide this distinction.

### Effects and dispatch

| Source of wholly unknown effects | First pass | Second pass |
|---|---:|---:|
| Direct opaque operation | 223 | 13 |
| Dynamic dispatch marker without an opaque marker | 41 | 35 |
| Inherited uncertainty | 125 | 45 |

Of 389 unknown calls, 294 moved to `NoKnownEffect`, two to `Possible` and
93 remained unknown. Both new positive sites occur in
[fetch.ebo](../examples/scopes/fetch.ebo). The request and its enclosing
conversion share the same potential HTTP operation. No request was sent.
Of 123 open effect sets, 56 kept their possible effects and lost the
unresolved sites. The other 67 remain open.

The analysis now follows deferred derivative and memoization callbacks
when invoked, checks both functions in training comparisons, and follows
the selected functions in closed feature projections. Six previously
unknown targets resolved to callable constructors. Dispatch totals are
2,939 resolved, eight open and 32 unknown. Unmodeled operations still
include graph invocation and computed case handlers.

### Native reasoning experiment

Run [semantic-reasoning.ebo](semantic-reasoning.ebo) to isolate the
contribution of the ontology and rules. The input excludes all effect
summaries and explicit type assertions. The two-rule control derives two
read facts. Adding the call rule gives four. The RDFS range rule
classifies existing scheme objects. See the [guide](semantic.md#what-the-native-reasoner-can-infer)
for scope. The corpus counts above measure linked reflection independently
of this demonstration.

## First pass

### Why schemes were missing

The original solver stopped on a construct outside its supported fragment
in 1,985 of 2,138 failures. The first recorded blockers included patterns
(124), lookups (109), binary expressions (100), local blocks (100), rule
calls (97) and indexing (75). Each failure could hide further blockers.

Linked reflection now follows more expression forms and uses known return
types of resolved native operations. All 118 prior signatures stayed the
same. Of the 739 gains, 438 record a native result contract and 301 do
not. The result contract is conditional on successful execution. For
example, `ctx` in [contract.ebo](../examples/compiler/contract.ebo) has
type `Snapshot` and retains the possible file read in its argument.
In [library.ebo](../examples/queries/library.ebo), the capture in
`interests(p)` constrains the parameter to an RDF term. The inferred
signature is `(Term) -> Pattern`.

Of the remaining 1,399 unknowns, 1,173 still hit unsupported cases,
including lookups (57), unique (56), rule (50), indexing (44) and
binary expressions (41). Parameter constraints, overloads and structured
results can require more evidence than the outer result type provides.
The added rules apply to semantic reflection. The ordinary checker and
its acceptance criteria are unchanged.

### Why effects were unknown

The original analysis treated most native operations as opaque even with
a resolved target. Among the 2,286 unknown calls, 1,547 carried a direct
opaque marker, 41 more carried a dynamic dispatch reason and 698 inherited
uncertainty. The same classification now gives 223, 41 and 125.

Of those original 2,286 calls, 1,886 now have no known effect, nine have
possible effects, two have both possible and unresolved effects, and 389
remain unknown. Another 363 previously open calls retained their possible
effects and lost their unresolved sites. No prior possible effect edge
disappeared. These are coverage checks. They cannot establish purity or
prove that every inferred signature matches runtime behavior.

First pass dispatch had 2,933 resolved calls, eight open candidate sets and 38
unknown targets. Native contracts describe what a resolved operation can
do, including invoking a callback. They do not settle which function a
caller might supply. See the [query guide](semantic.md) for the evidence
available at each site.

## Repeat the census

Run from the Ebo repository root. Set a separate output path for each
revision. The JSON groups entry hashes and site evidence by relative path.

```sh
EBO_SEMANTIC_AUDIT=/tmp/ebo-sites.json cargo test -p ebo-runtime \
  --test semantic_graph all_source_nodes_have_exact_spans_and_closed_local_edges \
  -- --nocapture
```

Set `EBO_SEMANTIC_REPLAY=1` on the same command to check each entry
against all three Ebo theories. The [replay](../crates/ebo-runtime/tests/semantic_graph/replay.rs)
reads the predicates from the rule heads, removes their conclusions,
then calls `explainConstraints`, `explain` and `explainBindings` offline.
Only reconstructed conclusions can feed a later stage. Effect propagation
also visits intermediate expressions, so its comparison uses the same
subjects on which reflection publishes an effect status. The native
solver still supplies lexical facts and specializes call contexts.

Save the two results as `/tmp/ebo-before.json` and `/tmp/ebo-after.json`.
The [comparison script](../scripts/compare_semantic.py) checks source
digests, site IDs, binding names and consistency of the status evidence
before counting transitions. Use `--details` to review every added or
removed signature, target, callback, possible effect and unresolved origin.
The audit records entry file digests. Keep imports fixed too when
comparing revisions.

```sh
python3 scripts/compare_semantic.py /tmp/ebo-before.json /tmp/ebo-after.json --details
cargo test -p ebo-runtime --test semantic_graph --test semantic_inference
```

The focused suite includes successful and contradictory examples,
interpreter comparisons, and rule replay after deleting conclusions.
Removing the Ebo premise for the enclosing argument from a two-caller
control removes both `callbackBinding` conclusions. The remaining
evidence still identifies the shared formal parameter. The audit itself
does not execute the 183 programs or test the truth of every inferred
scheme.
