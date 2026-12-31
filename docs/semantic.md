# Querying a linked Ebo program

Use `reflect(src, semantic: true)` to inspect the whole linked program as RDF.
This includes private definitions, comments and the full source of linked Ebo
files. Treat the result like the source when sharing it.

This example returns true. Only the lambda in `outer` captures its enclosing
parameter. The lambda in `shadow` introduces a new binding for the same name.

```ebo
...std::prelude.
...std::logic::prelude.
...std::rdf::prelude.
{ map, count, rowRecords } = std::collections.
e:: = <urn:ebo:semantic:v1:>.

pub outer(x) = map(y => x + y, [1]).
pub shadow(x) = map(x => x + 1, [2]).

g = snapshot(reflect(src, semantic: true)).
captures = match(g, pattern(?fn, ?param) { ?fn e::captures ?param. }).
result = count(rowRecords(captures)) == 1.
```

From Rust, use `ebo_runtime::static_check::semantic_graph(&program)` for the
same graph as Ebo. The lower-level `program.semantic_graph([])` exports
linker facts alone. Both paths inspect a linked program without invoking
the functions being inspected.

## Reading the graph

The [RDFS vocabulary](semantic.ebo) uses `e:` for `urn:ebo:semantic:v1:` and
`s:` for `urn:ebo:syntax:`. The schema is separate from the instance graph.
Query the emitted properties directly unless the consumer enables inference.

The Ebo module declares a named `graph ontology` at
`urn:ebo:semantic:v1:ontology`. Its classes use `as rdfs::Class` to preserve
RDFS semantics. Properties with both a domain and a range use Ebo's arrow
syntax. One-sided constraints leave the other side unspecified.

Save this query beside `semantic.ebo`. It finds the two properties from
`Program` to `Resource`, namely `entry` and `resource`.

```ebo
...std::prelude.
...std::logic::prelude.
...std::rdf::prelude.
{ count, rowRecords } = std::collections.
e:: = <urn:ebo:semantic:v1:>.
rdfs:: = <http://www.w3.org/2000/01/rdf-schema#>.

schemaGraph = selectGraph(dataset(src::semantic), e::ontology).
hits = match(snapshot(schemaGraph), pattern(?p) {
    ?p { rdfs::domain e::Program; rdfs::range e::Resource }.
}).
result = count(rowRecords(hits)) == 2.
```

* Start at an instance of `e:Program`. Follow `e:entry` to its main module or
  `e:resource` to every linked file. A source module holds `e:source`,
  `e:digest`, its resolution profile and whether only its data or syntax was
  requested. Archives and foreign RDF have typed identities and digests.
  Their bytes remain external. Each `e:importSite` gives the UTF-8 byte
  offset, length and linked destination, including destructured imports.
* For each source, follow `s:child` in ascending global preorder `s:index`.
  Every parser node has `s:kind`, `e:inFile`, a half-open UTF-8 byte span
  `[e:start, e:end)` and its linker scope. Blocks have a parent scope.
  This general representation also covers syntax without a specialized role.
  `s:text` summarizes direct tokens. Slice the source for exact spelling.
* Follow `e:declares` or `e:exports` to linker bindings. Each carries its
  name and class. `e:declaration` links back to the statement. Aliases can
  have multiple targets. Written type constraints remain syntax nodes.
  `e:returns` and `e:valueType` are optional static checker estimates.
* A reference has `e:resolution`. `Lexical` points via `s:target` to the
  defining occurrence, including a parameter, generator or lambda. `Standard`
  points to a library IRI. `MemberPath` also carries `s:member`. `RdfTerm`
  uses `s:iri`. `External` and `Unresolved` indicate gaps in static resolution.
  A computed lookup retains its `e:key` expression and `e:computedKey`.
* A call links to its callee expression and arguments. Sort arguments by
  `s:index`. `e:calleeBinding` is the statically identified operand, which
  may itself be a function parameter. The nearest definition or lambda
  records direct `e:uses` and lexical `e:captures`. `e:hostOperation` marks
  a recognized host reference. Neither use nor a reference proves execution,
  grants permission or enumerates every possible indirect effect.
* Operators, branches, comprehensions and RDF statements have role edges
  such as `e:left`, `e:condition`, `e:iterable` and `e:predicate`.
  These describe structure. Source order alone cannot establish evaluation
  order for deferred values or conditional branches.

Node identifiers are scoped to a linked snapshot. Their prefix incorporates
source digests, locations, profiles and import wiring. Re-linking at another
location can change identifiers. Do not join different snapshots by index.

## Editing semantic inference in Ebo

[semantic-rules.ebo](semantic-rules.ebo) is the source of native contracts
and rules for linked reflection. [semantic.ebo](semantic.ebo)
declares their vocabulary. The runtime embeds the module at build time,
links it offline and reads its exports once per process. Rebuild the CLI
after editing the module. An inspected program cannot replace these rules.

From the repository root, use the binary from that build for the examples.
A separately installed `ebo` can embed different rules even when the
package version matches. For a query saved as `docs/example.ebo`, run

```sh
cargo build -p ebo-cli --bin ebo
./target/debug/ebo run --offline --select result docs/example.ebo
```

### Contracts

`contracts()` combines the named graph `e::contracts` with the result of
`numericCases(base)`. The latter builds 121 cases for five numeric operators
using the input kinds, promotion policy and exclusions in the Ebo module.
Reading the named graph alone omits these generated cases. Each native
identity has an entry in the `urn:ebo:semantic:v1:native:` namespace. Follow
`e::nativeContract` from a reflected call or binding to the matching entry.
The linker resolves aliases and shadows before the lookup. The name of a
user function alone never selects a contract.

| Declaration | Interpretation |
|---|---|
| `resultKind`, `elementKind` | Successful result constructor and optional element constructor |
| `unaryResult`, `binaryResult`, `ternaryResult` | Result by positional arity |
| `listDomainResult`, `typeDomainResult` | Result by domain in a binary call |
| `firstInputKind`, `secondInputKind` | Input constraints applied by unification |
| `preservesKind`, `wrapResult` | Retain the first argument's type, optionally inside a new constructor |
| `acceptedKind`, `pendingKind`, `settledKind` | Admissible inputs and alternatives for an unresolved or settled observation |
| `initialKind`, `divideByLength` | Seed a reduction and optionally divide the total by the collection length |
| `keyedResult`, `groupedResult`, `otherResult` | Distinguish a single explanation from grouped explanations or a calculation |
| `argumentMode`, `recursiveElements` | Apply a domain to one value, each argument or the elements of a homogeneous list. Optionally descend through records and lists |
| `elementWrapper`, `valueCheck` | Wrap each output element in a further constructor or leave a runtime precondition |
| `requiredSlot`, `extraSlot`, `declaredKind` | Describe required inputs and produced record fields using named field specifications |
| `recordPosition`, `caseField`, `presentLayout`, `absentLayout` | Select a record contract by the presence of a field |
| `memberKind`, `valuesKind`, `scalarResult`, `axisResult` | Type vocabulary members, extracted values, scalar callbacks and mappings over keyed paths |
| `indexPolicy`, `pathPosition` | Distinguish sequence access, RDF subject binding, ordered triples, keys and terms |
| `unaryFirstKind`, `binaryFirstKind`, `ternaryFirstKind` | Constrain the first input for the selected positional arity |
| `positionalKind`, `positionDomain` | Preserve individual list positions or constrain selected items in an iteration or matrix operation |
| `overload`, `infix` | Relate an operator family to its symbol and match both input kinds to a result kind |
| `applicationInput` | A value of this kind accepts a single argument of the specified kind |
| `answerOption`, `defaultAnswer`, `optionName`, `optionValue`, `answerKind` | Select a plan's answer type from a literal option or the omitted option's default |
| `passesAnswer`, `readsAnswer` | Carry the plan's answer type through a wrapper or return it |
| `contractPosition`, `acceptsAnnotation` | Read an explicit type argument or allow the direct binding annotation |
| `resultField`, `outputKind` | Read a literal output contract in a record and accept only listed complete kinds |
| `resultPolicy` | Select the rule for transferring types and values through a primitive |
| `methodOf`, `methodName`, `exportPolicy` | Resolve operations on typed receivers and exported namespaces |
| `schemaPosition` | Follow a pattern or shape argument through immutable aliases |
| `elementPosition` | Supply the elements of a collection to a callback |
| `sizeVectorPosition`, `sizeVectorArity`, `denseInputArity` | Identify shape arguments and dense overloads |
| `sizeOption`, `computeKind`, `packFactor` | Interpret named sizes, compute precision and packed matrix widths |
| `dtypePosition` | Read the dense element dtype from a literal string |
| `handlerPosition` | Include each branch of an inline handler record as a possible callback |
| `choicesPosition`, `drawPosition` | Connect literal distribution elements to the inline callback's parameter |
| `effectPolicy` | Local computation, host operation or source-dependent match |
| `callbackPosition`, `projectionPosition` | Invoke a function or functions in a selected projection at a zero-based argument position |
| `deferUnary` | A single argument constructs a callable whose callback runs later |
| `requestTag` | A tagged record describes a possible host request |

A missing effect policy with no callback rule stays opaque. A missing result
contract leaves structural inference to solve the expression or report a gap.
The Rust solver handles scoping, fresh variables, unification, overload
checks, evaluation order, partial applications and target discovery.

### Deriving constraints

The `constraints()` export runs over linked facts before type solving.
Each variable in an Ebo rule ranges over graph nodes. For example, a
literal key on a lookup creates a `requiresField` obligation. A projection
also produces `copiesField`. A second record spread creates
`disjointFromPrefix`. These facts survive even if a call fails to supply
a required field.

The rules also identify calls through parameters, fixed IRI proposals,
type and dimension binders, branch guards, query outputs and shape fields.
`primitiveCall` and `policyFor` determine the `valueRule` for a call.
The `freeUse` and `parameterUse` facts identify a call's `lexicalInput`
binders. For comprehensions, `guardedUse` and `equalInGuard` allow a
`requiredIri` conclusion only for the same generator and field path.
A `subjectKey` at a shape view leads to a `sourceConstraint` on the
indexed receiver.

A rule can also require a specific expression structure. For example,
`softmax(causalMask(x))` preserves the precision of floating scores. The
`maskedScores` rule requires both linked native operations and an immediate
`unaryArgument` edge. Storing the mask first gives a separate `Float32`
tensor. Shadowing either function prevents this rule from applying.

The solver handles fresh instances, row unification and bounded arithmetic.
It reads these obligations without executing the inspected definitions.
`readsInput`, `requiredKey` and `dependsOnInput` record where a program
relies on externally supplied data, including through other bindings.

Save this example beside `semantic-rules.ebo`. The replay starts with
`constraintPremises`, so the derived `requiresField` and `copiesField`
facts have to be produced again. Use `evidenceFor` on the derivation to
inspect their proof. An exhausted rule budget leaves the affected checks
unresolved.

```ebo
...std::prelude.
...std::rdf::prelude.
...std::logic::prelude.
{ count, rowRecords } = std::collections.
rules = src::"semantic-rules.ebo".
e:: = <urn:ebo:semantic:v1:>.

pub projectFields(r) = r::{x,y}.
raw = reflect(src, semantic: true).
proofs = snapshot(conclusions(rules::explainConstraints(raw))).
hits = match(proofs, pattern(?site, ?key) {
    ?site { e::requiresField ?key; e::copiesField ?key }.
}).
result = count(rowRecords(hits)) >= 2.
```

### Propagation and evidence

The `propagation()` export contains ordinary Ebo clauses. The runtime
compiles the seed and recursive propagation forms into indexed worklists.
For each conclusion predicate, a seed copies an origin from one input edge.
A propagation clause follows a dependency to a source with that conclusion
and preserves its origin. New clauses in these forms use the same evaluator.
Other clause shapes require extending the compiler. The embedded module
rejects unsupported clause shapes during initialization.

`directEffect` and `directUnknown` mark the seeds. `evaluates` connects
an expression to a potentially evaluated child. `mayForce` leads to a
deferred value. `invokes` leads to a body that can run at this call,
including selected callbacks. These edges distinguish an applied function
from a partial application. Reflection publishes summaries on the program,
definitions, blocks, lambdas and calls.

To replay the proof in Ebo, save this query beside the module.
`explain` selects just the premise edges and runs `derive` with the same
clauses. The resulting derivation supports `evidenceFor` and
`verifyEvidence`. It includes intermediate facts for subexpressions.
The ordinary Ebo rule engine's graph and search budgets apply to replay.
This query restricts the input to the entry module and the three predicates
needed for these two functions. Including the imported analyzer itself can
exceed the transfer budget. For calls across modules or through callbacks,
include the relevant callees and their context and forcing edges too.

```ebo
...std::prelude.
...std::rdf::prelude.
...std::logic::prelude.
{ count, rowRecords, concat } = std::collections.
{ fromTriples } = std::rdf.
rules = src::"semantic-rules.ebo".
e:: = <urn:ebo:semantic:v1:>.

pub reader(path) = load(path).
pub caller(path) = reader(path).
raw = snapshot(reflect(src, semantic: true)).
local(p) = {
    hits = match(raw, pattern(?s, ?o) {
        ?program e::entry ?file.
        ?s { e::inFile ?file; $p ?o }.
    }).
    [(subject: r::fields::s, predicate: p, object: r::fields::o) for r in rowRecords(hits)]
}.
entry = fromTriples(concat(local(e::directEffect), local(e::evaluates), local(e::invokes))).
run = rules::explain(entry).
proofs = snapshot(conclusions(run)).
hits = match(proofs, pattern(?site) { ?site e::mayEffect ?origin. }).
result = count(rowRecords(hits)) > 0.
```

## What the native reasoner can infer

Run `ebo run docs/semantic-reasoning.ebo` from the repository root.
The [example](semantic-reasoning.ebo) starts from reflection and keeps only
`scheme`, `body` and `possibleTarget` edges. This removes all explicit
type assertions and effect summaries. It also gives the native rule engine
the IRI-only triples it accepts. The full graph contains literals such as
source text, positions and operation names.

* The declared range of `scheme` lets `rdfsClosure` classify the object of
  every existing scheme edge as a `Type`. The `owlRL` profile includes
  this inference. Neither profile creates a missing scheme or knows the
  argument types of a particular primitive.
* Three Ebo rules identify calls to the standard `load`, carry the original
  site to the enclosing function and propagate it to a caller. They yield
  four facts for the read, its function, the caller's call and the caller
  itself. Removing the call rule leaves two. The example covers fully
  applied functions with a single call as their body. Partial applications
  and deferred callbacks require additional premises.
* No rule identifies a target for `dynamic(f, path)`. An empty result
  cannot establish effect freedom. A closed target set needs positive
  evidence from resolution, or an explicitly bounded execution model.

Ebo implements [selected RDFS and OWL RL rules](reasoning.md) plus its own
`rule`, `theory` and `derive` operations. The example uses these operations
to express implications directly in Ebo. It requires no SWRL loader.
The ordinary reflection pipeline still uses the linked solver. It can
allocate fresh variables per application, unify them, reject infinite
types and record where a constraint failed.

## Execution boundary

Use `reflect(src, code: true)` for the existing compact projection.
Use [syntax reflection and invokeGraph](graph-program.md) for bounded
execution. The semantic graph describes static program structure. It does
not encode live closure instances, runtime values or a verified executable
translation of arbitrary RDF edits.

## Type evidence

A function or value binding has a separate `e:typeStatus` for its type scheme.
The checker emits `e:Inferred` with a structured `e:scheme`, or `e:Unknown`
with a `e:typeReason` such as incompatible alternatives, unsupported syntax
or an inference limit. When inference fails,
`e:partialType` preserves the function's parameter groups and result.
A `CoarseType` holds the checker's broad estimate, for example List without
an inferred element type. An `UnknownType` is a distinct gap with its own
identity. Follow `e:origin` to the source occurrence and `e:declaredConstraint`
to any written contract. An unknown scheme alone does not establish an
invalid program.

Follow `e:typeSlot` in zero-based `e:position` order and then `e:slotType`.
Function results use `e:resultType`. Curried groups nest function types.
Records use `e:fieldName`. Repeated variables within a scheme have the same
node. Separate bindings have separate variable identities. For `keep(x) = x.`
the input and result point to a single variable. For `invoke(f,x) = f(x).`
the first input is a function whose input and output are shared with the
second input and result of the enclosing function.

Individual occurrences link to `e:inferredType` when available. A literal
can retain its coarse `e:literalType` even when the enclosing scheme fails.
Written contracts are preserved as `e:declaredConstraint` expression trees.
Check `e:deferredCheck`, `e:typeDiagnostic` and `e:requirement` separately.
A checker estimate does not discharge a runtime validation requirement.

When an enclosing definition fails, the analyzer can still solve a call
in isolation. For example `(bad: count(17), ok: keep(n))` can retain
an `Int` result for `keep(n)` when `n` has an `Int` annotation. The call has
`localResult` as well as `inferredType`. Each `inputConstraint` pairs an
`assumedBinder` with a `slotType`. These checks start with fresh variables
and use only the lexical inputs of this call. No constraints from the
failed expression are carried over. An unbound result variable is
insufficient for a local result.

The notation `T0{format & toJson}` denotes a variable restricted by both
contracts. Follow `constrainedBy` to their declarations and `allowedKind`
to the intersection of permitted constructors. A compound argument may
have further constraints on its elements and fields. For instance `toJson`
checks record fields and list elements recursively. Numeric formatting
can require a finite decimal expansion. Such value checks are recorded
separately under `deferredCheck`.

Linked reflection also follows local blocks, record fields, list indexing,
RDF captures and selected native calls. For example, projecting a pattern
preserves its pattern type, while projecting rows produces rows.
`e:nativeResultContract` records native result assumptions used in a scheme.
They describe the type of a successful return. Input validation and runtime
errors remain separate.

Local bindings can depend on an enclosing parameter. The Ebo rules match
`captureUse` and `enclosingParameter` by binder identity and propagate
`requiresCapture` through referenced definitions. For example, in
`profile(cfg) = { field = cfg::name. field }.`, the type of `field` must
match the `name` slot of the captured input. Follow `conditionalScheme`
and `inputConstraint` to see the shared type, or `conditionalSignature`
for a short rendering. When that input is still required to determine a
local value's type, the binding retains `Unknown`. A call with a concrete
record can specialize the enclosing function independently.

See the [paired inference results](semantic-inference.md) for coverage and limits.

### Structural records

`getX(r) = r::x.` has the scheme `((x: T0, ...R1)) -> T0`. Its input has
an `x` slot and a row variable for the remaining fields. `e:rowTail` points
to that variable, and `e:lacksField "x"` rules out a duplicate. The slot
and result point at the same type node. A `RowUnion` links disjoint tails
through `leftRow` and `rightRow`. Closed records retain all their fields.
A computed selection can specialize when an argument supplies its key.

`get(r, key) = r::(key).` retains the family `Member(T0, key)`. Its
`receiverType`, `selectorType` and `selectorParameter` identify the
receiver and the exact binder. `xs[1]` instead has a `constantIndex`.
A caller can supply a wider record, a heterogeneous tuple or a fixed list.
The solver checks each key against the actual receiver. For example, a
field selected by `if(flag, "age", "name")` on `(age: 40, name: "Ada")`
has the result `if(flag, Int, String)`. Ordinary record access uses
`r::("name")`. A string subscript `r["name"]` fails in Ebo.

The two graph patch formats illustrate field-dependent results.
`graphDelta` produces a record with `before`, `after`, `inserted` and
`removed` graphs. `compactDelta` replaces the first two fields with
`base` and `target` strings. The rule for `reverseDelta` uses the presence
of `base` to choose its output layout. For `applyDelta`, required fields
depend on the same choice. Only the runtime can compare the actual graph
contents. An open row that might contain `base` keeps the choice unresolved.

A `FiniteMapType` carries the known domain of an immutable map. For each
`mapSlot`, `slotKeySource` identifies the source key and `slotKeyType`
and `slotType` describe the key and value. A constant update replaces one
entry, and a dynamic update loses the known domain. `entries` exposes
the order used by the runtime. At most 64 keys are tracked per map.
`get` returns a record with a `tag`, and a `value` field only for a key
known to be present. A filter such as `if m::team == ::ops` can prove
that key within a comprehension. Another field or a shadowing generator
cannot borrow the proof.

For `rowRecords(r)` the `rowSource` and `outputColumn` rules connect
a projected record to the query producing its fields. A known projection
gives a closed record of RDF terms. When only the rows are known, the
`RowFieldsType` represents `Columns(r)` and `columnsOf` points to the
binder or the supplying expression. Reading a specific field then requires
a matching column. The check remains on the generic binding and resolves
independently for each caller.

A query's projected keys matter to `why` as well. A full key can select
one explanation, while a partial key can produce grouped explanations.
When the projection is unknown, `ByKey(Explanation, Explanations)` records
both possibilities. Follow `coverageTest`, `completeResult` and
`partialResult` on the `KeyCoverageType`.

```ebo
...std::prelude.
...std::rdf::prelude.
...std::logic::prelude.
{ count, rowRecords } = std::collections.
e:: = <urn:ebo:semantic:v1:>.

pub getX(r) = r::x.
pub pick(r,k) = r::(k).
pub selected = pick((x: 1, label: "point"), "label").
g = snapshot(reflect(src, semantic: true)).
hits = match(g, pattern(?tail) {
    ?def { e::name "getX"; e::scheme ?fn }.
    ?fn { e::typeSlot ?arg; e::resultType ?item }.
    ?arg e::slotType ?record.
    ?record { e::rowTail ?tail; e::typeSlot ?field }.
    ?field { e::fieldName "x"; e::slotType ?item }.
    ?tail e::lacksField "x".
    ?call { e::name "selected"; e::signatureText "String" }.
}).
result = count(rowRecords(hits)) == 1.
```

### Types that depend on values

`Type` parameters carry fresh witnesses. `denotesType` connects a witness
to the represented type and `typeArgument` records explicit or inferred
arguments. A `ConditionalType` has `conditionParameter`, `trueType` and
`falseType` edges. Known Boolean arguments select one branch. An
`ObservationType` instead records a runtime distinction between
`settledType` and `pendingType`. For example a shape can specify the
endpoint of `unique(path)` while its cardinality still requires a snapshot.

A `KindCaseType` makes a type test explicit. For example `size(xs) = count(xs).`
has scheme `(T0{count}) -> IfKind(T0{count}, Path, IfSettled(Int, Path), Int)`.
Follow `kindInput`, `testedKind`, `trueType` and `falseType`. Supplying a
list gives an integer. A path can remain pending, and a boolean violates
the input contract.

For a mapped traversal, `mappedFrom` points to the originating subject
axis. A keyed array carries `keyedBy`. Compatible literal IRI axes can be
checked statically. When a frame header chooses an element type at runtime,
`headerSource` preserves its source and `possibleType` lists the choices.

`typeShape` describes a tensor's rank and ordered dimensions. A dimension
can carry an exact `size`, symbolic `sizeParameter` references, a
`sizeExpression` or a keyed `axisSource`. Equal scalar types alone never
imply equal sizes. The example below shares the formal size and checks the
specialized value independently. The invalid call is inside a function
so reflection can inspect it without running it.

```ebo
...std::prelude.
...std::tensor::prelude.
...std::logic::prelude.
...std::rdf::prelude.
{ count, rowRecords } = std::collections.
e:: = <urn:ebo:semantic:v1:>.

pub copyVector(n: Int, x: Float32[n]) = x.
pub data = copyVector(2, Float32[4,5]).
pub wrong() = copyVector(3, Float32[4,5]).
g = snapshot(reflect(src, semantic: true)).
hits = match(g, pattern(?dim) {
    ?def { e::name "copyVector"; e::scheme ?fn }.
    ?fn e::resultType ?generic.
    ?generic e::typeShape ?symbolic.
    ?symbolic e::dimension ?axis.
    ?axis e::sizeParameter ?p.
    ?instance { e::name "data"; e::scheme ?value }.
    ?value e::typeShape ?shape.
    ?shape e::dimension ?dim.
    ?dim e::size 2.
    ?invalid { e::name "wrong"; e::typeStatus e::Unknown }.
}).
result = count(rowRecords(hits)) == 1.
```

Check `shapeStatus` independently of `typeStatus`. A known tensor dtype
can have a symbolic, partial or unknown shape. Each `sizeConstraint`
records a relation, its operands and `constraintStatus`. The solver
substitutes actuals, checks exact rational constants and compares bounded
integer polynomials. Unsupported expressions and budget limits leave
obligations. A contradiction rejects the candidate scheme. This fragment
does not decide arbitrary Ebo predicates or equality of programs.

A successful `count` on a dense tensor returns its first extent. A scalar
tensor has no such extent. Literal lists and shape vectors carry their own
lengths, so `Float32[count(xs), 2]` can be checked independently of other
lists of the same element type. A count on a traversal may still be pending.
Without the enclosing value or a supplied input, the graph conservatively
retains that possibility and the corresponding `deferredCheck`.

On an RDF graph, a nonnegative integer selects an ordered triple and an
IRI starts a path. A `view` that consumes a graph subscript supplies the
additional `subjectKey` requirement. A one-column query key is a term,
while a wider query key is a list of terms.

Constant list indices can use `indexedSlot` refinements, including nested
pairs of matrices with distinct shapes. A `selectionConstraint` can bind
an index to its `iterationSource` or constrain the `requiredType` of the
selected item. For example, `lora(x, w, p[0], p[1], scale)` needs two
matrices with a shared inner dimension. The `lastAxisOf` reference on a
dimension connects it to the supplying factor. Applications check the
actual widths, ranks and element types.

`computeType` describes the logical dense layout of a packed weight.
`parameterTree` records the parameter structure preserved by a compatible
optimizer update. Differentiation can retain the field names, positions
and dimensions of this tree. For `crossEntropy` the last score axis
indexes classes. The preceding dimensions must agree with the labels.
The graph retains checks for values that only execution can supply.
These edges do not validate external model files or training checkpoints.

### Operators and reductions

The function `square(x) = x * x.` has the scheme
`(T0{Multiply}) -> Multiply(T0{Multiply}, T0{Multiply})`. An
`operatorConstraint` leads to an `OperatorType`. Follow `operatorRule` to
the overload and `leftOperandType` and `rightOperandType` to the inputs.
Each `applicableCase` belongs to at least one complete assignment of
constructor kinds to the connected operator constraints. Both uses of
`x` therefore have the same kind. The search handles up to 64 residual
equations and 65,536 case probes. An exhausted search leaves the scheme
unresolved. Concrete tensor shapes and dtypes have additional checks.

The product `2 * 2` gives an `Int`, while `std::math::square(2)` gives a
`Float`. Similarly, the initial integer zero matters to `sum`. For
`sum(map(x => x * x, xs))` an unknown length can yield an `EmptyCaseType`
with `collectionSource`, `emptyResult` and `nonemptyResult`. The empty
sum returns integer zero. A mean requires a nonempty collection, and
`mean([1,2])` gives a `Rational`.

## Dispatch and possible effects

This example finds the two candidate targets of the call through parameter
`f`. Inspecting it needs no file access.

```ebo
...std::prelude.
...std::logic::prelude.
...std::rdf::prelude.
{ count, rowRecords } = std::collections.
e:: = <urn:ebo:semantic:v1:>.

pub reader(path) = load(path).
pub keep(x) = x.
pub invoke(f,x) = f(x).
pub wrapper(flag,path) = invoke(if(flag,reader,keep),path).

g = snapshot(reflect(src, semantic: true)).
hits = match(g, pattern(?target) {
    ?call { e::targetStatus e::OpenSet; e::possibleTarget ?target }.
}).
result = count(rowRecords(hits)) == 2.
```

* `e:dispatch` and `e:resolutionTime` describe when the operand is selected.
  A direct function can have a resolved target and unknown effects.
  `e:dispatchReason` distinguishes a caller-supplied function, computed
  member and other runtime value.
* `e:targetStatus` is `Resolved` for a complete target set, `OpenSet` for a
  partial set or `Unknown` when no candidate was identified. For example,
  in `expectation(uniform([a,b]), f => f(0))` with two declared functions,
  dispatch is dynamic and both candidates are known. Passing the distribution
  in as a parameter leaves the set open or unknown. Follow
  `e:possibleTarget` to a declaration, lambda or library IRI. `e:mayBind`
  joins arguments to parameters. `e:partialGroup` points to the next
  parameter group. Follow `e:mayInvokeCallback` for functions that a
  native operation such as `map` or `iterate` can invoke. A derivative
  constructor is a possible target of a later call. That call can invoke
  the wrapped function. Feature computations follow the functions selected
  by a closed projection. Unknown selections keep the effect set open.
* `e:effectContract` classifies a resolved native operation as local, host,
  callback, deferred, source-dependent or opaque. Arguments can have their own effects.
  A local graph query and an endpoint request both use `match`. When the
  source is uncertain the graph retains a possible remote request and the
  unresolved site.
* Follow `e:mayEffect` from a definition or call to the original operation
  site. `e:operation` names a potential host operation. `e:protocolRequest`
  identifies a possible request record. Constructing a record does not
  prove a host acted on it. `e:whenTrue` and `e:whenFalse` link guarded arms
  to the controlling expression. `e:mayForce` follows a deferred binding.
* Effect status distinguishes `Possible`, `Unknown`, `OpenSet` (both known
  possibilities and unresolved sites) and `NoKnownEffect`. The last means
  the analysis found no modeled effect. It cannot certify purity. Inspect
  `e:unknownEffectAt` for unresolved calls and opaque native operations.

The first pass collects candidate targets through parameters, aliases,
results, branch alternatives and recursion. For a call with enough
evidence, `callContext` links to an invocation with `contextSite`,
`contextTarget` and a `boundArgument` per binding. Each links a
`formalParameter` to an `actualSource`. Follow nested contexts,
`selectedBranch`, `contextEffect` and `contextDependency` to see why a
particular caller acquired or avoided an effect. The enclosing call still
includes evaluation of its arguments and forced bindings.

For example, `invoke(keep, "x")` can have no known effect while
`invoke(read, "x")` may load a file. The declaration `invoke(f,x) = f(x).`
still admits other callbacks. `callsParameter` identifies an invocation
through a parameter. For a known function used only in calls, `callSignature`
and `instantiatedAt` retain the independent type instances. `drawCase`
records finite sampling alternatives, with `parentDraw` for nesting.
A known list or tuple index also selects a callback in the current frame.
A computed index whose value remains unavailable keeps the call open.

The `effectBindings()` rules connect a summary's `unknownEffectAt` to
`callsParameter` at the original call. The resulting `effectParameter`
can belong to a nested function. A specialized invocation records the
`contextParameter`. A `callbackBinding` must come from the enclosing
frame's `boundArgument` for that exact parameter. Replay the three joins
with `explainBindings(data)`.

Run `ebo run --select result example.ebo` to check two specializations
of the same source call.
The generic declaration still has an open effect set. The `localCall`
and `fileCall` definitions remain unevaluated.

```ebo
...std::prelude.
...std::logic::prelude.
...std::rdf::prelude.
{ count, rowRecords } = std::collections.
e:: = <urn:ebo:semantic:v1:>.

pub keep(x) = x.
pub reader(path) = load(path).
pub invoke(f,x) = f(x).
pub localCall() = invoke(keep, 4).
pub fileCall() = invoke(reader, "input").

g = snapshot(reflect(src, semantic: true)).
hits = match(g, pattern(?site, ?param, ?left, ?right) {
    ?fn { e::name "invoke"; e::declaration ?generic }.
    ?generic { e::effectStatus e::OpenSet; e::effectParameter ?param }.
    ?a { e::name "localCall"; e::declaration ?local }.
    ?b { e::name "fileCall"; e::declaration ?file }.
    ?local { e::effectStatus e::NoKnownEffect; e::body ?first }.
    ?file { e::effectStatus e::Possible; e::body ?second }.
    ?first e::callContext ?outerA.
    ?second e::callContext ?outerB.
    ?outerA e::callContext ?innerA.
    ?outerB e::callContext ?innerB.
    ?innerA { e::contextSite ?site; e::callbackBinding ?argA }.
    ?innerB { e::contextSite ?site; e::callbackBinding ?argB }.
    ?argA { e::formalParameter ?param; e::actualSource ?left }.
    ?argB { e::formalParameter ?param; e::actualSource ?right }.
}).
rows = rowRecords(hits).
result = count(rows) == 1 & rows[0]::fields::left != rows[0]::fields::right.
```

Specialization uses a depth limit of 64 and budgets of 16,384 steps per
site and one million steps per linked graph. Recursive calls without a
closed proof, unknown keys, unresolved spreads and external implementations
keep the original uncertainty. Failure to finish a proof never clears a
possible effect. Static summaries cannot authorize execution.

## Observed execution

A Rust host can opt into bounded interpreter observations on an existing
engine. Use a fresh run IRI each time. Retrieve the trace even on failure.

```rust
engine.begin_semantic_trace(10_000);
let outcome = engine.run_checked(Some("result"));
let graph = engine.take_semantic_trace(oxrdf::NamedNode::new("urn:run:example-1")?).unwrap();
```

The returned triples combine static facts and a separate `e:Execution`.
Sort its `e:event` nodes by `e:position`. `e:atOccurrence` links a source
event to syntax where available. Follow `e:observedTarget` to a binding and
`e:declaration` to compare it with a static candidate. Module instance IDs
and parameter groups are local to the run. Other callables can expose only
`e:callableKind`. Values record runtime kinds, errors record codes, and
`e:nativeDispatch` records entry into a native operation. `e:readSucceeded`
records the reader's actual outcome before parsing. A successful read can
still fail validation.

Tracing observes evaluator events without switching execution modes. Coverage is
always partial. VM internals, native kernels and external actions may have
no interpreter events. `e:omitted` counts only events dropped by the supplied
limit. Events omit raw values and requested paths, but the accompanying
static graph still includes source. Taking a trace ends recording.
