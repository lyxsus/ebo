# RDFx implementation architecture

**Decision.** Build RDFx in stable Rust as an embeddable library with thin clients.
Keep the Python grammar as an independent syntax reference. TransDisco stays
Python-only and can consume an explicit RDFx interface when a research task
requires it. Keep the language implementation in this repository.

## What runs today

| Component | Owns | Exercise it |
| --- | --- | --- |
| [rdfx-syntax](../crates/rdfx-syntax/src/lib.rs) | Tokens, source ranges, lossless trees, binder restrictions, recovery and formatting | [Frontend tests](../crates/rdfx-syntax/tests/frontend.rs) |
| [rdfx-core](../crates/rdfx-core/src/lib.rs) | Checked M1 request, names, slots, columns, hints and source-linked atoms | [Lowering tests](../crates/rdfx-core/tests/lower.rs) |
| [rdfx-data](../crates/rdfx-data/src/lib.rs) | Dataset lowering, graph catalogue, blank scope, serialization and isomorphism | [Data tests](../crates/rdfx-data/tests/data.rs) |
| [rdfx-analysis](../crates/rdfx-analysis/src/lib.rs) | Immutable file snapshots, cached parses, requests and datasets, outlines, lints and position conversion | [Database tests](../crates/rdfx-analysis/tests/database.rs) |
| [rdfx-runtime](../crates/rdfx-runtime/src/lib.rs) | Graph snapshots, indexed matches, inference, proof generation and replay | [Review tests](../crates/rdfx-runtime/tests/review.rs) |
| [rdfx-lsp](../crates/rdfx-lsp/src/lib.rs) | Offline editor diagnostics, document symbols and formatting | [Protocol test](../crates/rdfx-cli/tests/lsp.rs) |
| [rdfx-cli](../crates/rdfx-cli/src/main.rs) | File and stdin access, diagnostic rendering, process status | [Execution tests](../crates/rdfx-cli/tests/run.rs) |

The handwritten lexer keeps trivia and malformed tokens. Recursive descent
handles declarations, graphs and patterns. Pratt binding powers govern
operators. A Rowan green tree retains the source. Macro-generated typed views
borrow its structure without copying a second AST. Consumers must tolerate
missing children. Recovery wraps a broken statement in an error node and
resumes after a period. A missing period or an error in a nested block can
produce follow-on diagnostics. The parser limits recursive descent to 96
internal frames. This limit is an implementation safeguard.

The library uses UTF-8 byte ranges. The CLI uses one-based lines and Unicode
scalar columns. The analysis API also returns a zero-based UTF-16 column.
Subtract one from the line for an LSP position using that encoding.

Clone a database to retain a snapshot. A new file version invalidates the
whole file. Unchanged files share cached work. Parsing the same text as a
dataset and a program produces separate results. Analysis uses only the
supplied source. It never opens an external graph or executes an import.

## Dataset boundary

The [M2 data profile](data.md) uses a separate data entry on the same syntax
tree infrastructure. `rdfx-core::Vocabularies` validates absolute IRIs and
expands concrete prefixes for both query and data lowering. The evaluator
continues to check lexical shadowing. The data reader has no executable names.

1. `Analysis::dataset()` caches a complete dataset or diagnostic. One loader
   owns the label table for a single parse. It constructs the default graph
   first, then registers each named graph before visiting any triples in it.
2. `rdfx-data` uses OxRDF terms and insertion-ordered maps. Each graph maps
   a distinct triple to all contributing value ranges. Expansion of anonymous
   objects and lists writes to the enclosing graph. Quoted terms are built
   without a graph handle.
3. The [writer](../crates/rdfx-data/src/write.rs) takes only a dataset.
   It checks format capabilities before emitting text and assigns output
   labels across the whole document. The [identity check](../crates/rdfx-data/src/iso.rs)
   treats graph declarations as records alongside the graph/triple pairs.
   Blank positions include graph names, subjects and nested quoted terms.
4. The [CLI](../crates/rdfx-cli/src/data.rs) verifies a regenerated dataset
   and source replay separately. Formatting reparses the candidate text and
   compares the full syntax traversal, excluding whitespace only.

The [M1 runtime](../crates/rdfx-runtime/src/graph.rs) still indexes a single
Turtle snapshot of IRI triples. It has no implicit union of dataset graphs.
A future query over M2 data must select a graph view and retain the graph name,
snapshot and assertion occurrence in the evidence.

## Editor access

Use `rdfx lsp` over stdio. The server supports [full document changes](https://microsoft.github.io/language-server-protocol/specifications/lsp/3.17/specification/#textDocument_didChange),
[push diagnostics](https://microsoft.github.io/language-server-protocol/specifications/lsp/3.17/specification/#textDocument_publishDiagnostics)
[document symbols](https://microsoft.github.io/language-server-protocol/specifications/lsp/3.17/specification/#textDocument_documentSymbol)
and [formatting](https://microsoft.github.io/language-server-protocol/specifications/lsp/3.17/specification/#textDocument_formatting).
The [VS Code client](../editors/vscode/README.md) starts this server. A
formatting request can produce one whole-buffer edit, an empty edit list
when unchanged, or null for invalid or unopened buffers.
Each open URI gets a separate file cache. Diagnostics carry the buffer version.
Closing a document clears the diagnostics. Older changes cannot replace a newer
buffer. Requests run serially. A queued cancellation can suppress a
response before publication. Clients that support hierarchical symbols get
both definition and selection ranges. Others get a flat outline. There is no
graph reader, module loader or execution command in the server.

## Meaning and evidence

The [M1 contract](foundations.md) is implemented by three small interfaces.
The syntax frontend is shared with the editor. The host decides whether to
supply a graph. The runtime only sees a checked request and a reader or bytes.

| Operation | Result |
| --- | --- |
| `Analysis::prepare()` | A cached `Request` or the first diagnostic. No reads. |
| `request.pattern()` | Sorted variable slots, ordered public columns, hints and atoms. Each argument has a source range. |
| `rdfx_runtime::observe(request, reader)` | Calls the reader once with the selected resource. An error returns no partial observation. |
| `Observation::from_turtle(request, bytes)` | The in-memory alternative for a host with an existing buffer. |
| `keys()`, `witness_count()`, `unproven()` | Sorted distinct public keys, count before projection, unmet obligations by row and column. |
| `explain(key)` | All complete assignments for the key. Each includes one assertion chain per source atom. |
| `verify(key, witness)` | Replay one assignment from raw assertions against the pinned revision and public key. |
| `occurrence(i)`, `origins(i)` | An assertion by zero-based emission ordinal and all ordinals of that same fact. CLI ordinals start at one. |

`rdfx-core` registers names before following lexical references. It validates
every definition, including unused ones. Simple local aliases are allowed.
Strict cycles, unknown calls, inconsistent labels, unsupported forms and
unbound projected variables fail offline. The resolver currently limits
nested calls to 64 levels. Alias chains use an iterative walk. The editor's syntax checker can
still inspect draft programs outside this executable fragment.

The [CLI reader](../crates/rdfx-cli/src/run.rs) accepts relative local paths
inside the resolved source directory. It checks the canonical target before
opening it. This policy is for trusted projects on a stable filesystem.
A host handling untrusted paths or concurrent filesystem changes can use an
exact dependency manifest and pass the approved bytes directly.

The [graph reader](../crates/rdfx-runtime/src/graph.rs) consumes Turtle events,
preserves assertion order and interns IRI terms in a snapshot-local dictionary.
Only distinct triples enter the predicate, subject–predicate and predicate–object
indexes. [Inference](../crates/rdfx-runtime/src/inference.rs) walks backward
from a requested class, or forward from direct memberships for an unrestricted
class variable. The profile covers repeated type inheritance only.

The [join](../crates/rdfx-runtime/src/join.rs) selects the smallest available
bucket under the current bindings. It uses an explicit stack and rolls back
only the slots assigned by each step. Its first pass collects distinct projected
keys and counts complete bindings. It can still visit a large Cartesian product.
The [explanation pass](../crates/rdfx-runtime/src/evidence.rs) binds the
requested key first, then reconstructs the paths in source order. A witness
pins the graph, profile and resolved pattern together. Reloading even identical
bytes produces a separate revision. JSON exposes RDF terms and assertion
chains for inspection. It carries no portable revision credentials.

The CLI replays all requested paths before printing. Replay verifies positive
support for a particular binding. The [conformance checks](../conformance/README.md)
compare whole answer sets and all expected witnesses with independent code.
The [discovery study](discovery.md) explores how future optimizers can preserve
these observations.

### Follow one answer

In [review.rdfx](../examples/review.rdfx), the two uses of `?t` share one
binding. For `(bo, b1)`, the query and b1 share **graphs** and **logic**.
The membership proof uses the Fellow assertion and a subclass edge.
Keep four identities distinct.

1. A term keeps its exact RDF identity, including blank-node scope and literal spelling.
2. A source occurrence identifies a particular assertion in a document or graph. Two assertions can support a single graph triple.
3. A derivation names its rule and premise references. Several proofs can establish the same membership.
4. An answer key is the projected tuple in a query and its output schema. Its evidence can change independently.

Test the following sequence with full recomputation first. Keep the key stable
across compatible graph revisions. Version the evidence separately.

| Edit to [review.ttl](../examples/review.ttl) | Keys | Topic witnesses | Editor action |
| --- | ---: | ---: | --- |
| Start with subclass inference | 7 | 9 | Select Bo and b1 |
| Remove b1's logic edge | 7 | 8 | Retain selection and refresh its explanation |
| Then remove b1's graphs edge | 6 | 7 | Report the vanished key. Bo and b2 still match |

The [Rust regression](../crates/rdfx-runtime/tests/review.rs) exercises these
edits by full recomputation. Comparing the first two sets of keys alone would
miss a stale explanation.

### Split the checks by question

- **Static analysis** resolves lexical bindings, checks calls and tracks
  required capabilities. A type hint never adds a triple to the input.
- **Inference** proves membership under an explicit RDFS or OWL profile.
  Missing support can leave membership unknown.
- **Validation** checks a specified graph view against SHACL shapes. A missing
  required property can violate a constraint even when the ontology permits it.
- **Math and execution** handle dimensions, numeric domains, precision,
  device constraints and resource use as those operations arrive.

Give each obligation an origin and a status. Distinguish established,
refuted, unknown and unsupported. Surface validation violations separately.
For positive membership in `Adult & (Employed | Retired)`, evidence of Adult
and Employed suffices. Asking for every proof may require investigating
Retired. Track the requested observation when deciding which facts to fetch.

## Evolution of the engine

1. Extend source-linked lowering to captures and modules. Retain the tree
   for editing and formatting.
2. Connect the M2 dataset boundary to query evaluation with explicit graph
   selection and term-aware evidence. Keep the current evaluator as a
   reference for its fragment.
3. Let clients query that shared analysis. Extend the file cache to track
   definition and import dependencies. Version dataset snapshots separately.
   Compare incremental execution against full recomputation after edits.
4. Try relational plans for joins and projection, reduction for symbolic
   expressions, and sparse or dense kernels for suitable numeric regions.
   Preserve shared axes until every dependent use is accounted for. Compare
   answer keys, proof requirements, precision and other observable effects
   against the reference before accepting a replacement.

The [roadmap](../ROADMAP.md) tracks tooling, interchange, inference,
numerical execution and later integrations.
