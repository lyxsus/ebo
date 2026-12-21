# RDFx implementation architecture

**Decision.** Build RDFx in stable Rust as an embeddable library with thin clients.
Keep the Python grammar as an independent syntax reference. TransDisco stays
Python-only and can consume an explicit RDFx interface when a research task
requires it. Keep the language implementation in this repository.

## What runs today

| Component | Owns | Exercise it |
| --- | --- | --- |
| [rdfx-syntax](../crates/rdfx-syntax/src/lib.rs) | Tokens, source ranges, lossless trees, binder restrictions, recovery | [Frontend tests](../crates/rdfx-syntax/tests/frontend.rs) |
| [rdfx-analysis](../crates/rdfx-analysis/src/lib.rs) | Immutable file snapshots, cached parses, definition outlines, lints, position conversion | [Database tests](../crates/rdfx-analysis/tests/database.rs) |
| [rdfx-cli](../crates/rdfx-cli/src/main.rs) | File and stdin access, diagnostic rendering, process status | [CLI tests](../crates/rdfx-cli/tests/cli.rs) |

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
dataset and a program produces separate results. No graph is loaded and no
import is executed by any query in this layer.

## Next boundary — meaning and evidence

The [M1 build contract](foundations.md) proposes the first semantics.
[Conformance checks](../conformance/README.md) exercise selected cases with
the real frontend, a test-only Python model and external RDF libraries.
The [discovery study](discovery.md) separates claims that an optimizer can
propose from claims a checker can establish.

Design the semantic interface before choosing a VM. The following interfaces
are proposals for M1. They are neither RDFx keywords nor implemented methods.

| Query | Input | Result |
| --- | --- | --- |
| resolve | File revision, scope, source node | Binding, candidate origins or a diagnostic |
| requires | Resolved expression, requested operation | Obligations with source ranges |
| observe | Expression, arguments, graph snapshot, profile, requested observation | Answer keys, evidence references, residual obligations and dependencies |
| explain | Observation revision and answer key | Source occurrences and derivations for that revision |
| missing | Goal, evidence so far, requested observation | Remaining requirements that could affect the answer |

Use an explicit context for access capabilities, inference profile and any
limits. A type checker or hover can ask about unresolved obligations offline.
Only an authorized execution request can acquire a graph or invoke a model.
If a profile or snapshot changes, recheck dependent observations before reuse.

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

These are acceptance targets for the evaluator. The frontend parses the
program today. A future optimizer must preserve each requested observation
under the allowed edits. Comparing the first two sets of keys alone would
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

1. Lower complete syntax into a source-linked high-level representation with
   distinct lexical bindings, RDF names, pattern variables and captures.
   Retain the tree for editing and formatting.
2. Lower resolved expressions into a small typed core. Implement a reference
   evaluator with explicit graph input, a subclass traversal and joins that
   preserve witnesses. Add core and runtime crates when they have working code.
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
