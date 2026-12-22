# Syntax at a glance

Read a line by its job. It can state a fact, give a value a name, or ask for a result. A period ends a statement. Indentation is for people.

## A complete example

```ebo
:: = <urn:books:>.
shelf = graph {
    ada: Reader { likes maps, music }.
    atlas: Book { topic maps; pages 72 }.
}.
about(t) = pattern(?book) {
    ?book { topic $t }.
}.
match(snapshot(shelf), about(maps)).
```

`shelf` contains facts. `about` constructs a question from a topic. The last line asks it and returns the atlas. Try `music` instead. A reader likes it, but no book in this graph has that topic.

## Names and punctuation

| Form | Read it as |
| --- | --- |
| `:: = <urn:books:>.` | Use this vocabulary for bare RDF names. |
| `org:: = <urn:org:>.` | Bind a second vocabulary. |
| `::ada`, `org::lab` | Select a literal name. A path such as `a::b::c` is one qualified token. |
| `ns::(name)` | Evaluate the name before selection. |
| `lib = import("./library.ebo").` | Bind a module. The host decides which files it can supply. |
| `a: Reader, Reviewer.` | Assert two classes. A comma adds another value in the same position. |
| `a { likes music, maps; age 32 }.` | Give two likes, then begin another property. |
| `# a comment` | Ignore the rest of the line, outside a string or IRI. |

Whitespace can separate tokens. `a::b::c` and `a ::b ::c` are different. The first is one selection path and the second has three terms. [Why the punctuation matters](why-code.html).

## Data forms

| Form | What it preserves |
| --- | --- |
| `<urn:person:ada>` | An absolute identifier, also called an IRI. |
| `"Ada"@en`, `"بو"@ar--rtl` | Text with language and optional direction. |
| `"01"^^xsd::integer` | A typed literal with its lexical spelling. Bind the `xsd` vocabulary first. |
| `_:room` | The same unnamed node at each use within this dataset. |
| `office { floor 2 }` | A new unnamed object inside a record. |
| `[a, b, a]` | An ordered RDF collection in data, or a list in an expression. |
| `graph staff { bo: Fellow. }.` | A named graph in a dataset. Empty graphs are allowed. |
| `<<(bo employer lab)>>` | A statement used as a term. Referring to it does not assert it. |

See [facts and graphs](data.html) for working records and both export formats.

## Expressions and patterns

| Form | Meaning |
| --- | --- |
| `x = 7.` | Define a value. `x == 7` compares it. |
| `square(x: Int): Int = x * x.` | A function with parameter and result annotations. |
| `by(n)(x) = x * n.` | Supply arguments in stages. |
| `x => x + 1` | An unnamed function, also called a lambda. |
| `pattern(?a) { ?a likes ?t. }` | Return a column named a. Keep the topic as a witness. |
| `?x`, `$t` | Bind an unknown, or capture an outer value in a pattern. |
| `{ email: String?; employer: Company+ }` | A structural type. No suffix means one, `?` at most one, `+` one or more and `*` any number. |
| `?n in 0..3` | An inclusive range in a solver goal. |
| `items[0]`, `bank[1, 2]` | Index starting at zero. A list of indices can gather repeated values. |
| `hex"ff"`, `base64"/w=="` | Two spellings of the same byte. |

In a class header `:` asserts membership. In a definition or output annotation it expresses a promise. In a call such as `snapshot(g, infer: subclass)` it labels an argument. [Compare a type promise with a filter](reasoning.html).

## Operator precedence

From tightest to loosest, operators in the same row share precedence. Parenthesize a combination that someone reading quickly might misunderstand.

| Operators | Example reading |
| --- | --- |
| calls, selection and indexing | `f(x)[0]` uses the first result |
| `^` | right-associative power |
| `!`, unary `+` and `-` | logical negation and signs |
| `*`, `/`, `@` | multiplication, division and contraction |
| `+`, `-` | addition and subtraction, also difference where defined |
| `..` | range |
| `==`, `!=`, `<`, `<=`, `>`, `>=`, `<:`, `in` | comparison, subtyping or membership |
| `&` | conjunction, intersection or join |
| `\|` | alternatives or union |
| `implies` | implication, grouped to the right |
| `->` | function type, grouped to the right |
| `=>` | lambda body |

You cannot chain comparisons. Write both tests explicitly. The following leaves two possible integers.

```ebo
solve((?n in Int) & (1 < ?n) & (?n < 4)).
```

The [grammar](https://github.com/lyxsus/ebo/blob/main/ebo.lark) specifies what a parser can read. Use the [function reference](functions.html) to check an operation and [troubleshooting](errors.html) when a well-formed program still needs more information.
