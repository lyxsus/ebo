# Types, inference and validation in M4

An Ebo program can inspect several views of the same assertions. Select the
graph and rules at the call site. Queries, signatures, type checks, validation
and explanations then use that view.

```sh
cargo build --locked
target/debug/ebo check examples/reasoning/contracts.ebo
target/debug/ebo run --checked examples/reasoning/contracts.ebo
target/debug/ebo run examples/reasoning/inference.ebo
target/debug/ebo run --json examples/reasoning/targets.ebo
target/debug/ebo run examples/reasoning/reports.ebo
```

## One assertion, four questions

| Source | Question | Effect |
| --- | --- | --- |
| `bo: Researcher.` in a graph | What did the source say? | Adds one `rdf::type` assertion |
| `?r: Researcher.` in a pattern body | Which matches have evidence? | Restricts assignments in the selected view |
| `pattern(?r: Researcher) { q optedIn ?r. }` | Does every returned reviewer satisfy the promise? | Checks each candidate and keeps the evidence |
| `sh::targetClass Researcher` in a shape | Who must meet this policy? | Creates focus nodes for validation |

[Hints](../examples/queries/hints.ebo) removes Cy's type assertion. Run
`ebo run --json examples/queries/hints.ebo`. Four names still satisfy
the body, one promise is unknown, and the pattern with the extra condition
returns three. Inspection writes those results and exits 1 with `E004`.

- `check` parses the program, checks local binders and style, and links the
  module graph under the [import policy](modules.md#where-sources-come-from). It checks
  known native kinds, literal contracts and statically resolved calls,
  including imported and forward definitions. It never opens graph inputs
  or evaluates a call. Its success covers only what it can establish
  statically. A later execution may still require an unsupported operation.
  `?` means the kind is unknown. `--json` separates `bindings`, `diagnostics`
  and `deferred`. Zero static errors still permits deferred obligations.
- `run` enforces value, argument and return annotations at use. Unsatisfied
  output promises and unresolved exclusions remain inspectable. A validation
  report containing violations is an ordinary result.
- A loop can repeat one check many times. For each variable at each place in
  the source, `run` lists the first 16 successful checks. `--json` names the
  places where more succeeded in `checksOmitted`. Every check still runs, and
  a failed or unresolved one is always reported.
- `run --checked` withholds stdout and exits 1 on an evaluated unmet promise,
  incomplete exclusion or nonconforming `validate`. This includes evaluated
  intermediate calls. `conforms` returns a Boolean, so a program can ask
  whether a proposed edit would fix a violation. `--select name` forces
  only that export and its dependencies.

## Type expressions

[Contracts](../examples/reasoning/contracts.ebo) checks the same structural
requirement in several places.

```text
ctx = snapshot(g, infer: rdfsClosure).
Employed = Researcher & { employer: Company+; email: String? }.
reviewer: at(ctx, Employed) = bo.
pick(v: Snapshot, x: at(v, Researcher)): IRI = x.
chosen = pick(ctx, reviewer).
jobs = pattern(?r: Employed) { ?r employer ?where. }.
rows = checkTypes(ctx, jobs).
checkTypes(ctx, chosen, Employed | Retired).
why(rows, r: bo).
```

A pattern gets its view from `match` or `checkTypes(view, pattern)`.
`checkTypes(view, value, T)` checks a single value. Use `at(view, T)` as
the outer annotation on a definition, parameter or return requiring graph
evidence. Parameters may refer to earlier parameters. Unscoped class
membership stays unknown even when a graph is in lexical scope.

| Type expression | Evidence |
| --- | --- |
| `IRI` or `Iri`, `Term` | An IRI, or any RDF term respectively |
| `Int`, `Bool`, `String` | An `xsd:integer`, `xsd:boolean` or `xsd:string` with accepted lexical form |
| `Graph`, `Snapshot`, `Rows`, `Pattern`, `List`, `Validation`, `Type` | A runtime value of that kind |
| `Researcher`, `org::Company` | A matching type triple in the selected view |
| `A & B`, `A \| B` | Both checks, or at least one check. A decisive branch can suffice |
| `{ employer: Company+ }` | Count distinct values, then check every value. Extra properties are allowed |
| `A <: B`, `A -> B` | Structural guarantee comparison, with contravariant inputs and covariant outputs |

Type constructors can be ordinary functions. A `Type` annotation on
an argument or return value gives the corresponding expression a type
context. The following program needs no vocabulary or graph.

```text
Age: Type = Int.
orText(t: Type): Type = t | String.
Label = orText(Age).
first: Label = 21.
second: Label = "unknown".
```

Primitive names have their special meaning in type positions. Lexical
bindings shadow them. Use `::IRI` for a class named IRI in the default
vocabulary. For a field use no suffix for exactly one, `?` for zero or one,
`+` for one or more and `*` for any number. Counts describe the selected
graph. Missing a required field refutes that structural promise here.
[Variance](../examples/reasoning/variance.ebo) demonstrates both a
cardinality refinement and an arrow comparison. Comparing distinct nominal
classes or arbitrary compounds needs more evidence than structural `<:`
supplies. Checking an arbitrary function against an arrow is outside M4.

A check returns `established`, `refuted` or `unknown`. Missing class evidence
is unknown. Under `owlRL`, membership in an explicitly disjoint or
complementary class can refute the requested membership. If both class
memberships are present, the view itself can fail with `I001`. None of
these operations inserts a type assertion to satisfy a promise.

## Inference support table

`snapshot(g)` selects the default graph without inference.
`snapshot(g, named: staff, infer: owlRL)` evaluates just the named graph.
`materialize(g, owlRL)` is the positional form of the same view operation.
Use `asserted(view)` to extract its original assertions as a default graph.
[Scoped validation](../examples/reasoning/scoped.ebo) joins a schema and
a staff graph explicitly with `asserted(schema) | asserted(people)`.
`remove(view, delta)` and `add(view, delta)` update the selected graph. A
[tracked snapshot](exchange.md) reuses grounded supports across edits.
The default mode rebuilds from the selected assertions.
The old snapshot remains usable. The `complete: [...]` list for exclusions
is a promise about the selected view, including its inferred extensions.
Check the coverage of contributing predicates before making that promise.

The following table is the complete [implemented rule set](../crates/ebo-runtime/src/reason/rules.ebo),
written in Ebo and run by the native join engine.
Each row includes the earlier profiles. Rule labels follow the
[RDFS entailment rules](https://www.w3.org/TR/rdf11-mt/#rdfs-entailment)
and [OWL 2 RL/RDF rules](https://www.w3.org/TR/owl2-profiles/#Reasoning_in_OWL_2_RL_and_RDF_Graphs_Using_Rules).

| Profile | Added behavior | Rule labels |
| --- | --- | --- |
| `none` | Asserted triples only | `asserted` |
| `subclass` | Propagate membership along subclass edges | `rdfs9` |
| `rdfsClosure` (also `rdfs`) | Domain, range, subproperty propagation and transitive subclass and subproperty edges | `rdfs2`, `rdfs3`, `rdfs5`, `rdfs7`, `rdfs11` |
| `owlRL` | Equality, replacement in each RDF position | `eq-ref`, `eq-sym`, `eq-trans`, `eq-rep-s`, `eq-rep-p`, `eq-rep-o` |
| `owlRL` | Class and property equivalence, schema propagation | `scm-eqc1/2`, `scm-eqp1/2`, `scm-dom1/2`, `scm-rng1/2` |
| `owlRL` | Inverse, symmetric, transitive, functional and inverse-functional properties | `prp-inv1/2`, `prp-symp`, `prp-trp`, `prp-fp`, `prp-ifp` |
| `owlRL` | Existential membership from a witness, universal restrictions on existing values and explicit required values | `cls-svf1/2`, `cls-avf`, `cls-hv1/2` |
| `owlRL` | Contradictions involving difference, disjointness, complements, Nothing, irreflexivity and asymmetry | `eq-diff1`, `cax-dw`, `cls-com`, `cls-nothing2`, `prp-irp`, `prp-asyp`, `prp-pdw` |

These are finite RDF triple profiles. Derived subjects must be resources,
predicates must be IRIs and quoted terms are opaque. Axiomatic closure,
generalized literal subjects, datatype reasoning, keys, property chains,
OWL list constructors and general OWL consistency checking are outside
this table. Other vocabulary stays in the graph as data. A successful run
establishes only the consequences and clash checks in this fragment.

[Existence](../examples/reasoning/existence.ebo) has two possible companies.
An existential restriction cannot choose either name or create a third
one. Its shape still requires an explicit edge. In contrast, `owl:hasValue`
can demand an edge to a specific value.

[Aliases](../examples/reasoning/aliases.ebo) has two different asserted
graphs. `owl:sameAs` propagation makes both employer IRIs visible in both
closures. Both violate a maximum count of one. `canonicalize(owlView)`
explicitly projects onto the lexicographically least IRI in each equality
class. Blank nodes stay distinct. The original assertions and proof steps
survive. After dropping the western employment assertion, only one of
the two original graphs still entails both employment triples.

[Anonymous employers](../examples/reasoning/anonymous.ebo) compares two
graphs by `equivalent(a, b, simpleEntailment)`. A consistent blank-node
mapping in each direction may identify two nodes. `isomorphic(a, b)`
requires a bijection. SHACL counts distinct terms. These observations give
different answers even with the same input graphs.

## Validation support table

`validate(data, policy)` accepts a graph or an explicitly selected snapshot
on either side. A plain graph uses its asserted default graph. Compile
the shapes before enumerating targets, including when the data is empty.
The supported [SHACL Core](https://www.w3.org/TR/shacl/) fragment is below.

| Area | Supported SHACL terms and behavior |
| --- | --- |
| Targets | `targetNode`, `targetClass`, `targetSubjectsOf`, `targetObjectsOf` and implicit class targets. Deduplicate shape and focus pairs |
| Paths | Predicate IRIs, sequence lists, `alternativePath`, `inversePath`, `zeroOrOnePath`, `zeroOrMorePath` and `oneOrMorePath`. Keep one route per distinct endpoint |
| Counts | `minCount`, `maxCount`, `qualifiedValueShape` with `qualifiedMinCount` or `qualifiedMaxCount`, including `qualifiedValueShapesDisjoint` |
| Values | `class`, `datatype`, the six Core `nodeKind` choices, `in`, `hasValue` |
| Composition | `property`, `node`, `and`, `or`, `xone` and `not` on acyclic shapes |
| Reporting | `deactivated`, `severity` and `message`. Any result makes the report nonconforming |

SHACL class tests and class targets follow `rdf:type/rdfs:subClassOf*`
even on raw data. They do not implicitly add range, domain or equality
rules. In [targets](../examples/reasoning/targets.ebo) raw data has zero
targets. Range inference adds Bo. The report now records a minimum count
of one email, an observed count of zero and the range proof that selected
Bo. In [qualified counts](../examples/reasoning/qualified.ebo), Bo has
one qualifying employer and Cy fails because both contact branches pass.

For datatype checks the tag must match exactly. The shared lexical checker
supports `rdf:langString`, `rdf:dirLangString`, XSD string, boolean, decimal,
float, double, integer, long, int, short, byte, their unsigned variants and
the positive, negative, nonpositive and nonnegative integer types. It
preserves distinct lexical spellings. Dates, custom datatypes, regex,
comparisons, closed shapes, recursion and SPARQL extensions are outside this
fragment. Unsupported SHACL constraint parameters produce diagnostics.
Unrecognized application vocabulary has no executable behavior.

[`shacl.ebo`](../crates/ebo-runtime/src/validation/shacl.ebo) implements the
same fragment in Ebo. `ebo_runtime::self_host::check_shapes` calls it, and
[a differential test](../crates/ebo-runtime/tests/shacl_ebo.rs) holds its
targets, violations and error codes to the Rust validator's. It is a few
hundred times slower and keeps no proof traces, so `validate` stays native.
One case differs on purpose. An ill-formed `xsd:integer` under
`sh:minInclusive` is a violation in Ebo, while the native validator stops with
`V002`.

## Reading an explanation

In [inference](../examples/reasoning/inference.ebo) the RDFS view returns
zero keys. The OWL view adds `bo employer lab` by inverse property. Its
domain and subclass establish Researcher. The range establishes Organization
for the lab. Read `why` from top to bottom. Numbers refer to facts in one
view. Shared steps appear once per body in the text rendering.

- `run --json` keeps the [module result](modules.md) and adds `checks` for
  enforced annotations. A `why` body has `derivations` aligned to atoms and
  `checks` for its signature. Each trace carries `roots` and a topologically
  ordered `steps` array. An asserted step lists origins, including one-based
  Turtle events or half-open UTF-8 source ranges. A derived step names its
  rule and earlier premise IDs. A fact retains one derivation and all direct
  assertion occurrences. IDs are local to that evaluation.
- A validation contains `view`, `shapes`, `conforms`, `targets` and `results`.
  Targets include selection and data evidence. Findings include focus, path,
  source shape, constraint component, severity, parameter, value or count,
  observed values and branch outcomes where applicable. `source` concerns
  the shape. `evidence` concerns the data. `messages` retains the declared
  message terms, including language tags. A missing value has no invented
  `sh:value`.
  In terminal output, `selected by policy` identifies the declaration that
  chose the focus node. `data evidence` shows its supporting graph facts.
  Their fact numbers belong to separate views. For a failing value check,
  `affected value` singles out the term that failed among the observed values.
- [Reports](../examples/reasoning/reports.ebo) calls `reportGraph(result)`
  and queries the standard RDF report. It retains complex path definitions.
  Use the richer JSON view for rule steps and per-branch explanations.
- The [editor](../editors/vscode/README.md) offers offline checks by default.
  With explicit graph access it can show the proof and jump to its source.

## Diagnostics and repairs

| Code | Example and repair |
| --- | --- |
| `T001` | `n: Int = "3".` fails. Use `n: Int = 3.` or change the contract. For disjoint classes, inspect the two cited assertions |
| `T002` | `p: Person = bo.` lacks a view. Use `p: at(ctx, Person) = bo.` and supply the necessary evidence |
| `T003` | A duplicate field, unsupported type or excessive expansion requires a simpler contract. Merge duplicate field requirements using `&`. Types are bounded to 4,096 nodes and 48 levels |
| `E004` | [Cy lacks evidence](../examples/queries/hints.ebo). Supply a justified assertion, change the view or express an intended filter in the body |
| `P004` | An exclusion needs predicate completeness. Check the [policy contract](modules.md) before declaring a predicate complete in the selected view |
| `I001` | `a owl::sameAs b.` and `a owl::differentFrom b.` clash. Inspect both origins and correct the unsupported assertion |
| `I002` | Narrow the selected graph or rules. Inference limits are 262,144 added facts and 16,777,216 candidate visits. Simple entailment allows 1,048,576 search operations per direction |
| `I003` | Select `owlRL` before canonicalization. Use RDF 1.1 graphs for `simpleEntailment` |
| `V001` | `sh::minCount` needs a property path and nonnegative integer. Use `sh::property { sh::path email; sh::minCount 1 }` |
| `V002` | Replace an unsupported constraint or a recursive shape. For reachability, use a supported repeating property path |
| `V003` | Narrow the targets or simplify paths and shapes. Validation has a 1,048,576-unit traversal budget and a 32-level nesting bound |
| `V004` | Inspect the focus, shape, path and evidence. In [targets](../examples/reasoning/targets.ebo) add an email for Bo or revise the target policy |

## Embedding the evaluator

Start from a linked `ebo_modules::Program`. `ebo_runtime::static_check::analyze`
requires no graph reader. Supply the graph reader separately to
`ebo_runtime::program::Engine::new`. `run(None)` inspects the entry and
`run_checked(Some("chosen"))` checks one export. The engine keeps graph
identities and evidence with cached bindings. Selecting a cached value
checks the obligations of its dependencies, including consumed intermediate
results. A new engine starts a new evaluation session.

See [independent comparisons](../conformance/README.md#m4-acceptance) and
the [Rust runtime](../crates/ebo-runtime/tests/reasoning.rs) and
[CLI tests](../crates/ebo-cli/tests/reasoning.rs) for reproducible limits
and counterexamples.
