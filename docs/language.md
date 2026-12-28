# The Ebo language in one place

Ebo is a graph-native, evidence-aware, neuro-symbolic programming language.
It combines functional expressions, relational queries, logical rules,
constraints, tensor computation and automatic differentiation.
Its representation and checking mechanisms expose the evidence that supported
an answer, rather than treating every result as an opaque value.

The [language profile](https://lyxsus.github.io/ebo/overview.html#language-profile)
classifies the language, and separates current implementation coverage from
research goals. This tour describes notation and commands; each section names
the guide with the full rules. To learn Ebo step by step, start with
[your first query](https://lyxsus.github.io/ebo/intro.html).

Ebo source has three entry points. Pass one to a command with `--start`.

| Entry | Accepts |
| --- | --- |
| `dataset` | Namespace declarations, ground facts, named graphs including empty graphs |
| `program` | Dataset statements, imports, immutable definitions and expression statements |
| `expression` | One expression without a final period |

## A record

```text
:: = <https://example.org/review/>.
bo: Researcher, Reviewer { employer lab, west; topic graphs, logic }.
```

The record describes six triples. Whitespace has no structural meaning.
One colon introduces class assertions, two qualify a name, commas add values,
semicolons separate properties and a period ends the statement.

## Modules and pattern algebra

Start with an explicit [package](packages.md). In edition `"2027"`,
bindings are private until exported with `pub`. A prelude is an ordinary
namespace. Opening a projection brings just the listed declarations into
scope. The following [program](../examples/scopes/explicit.ebo) returns 14.

```ebo
{ Int } = std::types.
{ sum, map } = std::prelude.
square(x: Int) = x * x.
result = sum(map(square, [1, 2, 3])).
```

`src::metrics` resolves a sibling and `project::prelude` starts at the
project root. `packages::policy` selects a dependency alias in `package.ebo`.
Use `ebo package fetch` to acquire and pin it. [Atlas](../integration/atlas/README.md)
includes a vendored package and a `package.lock.ebo` for offline replay.

[Two patterns](../examples/queries/witnesses.ebo) ask whether the same reviewer
covers two topics. Keep `?w` public until after the join to require one shared
work. Project it away on each side to allow independent choices.

```text
onTopic(t) = pattern(?r, ?w) { ?w { author ?r; topic $t }. }.
same = project(onTopic(graphs) & onTopic(logic), ?r).
separate = project(onTopic(graphs), ?r) & project(onTopic(logic), ?r).
```

In the example pool, Bo and Cy qualify for `same`. Di and Eli also qualify
for `separate`. The [shortlist](../examples/queries/shortlist.ebo) imports a
[pattern library](../examples/queries/library.ebo) and returns Bo and Eli.
`whyNot` explains Cy's single distinct paper and Di's conflict with Ada.

Use `package link` to inspect dependencies, `doc` to print Markdown or
`run --select Fellow examples/names/cycle-a.ebo` to force one export.
All three accept `--json`. Network access defaults to off. Read the
[package guide](packages.md) for dependencies and pins, and the
[module guide](modules.md) for cycles, pattern algebra and evidence.

## Types, inference and validation

[Inference](../examples/reasoning/inference.ebo) starts with `lab employs bo`.
An inverse property gives `bo employer lab`. A domain and subclass establish
that Bo is a Researcher. `why` shows the premises for each step.

```text
staff = pattern(?who: Researcher, ?where: Organization) {
    ?who employer ?where.
    ?who: Researcher.
}.
ctx = snapshot(g, infer: owlRL).
after = match(ctx, staff).
why(after, who: bo, where: lab).
```

The body filters candidates. The signature checks each returned row.
`check` checks linked declarations and calls without loading graph data.
`run` retains inspection results when a promise is unresolved. Add
`--checked` to require all evaluated promises and explicit validations
before printing results.

[Targets](../examples/reasoning/targets.ebo) validates a raw graph and its
RDFS closure. The range declaration adds a target for whom email is missing.
[Reports](../examples/reasoning/reports.ebo) queries a report as RDF.
See the [reasoning guide](reasoning.md) for the supported rule and constraint
tables, explanation format, diagnostics and limits.

## Reduction and exact solving

```text
Square = pattern(?x: Int, ?y: Int) { ?y == ?x * ?x. }.
forward = solve(Square & (?x == 3)).
backward = solve(Square & (?y == 9)).
```

[Run this relation](../examples/math/constraints.ebo) in either direction.
The forward request gives `(3, 9)`. The backward request gives `(-3, 9)`
and `(3, 9)`. Each explicit answer is checked against the original goal.

[Reduce](../examples/math/reduction.ebo) a shared expression in stages.
[Inspect](../examples/compiler/guarded.ebo) the assumptions of a rewrite.
[Retry](../examples/math/search.ebo) a finite search with a larger budget.
An incomplete search retains the problem and reports why it stopped.
See the [solving guide](solving.md) for statuses, certificates, limits and
the distinction between `fixpoint(step)` and all solutions of a recursive equation.

## Exchange and incremental queries

Run `target/debug/ebo run --json examples/queries/live.ebo`. The first
correction removes a witness. Only the second removes Bo's first work
from the results. Every step checks against a clean rebuild.
Try `target/debug/ebo data exchange inspect examples/data/program.ebo` to read
a function without invoking it. The [exchange guide](exchange.md) covers
explicit execution, the portable RDF vocabulary and the local store.

## Linear algebra and planning

Run `target/debug/ebo run --checked examples/math/contraction.ebo`.
Bo and Cy each cover two topics. Counting distinct works gives Bo two
and Cy one. `target/debug/ebo run --json examples/compiler/plans.ebo`
compares the legal CPU kernels. The [planning guide](planning.md) explains
which observations each plan preserves and how the numerical checks work.

## Neural messages

```sh
target/debug/ebo run --checked --model examples/neural/scorer.json \
    --allow-backward https://example.org/review/backward7 examples/neural/messages.ebo
target/debug/ebo model neural exchange examples/neural/scorer.json examples/neural/frame.ebo \
    --compact --allow-backward https://example.org/review/backward7 \
    --incoming examples/neural/incoming.json
target/debug/ebo model neural attention examples/neural/pool.json
```

The [source program](../examples/neural/messages.ebo) returns scores and
keyed gradients. The exchange runs the scorer in a separate process and
checks the result against direct evaluation. The [neural guide](neural.md)
covers the binary format, explicit grants, proposals and numerical limits.

## Interactive views

```sh
target/debug/ebo run --checked examples/ui/assignment.ebo
target/debug/ebo app ui replay --html examples/queries/live.ebo history \
    https://example.org/review/bo https://example.org/review/b1 > target/witnesses.html
```

Open `target/witnesses.html` to follow Bo's evidence. The first change
removes a witness and preserves selection. The next removes the row.
The [interactive guide](interactive.md) explains local ranking, scriptable
actions, approvals and durable receipts.

## Checked discovery

```sh
target/debug/ebo run --checked --select separated examples/compiler/observations.ebo
target/debug/ebo run --checked --select observed examples/compiler/contract.ebo
target/debug/ebo run --checked --select summary examples/neural/attention.ebo
```

The first example finds an assertion deletion that separates two identical
OWL closures. The second asks how many facts a reviewer query needs to
read. The third searches for a mergeable attention message. See the
[discovery guide](checked-discovery.md) for the grammar, search limits,
evidence, reference fallbacks and read-only comparison with TransDisco.

## Live eligibility

```sh
bin=target/debug/ebo
model=examples/ui/ranker.json
$bin run --checked --select history --live-ranker "$model" examples/ui/live.ebo
$bin app ui replay --html examples/ui/live.ebo history --live-ranker "$model" \
  https://example.org/review/q https://example.org/review/bo > target/shortlist.html
```

Open `target/shortlist.html` to follow Bo through six revisions.
Removing one topic changes the explanation and score. Removing the
second leaves only one qualifying paper. A later employer change
introduces a conflict. Inspect the rejected keys as well as the ranked
shortlist. The [live policy guide](live.md) includes the watched policy,
fresh comparisons and a script that rechecks pending actions at delivery.

## Executable plans

Run `target/release/ebo run --checked examples/compiler/execute.ebo`
to see how the required observation changes the reads. The [execution guide](execution.md)
covers replay, permissions, drift and a discovered attention reduction.

## Representation discovery

Run `target/release/ebo run --checked examples/compiler/retain.ebo`
to see why preserving six answers can require 256 mutable states. The
[representation guide](representation.md) includes byte costs and packed sets.

## Distributed execution

Use `target/release/ebo run --checked examples/compiler/distributed.ebo`
to inspect a three-worker placement. [Run the local processes](distributed.md)
to interrupt a read, recover the remaining fragments and verify the result.

## Accelerator execution

Run the [combined policy](../examples/compiler/pipeline.ebo) across
the query plan, stored index, worker placement and live view. Compare it
with the [training example](../examples/neural/device.ebo), which scores
a graph, computes gradients and produces an immutable model update.

```sh
cargo build --release --locked
target/release/ebo run --checked --live-ranker examples/ui/ranker.json \
  --device auto examples/compiler/pipeline.ebo
target/release/ebo run --checked --model examples/neural/scorer.json \
  --allow-backward https://example.org/review/backward7 \
  --device auto examples/neural/fit.ebo
```

Use `--device metal` on macOS to require GPU execution for these
operations. The [accelerator guide](accelerator.md) covers receipts, scope,
the independent CPU check and the browser replay.

## Independent proof replay

```sh
target/debug/ebo proof issue examples/review.ebo | target/debug/ebo proof verify examples/review.ebo -
```

A verifier reloads the request and raw assertions, reconstructs each binding
and checks the selected row using a dependency-free Horn kernel. The same
commands accept linked programs with rules, inference, paths, `atLeast` and
exclusions. Add a name to choose one of several answers. See the
[certificate format and trust boundary](proofs.md).

## Rules and evidence

[Declare rules, derive a closure and query proofs as RDF](logic.md).
Run `target/debug/ebo run --checked examples/logic/rules.ebo` for the
seven reviewer pairs and two supports for the selected answer.

## Self-hosted analysis

[Run Ebo-written RDFS and scalar typing rules](self-hosting.md).
`target/debug/ebo check --self-hosted --json examples/logic/scalar.ebo`
infers Bool without executing the input program.

## Verified rule discovery

[Mine and check reusable shortcuts](rule-discovery.md) with
`target/debug/ebo run --checked examples/logic/discovery.ebo`.
Every accepted shortcut expands to a proof in the original theory.

## Verified scalar compiler

[Compile with Ebo rules](verified-compiler.md) and independently
verify the instructions and proof before executing them.

```sh
cargo build --locked --workspace
target/debug/ebo proof compile examples/logic/scalar.ebo | target/debug/ebo-verify examples/logic/scalar.ebo - --run
```

The example returns `true` after checking 31 proof steps. Omit `--run` for
verification alone. [Inspect the generated graph](../examples/logic/emit.ebo)
from an ordinary program.

## Lossless datasets

[The main data example](../examples/data.ebo) contains 22 default triples, five
in `shapes`, an empty graph named `pending` and six blank nodes. Try the
[identity, reification and collection examples](../examples/README.md#data-only-files)
with the same commands.

- `data roundtrip` rebuilds the dataset, reads it again and checks equality up to a single
  renaming of blank nodes. It then writes the original bytes reconstructed from
  the syntax tree. Add `--check` for the counts alone.
- `data export` regenerates Ebo using full IRIs and explicit list cells. Select a
  standard format with `--format trig|nquads|turtle|ntriples`. The command
  refuses a target that would lose information, including an empty graph.
- `fmt` writes a formatted document with the same tokens and comments.
  It indents with four spaces and separates top-level function, shape and
  graph blocks with an empty line, keeping import groups and simple facts
  compact. `fmt --check` exits with status 1 when the source would change.

All three commands take a path or `-` and write to stdout. See the
[data profile](data.md) for the identity rules, interchange matrix,
version selection, Rust API and diagnostics.

## Editor support

Use the [VS Code extension](../editors/vscode/README.md) or point an editor's
language server command at `target/debug/ebo` with the
argument `lsp` for `.ebo` files. The server communicates over stdio and
uses full-document synchronization, UTF-16 positions, syntax and lint
diagnostics, document symbols and formatting. Open a library and its client
together for scoped completion, definitions, references and rename. Semantic
requests see only open buffers and never fetch imports. Hovers show types
and deferred checks. [Opt in](../editors/vscode/README.md#inspect-graph-evidence)
for inferred types, validation, watch updates, rejection reasons and links to proof sources.

Try an editor recovery case. The command reports the error, prints `kept` on
line two and exits with status 1.

```sh
printf 'broken = .\nkept = 42.\n' | cargo run --locked -- inspect symbols -
```

## First program

[examples/review.ebo](../examples/review.ebo) reads [review.ttl](../examples/review.ttl).
Run it with `cargo run --locked -- run examples/review.ebo`.

```text
:: = <https://example.org/review/>.
ctx = snapshot(load("./review.ttl"), infer: subclass).

works = pattern(?r, ?w) {
    q { optedIn ?r; topic ?t }.
    ?r: Researcher.
    ?w { author ?r; topic ?t }.
}.

rows = match(ctx, works).
why(rows, r: bo, w: b1).
```

The CLI prints seven distinct pairs from nine complete bindings. The two
occurrences of `?t` have to agree. For Bo and b1, both graphs and logic
satisfy that constraint. The explanation starts with the graphs witness.

```text
why(?r = ::bo, ?w = ::b1) · 2 witnesses
  1  ?t = ::graphs
     #2  q optedIn bo.
     #6  q topic graphs.
     bo: Researcher.  (by subclass)
       #10  bo: Fellow.
       #1  Fellow rdfs::subClassOf Researcher.
     #18  b1 author bo.
     #19  b1 topic graphs.
```

The numbers are one-based assertion ordinals in this load of the Turtle
file. The trace abbreviates the standard subclass predicate as
`rdfs::subClassOf`. Each witness includes one grounded path per condition. Change the
last line to `why(rows, w: c1, r: cy).` to see a direct Researcher assertion.
Removing one topic from b1 leaves a single witness for Bo and b1. Removing
both drops that pair and retains Bo and b2.

### Local query scope

- Declare concrete vocabularies, use simple immutable bindings and end with
  one `why` call on a `match` result. Supply exactly one named IRI per output.
  All definitions are checked before the one selected dependency is opened.
- `load` takes a quoted local path relative to the resolved program directory.
  The CLI confines reads to this directory or the nearest declared
  [project root](modules.md#where-sources-come-from). Absolute paths,
  URLs and symlink escapes fail. Use trusted local projects. The library
  lets a host authorize an exact resource or supply bytes directly.
- Supply one Turtle graph of IRI triples. Use absolute IRIs or an explicit
  Turtle base. Duplicate assertions retain separate origins. Blank nodes,
  literals, imports and general expression evaluation are outside this query profile.
- `infer: none` uses assertions. `infer: subclass` also follows subclass
  edges for type membership. A pattern body accepts positive triples with
  fixed predicates, class headers and fields. Each row is a distinct
  projection in signature order. An output hint checks each projected row.
- `--json` prints full IRIs in `columns`-ordered `keys` and the `selected`
  tuple. The selected row's `witnesses` include all variable bindings in
  `terms` and assertion triples in `paths`, in source condition order.
  Proof replay checks each path against this snapshot before printing.

| Exit | Meaning |
| --- | --- |
| 0 | Successful query, including zero matches. A missing selection produces empty witnesses and a diagnostic on stderr. |
| 1 | Syntax, resolution or Turtle error. An unmet output hint also exits 1 and preserves inspection results with an extra `unproven` array in JSON. |
| 2 | Usage or I/O failure, denied dependency or internal execution error. |

## Data and code

The remaining examples illustrate the wider grammar. Use `check` to parse them.

```text
:: = <https://example.org/review/>.
ex:: = <https://example.org/>.
rdf:: = <http://www.w3.org/1999/02/22-rdf-syntax-ns#>.
people:: = <https://example.org/people/>.
rules = src::rules.
remote = src::<https://example.org/people.ebo>.

ex::bo: people::Researcher.
ex::bo employer lab.
ex::bo { home _:a; office _:a; trip [lab, west, lab]; badge {} }.
_:a: Address { city "თბილისი"@ka }.
claim { rdf::reifies <<(ex::bo employer lab)>>; source feed }.
graph incoming { ex::bo: Reviewer. }.
proposed = graph { ex::bo: Reviewer. }.
```

- Top-level facts belong to the default graph. A named graph statement
  preserves the graph name, even with an empty body. A graph expression
  constructs a value. Only the program entry admits definitions and imports.
- A namespace provides IRI spelling. An import names a module dependency.
  Linking, permissions and name resolution are separate from parsing.
- In RDF object position, braces denote a fresh blank node. An explicit
  label shares a blank node within a dataset. A short triple can use a label,
  but an inline blank node needs a record, as in `bo { employer { name "Lab" } }.`
  This makes a missing colon in `bo: Researcher { employer lab }.` a syntax error.
- Brackets preserve order and repeats. They denote an RDF collection in data
  and a list in an expression. A triple term in `<<(s p o)>>` describes a triple.
  Asserting its enclosing statement alone does not assert the described triple.
- Commas in a class header assert every class. Use an expression to form a union
  or an intersection. `Fellow <: Researcher.` is a subtype proposition.
  Use `Fellow rdfs::subClassOf Researcher.` to write the RDF fact.

## Names are values

Browse the [standard library](https://lyxsus.github.io/ebo/std.html) to see every namespace and copy imports. The [checkout example](../examples/shop/checkout.ebo) uses a [prelude](../examples/shop/prelude.ebo) to re-export selected names from a [shipping policy](../examples/shop/shipping.ebo).

```text
:: = <https://example.org/review/>.
org:: = <https://example.org/org/>.
...std::types::{Float32}.
...std::math::{vec}.
...std::tensor::{linearAlgebra}.
people = src::people.
personClass = people::Researcher.
math = linearAlgebra(Float32).

bo: <https://example.org/people/Researcher> { employer org::lab }.
features = vec([3, 4]).
score = math::norm(features).
calculate(math, x, y) = math::add(x, y).
select(ns, key) = ns::(key).
invert(A) = std::tensor::inverse(A).
```

The [namespace examples](../examples/names/overview.ebo) separate three ideas.

| Spelling | Meaning |
| --- | --- |
| `:: = <urn:r:>.` | Bind the default vocabulary. `::bo` explicitly selects the default even if a local definition shadows `bo`. |
| `org:: = <urn:o:>.` | Concrete vocabulary declaration. In code this abbreviates `org = vocabulary(<urn:o:>).` |
| `base = <urn:o:>.` | Bind an ordinary IRI value. No implicit conversion or network access. |
| `people = src::people.` | Bind a sibling module. Select its public members by name. |
| `ns::lab` and `ns::(key)` | Look up the literal name lab or evaluate the key first. |
| `::` | Refer to the default vocabulary value in code. |

The data entry accepts concrete IRI declarations and static names. Imports,
dynamic lookup and computed vocabulary bindings require a program. The checker
also accepts the 0.1 spellings `namespace org "urn:o:".`, `import "./people.ebo" as people.`
and `import {A, B} from "./people.ebo".` for compatibility.

**Token boundaries.** Keep a static path together. `a::b::c` is one qualified
reference. `a ::b ::c.` is a triple with two explicitly default-qualified terms.
Use `bo: ::Person.` with a space to keep the class colon distinct. Whitespace
around declaration punctuation and between complete tokens is insignificant.

**Linking contract.** A namespace relates local names to typed
values and their origins. A vocabulary constructs IRIs by exact concatenation,
without inserting a slash or hash. A closed module must report missing exports.
With no explicit default, RDF names use the logical resource IRI without
its fragment, followed by `#`. A standalone file uses its absolute file URL,
which changes on relocation and can expose private paths. Set an explicit
vocabulary or a [package base](../integration/identity/package.ebo) for shared data.
Asserted local RDF names are public module members. Ordinary explicit-module
bindings still need `pub`. Re-exporting preserves the original term. Merge identical
bindings while retaining origins, and report competing values at unique lookup.
Import order and OWL equivalence cannot resolve an RDF term collision.

The [linker](packages.md) resolves static dependencies, forwarding
and cycles. To traverse RDF edges, bind the graph explicitly. For example,
`self[::bo]::employer` retains the RDF keys and [path evidence](paths.md).
[Records](structures.md) and modules use `::` for member selection.

## Expressions and types

```text
age: Int = 21.
square(x: Int): Int = x * x.
Square(x, y) = y == square(x).
AtLeast(n)(x) = x >= n.
Employed = Researcher & { employer: Company+; email: String? }.
about(t: Topic) = pattern(?r: Researcher, ?w) {
    ?w { author ?r; topic $t }.
}.
law = forall(Int, x => x + 0 == x).
weights = solve((M @ ?w) == target).
```

- `=` defines a local name. `==` compares expressions. No leading keyword is
  required. Parsing `square(?x) = 9.` produces a diagnostic suggesting `==`.
- In a fact, `bo: Researcher.` asserts a class. A colon on a definition or a
  parameter introduces a type expression. Inside a pattern, `?r: Researcher.`
  requests membership evidence. An output hint has a separate proof obligation.
  The [output policy](foundations.md#one-expression-language-different-questions)
  keeps candidates visible during inspection and requires evidence before
  returning a fully checked result.
- In an expression a bare name refers to a definition, a parameter or an import.
  Write `::name` for an RDF term. Facts, patterns and types read a bare name as a
  term. An unbound name in an expression is error M003, with the closest spelling.
- `if test then yes else no` chooses between two expressions. The condition is
  evaluated first, then only the selected branch. Both branches are full
  expressions, and conditionals associate to the right. Parenthesize a
  conditional when using it as an arithmetic operand, call argument, index,
  receiver, or condition of another conditional. A conditional cannot be used
  as an unparenthesized lambda condition. For example,
  `if ready then (if cached then local else remote) else wait` makes the nesting
  explicit. `if(ready, yes, no)`, `when { test: value; otherwise: value; }`,
  and the guarded-choice form `if { test => value; else => value }` remain
  supported. `&`, `|` and `!` combine tests, and skip a right side that cannot
  matter. The words `if`, `then`, and `else` remain ordinary identifiers outside
  their contextual delimiter positions.
- `?x` is a logical variable. `$t` captures a lexical value inside a pattern.
  A pattern signature lists its projected variables. Other witnesses stay local.
- In an expression, a structural type uses `{ property: Type }`. The proposed
  value counts are exactly one by default, zero or one with `?`, zero or more
  with `*`, and one or more with `+`. Group a compound field type with parentheses.
  The grammar checks spelling only. [data.ebo](../examples/data.ebo) also shows
  a SHACL shape expressed directly as RDF.
- Call arguments may have labels. Definitions use the same surface form as
  calls. A second syntax check requires a local head and distinct bare or
  annotated parameters across the parameter groups. It rejects duplicate
  definitions, duplicate pattern outputs and captures outside a pattern.

### Precedence from tightest to loosest

| Syntax | Grouping |
| --- | --- |
| `f(x)(y)`, `a[i]`, `v::{x, y}` | Calls, indices and selectors, left |
| `^` | Power, right. `-x^2` means `-(x^2)` |
| `!`, unary `+`, unary `-` | Prefix |
| `*`, `/`, `@` | Left, including matrix contraction and binary relationship composition |
| `+`, `-` | Left |
| `..` | One interval |
| `==`, `!=`, `<`, `<=`, `>`, `>=`, `<:`, `in` | No comparison chains |
| `&` | Left |
| `\|` | Left |
| `implies` | Right |
| `->` | Function type, right |
| `x => body` | One-argument lambda, right |
| `if test then yes else no` | Conditional expression, right-associative; branches are full expressions |

`+` also joins two strings: `"hello, " + name`. It does not turn a number
into text; `format("layer ", n)` does.

Write `(A & B) == A` for inclusion by intersection. `A & B == A` compares B
with A first. Use `implies` for implication. `=>` begins a lambda body or a guarded-choice value. Conditional syntax uses
contextual `if`, `then`, and `else` delimiters. Parentheses make nested conditions
and use as an operand explicit.

### Lexical rules and limits

Names use Unicode word characters and cannot begin with a decimal digit.
The reserved unqualified words are `namespace`, `import`, `as`, `from`, `graph`,
`pattern`, `in`, `implies`, `true` and `false`. Use a qualified name or an
absolute IRI for other spellings. `pub`, `shape`, `if`, `then`, `else`, `when` and `otherwise` are contextual.
`#` starts a line comment outside tokens.
Strings use double quotes and JSON-style escapes. Language tags attach directly
as in `"Bo"@en`. For matrix multiplication following a string, separate `@`
from the string with whitespace. A decimal point requires a digit on each side.

Executable queries and [datasets](data.md) share absolute IRI
validation and concrete vocabulary expansion. [Modules](modules.md)
and [reasoning](reasoning.md) have separate execution boundaries.
A syntactically valid edit can change meaning.
Replacing the comma in `bo: A, B { p v }.` with a period creates two legal
statements.

[Inspect a program as RDF](https://lyxsus.github.io/ebo/verified-compiler.html#inspect-a-program-as-rdf) or [replay an integer polynomial proof locally](../integration/reflection/README.md).
