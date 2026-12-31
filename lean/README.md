# Ebo in Lean

This directory has two parts. One [writes any Ebo program as Lean](#programs),
so that you can prove things about it. The other proves that two of
[Ebo's checkers](#checkers) are sound.

## Programs

```sh
cargo build --locked -p ebo-cli --bin ebo
cd lean
lake build
../target/debug/ebo proof lean ../examples/scopes/board.ebo > Board.lean
lake env lean Board.lean
```

**Any program that links has a Lean file. That does not make it verified.** The
file holds the program as data, and Lean proves only what it can compute from the
definitions here. Lean sorts every result into one of these:

| Result | Meaning |
| --- | --- |
| `answer`, `proved` | A theorem says that this is the value |
| `failed`, `proved` | A theorem says that Ebo must end with an error |
| `answer` | A value that Lean could evaluate but could not quote in a theorem |
| `unknown` | It needs something that is not defined here. The first such thing is named |
| `limit` | It did not end within 1,000 nested steps |

In the 26 December 2026 run before the extensions below, 181 of 182 example
programs linked and certified.
Lean proved 317 of 1,213 results (26.13%). Another 894 needed unsupported
operations and two reached the step limit. These counts exclude the separate
regression cases in [cases](cases).

### Local RDF inputs

By default `ebo proof lean` leaves file loading to the host. Set
`EBO_LEAN_INPUT_ROOT` to a trusted directory only when its data may be included
in the generated Lean source. From the repository root, for example,

```sh
EBO_LEAN_INPUT_ROOT="$PWD/examples" target/debug/ebo proof lean examples/review.ebo
```

[The exporter](../crates/ebo-runtime/src/lean/inputs.rs) accepts direct calls
to the linked RDF loader with a single literal relative path. Each path is
resolved relative to the declaring module and must stay inside the selected
directory. Ambiguous paths and repeated reads with fresh blank nodes stay
unresolved. The exporter accepts up to 16 paths, at most 256 KiB per file
and at most 2,000 triples and named graph declarations combined. A shared
blank scope covers the default graph, named graphs, graph names and quoted
terms in the file. A quoted triple is never an additional assertion.
Directional language tags keep their direction.

`#certify files program` still checks the original syntax. For each label
`#answers_with_inputs program inputs` first tries to prove the answer for
`program`. Only a result blocked by `load` is tried again with
`Program.loaded program inputs`. The corresponding dataset command is
`#answers_with_datasets program inputs` and uses `Program.loadedDatasets`.
A theorem about either loaded program carries `fileInputs` in its report.
It assumes the embedded data. Neither the contents of the file on disk nor
the parser that read it are proved by that theorem.

[The example runner](programs.py) sets the input root for sources inside
`examples/` and reports plain and input-dependent proofs separately. With
the same opt-in, the exporter can supply source locations for subject
selections and annotated pattern outputs. These labels are used only when
rendering JSON. The theorem retains the syntax index.

### Evaluator extensions awaiting verification

The following changes are drafts. The run above predates them. The kernel,
axiom audit and runtime comparisons still need to be run together.

* Persistent maps use RDF keys. `rowRecords` exposes each key once with its
  witness count. Equal-schema intersections retain the product of witness
  counts. A full graph patch checks its base before applying. For a direct
  compact patch or its reversal on ground graphs, the evaluator checks
  both sets of triples and preserves the order of surviving assertions.
  The compact digest fields themselves still require host support.
* `variant` and `caseOf` check the selected payload, including nested
  `Self` fields. A refinement check reruns the predicate. A function with a
  quotable environment can have a theorem even though the runtime does
  not print its environment for comparison.
* A direct selection from a block of public definitions evaluates the selected
  binding lazily. Returning a module instance still requires the host. A
  single record or tuple can supply the arguments of a linked definition.
  Cycles are detected only through mandatory first reads in a single frame.
* Inferred snapshots keep their assertions separate from the closure.
  An edit recomputes the closure with the same profile and coverage. This
  models the resulting facts and leaves incremental maintenance statistics
  outside the proof.
* [Relations.lean](Ebo/Relations.lean) matches untyped edges, reversals,
  composition and reachability on finite graphs. For each source, reachability
  expands each vertex once and retains each terminal edge witness. Reflexive
  closure adds a zero-step witness, including for isolated graph subjects.
  The evaluator returns `unknown` if it cannot bound the work.
* A rule can use a single positive pattern as its body. The rule preserves
  private variables inside premises and only exposed variables may appear
  in its head.

* [Reflection.lean](Ebo/Reflection.lean) describes a rule or ordered theory
  as inert RDF. Repeated occurrences of a variable share a slot within a
  clause. Two different rules have separate slots. The reflection is
  limited to single-evaluation scopes, 64 clauses and 128 premises in total.
* [GraphTypes.lean](Ebo/GraphTypes.lean) checks positive evidence for
  `at(view, T)`, flat graph records and output promises. For a single
  nominal promise on IRI values outside OWL, an absent type witness keeps
  the full candidate rows and records each unmet promise. Inspection
  results with unresolved promises are separate from ordinary rows.
  Structural subtyping compares required fields, multiplicities and
  function variance. Unsupported nominal comparisons remain open.
* [GraphComparison.lean](Ebo/GraphComparison.lean) checks one renaming
  across the entire dataset. After a first candidate it tries every
  bijection for small datasets with up to five blanks. The draft of
  `compareBlanks_sound` covers all three positive branches, including
  exact comparison with no blanks. Negative search completeness remains
  unproved. Simple entailment
  checks substitutions in both directions and allows several query blanks
  to name the same endpoint. A search above the budget stays open.
* Finite `forall` applies a one-parameter lambda in list order and stops
  at the first counterexample. An empty list passes without calling the
  predicate. Quantified claims over arithmetic domains remain open.
  `objects` on an IRI subject and predicate returns distinct endpoints.
  `singleton`, `union` and `successors` preserve exact set keys, separate
  from lists. The successor call needs a literal graph and IRI predicate.
  Native blank ordering, general patterns and recursive fixed points are
  outside this subset.
* [Cardinality.lean](Ebo/Cardinality.lean) covers Boolean two-argument
  `conforms` on explicit nodes, classes, subjects and objects of a predicate.
  Class membership follows type and zero or more subclass steps in the
  selected graph. The evaluator checks the whole schema before returning
  an answer. Direct property checks cover minimum and maximum counts,
  required values, classes, node kinds and supported datatypes. Qualified
  bounds count distinct matching values. Disjoint counts exclude matches
  of sibling shapes from all parents. A qualifier can test class, node
  kind, datatype and exact membership in a bounded RDF list. One layer
  of `node`, `not`, `and`, `or` and `xone` combinations can constrain
  a focus. Lists preserve repeated branches. Compiled branches and
  direct properties retain their source shapes. A rejected focus
  identifies the selecting shape but does not count separate issues.
  Cyclic or ambiguous lists,
  complex paths and full validation reports remain open.
  `canonicalize` on OWL snapshots projects visible facts without removing
  the original assertions.
* [Watch.lean](Ebo/Watch.lean) and [WatchCalls.lean](Ebo/WatchCalls.lean)
  track positive matches and private witnesses through supported edits,
  joins, projections and grouped counts. The verifier recomputes supported
  views and their matching assignments. Shared consumers of a cached edit
  and the runtime revision identifier remain outside this model.
* Exact decimal comparisons use the rational value. `signbit` can
  distinguish the two decimal zeros. For bounded scalar addition,
  subtraction, multiplication and division a decimal input keeps the
  result decimal, including the sign of zero. Each operand is limited
  to 256-bit magnitude and denominator. Exact powers allow signed
  integer exponents of magnitude at most 64. Zero to a nonpositive
  power is undefined. The tensor scalar conversion preserves a negative
  decimal zero. Scalar floating `signbit` observes the stored sign.
  The translation and decimal reader leave numeric spellings over
  5,000 bytes open. For example proofs, `Program.candidate` screens
  demanded exact scalar results against the 16,384-bit bound. This
  screen can decline an answer. It cannot supply a replacement value.
  Kernel checking still reduces `Program.answer` over mathematical
  integers for every host. Internal allocations and hidden intermediates
  of arbitrary builtins are outside the screen. Native floating powers
  remain open.
* [Exact.lean](Ebo/Exact.lean) and [Linear.lean](Ebo/Linear.lean) implement
  bounded exact complex arithmetic and matrix operations. The inverse
  computation checks both products. [Labels.lean](Ebo/Labels.lean) keeps
  logical IRI keys separate from physical storage slots for supported
  local vectors and matrices.
* The bounded floating array model applies `square`, `zerosLike` and
  `onesLike` at both precisions. Scalar arguments enter as Float64.
  `diag` preserves diagonal cells, including signed zeros, on vectors
  of at most 64 cells. A labelled vector supplies both output axes.
* [Packed.lean](Ebo/Packed.lean) covers bounded base64 and hexadecimal
  decoding, little-endian integer fields, byte slices and repeated index
  selections. Packing requires an exact round trip. Packed buffers are
  limited to 512 bytes, with at most 4,096 cells.
* The draft of `at_list_indices` states that every successful selection
  preserves both order and repetitions. `at_list_vector` covers the same
  selection through a whole-number tensor. `at_tensor_indices` relates
  bracket selection to dense gather for routes of up to 4,096 keys.
  The dense gather also limits its output to 65,536 cells.
* [IntegerTensor.lean](Ebo/IntegerTensor.lean) gives the proposed contracts
  for checked writes (`made_iff`), partial sums (`total_iff`) and ties
  (`firstMax_spec`). The evaluator checks nonzero stride products even for
  an empty tensor. `toList` counts every allocated list entry, up to
  1,048,576 entries at rank 128 or below. The 64-bit `arange` model takes
  unsigned indices and converts each output to signed 64-bit form.
  [Six original expressions](cases/answers_tensor_graph_context.ebo)
  retain their shared graph binding for later whole-graph comparison.

### Further coverage drafts

These definitions have not been built or checked. The last measured
counts above predate all of them. A definition alone does not certify
a result. The evaluator must construct a theorem for the original label.

* [Inventory.lean](Ebo/Inventory.lean) models the default header, repeated
  blocks, empty named graphs and recursive term components on an already
  decoded dataset. The proposed `common_witness` statement requires a
  single renaming across all headers, selections and nested bindings.
  `missing_iri` gives an obstruction independent of triple counts.
  `Admission.project` models the per-call header, assertion, selected
  source and fuel limits with explicit source and blank byte counts.
  `Admission.decoded` charges one unit per started 64-byte block after
  successful decoding. These conditional statements exclude aggregate
  boundary transfers. Source-label sizes are absent from file assumptions.
  General `graphEntries` calls and native blank labels in `termComponents`
  remain open. The concrete component reader covers bounded IRIs, typed and
  language-tagged literals, and four quote levels with IRI subjects.
  The default vocabulary for unshaped projections must be unique in a
  single source file. A declared shape still controls its own fields.
* [Routes.lean](Ebo/Routes.lean) checks composed gathers against forward
  selection. [Tables.lean](Ebo/Tables.lean) checks a complete finite
  function with up to 256 input tuples and two outputs. Table lookup
  decodes the retained layout and keeps the original witness count.
  [Protocol.lean](Ebo/Protocol.lean) models projected cuts on at most
  256 feasible rows and a retry after an absent acknowledgement. The
  analysis value retains the first conflicting pair or the separate
  delivery histories. A retry result makes no liveness claim.
* [ColumnOps.lean](Ebo/ColumnOps.lean) handles bounded Int64 vectors.
  [StoredColumns.lean](Ebo/StoredColumns.lean) checks integer packing
  for up to 64 entries in eight parts. [TextColumns.lean](Ebo/TextColumns.lean)
  and [TextQueries.lean](Ebo/TextQueries.lean) keep text values, language
  tags and typed keys distinct. The compressed text subset is ASCII.
  [TextRuns.lean](Ebo/TextRuns.lean) recognizes selected anchored and
  repeated character classes. Other regular expressions stay open.
* [Portable.lean](Ebo/Portable.lean) includes a UTF-8 round-trip condition.
  [ReadJson.lean](Ebo/ReadJson.lean) accepts up to 2,048 bytes of bounded
  JSON with Int64 numbers and distinct decoded keys. [Xml.lean](Ebo/Xml.lean)
  accepts up to 512 input bytes in a subset with nested elements,
  attributes and ordered mixed content.
* [Scored.lean](Ebo/Scored.lean) keeps exact score/value pairs through
  stable selection and concatenation. Integer scatter accumulates
  repeated destinations. Finite expectations apply the consumer once
  per outcome, so the same function is reused within one draw. The
  model admits at most 64 outcomes per expectation. Runtime-wide
  allocation and nested call budgets remain outside the model.
* [Attention.lean](Ebo/Attention.lean) covers a bounded CPU causal
  attention calculation and the first maximum after Float32 conversion.
  The rotary embedding subset is restricted to position zero and a
  single step of width two. Nonzero native trigonometry, other backends
  and end-to-end generation remain open.
* [Differentials.lean](Ebo/Differentials.lean) records first- and second-order
  Float64 actions on a scalar or array, or a list or record of inputs.
  It accepts direct parameter paths, addition, subtraction, multiplication,
  division by an inactive value, scalar broadcasting, negation, square,
  sum, mean and stopped gradients. A first-axis gather with literal
  indices scatters contributions in order on the reverse pass.
  A forward sweep follows dependencies back from the requested output
  slots before propagating tangents. A stopped branch still computes
  its primal. A standalone stop on a rank-zero floating array returns
  the scalar cell. The sweep retains repeated uses of one slot and
  distinguishes an absent contribution from a signed zero. Each input
  and seed tree shares one leaf budget across siblings. The limits are 16 inputs,
  32 cells per input, 64 total cells, 64 recorded operations and 256
  Jacobian or Hessian entries. For a scalar output, the second sweep
  differentiates the recorded pullback, retaining both operands of a
  product. A Hessian-vector product uses the direction directly. An
  operator value retains its closure. Constructing one does not establish
  its action on an argument. Higher orders, arbitrary captures, general
  broadcasting and nested derivative calls in a body stay open.

### What is defined

[Program.lean](Ebo/Program.lean) defines whole numbers, fractions, text,
Booleans, functions, recursion, blocks, `if`, lists, tuples, records and loops.
Collection operations include `count`, `map`, `iterate`, `ordered`, `first` and
`take`. Row enumeration uses distinct public keys in RDF order. Lists preserve
their original order.

The evaluator recognizes `Int`, `Rational`, `Bool`, `String`, `IRI`, `Term`,
`Graph`, `Snapshot`, `Rows`, `Pattern`, `List` and `Tensor`, as well as records
and tuples of types. It leaves uncertain coercions to the host. A tensor
type such as `Float32[2, 2]` makes a list into a tensor and checks the dtype
and shape of a tensor.

Of `std::logic`, `rule`, `theory`, `derive` and `conclusions` are defined. `derive`
applies the rules until nothing new appears. The types `Clause`, `Theory` and
`Derivation` are checked. It is `unknown` when Ebo might reach
its budget of probes or its limit on facts first.

`snapshot(g, infer: p)` with the profile `none`, `subclass`, `rdfs`, `rdfsClosure` or
`owlRL` is defined, and `match` on it. [Infer.lean](Ebo/Infer.lean) holds the rules of
`reason/rules.ebo`; a contradiction is an error. It is `unknown` when the closure is large.

[Rdf.lean](Ebo/Rdf.lean) defines RDF as Ebo has it:

- Two literals are equal if their spelling, datatype and language are equal. So
  `1` and `01` differ. Ebo lowers language tags before it compares them.
- A graph is a set of triples. `==` on graphs is equality of these sets and not
  isomorphism.
- A blank node belongs to the graph literal that contains it, so equal labels in
  two graphs are two nodes. `Graph.Isomorphic` is equality up to a renaming, and
  is proved to be an equivalence.
- A dataset has a default graph and a catalogue of named graphs.
  `dataset` can merge resources and `selectGraph` extracts one graph.
  A named snapshot of an empty graph succeeds. A missing name fails.
  Equality compares the catalogue as well as its triples. File aliases and
  public member selections follow their linked declarations.

[Match.lean](Ebo/Match.lean) defines queries as Ebo runs them, which is not how
SPARQL does:

- A pattern gives one witness for each assignment of all its variables. `keys` are
  its outputs without repetition, and `witness_count` counts the assignments.
- `&` multiplies witnesses, `|` adds them, `project` sums them, and `atLeast`
  counts a group once.
- `-` needs a snapshot in which the predicates on its right are closed. Without
  one, the result is `unknown`.
- An output that no fact binds, a wrong column and a capture that is no RDF term
  are errors. A variable without a value never reaches a result.

[Float.lean](Ebo/Float.lean) and [Tensor.lean](Ebo/Tensor.lean) define numbers and
tensors, and [Dense.lean](Ebo/Dense.lean) says what Ebo does with them:

- `Int1` to `Int64` and `UInt1` to `UInt64` hold exact whole numbers. A cell outside
  its dtype is an error. The draft defines addition, subtraction and
  multiplication for matching shapes and dtypes or one signed 64-bit scalar.
  Arithmetic, negation and unary matrix transpose write byte-aligned cells
  of the original dtype. Sums use a signed 128-bit accumulator and must
  return a signed 64-bit value. Both sums and first-maximum indices can
  read packed cells.
- `Float32` and `Float64` hold finite IEEE 754 numbers. `+ - * /` round the exact
  result once, to the nearest number and to an even last digit in a tie. A result that
  is not finite is an error. A number that meets a tensor takes its dtype.
- Shapes are row-major and broadcast from their last axes. `sum`, `mean`, `@` and
  `reduceSum(…, "left")` add from left to right and round after each step.
  `"pairwise"` adds halves, and `"wide"` adds in `Float64`.
- Of the operations of dense models, `arange`, `gather`, `chunk`, `concatLast`,
  `repeatAxis`, `meanLast`, `addmm`, `int8Linear`, `layerNorm`, `rmsNorm`, `softmax`,
  `silu`, `geluNew`, `square`, `onesLike`, `zerosLike`, `sqrt`, `rsqrt`, `sin` and
  `cos` are defined, for Float32 where
  numbers round. [Math32.lean](Ebo/Math32.lean) has the same math library as Ebo's CPU,
  so its answers have the same bits. A GPU uses its own, and nothing here covers it.
- `quantize` to `Int4` and `Int8` gives one scale for each row, and `dequantize`
  brings the weights back.

Other dtypes, groups of weights with offsets, unsupported axis combinations,
`exp`, gradients and general decimal arithmetic remain `unknown`. A signed
decimal zero is retained for conversion to floating point.

A record has a value only if all its fields have one. So with
`r = (a: one, b: 1 / 0)`, `r::a` ends with the error in `b`.

### What is proved

Each theorem holds for all inputs of the kind that it names, and uses no axiom
besides Lean's own three.

| Theorem | What it says |
| --- | --- |
| `Rdf.solve_iff` | `solve` finds a binding if and only if it extends the given one, makes every atom a triple of the graph, and binds no more than the atoms need |
| `Rdf.solve_nodup` | It finds no binding twice, in a graph without repeated triples |
| `Rdf.solve_same`, `Rdf.solve_rename` | The order of the triples and the names of blank nodes do not matter |
| `Rdf.Plan.mem_rows` | The rows of a plan with `&`, `\|`, `-`, `project` and `atLeast` are exactly the keys that its logical reading allows. It speaks about keys, not about the number of witnesses |
| `Program.answer_final` | A value or an error found without the host stays the same for every host and every higher step limit |
| `Program.translated`, in each file | The program is what [Syntax.lean](Ebo/Syntax.lean) computes from the syntax tree in the same file, its nodes are numbered without gaps, and every name leads to the innermost declaration around it |
| `Syntax.Certified.of_graph` | Such a program follows from its RDF syntax graph alone. `readFiles` computes the tree from any graph with the same triples, in any order |
| `Syntax.lookup_defs`, `index_unique` | The number of a definition leads to its own body and to no other |
| `Syntax.lexical_sound`, `find_here` | A name in a certified program leads to the nearest declaration of it, with nothing in between that could give the name |
| `Syntax.arrange_spec` | In a call with labels, each parameter gets exactly one argument, by its label or else by its place |
| `Syntax.decode_…` | One equation for each form of expression, such as `decode_binary`, and `decode_unknown` for all others |

`Program.translated` is the certificate of a translation. Lean's kernel checks it, so
[translate.ebo](translate.ebo) need not be trusted. A name that comes from
another file, from `...` or through a definition such as `lib = src::lib` is
taken as the linker resolved it.

To prove a property for all inputs, state it about `program.call`.
[Identities.lean](Ebo/Example/Identities.lean) does so for
[open.ebo](../integration/reflection/open.ebo).

```lean
theorem shifted_expanded (h : Host) (x : Int) :
    program.call h 10 Names.shifted [.int x] = program.call h 10 Names.expanded [.int x]
```

### Ebobo's rules

Ebobo, which generates graph programs, runs them as rules over tables of small
numbers. [RuleIr.lean](Ebo/RuleIr.lean) repeats the functions that match and join
rows there, and proves that they agree with `Match.lean`:

| Theorem | What it says |
| --- | --- |
| `RuleIr.matched_eq` | Sorting a table and searching it twice finds the rows with the wanted key, and no others, in tables below 16,384 rows |
| `RuleIr.derive_pattern` | The rule of a pattern gives the reference rows as numbers, in the same order and as often, or it refuses because a limit is exceeded |
| `RuleIr.mem_round` | After one round, a table holds its old rows and the keys of the patterns that write it, each once |

They hold for patterns with at most twelve variables and four outputs, if every
term has a number from 0 to 31 of its own and a table holds the triples of each
predicate. They do not cover the repetition of rounds, guards, or the steps that
read and paint a grid. They assume that `sortOrder` is a stable sort, that
`uniqueKeys` keeps each number once, and that the definitions here say what the Ebo
module does. `programs.py` tests the first two. The last was tested once, on 200
random rule programs against the module at commit 196cb8f, which is not public.

### Tensors on real hardware

These theorems are in [Float.lean](Ebo/Float.lean), [Tensor.lean](Ebo/Tensor.lean) and
[Backend.lean](Ebo/Backend.lean):

| Theorem | What it says |
| --- | --- |
| `Float.nearest_best`, `nearest_even` | Rounding picks the nearest number, and the even one in a tie |
| `Float.add_close` | A finite sum of two numbers is off by at most the share 2⁻²⁴ of the exact sum in `Float32`, or 2⁻⁵³ in `Float64`, also for the smallest numbers |
| `Tensor.offset_place`, `place_offset`, `expand_total` | Each index has one cell, and broadcasting fills every cell of the common shape |
| `Tensor.exact_sum_perm` | Exact sums do not depend on the order. `Float.add_not_associative` shows that rounded ones do |
| `Tensor.quantize_close` | A weight comes back within half a scale, plus what rounding the quotient adds, unless its code was cut off |
| `Backend.tiled_product`, `byPanel_product` | **CPU.** A matrix product in blocks, panels and groups of rows has the bits of the plain sums, however the loops are cut |
| `Backend.same_order` | **Threads.** So has any schedule that keeps the order of the terms of each cell |
| `Backend.fused`, `in_parts` | **Fused steps and vector lanes.** One pass over the cells, in parts of any size, has the bits and the errors of one array for each step |
| `Backend.Faithful.same` | **Compiled code.** Operations that give the right bits give the right products and sums |
| `Backend.sum_close` | The error of `sum` over n numbers is at most ((1 + u)ⁿ − 1) times the sum of their sizes, where u is the share above |
| `Backend.Order.certificate`, `two_backends` | **GPU.** The same bound for any order of additions, by the number of roundings on the longest path, and for the difference of two backends |
| `Backend.Order.metal4_close`, `metal16_sum` | The bound for the four and sixteen partial totals of the Metal kernels |

They are about models of the kernels that are written in Lean, not about the Rust,
Metal or WebGPU code. For real code they hold under these assumptions:

- The code adds in the order of its model.
- Each instruction, and each lane of a vector instruction, rounds as IEEE 754 says, to
  the nearest number. The CPU code does not fuse a product with a sum.
- For partial totals, no product is so small that it loses digits. This is the
  condition `Near` of the theorems. A fused product and sum is allowed there.

Results of Metal, WebGPU or generated code have not been compared with
Lean. The CPU has, with small tensors, as the next section says. The larger blocks
are compared with plain sums by the tests in
[dense.rs](../crates/ebo-runtime/src/program/dense.rs).

### Closed graph lookups

For a closed default graph without inference, `unique` counts distinct RDF
keys before decoding them. For example, two walks to the same name produce
one key and two witnesses. `ClosedPath.mem_keys` and `ClosedPath.keys_nodup`
show that the keys contain each endpoint exactly once.

* One key gives its scalar value (`single_resolved`).
* Zero or several keys give an invalid obligation (`single_obligation_iff`).
  The theorem retains the requested operation, subject, predicates and bag of
  endpoints. It requires readable endpoints. The current decoder handles
  IRIs, strings, Booleans, integers and exact decimals within the runtime
  limits. Distinct lexical forms stay separate RDF keys.
* `otherwise` evaluates a fallback only for established absence. An existing
  invalid request survives all observers (`observe_obligation`). Counting
  changes the request to `count` while retaining the evidence (`count_obligation`).

The translator resolves predicate steps from one default vocabulary in a
single file. The closed-path theorem above does not require inference.

### Additional access paths awaiting verification

[Shapes.lean](Ebo/Shapes.lean) checks cardinality per source before joining
the witnesses of different subjects. It covers nested fields, computed
selectors, supported derived relations, projections and ordered mapping.
The bounds describe distinct endpoints. The bag retains all witnesses.

For a direct, single-source step in a materialized view, `AccessPath`
records missing predicate coverage and any supported unnamed OWL witness.
An existential witness needs the membership, property and restriction
premises in the selected graph. It may establish existence without naming
a key. Incomplete paths cannot justify a fallback or settle uniqueness.
Bare open-snapshot cases and unsupported compositions remain unresolved.

The two inputs from `failures_paths.ebo` are preserved in
[obligations_paths.ebo](cases/obligations_paths.ebo). Each obligation case
requires a certified program, a matched invalid `unique`, a proof and comparison
for every result, and successful execution. The comparison checks graph
triples, the source of graph `g` in each runtime snapshot, the path label,
operation, status, bounds, reasons, keys, values and witness count.

Run the focused checks after building both tools.

```sh
python3 lean/programs.py lean/cases/obligations_*.ebo lean/cases/answers_path*.ebo \
    lean/cases/failures_default.ebo lean/cases/unsupported_paths.ebo
```

### What is tested

Nothing here is a proof about the Rust runtime. [programs.py](programs.py) tests
the definitions against it:

```sh
python3 lean/programs.py
```

For a quick check, run `python3 lean/programs.py lean/cases/answers.ebo`.
Run `python3 lean/programs.py --only rejections` to check the comparator itself.
[rejections.ebo](rejections.ebo) supplies 15 expected observations and 12
adversarial controls for the rejected-row fixture. This check only needs the CLI.

It takes the programs in [cases](cases), the examples and random programs from
[generate.ebo](generate.ebo). The native generator uses keyed Ebo random streams.
A seed and index reproduce a case independently of batch size. Historical Python
seeds used a different stream. For each program the runner compares the syntax tree in the Lean file
with the graph that `ebo proof lean --graph` prints, every proved answer with
`ebo run`, and every proved error with an error of `ebo run`. A program that fails
while Lean has all of its answers is a problem, and so is the opposite. The report
counts the results that could not be compared. Floating point answers must have the same
bits, including the sign of zero.

### What stays trusted

- Lean's kernel, and the definitions in this directory as a description of Ebo.
- Ebo's parser and linker, which make the syntax graph. The test compares the graph
  with the tree, but does not check that the graph is right about the source.
- The explicit RDF inputs for theorems marked `fileInputs`. Source labels
  are checked during runtime comparison and do not enter these theorems.
- The Rust runtime, as far as the tests do not reach.
- Ebo stops at limits that the definitions lack, such as the size of a number.

## Checkers

Ebo accepts a conclusion when a small checker accepts its certificate. The
proofs here show that two of these checkers accept only true conclusions. They
use Lean 4.19.0 and no other library.

| Checker | Theorem | What it says |
| --- | --- | --- |
| [Proof kernel](../crates/ebo-kernel/src/lib.rs), concrete claim | `Kernel.check_sound` | In every model where the rules are valid and the facts hold, the goal holds, and so does every step |
| The same, as a derivation | `Kernel.check_derives` | The goal is derivable from the facts by the rules |
| Proof kernel, proposed rule | `Kernel.checkRule_sound` | The rule is valid in every model of the theory, for every choice of values for its slots |
| [`ebo-reflect --prove`](../crates/ebo-cli/src/bin/ebo-reflect/open.rs) | `Polynomial.check_sound` | Two expressions that agree on the checked grid agree on all integers |

[Audit.lean](Ebo/Audit.lean) fails the build when any theorem uses an axiom
besides Lean's standard `propext`, `Classical.choice` and `Quot.sound`. An
unfinished proof would show up there.

### Run

Install [Lean](https://lean-lang.org/install/). It reads the version from
`lean-toolchain`. Then, from the repository root:

```sh
(cd lean && lake build)
cargo build --locked -p ebo-cli --bins
cargo build --locked -p ebo-runtime --example kernel_cases
bash lean/check.sh
```

To check one certificate of your own program:

```sh
target/debug/ebo proof issue examples/review.ebo > target/review.proof
target/debug/ebo proof export examples/review.ebo target/review.proof > target/review.cases
lean/.lake/build/bin/ebo-lean-check target/review.cases
```

### What is compared

The theorems are about Lean definitions that follow the Rust code. They say
nothing about the Rust code by themselves. `check.sh` runs both on the same
input and stops at the first difference:

- 16,016 generated kernel questions, half of them damaged on purpose, with both
  sides of the size and work limits. Every kind of error occurs. Rust and Lean
  must report the same error at the same step, or the same trace.
- Certificates of four example programs, as issued and with one wrong step.
- Two polynomial identities, as issued and with a wrong value, a missing or
  repeated point, a wrong degree or a false claim.

This is a test, not a proof that the two agree on every input.

### What stays trusted

- Everything before the kernel: the parser, the translation of a program into
  rules, facts and a goal, and the scan that finds no excluded match.
- The facts themselves. The theorems say what follows from them.
- Lean's kernel, for the theorems. The comparison also relies on Lean's
  compiler, on the Rust compiler and on the code that writes and reads cases.

Both checkers may refuse a true claim. The theorems do not cover completeness,
floating-point numbers, or the exact rational laws of `prove` and `orient`.

## Files

| File | Content |
| --- | --- |
| [Ebo/Kernel.lean](Ebo/Kernel.lean) | Kernel model and its proofs |
| [Ebo/Polynomial.lean](Ebo/Polynomial.lean) | Model of the grid check and its proof |
| [Ebo/Program.lean](Ebo/Program.lean) | What Ebo programs mean |
| [Ebo/Rdf.lean](Ebo/Rdf.lean) | Terms, graphs, datasets and isomorphism |
| [Ebo/Match.lean](Ebo/Match.lean) | Patterns and plans, and the proof that matching is sound and complete |
| [Ebo/Float.lean](Ebo/Float.lean) | Rounding of `Float32` and `Float64`, and its error |
| [Ebo/Tensor.lean](Ebo/Tensor.lean) | Shapes, broadcasting, sums, products and quantization |
| [Ebo/Math32.lean](Ebo/Math32.lean) | `exp`, `tanh`, `sin` and `cos` in Float32, as Ebo computes them |
| [Ebo/Dense.lean](Ebo/Dense.lean) | Ebo's operations on tensors, with their errors |
| [Ebo/Backend.lean](Ebo/Backend.lean) | What kernels must keep, and error bounds for other orders |
| [Ebo/Value.lean](Ebo/Value.lean) | Expressions and values |
| [Ebo/RuleIr.lean](Ebo/RuleIr.lean) | Ebobo's joins, and the proof that they find what the reference finds |
| [Ebo/Syntax.lean](Ebo/Syntax.lean) | The syntax tree, the program that it means and the check of its names |
| [Ebo/Translation.lean](Ebo/Translation.lean) | What the certificate of a translation is worth |
| [Ebo/Answers.lean](Ebo/Answers.lean) | The commands `#certify` and `#answers` |
| [translate.ebo](translate.ebo) | Writes a program's graph as Lean |
| [cases](cases) | Programs that both must answer, both must fail, or Lean must leave open |
| [programs.py](programs.py), [generate.ebo](generate.ebo) | Compare Lean with `ebo run` |
| [Main.lean](Main.lean) | Reads cases and compares answers |
| [obligation.rs](../crates/ebo-runtime/src/obligation.rs) | Writes kernel cases |
| [kernel_cases.rs](../crates/ebo-runtime/examples/kernel_cases.rs) | Generates kernel cases |
