# RDFx

RDFx is a draft language for writing RDF data and querying it with typed expressions.
This repository contains an executable **v0.1 grammar** and a syntax checker.
The name is provisional. The checker builds a source-positioned tree. It never
fetches imports, reads a graph named in a program, evaluates a query or infers a fact.

```text
namespace "https://example.org/review/".
bo: Researcher, Reviewer { employer lab, west; topic graphs, logic }.
```

The record describes six triples. Whitespace has no structural meaning.
One colon introduces class assertions, two qualify a name, commas add values,
semicolons separate properties and a period ends the statement.

## Try the grammar

Run from this repository with Python 3.12 and uv.

```sh
uv run --locked python grammar.py examples/data.rdfx --start dataset
uv run --locked python grammar.py examples/review.rdfx --tree
echo 'solve((?x in Int) & (?x ^ 2 == 9))' | uv run --locked python grammar.py --start expression --tree -
uv run --locked python -m unittest -v
```

[rdfx.lark](rdfx.lark) is the machine-readable grammar. [grammar.py](grammar.py)
builds a strict LALR parser with a shared lexer and checks the restrictions on
binders described below. Import `parse(source, start="program")` to obtain a tree.
Use [test_grammar.py](test_grammar.py) and [syntax-cases.tsv](syntax-cases.tsv)
to reproduce the syntax checks.

| Entry | Accepts |
| --- | --- |
| `dataset` | Namespace declarations, ground facts, named graphs including empty graphs |
| `program` | Dataset statements, imports, immutable definitions and expression statements |
| `expression` | One expression without a final period |

## First program

[examples/review.rdfx](examples/review.rdfx) describes the first evaluation target.
Its input is [review.ttl](examples/review.ttl).

```text
namespace "https://example.org/review/".
ctx = snapshot(load("./review.ttl"), infer: subclass).

works = pattern(?r, ?w) {
    q { optedIn ?r; topic ?t }.
    ?r: Researcher.
    ?w { author ?r; topic ?t }.
}.

rows = match(ctx, works).
why(rows, r: bo, w: b1).
```

A future evaluator should return seven distinct reviewer–work pairs. The
explanation for Bo and b1 should retain both shared topics and the path from
Fellow to Researcher. Only `?r` and `?w` are projected. Removing one matching
topic from b1 should leave one witness for that pair. Removing both should
remove the pair. The syntax checker only parses this file.

## Data and code

```text
namespace ex "https://example.org/".
import "./rules.rdfx" as rules.
import {Researcher, Reviewer} from "https://example.org/people.rdfx".

ex::bo: Researcher.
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
- In a record, braces denote a fresh blank node in object position. An explicit
  label shares a blank node within a dataset. A short triple can use a label,
  but an inline blank node needs a record, as in `bo { employer { name "Lab" } }.`
  This makes a missing colon in `bo: Researcher { employer lab }.` a syntax error.
- Brackets preserve order and repeats. They denote an RDF collection in data
  and a list in an expression. A triple term in `<<(s p o)>>` describes a triple.
  Asserting its enclosing statement alone does not assert the described triple.
- Commas in a class header assert every class. Use an expression to form a union
  or an intersection. `Fellow <: Researcher.` is a subtype proposition.
  Use `Fellow rdfs::subClassOf Researcher.` to write the RDF fact.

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
  Handling unproven hints remains open.
- `?x` is a logical variable. `$t` captures a lexical value inside a pattern.
  A pattern signature lists its projected variables. Other witnesses stay local.
- In an expression, a structural type uses `{ property: Type }`. The proposed
  value counts are exactly one by default, zero or one with `?`, zero or more
  with `*`, and one or more with `+`. Group a compound field type with parentheses.
  The grammar checks spelling only. [data.rdfx](examples/data.rdfx) also shows
  a SHACL shape expressed directly as RDF.
- Call arguments may have labels. Definitions use the same surface form as
  calls. A second syntax check requires a local head and distinct bare or
  annotated parameters across the parameter groups. It rejects duplicate
  definitions, duplicate pattern outputs and captures outside a pattern.

### Precedence from tightest to loosest

| Syntax | Grouping |
| --- | --- |
| `f(x)(y)` | Call, left |
| `^` | Power, right. `-x^2` means `-(x^2)` |
| `!`, unary `+`, unary `-` | Prefix |
| `*`, `/`, `@` | Left, including matrix contraction |
| `+`, `-` | Left |
| `..` | One interval |
| `==`, `!=`, `<`, `<=`, `>`, `>=`, `<:`, `in` | No comparison chains |
| `&` | Left |
| `\|` | Left |
| `implies` | Right |
| `->` | Function type, right |
| `x => body` | One-argument lambda, right |

Write `(A & B) == A` for inclusion by intersection. `A & B == A` compares B
with A first. Use `implies` for implication and reserve `=>` for lambdas.

### Lexical rules and limits

Names use Unicode word characters and cannot begin with a decimal digit.
The reserved unqualified words are `namespace`, `import`, `as`, `from`, `graph`,
`pattern`, `in`, `implies`, `true` and `false`. Use a qualified name or an
absolute IRI for other spellings. `#` starts a line comment outside tokens.
Strings use double quotes and JSON-style escapes. Language tags attach directly
as in `"Bo"@en`. For matrix multiplication following a string, separate `@`
from the string with whitespace. A decimal point requires a digit on each side.

The draft recognizes a compact RDF surface syntax. Full IRI and language tag
validation, RDF expansion and round-tripping, scope resolution, type checking,
execution and proof generation remain future work. A syntactically valid edit
can change meaning. For example, replacing the comma in `bo: A, B { p v }.`
with a period creates two legal statements.
