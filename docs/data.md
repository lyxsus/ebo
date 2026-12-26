# Ebo data profile 0.2

The Rust reader accepts an entire UTF-8 document through the `dataset` entry.
It resolves concrete vocabularies in memory. Imports, calls, variables and
definitions are outside this entry. An ontology, a SHACL shape, a neural
message or a description of a program enters the dataset as ordinary RDF.
Loading any of them has no execution or inference effects.

## Try the two round trips

Build with `cargo build --locked` in the repository root. These commands read
the same [source](../examples/data.ebo) and write to standard output.

```sh
target/debug/ebo data roundtrip --check examples/data.ebo
target/debug/ebo data roundtrip examples/data.ebo | cmp - examples/data.ebo
target/debug/ebo data export examples/data.ebo | target/debug/ebo data roundtrip --check -
target/debug/ebo data export --format trig examples/data.ebo
```

**Source fidelity.** `data roundtrip` first regenerates Ebo solely from the
dataset, reads that text in a fresh blank-node scope, checks isomorphism and
requires a second serialization to match the first. It then reconstructs the
original text from the syntax tree and compares every byte with the input.
On success it writes that original text, including comments, duplicate
assertions, line endings, typed literal spellings and any missing final newline.
`--check` performs the same checks and prints a summary instead.

**Dataset fidelity.** `data export` defaults to fresh Ebo. It writes full IRIs,
one statement per graph triple and explicit list cells. Labels such as
`_:b0` follow first use across the entire output. The default graph comes
first and named graphs follow their first declaration order. This output is
stable on a second export. It does not encode source trivia, prefix choices,
duplicate occurrences or source ranges. Reordering the input may change the
output order and labels. Use dataset isomorphism to compare meaning.

**Formatting.** `ebo fmt --start dataset file.ebo` prints a formatted
source document. `--check` succeeds only for a document already in that form.
The formatter preserves token spellings and comments. It checks the entire
tree again after changing whitespace. The default entry for `fmt` is `program`.
All three commands accept `-` for stdin and leave the input file alone.

## Expected observations

| Example | Default triples | Named graphs | Total graph/triple pairs | Blank nodes |
| --- | ---: | --- | ---: | ---: |
| [Records and shapes](../examples/data.ebo) | 22 | `shapes` has 5, `pending` has 0 | 27 | 6 |
| [Identity](../examples/data/identity.ebo) | 25 | None | 25 | 6 |
| [Sources](../examples/data/sources.ebo) | 8 | `directory` and `survey` each have 2, `corrections` has 0 | 12 | 1 |
| [Itinerary](../examples/data/itinerary.ebo) | 32 | None | 32 | 9 |

In `sources.ebo` the office in both named graphs is the **same room**.
The default graph describes four reifiers. Two identify the same quoted
west-employer triple and have separate sources. A third describes the east
claim. A fourth quotes the third assertion. No graph asserts east as Bo's
employer. The distinction follows [RDF 1.2 triple terms and reification](https://www.w3.org/TR/rdf12-concepts/#section-triple-terms).

## Identity rules

- A dataset contains one default graph and a catalogue of named graphs. A
  name may be an IRI or a blank node. Repeated blocks for a name contribute
  to the same set of triples, including when the first or last block is empty.
- Each load has one blank-node scope shared by graph names, graph bodies,
  the default graph and nested triple terms. Anonymous objects, including
  `{}`, allocate a fresh node each time. A new parse gets a fresh scope.
  Cloning a dataset or reading the same cached analysis keeps the scope.
- Comma-separated classes add one `rdf:type` assertion per class.
  Comma-separated values assert separate facts. A repeated fact has one
  membership and multiple source ranges. `[a, b, a]` allocates three cells
  with `rdf:first` and `rdf:rest` links. `[]` denotes `rdf:nil`. The writer
  can also preserve shared tails and cyclic graphs spelled with explicit links.
- `<<(s p o)>>` creates a triple term in object position, including nested
  terms. `rdf::reifies` is an ordinary property. Only a separate assertion
  of `s p o.` adds that triple to a graph.
- Vocabulary prefixes are registered for the whole document. `::` names
  the default vocabulary. `org::name` appends `name` to the declared IRI
  exactly. The reader accepts the legacy `namespace org "urn:o:".` spelling.
  Without a declaration, bare names use the logical resource IRI stripped
  of any fragment, followed by `#`. Local file URLs expose location. Choose a
  package base for stable resource names. Explicit vocabulary declarations
  win verbatim. No fetch, module execution or OWL identity merging occurs.
- An IRI uses `<...>` with an absolute scheme. The lexer admits Unicode and
  no backslash escapes in IRI tokens. The reader validates the expanded IRI
  and preserves its spelling. String literals use JSON escapes, including
  paired UTF-16 surrogate escapes. Unpaired surrogates fail to load.
- A literal keeps its Unicode lexical form and datatype. Plain strings and
  explicit `xsd::string` share RDF identity. Language tags are checked and
  lowercased for term comparison. A direction such as `"بو"@ar--rtl`
  remains part of the term. The two language-string datatypes require the
  tagged syntax. No Unicode normalization or numeric conversion takes place.
- Bare integers, decimals, exponent forms and booleans use the corresponding
  XSD datatypes `integer`, `decimal`, `double` and `boolean`. Signs and zeros
  survive. `"01"^^xsd::integer` and `"1"^^xsd::integer` remain different terms.
  The reader admits ill-typed lexical forms such as `"abc"^^xsd::integer`.
  Datatype validation is a separate operation.

## Reading a dataset in Ebo

Use `graphEntries(dataset(resource))` from `std::rdf` to discover graph
names, including empty graphs. The first entry represents the default
graph. The remaining entries follow the catalogue's first declaration
order. Each entry carries a selected single graph in `graph`. Pass that
value to `triples` to read its assertions. A quoted statement contributes
no extra row.

| Entry `kind` | Entry `name` |
| --- | --- |
| `"default"` | null |
| `"iri"` | The graph IRI |
| `"blank"` | The scoped RDF term |

Use `termComponents(term)` to inspect a single RDF term. Compare blank
values directly with `==`, including across a header and a quoted child.
Their identity belongs to the loaded dataset. A string such as `"_:label"`
is a literal.

| Term `kind` | Other fields |
| --- | --- |
| `"iri"`, `"blank"` | `value` holds the original RDF value |
| `"literal"` | `lexical` holds the exact decoded text, `datatype` the datatype IRI, `language` the tag or null, and `direction` either `"ltr"`, `"rtl"` or null |
| `"triple"` | `subject`, `predicate` and `object` are typed RDF values. Apply `termComponents` again to inspect a nested object. |

`graphEntries` accepts at most 16,384 graph headers including the default,
16,384 assertions and 1 MiB of combined source labels for the selected
graphs. `termComponents` accepts up to 65,536 bytes of the runtime's RDF
term encoding and rejects terms beyond the RDF parser's depth limit.
Exceeding a limit fails the call without returning a partial result.
Reflected programs also pay fuel for every header and row and for each
64-byte block of a projected term. Their aggregate transfer limits still
apply, including a limit of 16,384 headers in each direction.

## Version and interchange

The exchange profile is `ebo-data/0.2`. Pin it with `--profile ebo-data/0.2`
on `data roundtrip` or `data export`, or use `ebo_data::DATA_PROFILE` in a host.
This version travels in the calling protocol. Files have no magic header.
Comments always remain comments. Unknown requested profiles fail before input
is read. An unpinned invocation uses the current build's profile. Keep the
profile alongside stored data when negotiating future readers.

Standard RDF exports default to RDF 1.2. Request `--rdf-version 1.1` to
require its smaller feature set. The version controls which terms the
writer admits. It adds no directives to the output.

| `--format` | Named graphs | Empty named graphs | Triple terms and language direction |
| --- | --- | --- | --- |
| `ebo` | Yes | Yes | Yes |
| [`trig`](https://www.w3.org/TR/rdf12-trig/) | Yes | Yes | 1.2 |
| [`nquads`](https://www.w3.org/TR/rdf12-n-quads/) | Yes | No | 1.2 |
| [`turtle`](https://www.w3.org/TR/rdf12-turtle/) | No | No | 1.2 |
| [`ntriples`](https://www.w3.org/TR/rdf12-n-triples/) | No | No | 1.2 |

An unsupported export fails before writing a payload. For example,
`ebo data export --format nquads examples/data.ebo` reports `D004` because
`pending` would disappear. Use TriG or Ebo here. Some receiving libraries
only expose a stream of quads, even for TriG. A caller using such an API
must check graph names separately. The [comparison suite](../conformance/README.md#m2-acceptance)
exercises that failure mode.

## Rust interface

```rust
use ebo_data::{Dataset, Format, RdfVersion};

let input = ":: = <urn:x:>. a p _:x. graph empty {}.";
let first = Dataset::parse(input).unwrap();
let second = Dataset::parse(&first.to_ebo()).unwrap();
assert!(first.is_isomorphic_to(&second));
let trig = second.export(Format::TriG(RdfVersion::V12)).unwrap();
assert!(trig.contains("GRAPH <urn:x:empty> {}"));
```

`Analysis::dataset()` caches a successful load or its first diagnostic for a
specific dataset entry and revision. `Dataset::graphs()` yields the catalogue,
`Graph::triples()` yields set members and `Graph::origins(triple)` returns
the byte ranges of the corresponding source values. List links point at
their items. Keep the matching source revision with the ranges.

The implementation holds the complete document and dataset in memory.
The [isomorphism checker](../crates/ebo-data/src/iso.rs) compares fixed RDF
terms and ordered blank positions, including a record for each graph name.
It first tries the first-occurrence mapping. If needed it searches for a
single injective mapping across all records. Reordered symmetric graphs can
require exponential search. The fast path used for regenerated Ebo avoids it.

## Diagnostics

| Code | Repair |
| --- | --- |
| `S001`, `S002` | Fix the syntax or duplicate declaration. Use the program entry for code. |
| `R001`, `R002` | Use a concrete vocabulary, qualify a bare name or correct the IRI. |
| `D001` | Pass a dataset parse to the reader. |
| `D002` | Correct the Unicode escapes in a string. |
| `D003` | Supply a valid language tag and optional direction. |
| `D004` | Choose an output format and RDF version that can retain the dataset. |
| `D005`, `F001` | A round-trip or formatting invariant failed. Keep the original and report the input. |

The CLI uses exit status 0 on success, 1 for invalid data, refused exports
and formatting differences, and 2 for usage, I/O and internal verification
errors. Standard RDF formats are export targets here. The separate
[M1 evaluator](language.md#local-query-scope) still reads a local Turtle
graph with IRI terms.
