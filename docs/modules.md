# Modules and patterns

New modules explicitly choose public names and standard library imports.
Read [packages and preludes](packages.md) for dependencies, [structural
contracts](structures.md) for module interfaces and [graph paths](paths.md)
for the meaning of selection on a graph-bound subject.

[Start here](../README.md) · [Example index](../examples/README.md) · [Tests](../conformance/README.md#m3-acceptance)

**When must two matches use the same paper?** Keep `?w` visible across
the join when its identity matters. Project it out before the join when each
side may choose its own paper. Both queries use the same graph and functions.

```sh
cargo build --locked
target/debug/ebo run examples/queries/witnesses.ebo
target/debug/ebo run examples/queries/shortlist.ebo
target/debug/ebo run --json examples/queries/shortlist.ebo
target/debug/ebo run --select middle examples/queries/what-if.ebo
```

| Result | Public keys | Complete assignments |
| --- | --- | --- |
| `same` | bo, cy | 2 |
| `separate` | bo, cy, di, eli | 5 |
| `once` in [reuse](../examples/compiler/reuse.ebo) | 7 reviewer and work pairs | 9 |
| `twice` in reuse | The same 7 pairs | 13 |

## Link a module

```text
...std::rdf::prelude.
:: = <https://example.org/review/>.
lib = src::library.
ctx = snapshot(load("../review.ttl"), infer: subclass).
rows = match(ctx, lib::works(::q)).
why(rows, r: ::bo, w: ::b1).
```

Run that fragment from the [queries directory](../examples/queries) under
the [example project](../examples/ebo.json). The importing program supplies
`q`. The library expands the predicates in its own vocabulary.

- `check` parses a source without reading its dependencies.
- `package link` registers declarations and resolves static imports. It reports source
  locations, SHA-256 digests, exports and origins. `doc` prints a Markdown
  page from the same declarations and preceding `#` comments, and with
  `--rdf` a dataset that `reflect(src::library)` also returns. Neither
  command loads query data or forces a value.
- `run` evaluates the entry file's value definitions and observations. Imported
  values are forced only when needed. An imported top-level query never runs.
  `run --select name` forces just that export. A path like `b::a::Researcher`
  works too. Selection leaves unrelated entry expressions dormant.

```sh
target/debug/ebo package link --json examples/queries/shortlist.ebo
target/debug/ebo doc examples/queries/library.ebo
target/debug/ebo run examples/names/templates.ebo
target/debug/ebo run --select same::Researcher examples/names/collisions.ebo
```

`lib = src::library.` finds a sibling resource. Use `lib = src::"./library.ebo".`
for an exact filename. `{ pool, works } = lib.` binds two names privately.
`pub { pool, works } = lib.` forwards them. `pub ...lib::{pool, works}.`
opens and forwards a projection. `pub api = lib::{pool, works}.` keeps
those names under `api`. In each case, functions still see private helpers
in their original file. The default vocabulary stays local. Use `::name`
to select a shadowed RDF term or `$name` to capture a value in a pattern.

| Expression | Lookup |
| --- | --- |
| `v:: = <urn:people:>.` | Make a vocabulary. `v::bo` expands to `<urn:people:bo>` by exact concatenation. |
| `vocabulary(base)` | Construct a vocabulary from a valid absolute IRI or its string spelling. An ordinary IRI on its own has no members. |
| `lib::works` | Select an export of a closed module. Missing names give M003. |
| `choose(ns, key) = ns::(key).` | Select one member using a nonempty string. A dynamic key cannot contain `::`. |
| `a::v::bo` | Select the exported vocabulary `v` and then build the term `bo`. |
| `mergeExports([a, b])` | Collect candidates from both namespaces. Import order never decides the result. |
| `moduleOf("X", value)` | Construct a one-member namespace. |
| `candidates(ns, "X")` | Inspect values and their separate origins. |

The [collision fixture](../examples/names/collisions.ebo) has two paths to
one IRI. Adding a distinct IRI creates a conflict. Unique selection through
`ambiguous::Researcher` reports M004 and both alternatives. RDF term identity
is independent of OWL equivalence. Property traversal uses an explicit
[pattern over a chosen graph](../examples/names/traversal.ebo).

## Cycles and instances

```sh
target/debug/ebo package link examples/names/cycle-a.ebo
target/debug/ebo run --select Fellow examples/names/cycle-a.ebo
target/debug/ebo run --select Researcher examples/names/cycle-a.ebo
```

The linker registers names before following dependencies. `pub ...b.`
opens and forwards every public member. `pub { Fellow } = b.` binds and
forwards one declaration. An explicit binding takes priority over a spread.
A cycle with no source cannot invent a declaration.

In [cycle A](../examples/names/cycle-a.ebo) and
[cycle B](../examples/names/cycle-b.ebo), `Fellow` has a single grounded
origin and `Researcher` forwards a concrete term. Two modules that each
selectively re-export the other’s undefined alias fail linking with M005.
Selecting `strict` reports
M006 with the forced initialization chain. The linker leaves strict expressions
deferred. A dynamic computation does not participate in positive propagation.

One canonical source location has one content revision and one default module
instance during a session. Different locations may have identical bytes.
`instantiate(a)` allocates a new instance of that module. Imports of its own
dependencies still use their shared instances. `sameInstance` checks the
instance, while `isomorphic` compares datasets including blank-node structure.

In [instances](../examples/names/instances.ebo), two references to the
shared room join. A fresh instance has an isomorphic directory with a distinct
room. Binding a loaded graph and reusing the binding preserves blank identity.
Each independent evaluation of `load` or a graph literal creates a new scope.
Source labels and printed blank identifiers are local to their scope.

## Where sources come from

The CLI resolves imports and loads relative to the declaring source. The
nearest `package.ebo` defines a package. In legacy projects the nearest ancestor `ebo.json` up to the repository boundary defines the trusted
project root. Without one the entry file's directory is the root. An empty
manifest `{}` suffices to share local fixtures across directories. Absolute
local paths and symlinks escaping the canonical root fail. Use trusted local
projects. This file policy is not an OS sandbox.

In a legacy `ebo.json` project an HTTPS module must have a pin in the project's `imports` map, keyed by
canonical URL. Use the lowercase SHA-256 digest of the exact UTF-8 source
bytes. The following example pins an empty source file.

```json
{
  "imports": {
    "https://example.invalid/empty.ebo": "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
  }
}
```

- The [remote example](../examples/queries/remote.ebo) parses offline.
  It deliberately lacks a pin and fails linking with M001.
- By default a pinned URL reads only `.ebo/cache/<digest>.ebo` under
  the project root. The CLI verifies cached bytes on every read. A bad digest
  fails even if networking was authorized.
- Only an unlocked `run --allow-network` can fetch a missing legacy pin.
  For package locks use `package fetch --allow-network`. Linking, documentation,
  checking and editor requests remain offline. The CLI accepts HTTPS status 200,
  disables redirects and checks the bytes before caching. Every transitive
  remote dependency needs its own pin. Relative paths from HTTPS sources
  resolve as URLs. Remote sources cannot load local graphs.
- The module reader accepts up to 8 MiB per dependency. Graph files follow
  the local reader. The embeddable API takes separate host callbacks for
  module sources and graph inputs.

## Pattern algebra

```text
onTopic(t) = pattern(?r, ?w) { ?w { author ?r; topic $t }. }.
same = project(onTopic(graphs) & onTopic(logic), ?r).
separate = project(onTopic(graphs), ?r) & project(onTopic(logic), ?r).
```

Patterns have an ordered list of public columns. Each body gets local logical
slots, including variables omitted from the signature. Each occurrence in a
join can choose its own private bindings, including two uses of a cached plan.
A repeated variable inside one body must agree at every occurrence.
Names captured through `$p` are resolved in the defining environment.
Functions can return patterns, namespaces and ordinary values. A returned function keeps its defining environment.

| Operation | Result and evidence |
| --- | --- |
| `a & b` | Equijoin on every common public name. Keep the left order and append new right columns. With no shared name, take the Cartesian product. Pair the compatible witnesses. |
| `project(p, ?w, ?r)` | Reorder or hide columns. Only visible, distinct names can be selected. `project(p)` has one empty key if any match exists. Hidden assignments remain explainable. |
| `a \| b` | Require the same names. Align right columns to left order. Return distinct keys and retain witnesses from both alternatives. |
| `a - b` on patterns | Keep left candidates with no compatible right witness under a declared completeness policy. |
| `atLeast(p, 2, by: ?r, distinct: ?w)` | Count distinct works per reviewer. `by: [?x, ?y]` groups by several columns. Require a positive threshold. Each group keeps the evidence for each distinct value. |
| `match(ctx, p)` | Evaluate the plan against the selected graph. Rows are sets of public keys with separate assignments. |
| `a - b` on rows | Compare the observed finite key sets. An unresolved compatible alternative blocks a definite absence. |
| `remove(ctx, delta)` | Build a revised default graph snapshot without changing the old one. Graph subtraction requires single default graphs. |

Use parentheses to make grouping explicit. In particular `-` binds more
tightly than `&`. See [operator precedence](language.md#precedence-from-tightest-to-loosest).
The [certainty example](../examples/queries/certain.ebo) uses the small
`map(x => ..., list)` and `intersectAll` operations to compare observations
from multiple snapshots.

## What an explanation establishes

[Shortlist](../examples/queries/shortlist.ebo) declares
`complete: [::author, ::employer]` on its snapshot. This is a caller's assertion
about the selected view. Without the declaration, a witnessed conflict can
still exclude Di. An absent conflict leaves Bo and Eli unresolved. Subclass
inference adds a dependency on `rdfs:subClassOf` to type tests. The current
check conservatively requires every predicate read by a negative subplan.

| Observation | Evidence |
| --- | --- |
| `why(rows, r: ::bo)` | Bo belongs through Fellow, has b1 and b2, and has no conflict under the declaration. |
| `whyNot(rows, r: ::cy)` | c1 has two topic witnesses and counts once. Two distinct works are required. |
| `whyNot(rows, r: ::di)` | Ada authored q. Both Ada and Di have employer lab. |
| A key outside the candidate pool | Missing positive evidence in this view. No global negative claim follows. |

`run --json` returns `values` by name and `observations` in source order.
Rows include `columns`, `keys`, `witness_count`, `rejected` and `unproven`.
Each requested explanation carries its selected key, membership, ordered
witness steps or a reason. A body step identifies its source site, snapshot,
local bindings and paths. The aligned `origins` preserve one-based Turtle
event numbers or half-open UTF-8 byte ranges in Ebo. Duplicate assertions
remain one graph fact. M1's single explained Turtle request keeps the
[original JSON contract](language.md#local-query-scope).

Unresolved exclusions (P004) and unproved type hints (E004) leave inspection
results available and exit 1. A normal policy exclusion is a successful result.
Invalid calls, schemas, sources and lookups fail before a result is published.
`whyNot` describes the recorded candidate and cause within this operator tree.
It does not enumerate every possible repair.

## Execution boundary

[Dataset queries](../examples/queries/dataset.ebo) loads `.ebo` through the
data-only parser. Other graph paths use Turtle. `snapshot(source)` selects the
default graph with no inference. `named: shapes` selects an existing named
graph by IRI. An empty named graph is valid. A missing graph gives a diagnostic.
Ground literals and quoted triples preserve RDF term identity. Bind a blank
through a variable. Nested variables in quoted terms, variable predicates
and collection syntax inside a pattern remain outside this evaluator.

[M4](reasoning.md) adds `infer: rdfsClosure` and `infer: owlRL` to the
`none` and `subclass` profiles. [Hints](../examples/queries/hints.ebo) checks
output promises separately from body membership. Value and function
annotations are enforced at use. `check` links without evaluating a
graph. `run --checked` gates publication of checked results.
[M5](solving.md) supports curried calls, pure constraint patterns and exact
solving. Positive recursion uses `fixpoint` on a fixed graph. General recursive
functions and device kernels remain on the [roadmap](../ROADMAP.md).
The [namespace overview](../examples/names/overview.ebo) runs with the
[M7 numeric namespace](planning.md). Its uncalled `std` example is provisional.

Evaluation is in memory. Expression depth is bounded at 80 and pattern
composition at 96. The current evaluator limits materialized proof steps
at a leaf or binary operation to 1,048,576. A rejected expansion never
publishes a truncated answer. This is an implementation guard, independent
of the semantics of a query.
