# Self-hosted analysis

M18 moves two finite theories into ordinary, importable RDFx source. The
Rust reader resolves the shape of a scalar program and the generic rule
engine searches for evidence. The [M16 checker](proofs.md) knows neither
RDFS nor the meaning of addition. The native M4 reasoner and static checker
remain available as separate implementations.

```sh
cargo build --locked
target/debug/rdfx run --checked --json examples/logic/selfhost.rdfx
target/debug/rdfx typecheck --self-hosted --json examples/logic/scalar.rdfx
target/debug/rdfx run --json examples/logic/scalar.rdfx
```

## RDFS

[The RDFS module](../examples/logic/rdfs.rdfx) exports `subclass` and
`closure` theories plus `infer(view)`. It implements the six positive rules
of the existing RDFx RDFS profile for named IRIs. They cover inheritance,
domain, range, subproperty lifting and both transitive hierarchies.
A predicate slot in a triple template can bind to a different property on
each application. These rules require an assertion-only snapshot.

The [example](../examples/logic/selfhost.rdfx) goes from a `wrote` statement
through the superproperty, domain and superclass to a Researcher judgment.
`evidenceFor` retains the path. The [comparison](../crates/rdfx-runtime/tests/self_host.rs)
checks complete triple sets on all 256 subsets of eight varying assertions
including a class cycle. RDFx does not claim full RDFS entailment, support
for literal-valued triples in this profile or the entire OWL rule table.

## Syntax as data

`parseSource(text)` returns an inert `Syntax` value. The supported source
has zero or more unannotated scalar definitions and one final expression
statement. Each has a terminating period. Supported expressions are
nonnegative integer literals fitting i64, Booleans, local references,
parentheses, addition, multiplication and equality. Forward references are
resolved without executing them. Imports, calls, graph operations, free
variables, duplicate definitions, unsupported operators and missing names
fail explicitly. The reader admits up to 64 KiB and 256 expression nodes
within the usual parser depth limit.

`reflect(tree)` returns an IRI graph using `urn:rdfx:syntax:`. Node names
include the source digest and occurrence index. The document links to its
`root`, also available from `syntaxRoot(tree)`. Each node has a `kind`.
Literals expose their `value` as an integer or Boolean IRI. Binary nodes
reference `left` and `right`. A reference links to a definition via
`target`. Two uses have distinct source spans and share the same target.
The tree's JSON includes half-open byte spans. No type conclusions are
added by the reader.

## Type judgments

[The typing module](../examples/logic/types.rdfx) derives `type` and
`error` facts. It supports nested expressions and shared references.
Both numeric operators need integer operands. An invalid Boolean operand
derives `ExpectedInt` and propagates through references and enclosing
operations. Equality returns Bool for any two established operand types,
including one Int and one Bool. An ungrounded alias cycle stays unknown.

The CLI invokes the embedded copy of this library offline. The input
program cannot choose an alternative library or resolve an import.
`typecheck --self-hosted` checks all nodes including unused bindings. It
reports the type of the final observation, the definition types, node
statuses, source offsets and a proof for an error when available, otherwise
for the supported result. Exit 0 requires every node to have a type. Exit 1
indicates a refuted or unknown judgment. Malformed or unsupported input
exits 2. The default native checker still runs for general RDFx programs.
Native static analysis can defer operations outside the cases compared.
