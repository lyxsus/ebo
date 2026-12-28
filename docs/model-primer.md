# Ebo for models

Read this once, then write Ebo. It is generated from a primer and the builtin docs, so every name under "Builtins" exists.

## Shape of a program

A program is statements, each ending with a period. Definitions are immutable and may be used before they appear. Comments start with `#`. Nothing is in scope until you import it: open the preludes you need, or bind single names from a module.

```ebo
...std::prelude.
square(x) = x * x.
result = sum(map(square, [1, 2, 3])).
```

`ebo run file.ebo` prints every definition, `ebo run --select result file.ebo` prints one, `--json` gives JSON and `ebo check file.ebo` reports all errors without running.

To make a model produce only programs that parse, constrain it with [ebo.gbnf](ebo.gbnf).

`ebo edit file.ebo` lists definitions by id and changes one at a time (`show`, `replace`, `insert`, `delete`, `rename`), so a program need not be rewritten whole.

With `--json`, `check` and `run` report each error as one JSON object with `code`, `file`, `line`, `column`, `endLine`, `endColumn` and `message`. A misspelled or unbound name also has a `fix`: replace the text from `fix.line`, `fix.column` to `fix.endLine`, `fix.endColumn` with `fix.text`.

## Values, choices and blocks

`&` is and, `|` is or, `!` is not, `==` and `!=` compare. `if test then yes else no` chooses one value lazily. A block in braces holds definitions and ends with one expression without a period. Records use `(name: value)` and are read with `::`. Lists index from zero.

```ebo
...std::prelude.
price(cents, express) = if {
    express => 900;
    cents >= 5000 => 0;
    else => 450
}.
total(items) = {
    goods = sum(map(i => i::cents, items)).
    (goods: goods, delivery: price(goods, false))
}.
result = total([(cents: 1200), (cents: 700)]).
```

`xs[i]` or `at(xs, i)` is an element. The words `true`, `false`, `namespace`, `import`, `as`, `from`, `graph`, `pattern`, `in` and `implies` are reserved, so none can name a definition or a field. There is no `%` operator: the remainder is `a - b * floor(a / b)`.

## Repetition

There are no statements that loop. Use `map`, a list comprehension, `sum`, recursion, or `iterate(initial, steps, update)`, where `update` is a named function of the value and the step number. A lambda takes one argument: `x => x + 1`.

```ebo
...std::prelude.
{ arange } = std::nn.
evens = [n * 2 for n in arange(0, 5, 1) if n > 1].
double(value, step) = value * 2.
power = iterate(1, 10, double).
fact(n) = if n <= 1 then 1 else n * fact(n - 1).
result = [evens, power, fact(5)].
```

## Numbers and text

Whole numbers and decimals are exact: `1 / 3` stays a fraction. `floor` rounds down. Text is double quoted.

```ebo
...std::prelude.
...std::text.
{ floor } = std::math.
half = floor(7 / 2).
words_ = split("a b c", " ").
loud = upper(join(words_, "-")).
result = [half, count(words_), loud].
```

A string takes JSON escapes only, so write the backslashes of a pattern twice. `findRegex` returns records with `text`, `start`, `end` and `groups`, and `groupByKey(rows, "field")` returns records with `key` and `items`.

```ebo
...std::prelude.
...std::text.
{ groupByKey } = std::collections.
digits = [m::text for m in findRegex("a1 b22", "\\d+")].
rows = [(kind: "a", n: 7), (kind: "b", n: 2), (kind: "a", n: 1)].
totals = [(kind: g::key, total: sum(map(r => r::n, g::items))) for g in groupByKey(rows, "kind")].
result = [digits, totals, rows[1]::n].
```

## Tests and modules

`ebo test file.ebo` runs the functions named `test_...`, which take no argument and return a Boolean: `test_total() = total([1, 2]) == 3.` To share a definition between files, write `pub total(xs) = sum(xs).` in `shop.ebo` and `shop = import("./shop.ebo").` where it is used, then `shop::total`.

## Maps

```ebo
...std::prelude.
...std::collections.
stock = put(put(emptyMap(), "apple", 3), "pear", 0).
apple = get(stock, "apple").
result = [apple::tag, apple::value, get(stock, "fig")::tag].
```

## Facts and queries

Bind a vocabulary with `:: = <urn:x:>.`. In facts and patterns a bare word is a term of that vocabulary; in an expression write `::word`. In a graph, `ada { likes maps; age 36 }.` gives one subject two properties and `a: Reader.` asserts a class. `pattern(?a, ?b) { conditions }` is a question; `match(snapshot(graph), question)` answers it. `rowRecords` turns answers into records, `rowTensors` into vectors.

```ebo
...std::prelude.
...std::collections.
:: = <urn:team:>.
team = graph {
    ada { knows bo; age 36 }.
    bo { knows cy; age 41 }.
}.
older = pattern(?who) { ?who age ?age. }.
answers = match(snapshot(team), older).
result = [count(answers), map(r => r::fields, rowRecords(answers))].
```

Facts can be inferred: `snapshot(graph, infer: owlRL)`. `why(answers, who: ada)` explains an answer.

Rules add facts: premises first, then the conclusion, with variables written `?x` and terms `::word`.

```ebo
...std::prelude.
{ rule, theory, derive, conclusions } = std::logic.
:: = <urn:team:>.
family = graph { ada parent bo. bo parent cy. }.
up = rule([[?x, ::parent, ?y]], [?x, ::ancestor, ?y]).
over = rule([[?x, ::parent, ?y], [?y, ::ancestor, ?z]], [?x, ::ancestor, ?z]).
known = conclusions(derive(snapshot(family), theory([up, over]))).
result = count(match(snapshot(known), pattern(?who) { ada ancestor ?who. })).
```

A Parquet or Arrow file is imported like a module: `sales = import("./sales.parquet").`, then `sales::rows` is a list of records, one field per column.

`httpRequest(method, url, headers, body)` from `std::http` returns `status`, `headers` and `body`; headers are `[name, value]` pairs and the response body is bytes, so read text with `fromUtf8`. It works only under `ebo run --allow-net`.

## Tensors

```ebo
...std::prelude.
...std::tensor.
{ random, substream, normal } = std::random.
{ softmax } = std::nn.
x = normal(substream(random(1), "x"), [4, 8]).
w = normal(substream(random(2), "w"), [8, 3]).
scores = softmax(x @ w).
result = [shapeOf(scores), sum(scores)].
```

`normal` draws Float32. `@` is the matrix product, `*` elementwise. `gradient(f, x)` from `std::diff` differentiates a function of tensors.

## When something fails

Every error names a file, line, column and code. An unknown name suggests a spelling or the import that binds it. `require(condition, value, message: "why")` stops a run with your message. `ebo doc std::text` prints the documentation of a module with its examples.
