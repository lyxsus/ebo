# Exchange and incremental queries

## Send an expression as RDF

Build with `cargo build --locked`. Start at the repository root.

```sh
target/debug/ebo run --checked examples/math/binders.ebo
target/debug/ebo data exchange inspect examples/data/program.ebo
target/debug/ebo data exchange roundtrip examples/data/program.ebo
target/debug/ebo data exchange emit received examples/math/exchange.ebo > target/affine.ebo
target/debug/ebo data exchange invoke 7 target/affine.ebo
```

The [function](../examples/math/exchange.ebo) computes `3*x + 1`. The last
command explicitly grants exact evaluation and prints 22 with its reduction
steps. [Compare](checked-discovery.md#compare-a-pinned-operation-with-transdisco)
also invokes an exact description, after checking a host pin and transcript.
`emit` runs a selected local export under the ordinary offline host policy.
`inspect` and `roundtrip` accept only inert data. The latter writes regenerated
Ebo after checking dataset isomorphism and structural equivalence.

### Version 1 vocabulary

All local names in this table expand under `urn:ebo:expr:1:`. Use one default
graph. A class uses `rdf:type`. Each field occurs once unless marked otherwise.
Lists are standard `rdf:first` and `rdf:rest` chains ending at `rdf:nil`. A cell
belongs to one list. References may share parameters, captures, free slots and
application subgraphs. See the [square graph](../examples/data/program.ebo).

| Class | Fields and meaning |
| --- | --- |
| `Expression`, `Function`, `Exists` | One root. `version "1"`, `parameters` list, `body` term, one or more `dependency` and `requires` values, zero or more `capture` values |
| `Dependency` | `module` IRI and `version` string. Each module has one pin |
| `Parameter` | `label` string and `domain` of `Int`, `Rational`, `Bool` or unannotated `Scalar` |
| `Capture` | `label` and closed scalar `value` |
| `Free` | `label` without the question mark. One node per distinct free name |
| `Application` | `operator` IRI and ordered `arguments` list of terms |

A term refers to a declared binder, capture, free slot or application, or is a
literal with datatype `xsd:integer`, `xsd:boolean` or `urn:ebo:expr:1:Rational`
in `p/q` form with positive denominator. The [operator table](../crates/ebo-runtime/src/exchange/mod.rs)
fixes arity and meaning. Unknown operators, extra fields, cycles, dangling
references, disconnected statements, repeated labels and conflicting versions
are errors. The reader accepts up to 300,000 triples. It applies the M5 depth,
expanded term and scalar bit limits. The profile allows 128 parameters and 128
captures. Labels use letters, digits and underscore and cannot start with a digit.

`encode(f, scale: 3)` quotes a single parameter group with scalar operators
and explicit capture values. The builtin `if` can select one branch. The body cannot load a file or call an arbitrary
function. Quotations with return contracts, nested binders and other scalar
types are outside this profile. `encode(residual)` encodes a previously
constructed pure expression. `decode(graph)` always returns an inert description.
An expression has no parameters. An existential has one typed parameter.
In the [binder example](../examples/math/binders.ebo), the printed `@0` is
a bound position, `?y` stays free and `#scale` would name a capture.
`substitute` operates simultaneously on free slots. `equivalent(a,b,integerLogic)`
compares description structure modulo parameter labels. A false result only
establishes a structural difference.

Every description must request `urn:ebo:capability:exact` and pin
`urn:ebo:kernel:exact` to version `"1"`. Declared requirements never populate the
host's `Authority`. The Rust `Description::invoke` API checks the independent grants,
pins, closedness and argument types before M5 reduction. The CLI supplies just
the built-in exact kernel and accepts signed 64-bit integer arguments. A host
may also pass exact rational and Boolean atoms. Formulas under `Exists` have
no invocation contract. Extra dependencies and grants can constrain evaluation
but cannot extend the operator table.

## Maintain a projected answer

```sh
target/debug/ebo run --checked --json examples/queries/live.ebo
```

[Live](../examples/queries/live.ebo) opts into a tracked snapshot. `watch(ctx,
works, by: ?r)` stores complete assignments and counts distinct public keys
per reviewer. Omit `by` to count all keys together. Groups with zero keys
are absent. `remove` and `add` return immutable snapshots. `advance` returns a
new watch. `current` exposes ordinary rows, including a fresh proof on demand.

| Change | Keys | Witnesses | Bo's works | Affected key |
| --- | ---: | ---: | ---: | --- |
| Initial | 7 | 9 | 2 | All added |
| Remove logic from b1 | 7 | 8 | 2 | Only the explanation of Bo/b1 |
| Remove graphs from b1 | 6 | 7 | 1 | Bo/b1 removed |
| Restore both | 7 | 9 | 2 | Bo/b1 added |

The tracked profiles retain assertion occurrences and all distinct direct rule
supports except immediate self-justifications. A displayed proof follows one
grounded acyclic path. On revision the runtime walks reachable supports from
surviving assertions. A cycle cannot keep itself alive. Only newly admitted
facts trigger rule joins. Deletions use the reverse assignment index, and
insertions anchor a join at each new fact. Private variables are fresh on each
use of a pattern. Evidence changes include alternative rule dependencies,
source changes and hidden witnesses, even if the visible proof still works.

`verifyWatch` repeats saturation and uses the ordinary M3 evaluator. It
compares grounded support graphs, complete bindings, grouped counts and
rejections. A positive watch supports conjunctions and projections with
fixed predicates, including class tests in the body. [M11](live.md)
also maintains anti-joins, unions and thresholds. Signature hints select
a disclosed fresh evaluation. Canonicalized snapshots require ordinary
`match`. Index copies, graph
comparison and support walks can still take linear time. Tracked views have
an additional budget of 1,048,576 ground firings. A limit reports an error.

## Journal and recovery

```sh
bin=target/debug/ebo
db=$(mktemp -d)
$bin db commit --journal "$db" 0 examples/review.ttl
base=$($bin db head "$db" | python3 -c 'import json,sys; print(json.load(sys.stdin)["id"])')
printf ':: = <https://example.org/review/>. b1 topic logic.\n' > target/edit.ebo
$bin db patch "$db" "$base" target/edit.ebo - --name correction
$bin db watch "$db" examples/queries/live.ebo works --infer subclass --by r --verify
$bin db show "$db" "$base"
```

Use a dedicated local directory. `db commit --journal` accepts Ebo data or
Turtle and starts the history. Later edits use `db patch` with the exact head
ID, a document to remove, a document to add and a name. Write `-` for either
document to leave it out. Both documents are single default graphs. `--graph IRI` directs both to a named graph. An addition
can create an empty graph. Removal drops that asserted triple with all its
origins in the selected graph. Blank labels in a removal cannot address
prior scopes and are rejected. Additions receive fresh blank scopes. Reads
through one Store handle preserve scopes across revisions. Independent
handles compare datasets up to blank renaming.

`db show` defaults to the head and exports assertions only. `db watch` replays
one selected pattern over the history. The graph must exist at each revision.
Use a separate `--complete IRI` argument for each known-complete predicate
when [watching an exclusion](live.md#recheck-a-click-against-the-journal).
Unresolved history is available for diagnosis with a failing exit status.
Add `--shapes FILE` for full SHACL revalidation at each step, including changes
to inferred targets. Shape validation is recomputed. A store commit only
accepts asserted data and has no power to select an inference or validation
policy.

**Compatibility policy.** `ebo-journal/1` is UTF-8 JSON with one immutable
record per revision. [M9 approved intents](interactive.md#replay-a-local-action)
use a v2 record for atomic completion. A pre-M9 reader stops on that
record. Each record stores format, sequence, parent digest, edit
name and the original labelled data text. The file name carries the sequence
and SHA-256 of the record bytes. Ebo inputs use the `ebo-data/0.2` profile.
No serialized Rust structures, numeric IDs, proofs or binary indexes are stable
storage. Rebuild them from the text. Readers reject unknown versions, broken
parent links, sequence gaps, changed bytes and records over 64 MiB. Export
data before migrating to an incompatible version. Retain the journal for
the original occurrences and edit history.

Writers serialize the base check and publication under an OS file lock.
The writer validates, writes and syncs a temporary file in the directory,
publishes the unique final name without replacement and syncs the directory
on Unix. Only final records participate in replay. Reopen the head after
an uncertain result. `J003` rejects a stale base. `J002` covers journal errors,
`J001` watch errors and `X001` portable expression errors. The journal assumes
cooperating local writers and a local filesystem with file locking and atomic
publication. It provides no replication, tamper protection or guarantee
against external deletion of a whole suffix. The tests terminate a writer
after file sync and before publication. They do not simulate a device power loss.
