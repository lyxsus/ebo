# Built-in functions

Look up a name, see what it takes and open a working program at the call site. The entries cover runtime functions and three related language forms. Use the filter to search by name, option, task or result.

Start with [load](#fn-load), [snapshot](#fn-snapshot), [pattern](#fn-pattern) and [match](#fn-match). See [one complete query](#read-a-call) or [how to read a signature](#read-the-signatures).

<!--library:functions-->

## Read a call

```ebo
:: = <https://example.org/review/>.
ctx = snapshot(load("./review.ttl"), infer: subclass).
features = pattern(?r, ?t) {
    ?w { author ?r; topic ?t }.
}.
rows = match(ctx, features).
```

Read the first call from the inside out. [load](#fn-load) reads a project file. [snapshot](#fn-snapshot) chooses the view. The named argument `infer: subclass` lets a class membership follow subclass links. You could leave it out of this particular query because it asks only about authors and topics.

[pattern](#fn-pattern) describes two output columns, reviewer and topic. The work `?w` is evidence for the connection. [match](#fn-match) performs the search. Look for **10 rows and 11 witnesses**. Ada appears because the query includes the submission. It has no opt-in test.

The blue `Snapshot` and `Pattern` labels you may see after pressing **Edit** are inferred types. They are not part of the source. Use **Types** to hide them.

## Read the signatures

- Text before `→` shows how to call a function. Text after it describes what comes back. The arrow here is documentation notation.
- Names like `view` and `data` explain positional inputs. The option names with colons are actual Ebo labels. Some depend on the operation, and `atLeast` requires both of its labels.
- `…` allows additional arguments. For instance `why(rows, r: bo, w: b1)` selects one key using its column names. The labels for `reduce` name free variables instead.
- `graph`, `pattern` and `import` are part of the grammar. They’re included here because they often appear beside functions.
- A function may require a particular graph, model or host. See [playground settings](playground.html#settings-help) when a program works only in a specific mode.

## When a capital letter changes the result

[`Float32(n)`](#fn-Float32) converts one number. [`float32(xs)`](#fn-float32) converts a numerical list or a tensor to a Float32 tensor. The capitalized name also appears as a type, as in `Float32[1, 2]`. Try giving both calls the same large integer.

```ebo
n = 16777217.
one = Float32(n).
row = float32([n, 2]).
values = toList(row).
dimensions = shapeOf(row).
```

Compare `one` and the first number in `values`. Both are `16777216.0`. Just above 16,777,216, consecutive representable Float32 numbers are two integers apart. Both calls round the input the same way. Only `row` has a tensor shape, `[2]`.

Change `n` to `16777218`. That number is representable, so both results keep it. For a case where rounding changes a prediction, [merge two attention pools](playground.html#neural/rounding.ebo).
