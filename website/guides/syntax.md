# Syntax at a glance

Read a line by its job. It can state a fact, give a value a name, or ask for a result. A period ends a statement. Indentation is for people.

## A complete example

```ebo
{ snapshot, match } = std::rdf.
:: = <urn:books:>.
shelf = graph {
    ada: Reader { likes maps, music }.
    atlas: Book { topic maps; pages 72 }.
}.
about(t) = pattern(?book) {
    ?book { topic $t }.
}.
match(snapshot(shelf), about(::maps)).
```

`shelf` contains facts. `about` constructs a question from a topic. The last line asks it and returns the atlas. Try `music` instead. A reader likes it, but no book in this graph has that topic.

## Names and punctuation

| Form | Read it as |
| --- | --- |
| `:: = <urn:books:>.` | Use this vocabulary for bare names in facts and patterns. |
| `org:: = <urn:org:>.` | Bind a second vocabulary. |
| `::ada`, `org::lab` | Select a literal name. An expression needs this spelling for an RDF term. A path such as `a::b::c` is one qualified token. |
| `ns::(name)` | Evaluate the name before selection. |
| `...std::prelude.` | Open the common definitions in this scope. |
| `lib = src::library.` | Bind a source-relative module. A quoted selector chooses an exact file. |
| `pub { energy } = lib.` | Re-export a declaration. Plain bindings in explicit modules stay private. |
| `subset = lib::{energy, distance}.` | Keep two names in a namespace without opening them. |
| `p = (x: 3, y: 4).` | Build a record. Use `p::x` to read x and `f(...p)` to supply named arguments. |
| `p = self[::ada].` | Bind a subject to a graph. Follow a property with `p::employer`. |
| `a: Reader, Reviewer.` | Assert two classes. A comma adds another value in the same position. |
| `a { likes music, maps; age 32 }.` | Give two likes, then begin another property. |
| `# a comment` | Ignore the rest of the line, outside a string or IRI. |

Whitespace can separate tokens. `a::b::c` and `a ::b ::c` are different. The first is one selection path and the second has three terms. [Why the punctuation matters](why-code.html).

## Import and export names

An import is a binding or a spread. Ordinary bindings are private in explicit modules. `pub` adds a name to the public namespace. See [a complete three-file program](modules.html#price-a-cart-in-three-files) and [the standard library tree](std.html).

| Form | Effect |
| --- | --- |
| `{ map, sum } = std::prelude.` | Explicitly bind two names. |
| `...std::rdf::prelude.` | Open the RDF prelude privately. |
| `quote = src::shipping::delivery.` | Give a sibling’s public function a local alias. |
| `{ delivery } = src::"./shipping.ebo".` | Select one name from a literal filename. |
| `...src::shipping::{delivery}.` | Open a projection. Explicit declarations take priority over a spread. |
| `pub fee(n) = n * 2.` | Define and export a function. |
| `pub { quote }.` | Expose an existing local name. |
| `pub { delivery } = src::shipping.` | Import and re-export the original declaration. |
| `pub ...src::prelude.` | Open and re-export every public name. |
| `pub rates = src::shipping::{delivery}.` | Publish a nested API. Call it as `rates::delivery(5000, false)`. |
| `weights = src::"./model.safetensors".` | Link a binary resource. `weights::"block.0.weight"` selects a single literal key. |
| `lib = src::<https://example.org/lib.ebo>.` | Name a pinned remote dependency. A bare IRI remains RDF data. |

Use [packages](packages.html) to define the project root and [records and functions](structures.html) to describe public contracts. In a computation block the final expression has no period. A brace block containing declarations alone exposes its public names.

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
| `if ready then 1 else 2` | Choose one of two values lazily. |
| `if(ready, 1, 2)` | Legacy call spelling for one condition and two values. |
| `when { a: 1; b: 2; otherwise: 3; }` | The value of the first condition that holds. [See an example](#choose-between-several-cases). |
| `pattern(?a) { ?a likes ?t. }` | Return a column named a. Keep the topic as a witness. |
| `?x`, `$t` | Bind an unknown, or capture an outer value in a pattern. |
| `shape { email: String?; employer: Company+ }` | An RDF shape. No suffix means one, `?` at most one, `+` one or more and `*` any number. |
| `?n in 0..3` | An inclusive range in a solver goal. |
| `items[0]`, `bank[1, 2]` | Index starting at zero. A list of indices can gather repeated values. |
| `hex"ff"`, `base64"/w=="` | Two spellings of the same byte. |

In a class header `:` asserts membership. In a definition or output annotation it expresses a promise. In a call such as `snapshot(g, infer: subclass)` it labels an argument. [Compare a type promise with a filter](reasoning.html).

## Choose between several cases

List the conditions in order, each with its value. Ebo takes the first one that holds, and does not evaluate the rest. `otherwise` covers everything that is left, so it is always the last arm and is required.

```ebo
...std::prelude.
delivery(cents, express) = when {
    express: 900;
    cents >= 5000: 0;
    cents < 0 | cents > 100000: require(false, 0, message: "check the total");
    otherwise: 450;
}.
prices = [delivery(1200, false), delivery(5000, false), delivery(1200, true)].
```

The prices are 450, 0 and 900. `|` between two conditions means *or*, `&` means *and*, and `!` means *not*. Like the choice itself, `|` and `&` skip the right side when the left side already decides. `&` binds tighter than `|`.

`if test then yes else no` is the preferred conditional form. It evaluates the condition and only the selected branch. Branches are full expressions and conditionals associate to the right. Parenthesize a conditional when using it as an arithmetic operand, call argument, index, receiver, or condition of another conditional. For example, `if ready then (if cached then local else remote) else wait` spells out nested conditions. The legacy `if(ready, yes, no)` call and guarded-choice spelling `if { condition => value; else => value }` remain supported. The words `if`, `then`, and `else` remain ordinary identifiers outside their contextual delimiter positions.

## Bare names

In a fact, a pattern or a type, a bare name such as `maps` is an RDF term. In an expression a bare name must be something you defined or imported. To use an RDF term there, write `::maps`. A typing mistake is then an error instead of a new identifier.

```text
...std::prelude.
:: = <urn:desk:>.
status = "open".
open = statsu == "open".
```

Ebo answers `unknown name statsu. Did you mean status? Write ::statsu for the RDF term`.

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
| `&` | logical and, intersection or join |
| `\|` | logical or, alternatives or union |
| `implies` | implication, grouped to the right |
| `->` | function type, grouped to the right |
| `=>` | lambda body, or the value of a case in `if { }` |
| `if … then … else …` | Conditional expression, right-associative. Parenthesize when used as an operand. |

You cannot chain comparisons. Write both tests explicitly. The following leaves two possible integers.

```ebo
{ solve } = std::math.
{ Int } = std::types.
solve((?n in Int) & (1 < ?n) & (?n < 4)).
```

The [grammar](https://github.com/lyxsus/ebo/blob/main/ebo.lark) specifies what a parser can read. Use the [function reference](functions.html) to check an operation and [troubleshooting](errors.html) when a well-formed program still needs more information.

## Tagged results and stack-safe iteration

[The arithmetic example](https://github.com/lyxsus/ebo/blob/main/integration/general/arithmetic.ebo) imports constructors and handlers from a sibling Ebo module. A result has a `tag` and a `value`. `either` receives both handlers and invokes just the selected one. These are ordinary records and functions. Tags are checked at use, with no static exhaustiveness claim.

```sh
ebo apply integration/general/arithmetic.ebo double '[21]'
ebo apply integration/general/arithmetic.ebo factorial '[{"n":5,"acc":1}]' --steps 10
```

The results are 42 and 120. Pass a JSON array of positional arguments. The portable subset supports signed 64-bit integers, strings, booleans, lists and records. With `--steps N` a single state advances through Continue until Done. Every call consumes one step. Exhaustion is an error. Imports are local and the entry cannot read graphs.

## Closed alternatives

Open [the checked variant example](https://github.com/lyxsus/ebo/blob/main/examples/scopes/variants.ebo). The record `(Success: Int, Failure: String)` is the complete alternative set. `variant(Outcome, "Success", 21)` checks the payload. `caseOf(Outcome, item, (Success: double, Failure: recover))` validates it again and calls only the selected handler. The checker reports missing and extra labels when both records resolve statically. Computed records are checked at the call.

[Generic functions and recursion](https://github.com/lyxsus/ebo/blob/main/integration/general/generic.ebo) uses `identity(T: Type, value: T): T`. The checker specializes explicit scalar type arguments and the evaluator enforces contracts on actual values. Direct positional self calls without a result annotation in the last position of an `if`, in either form, replace the current frame for up to 100,000 iterations. Symbolic branches, captures in curried calls and differentiation use the ordinary evaluation budget.
