# Ebo implementation architecture

**Decision.** Build Ebo in stable Rust as an embeddable library with thin clients.
Keep the Python grammar as an independent syntax reference. TransDisco stays
Python-only and can consume an explicit Ebo interface when a research task
requires it. Keep the language implementation in this repository.

## What runs today

| Component | Owns | Exercise it |
| --- | --- | --- |
| [ebo-kernel](../crates/ebo-kernel/src/lib.rs) | Ground and symbolic positive proof replay, no dependencies | [File verification and authority](proofs.md) |
| [ebo-code](../crates/ebo-code/src/lib.rs) | Inert scalar reader, register obligations, independent verification and bounded execution | [Verified compiler](verified-compiler.md) |
| [ebo-syntax](../crates/ebo-syntax/src/lib.rs) | Token and node kinds, source ranges, lossless trees and their saved form. The [parser](../crates/ebo-runtime/src/lang/parser.ebo) is written in Ebo | [Frontend tests](../crates/ebo-syntax/tests/frontend.rs) |
| [ebo-core](../crates/ebo-core/src/lib.rs) | Checked M1 request, names, slots, columns, hints and source-linked atoms | [Lowering tests](../crates/ebo-core/tests/lower.rs) |
| [ebo-modules](../crates/ebo-modules/src/lib.rs) | Source digests, lexical scopes, export propagation, origins and navigation | [Link tests](../crates/ebo-modules/tests/link.rs) |
| [ebo-data](../crates/ebo-data/src/lib.rs) | Dataset lowering, graph catalogue, blank scope, serialization and isomorphism | [Data tests](../crates/ebo-data/tests/data.rs) |
| [ebo-analysis](../crates/ebo-analysis/src/lib.rs) | Immutable file snapshots, cached parses, requests and datasets, outlines, lints and position conversion | [Database tests](../crates/ebo-analysis/tests/database.rs) |
| [ebo-memory](../crates/ebo-memory/src/lib.rs) | Opt-in heap accounting and per-request allowances, shared through `ebo_runtime::memory` | [Allocator and evaluator tests](../crates/ebo-runtime/tests/memory_leaf.rs) and [CLI limits](../crates/ebo-cli/tests/memory.rs) |
| [ebo-runtime](../crates/ebo-runtime/src/lib.rs) | Graph views, patterns, typed matches, inference, policy evidence, module instances and exact constraints | [Review](../crates/ebo-runtime/tests/review.rs), [modules](../crates/ebo-runtime/tests/modules.rs) and [reasoning](../crates/ebo-runtime/tests/reasoning.rs), [solving](../crates/ebo-runtime/tests/solving.rs) |
| [ebo-lsp](../crates/ebo-lsp/src/lib.rs) | Open-buffer navigation, diagnostics, document symbols and formatting | [Protocol test](../crates/ebo-cli/tests/lsp.rs) |
| [ebo-cli](../crates/ebo-cli/src/main.rs) | Project roots, local and pinned HTTPS imports, graph input, diagnostics and output | [CLI](../crates/ebo-cli/tests/run.rs) and [module tests](../crates/ebo-cli/tests/modules.rs) |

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

`ebo` also keeps the syntax tree of each file that it parsed without mistakes,
so that the next run reads the tree instead of parsing. The trees live in the
`ebo/trees` folder of your cache directory. The default cache directory is
`~/.cache` on Linux and `~/Library/Caches` on macOS. Set `EBO_CACHE` to
use another folder, or to `off`. A tree is named after the hash of its source
and of the parser, and carries a checksum, so a changed file, a damaged tree or
another version of Ebo only means parsing again. After an edit, only the
statements that changed are parsed.

What `ebo check` said about a program stays there too, with every source that
the program linked. The next check asks for the same imports again and compares
them in full. It repeats the answer only if nothing differs. The folder holds at most
256 MiB. Then the trees that nobody has read for the longest time go. You can
delete it at any time. `ebo-verify` and `ebo-skill-verify` never use it.

## Dataset boundary

The [M2 data profile](data.md) uses a separate data entry on the same syntax
tree infrastructure. `ebo-core::Vocabularies` validates absolute IRIs and
expands concrete prefixes for both query and data lowering. The evaluator
continues to check lexical shadowing. The data reader has no executable names.

1. `Analysis::dataset()` caches a complete dataset or diagnostic. One loader
   owns the label table for a single parse. It constructs the default graph
   first, then registers each named graph before visiting any triples in it.
2. `ebo-data` uses OxRDF terms and insertion-ordered maps. Each graph maps
   a distinct triple to all contributing value ranges. Expansion of anonymous
   objects and lists writes to the enclosing graph. Quoted terms are built
   without a graph handle.
3. The [writer](../crates/ebo-data/src/write.rs) takes only a dataset.
   It checks format capabilities before emitting text and assigns output
   labels across the whole document. The [identity check](../crates/ebo-data/src/iso.rs)
   treats graph declarations as records alongside the graph/triple pairs.
   Blank positions include graph names, subjects and nested quoted terms.
4. The [CLI](../crates/ebo-cli/src/data.rs) verifies a regenerated dataset
   and source replay separately. Formatting reparses the candidate text and
   compares the full syntax traversal, excluding whitespace only.

The [M1 runtime](../crates/ebo-runtime/src/graph.rs) still indexes a single
Turtle snapshot of IRI triples. It has no implicit union of dataset graphs.
[M3 views](../crates/ebo-runtime/src/view.rs) select one graph from an M2
dataset or a Turtle input. Each distinct triple keeps its event numbers
or source byte ranges. The graph name and inference profile travel with
the snapshot evidence.

## Resources and observation boundaries

[Atlas](../integration/atlas/README.md) exercises one linked resource graph
from editor resolution through inference reload. The implementation uses
separate checks for what can be read, what follows from a view and which
effects the host will authorize.

| Question | Implementation |
| --- | --- |
| Which declaration does a name select? | [Lexical and public lookup](../crates/ebo-modules/src/resolve.rs) follows identities through projections and re-exports. [Native declarations](../crates/ebo-modules/src/standard.rs) share identities across preludes. |
| What does a file assert? | [Static extraction](../crates/ebo-data/src/lower.rs) lowers only concrete RDF. [Resource edges](../crates/ebo-modules/src/resources.rs) can stop at a data-only use without following the imported program. |
| What could be acquired? | [The package resolver](../crates/ebo-cli/src/packages/resolve.rs) selects versions and pins. [Replay](../crates/ebo-cli/src/packages/replay.rs) rechecks manifest edges and bytes. Only explicit acquisition can repopulate the project cache. |
| Can the value satisfy this call? | [A contextual decision](../crates/ebo-runtime/src/capability.rs) records the inspected signature and remaining obligations. Checking an interface does not run a probe call. |
| What do these subjects reach? | [Traversal](../crates/ebo-runtime/src/program/traversal/mod.rs) keeps the view, endpoint keys, evidence and access obligations. [Feature materialization](../crates/ebo-runtime/src/program/features/mod.rs) adds an element type, axes and explicit cell states. |
| Can execution resume? | [A journal](sessions.md) binds an answer to the request and linked revisions. [Training state](training.md) also preserves named parameters, optimizer buffers and numerical settings. |
| Can a result be reused? | [The score planner](../crates/ebo-runtime/src/program/scoring.rs) checks a bounded row-preserving expression and a fingerprint of its context, then reattaches the numerical output to the new axis. The direct path remains available via `--reference`. |

## Static linking and execution

[Program::link](../crates/ebo-modules/src/link.rs) takes an entry source
and a module resolver. Each source has a canonical host location and a digest.
The linker registers a module before visiting its dependencies. An iterative
queue propagates positive export facts until no new declaration can flow.
Static selectors can then follow aliases. Each ungrounded alias component
retains its own trace. Linking has no graph reader and forces no calls.

The [engine](../crates/ebo-runtime/src/program/mod.rs) takes a linked
program and a separate graph reader. It caches forced bindings by module
instance and declaration ID. Cached values include their transitive checks
and the first obstacle to checked publication. Repeated selections reuse the
same graph and present only relevant evidence. An active binding stack identifies strict value
cycles. A function receives checked arguments in parameter order and resolves its
body in the defining module. Explicit captures cross into a pattern as ground
terms. The original syntax tree remains available to the editor.

[Plans](../crates/ebo-runtime/src/algebra.rs) have ordered public schemas.
A match memoizes repeated operations within one immutable view. The graph
index and the positive body enumerator are shared with M1. Composition joins
on shared public names, independently combines private assignments and
retains source steps in order. A key may have multiple witnesses or a
recorded reason for exclusion. Uncertain exclusions survive projection and
joins until another condition decides the answer. See the
[M3 contract](modules.md) for completeness, limits and examples.

`ebo-cli` owns the filesystem and network policy. The [host](../crates/ebo-cli/src/host.rs)
reads [the package graph](packages.md) or a legacy `ebo.json`, confines
file reads to declared roots and verifies pinned dependencies. A detached link can therefore
serve both `doc` and `package link` without evaluating a graph or top-level query.

## M4 evidence and graph views

[Static analysis](../crates/ebo-runtime/src/static_check.rs) needs a linked
program only. The CLI and language server can use it with no graph reader.
It follows known signatures through the module graph and records checks
that require runtime values or a specific graph. The evaluator enforces
[contracts](../crates/ebo-runtime/src/types.rs) on parameters and outputs
in the declaration's scope. Pattern lowering allocates slots independently
of the type expression on each column.

A [view](../crates/ebo-runtime/src/view.rs) seeds an immutable proof arena
with the selected graph's asserted facts and their origins. The
[rule engine](../crates/ebo-runtime/src/reason/saturate.rs) drives indexed
joins from a worklist. Each firing belongs to its latest premise. New facts
point only to earlier facts. Matching, type checks and the
[SHACL validator](../crates/ebo-runtime/src/validation/shacl.ebo) share
that index. A trace holds the arena and root IDs. Iterative postorder
traversal recovers a proof even when the schema has cycles.

For direct edits to raw views without inference, the original index stays
shared. Persistent maps store changed buckets. The [fact order](../crates/ebo-runtime/src/graph/order.rs)
maps stable entries to dense proof positions and back. It stores only removed
base positions and live additions. Each changed path has at most 32 forks.
Extra terms are reference counted by occurrence within a revision, so a new
term can reuse a vacant slot while older revisions keep their meanings.
Skipped revisions, large untracked changes and canonical views can still
require a rebuild.

With inference, graph edits rebuild the closure. Tracked views can reuse grounded
supports across revisions. Canonical IRI projection uses another
index over the same evidence. Validation keeps a separate shapes arena
so each result can explain both the rule it checks and the observed
data. Read the [M4 guide](reasoning.md) for profiles, budgets and diagnostics.

## M5 exact expressions

The [program evaluator](../crates/ebo-runtime/src/program/computation.rs)
resolves scopes, curried functions, contracts and graph operations. It hands
an immutable expression to the [exact kernel](../crates/ebo-runtime/src/exact/mod.rs).
Only the caller can supply a graph or module reader. Recursive operations
capture a fixed relation with supporting RDF traces. The kernel cannot
reopen the source or silently choose another graph.

`Expr` shares immutable nodes. A reduction memoizes by node identity under
one substitution and arithmetic policy. The explanation trace also
identifies repeated pure arithmetic on identical inputs. The trace stores
source sites, dependencies and additional occurrences. A later reduction
starts from the folded result. The engine retains traces with the binding
that demanded them, even on a cache hit.

The [solver](../crates/ebo-runtime/src/exact/solve/mod.rs) lowers scalar
contracts, propagates known coordinates and dispatches on the remaining
expression. It uses arbitrary-precision integers and normalized fractions
from `num-bigint` and `num-rational`, with `num-integer` and `num-traits`
for exact conversions, divisibility and basis changes. It replays explicit
answers on the original goal. Linear systems also replay row operations.
The [proof checker](../crates/ebo-runtime/src/exact/proof.rs) alone can
issue the proof carried by a directed rule. Read the [execution guide](solving.md)
for obligations, limits and failure states.

## Editor access

Use `ebo lsp` over stdio. The server supports [full document changes](https://microsoft.github.io/language-server-protocol/specifications/lsp/3.17/specification/#textDocument_didChange),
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
both definition and selection ranges. Others get a flat outline.

[Semantic requests](../crates/ebo-lsp/src/navigation.rs) link open buffers
in memory. Completion and definitions follow imports. References and rename
also include open clients of the same export. A rename refuses ambiguous
or dynamic uses, public join keys and potential changes to RDF identity.
[Type diagnostics and hover](../crates/ebo-lsp/src/semantics.rs) default
to static analysis. With explicit opt-in, evaluation may read open local
Ebo or Turtle buffers only. Refresh on edits to any open dependency.
Evidence actions carry the source version and, for Ebo, the exact range.
There is no filesystem fallback, network fetcher or arbitrary execution command.

## Meaning and evidence

The [M1 contract](foundations.md) is implemented by three small interfaces.
The syntax frontend is shared with the editor. The host decides whether to
supply a graph. The runtime only sees a checked request and a reader or bytes.

| Operation | Result |
| --- | --- |
| `Analysis::prepare()` | A cached `Request` or the first diagnostic. No reads. |
| `request.pattern()` | Sorted variable slots, ordered public columns, hints and atoms. Each argument has a source range. |
| `ebo_runtime::observe(request, reader)` | Calls the reader once with the selected resource. An error returns no partial observation. |
| `Observation::from_turtle(request, bytes)` | The in-memory alternative for a host with an existing buffer. |
| `keys()`, `witness_count()`, `unproven()` | Sorted distinct public keys, count before projection, unmet obligations by row and column. |
| `explain(key)` | All complete assignments for the key. Each includes one assertion chain per source atom. |
| `verify(key, witness)` | Replay one assignment from raw assertions against the pinned revision and public key. |
| `occurrence(i)`, `origins(i)` | An assertion by zero-based emission ordinal and all ordinals of that same fact. CLI ordinals start at one. |

`ebo-core` registers names before following lexical references. It validates
every definition, including unused ones. Simple local aliases are allowed.
Strict cycles, unknown calls, inconsistent labels, unsupported forms and
unbound projected variables fail offline. The resolver currently limits
nested calls to 64 levels. Alias chains use an iterative walk. The editor's syntax checker can
still inspect draft programs outside this executable fragment.

The [CLI reader](../crates/ebo-cli/src/run.rs) accepts relative local paths
inside the resolved source directory. It checks the canonical target before
opening it. This policy is for trusted projects on a stable filesystem.
A host handling untrusted paths or concurrent filesystem changes can use an
exact dependency manifest and pass the approved bytes directly.

The [graph reader](../crates/ebo-runtime/src/graph.rs) consumes Turtle events,
preserves assertion order and interns IRI terms in a snapshot-local dictionary.
Only distinct triples enter the predicate, subject–predicate and predicate–object
indexes. [Inference](../crates/ebo-runtime/src/inference.rs) walks backward
from a requested class, or forward from direct memberships for an unrestricted
class variable. The profile covers repeated type inheritance only.

The [join](../crates/ebo-runtime/src/join.rs) selects the smallest available
bucket under the current bindings. It uses an explicit stack and rolls back
only the slots assigned by each step. Its first pass collects distinct projected
keys and counts complete bindings. It can still visit a large Cartesian product.
The [explanation pass](../crates/ebo-runtime/src/evidence.rs) binds the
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

In [review.ebo](../examples/review.ebo), the two uses of `?t` share one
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

The [Rust regression](../crates/ebo-runtime/tests/review.rs) exercises these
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

1. Extend the [profiles](reasoning.md) only with named rules and independent
   comparisons. Keep the current evaluators as references for their fragments.
2. Extend the file cache to track
   definition and import dependencies. Version dataset snapshots separately.
   Compare incremental execution against full recomputation after edits.
3. Compare other join plans, reduction for symbolic expressions, and
   sparse or dense kernels for suitable numeric regions.
   Preserve shared axes until every dependent use is accounted for. Compare
   answer keys, proof requirements, precision and other observable effects
   against the reference before accepting a replacement.

The [roadmap](../ROADMAP.md) tracks tooling, interchange, inference,
numerical execution and later integrations.

## M6 exchange, assertion storage and maintenance

[Descriptions](../crates/ebo-runtime/src/exchange/mod.rs) quote a scalar
fragment into a closed RDF shape. They retain separate binder slots, free
names and explicit captures. Only a host can invoke the M5 kernel.
[Store](../crates/ebo-runtime/src/store.rs) replays a versioned chain of
text assertions. Both APIs keep authorization outside the data.

The [support walk](../crates/ebo-runtime/src/reason/reuse.rs) regrounds
prior firings under surviving assertions. Saturation anchors on new facts.
A [watch](../crates/ebo-runtime/src/incremental/mod.rs) holds the projected
keys, assignment reverse index and counts. A revision reuses bindings while
rebuilding traces against the current proof arena. The [guide](exchange.md)
describes bounds, recovery and the compatible query fragment.

## M7 keyed execution

[Relations](../crates/ebo-runtime/src/tensor/mod.rs) attach ordered RDF
terms, space and snapshot to weighted coordinates. The compiler reuses
the M6 query slots for a two-edge join. Grounded incidence retains links
to the shared proof arena. A [planner](../crates/ebo-runtime/src/tensor/plan.rs)
admits alternatives only under the caller's permissions, requested algebra
and resource bounds. Kernel selection is deterministic. Timed comparison
is separate and checks each execution against enumeration.

[Exact linear maps](../crates/ebo-runtime/src/exact/complex.rs) reuse M5
row certificates. Floating operations have a separate scalar type. An
explicit tolerance check records the candidate, rational reference, error
and bound. See [planning](planning.md) for costs and supported observations.

## M8 numerical execution and transport

The [frame boundary](../crates/ebo-runtime/src/neural/frame.rs) validates
typed ordered inputs against an independent host contract. The RDF reader
and physical packet decoders both construct that same frame type. A
[session](../crates/ebo-runtime/src/neural/session.rs) checks the full
pointwise model against shared execution. The reverse pass consumes a
tape and checks the cotangent's parent. Wire compression preserves every
recipient independently of the scorer's permission to share work.

The expression evaluator accepts an optional host model and a separate
backward grant. It can inspect a frame without either. [Programs](../examples/neural/messages.ebo)
use M7 keys bound to a score receipt. A proposed triple remains quoted.
Approval is a host operation with an M6 journal base check. The
[protocol guide](neural.md) describes the v1 wire contract, finite numerical
policy, checks and independent peer.

## M9 local views and actions

[Interactive views](interactive.md) keep a pure projection separate from
the retained host state. A screen reconciles by logical key. The rendered
occurrence, handle lifetime, proof revision, optional score and pending
intent IDs can change independently. The interpreter retains the underlying
rows for explanations. Policies with exclusions declare completeness before
ranking. The model observes only admitted subjects. Ranking replies must
match both the pending local request and the M8 frame header.

A host materializes an intent from a preview. A live grant binds its exact
digest. The host evaluates current policy at the journal head. The same M6
compare-and-append guard publishes the patch and typed receipt together.
On a retry the journal supplies the original receipt or rejects a reused
identifier. [The scripted transport](../crates/ebo-cli/src/ui/trace.rs)
uses an isolated directory and makes response delivery a separate step.
The read-only HTML inspector only traverses serialized states.

## M10 bounded discovery

[Discovery](checked-discovery.md) is explicit in source. The evaluator
inspects the resolved function binding and refuses unsupported forms or
shadowed builtins. Counts use exact coefficient rows, explicit view
functions and a verified deterministic transition table. An exhausted
search retains a reference count path. A positive key audit walks tracked
derivations, projects the supported assertion axes and builds a finite
reference separately from the learner and batch planner. Reports carry
evidence and no execution authority.

The [runtime module](../crates/ebo-runtime/src/discovery/mod.rs) keeps
the rational elimination code independent of graph loading. The
[expression bridge](../crates/ebo-runtime/src/program/discovery.rs)
owns source recognition. The [CLI adapter](../crates/ebo-cli/src/exchange/compare.rs)
checks a host-pinned program and a forward transcript under the existing
exact interpreter. A separate, optional Python test imports the original
research operation. Neither project links the other's runtime.

## M11 live policies

[Watch](../crates/ebo-runtime/src/incremental/mod.rs) compiles a resolved
plan. Positive bodies retain reverse indexes over full assignments. Plans
with signature obligations use the ordinary evaluator and report the
reason for fallback. The [partitioned evaluator](../crates/ebo-runtime/src/incremental/policy.rs)
splits other plans into maintained positive inputs and relational operators.
Repeated references to the same compiled input share an index. A positive
subtree directly under a threshold can fuse into one assignment search.
Other joins keep their negative explanations.

A partition column must be present at every remaining operator and input.
Consequently a join partner, blocker or distinct group for a key must
belong to its partition. With no common column every input goes into one
partition. Removing the last input also retires the cached partition.
Completeness changes invalidate every remaining group. A destination
can reuse one [support comparison](../crates/ebo-runtime/src/incremental/delta.rs)
across watches from the same predecessor instance. A weak reference keeps
the comparison from retaining old views. Clean verification bypasses it.

When a watch ends in `atLeast` over a positive input, the grouping columns
and distinct column may cover the entire public key. If the distinct column
is outside the grouping columns, [the bucket size](../crates/ebo-runtime/src/incremental/policy/threshold.rs)
then gives the exact count. Multiple private assignments for one member
contribute separate proofs and count once. The watch checks the proof
budget on each update and resolves members only when an explanation or
the full result is requested. An additional public column can repeat a
member, so that case still groups the rows explicitly.

A [nested threshold](../crates/ebo-runtime/src/incremental/policy/nested.rs)
can reuse the same count when its grouping columns match the partition
in order. For an accepted group, the watch maintains the number of
supporting assignments and records changes to membership and evidence.
A join or exclusion can then use the group without enumerating its
members. Each use still consumes the full proof budget. Explanations
resolve the members from the current revision. Groups below threshold
and inputs with extra public columns use ordinary grouping, which also
builds the rejection evidence. The [reviewer benchmark](../crates/ebo-runtime/examples/nested_cost.rs)
compares changes to a conflict with changes to a qualifying work.

The general partitioned path uses the ordinary relational operators.
[Evidence recipes](../crates/ebo-runtime/src/incremental/proof.rs)
retain input numbers, body indexes and RDF bindings. Only the current
view resolves them into traces. Repeated products share those traces
within one partition, and the expansion budget still counts each use.
A selected explanation can skip other keys. Whole-result consumers
share a materialization confined to one watch revision.

[Live ranking](../crates/ebo-runtime/src/interactive/live.rs) prepares
a fresh keyed request for the eligible axis. The maintained path reads
assignment counts. The check lowers the graph independently and runs
the whole pointwise model. The [action host](../crates/ebo-cli/src/ui/trace.rs)
uses scores only for presentation and evaluates eligibility again during
delivery. No effect is granted by the serialized view. See [the guide](live.md)
for the distinction between a journal head, visible snapshot, key and
evidence revision.

## M12 · Executable plans

[Execution](execution.md) consumes a typed policy and the original algebra.
A finite oracle and the optimizer share an answer dictionary. Only the
reachable, replayed portion of the search becomes executable. The host
checks scope and authority, then supplies the requested bits. An audit
has a separate full-view path. A proof of additive weighted coordinates
similarly produces an exact rational kernel for a single forward pass.

## M13 · Representation discovery

The [representation compiler](representation.md) consumes set operations,
a count observer or a checked query contract. Partition refinement gives
a reference state machine. Concrete encoders and transitions must commute
on the whole finite domain. The chosen register stores no hidden raw
history. A separate byte objective accounts for layout-specific tables
and packed records. An opt-in editor session exposes width and state count.

## M14 · Distributed execution

[Placement](distributed.md) works on the verified batching policy.
The coordinator checks each worker's assigned mask and pins one revision.
Round-local fragments and loss events form a bounded replay log. The
host owns process launch, timeout, failure injection and atomic prefix
publication. Recovery reconstructs the same coordinator from validated
history. The pure preview and editor have no transport effects.

## M15 · Accelerator execution

The [device runner](accelerator.md) is installed by the host before
evaluation. A graph call lowers the two-edge pattern to two sparse
incidence relations. The CPU oracle uses M7 natural contraction and M8
full evaluation. The Metal command buffer intersects sorted private
indices and carries features, activations and derivatives between
kernels. An immutable training value retains the batch and the next
model revision. Each continuation checks the new score receipt and the
current host grant. The language server shows call requirements without
installing a model. A view links to the exact batch that scored it,
independently of its graph digest and of the reference rebuild.

## M16–M20 · From a proof to verified code

The dependency-free [logical kernel](proofs.md) owns positive Horn replay.
Its inputs are symbols in a caller's context. It neither interprets RDF
vocabularies nor searches for proofs. Each caller fixes the policy,
assumptions and observation before supplying evidence. The M1 certificate
adapter binds raw source occurrences to private query slots and a selected
row. The [rule engine](logic.md) shares facts in a finite closure and
retains alternative first-round supports. The editor can display evidence
or reflect it as triples without treating those triples as axioms.

[Source analysis](self-hosting.md) supplies the first ordinary modules for
RDFS and scalar type judgments. [Discovery](rule-discovery.md) proposes
specializations, proves them on rigid variables and expands each use into
base applications. Search can be replaced independently of the checker.

The [scalar compiler](verified-compiler.md) emits a graph of typed registers
with proof references. The runtime embeds the compiler modules and assembles
that graph. The independent `ebo-code` crate contains the inert source
reader, a pinned copy of the accepted rules, obligation reconstruction and
a bounded register machine. The `ebo-verify` executable, built from `ebo-cli`,
checks the wire with this crate alone. It links `ebo-runtime` only for the
parser, which is written in Ebo. Both paths invoke the same logical kernel.
Only verified code can run. A new policy needs independent review before
it can change what the checker accepts.

## Explicit dependency revisions

The [dependency scheduler](../crates/ebo-runtime/src/incremental/dependency.rs)
maintains an explicitly declared directed, acyclic graph of pure computations.
It complements pattern watches: a watch maintains RDF query/evidence results,
while the scheduler can maintain arbitrary typed values returned by pure
operators, including source contracts and proof-bearing results.

An embedding validates a topologically ordered definition once, then pins its
version and evaluator. Inputs and operator arguments have stable positions;
operators also have descriptive identities. An immutable snapshot retains its
exact in-process revision token, its values and the delta of the most recent
transaction. For example, in a Rust host using Ebo's runtime:

```rust
use ebo_runtime::incremental::dependency::{Dependencies, Node};
use std::convert::Infallible;

let graph = Dependencies::new(
    "scaling-v1",
    vec![
        Node::input("measurement"),
        Node::derived("doubled", vec![0]),
    ],
    |_, args: &[&i64]| Ok::<_, Infallible>(*args[0] * 2),
)?;
let initial = graph.rebuild([(0, 4)])?;
let next = initial.advance(initial.revision(), [(0, 7)])?;
assert_eq!(next.value(1), Some(&14));
assert_eq!(next.changes().evaluated, vec![1]);
assert_eq!(initial.value(1), Some(&8));
```

An embedding can call a linked Ebo program with `program::offline_call` in the
pinned evaluator rather than using a Rust arithmetic function. The
[qualification](../crates/ebo-runtime/tests/dependency.rs) executes actual Ebo
operators, validates and compares typed output records, and independently
checks each new revision against a full reference computation.

An edit validates the whole batch against its exact base. Only input values
may change. The reverse-edge index and ordered dirty frontier schedule each
affected operator at most once, after its changed dependencies settle. Equality
compares entire observable values, not just answers: two identical conclusions
with different witness sets are different observations. A node whose output does
not change stops propagation. The persistent vector shares untouched values and
paths with the prior snapshot. An evaluator error returns no new snapshot. Two
sibling revisions at the same sequence number still have different identities.

The API validates graphs, declared effects, and transaction edits, but cannot
prove an arbitrary host evaluator pure or determine whether a caller's equality
omits important evidence. These are explicit contracts: provide immutable
values and a deterministic evaluator of only the supplied arguments; when code
or configuration changes, construct a new definition and rebuild. This is not
a change to evaluation of arbitrary Ebo language expressions, a distributed
scheduler, an external revision serialization or a persistent result catalogue.
A consumer may combine the scheduler's changed positions with the evidence of
RDF watches or a subscription, using its own transaction/publication boundary.

### Finite replay from Ebo

`std::incremental::replay(nodes, version, batches, evaluate)` exposes the same
native scheduler without a host-language callback. Its source-defined
function receives a node's declaration record and the ordered dependency
values. For example:

```ebo
pub scale(node, values) = values[0] * 2.

nodes = [
    (id: "measurement", input: true, pure: true, deps: [], value: 4),
    (id: "doubled", input: false, pure: true, deps: [0])
].

run = std::incremental::replay(
    nodes,
    "scaling-v1",
    [[(index: 0, value: 7)], [(index: 0, value: 7)]],
    scale
).
```

The first receipt includes every value; subsequent receipts contain only
changed positions, their IDs and complete new values. The last no-op receipt
has no evaluated nodes, changed values or reverse-edge visits. Receipts also
expose the ordinal revision and actual evaluated positions. This is a finite
transaction sequence, not a serializable runtime snapshot handle. The host
must validate an external journal's cursors and refuse gaps before replay.

The binding bounds the definition to 4,096 nodes and the sequence to 256
batches, imposes a cumulative data/transfer budget, and evaluates callbacks
under the existing metered graph-program capability allowlist. Data must be
concrete, recursively comparable values (exact numbers, booleans, strings,
IRI/RDF terms, lists, tuples and records), not live handles or functions.
This rejects directly or indirectly invoked disallowed native capabilities;
it is not a static proof that a source-defined function's captures are pure.
The caller declares deterministic immutable dependencies and versions, as in
the embedding API. Changes to a definition or its evaluator require rebuild.
