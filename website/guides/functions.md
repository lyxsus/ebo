# Built-in functions

Look up a name, see what it takes and open a working program at the call site. Functions are grouped by the module that declares them. See the [standard library tree](std.html) for every namespace and everything it exports. **Copy import** gives you one selective binding for the function. Use the filter to search by name, option, task or result.

Start with [load](#fn-load), [snapshot](#fn-snapshot), [pattern](#fn-pattern) and [match](#fn-match). See [one complete query](#read-a-call) or [how to read a signature](#read-the-signatures).

<!--library:functions-->

<span id="fn-import"></span>

For legacy `import(path)` calls, see [migrating a module](modules.html#read-an-older-file) or [the current `src` form](#fn-src).

## Read a call

```ebo
...std::rdf::prelude.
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
- `…` allows additional arguments. For instance `why(rows, r: ::bo, w: ::b1)` selects one key using its column names. The labels for `reduce` name free variables instead.
- `graph`, `pattern`, `src::` and `pub` are language forms. The [imports and exports guide](modules.html) also covers older programs.
- A function may require a particular graph, model or host. See [playground settings](playground.html#settings-help) when a program works only in a specific mode.

## Convert one number or a whole list

[`Float32(n)`](#fn-Float32) converts one number. [`toFloat32(xs)`](#fn-toFloat32) converts a numerical list or a tensor to a Float32 tensor. `Float32` also appears as a type, as in `Float32[1, 2]`. Try giving both calls the same large integer.

```ebo
{ toFloat32 } = std::nn.
{ Float32 } = std::types.
{ toList, shapeOf } = std::tensor.
n = 16777217.
one = Float32(n).
row = toFloat32([n, 2]).
values = toList(row).
dimensions = shapeOf(row).
```

Compare `one` and the first number in `values`. Both are `16777216.0`. Just above 16,777,216, consecutive representable Float32 numbers are two integers apart. Both calls round the input the same way. Only `row` has a tensor shape, `[2]`.

Change `n` to `16777218`. That number is representable, so both results keep it. For a case where rounding changes a prediction, [merge two attention pools](playground.html#neural/rounding.ebo).

## Repeat a step and find the extremes

You put 100 in savings and add a tenth of the balance each year. Quotes for the same repair come in at 80, 65 and 90.

```ebo
{ iterate, count, min, max } = std::prelude.
grow(balance, year) = balance + balance / 10.
savings = iterate(100, 2, grow).
quotes = [80, 65, 90].
cheapest = min(quotes).
spread = max(quotes) - min(quotes).
capped = min(cheapest, 60).
received = count(quotes).
```

Look for `savings = 121`. [iterate](#fn-iterate) starts with 100 and calls `grow` twice. The second argument of `grow` is the step number, counting from zero. [min](#fn-min) and [max](#fn-max) take one list or two values. [count](#fn-count) gives the length of a list. It also counts sets, rows and the first axis of a tensor.

Change the 2 to 0. `savings` is the starting value, 100. Use `iterate` when you know the number of steps. [fixpoint](#fn-fixpoint) keeps going until a set stops growing.

## Recognize a function by its name

Most names come from a short list of habits.

| Name | What it tells you | Example |
| --- | --- | --- |
| `toX`, `fromX` | Converts to or from a format | `toHex`, `fromHex` |
| `verifyX`, `checkX` | Tests a result and reports what it finds | `verifyEvidence` |
| A plain verb | Works on the value in front of it | `split`, `join`, `put`, `get` |
| `split`, `join`, `lower`, `format` | Text, from `std::text` | `join(["a", "b"], "-")` |
| `put`, `get`, `drop`, `entries` | Maps, from `std::collections` | `get(map, key)` |

Ebo is in alpha and some names changed recently. If an older program reports a missing name such as `fold`, `length` or `splitText`, look it up in the [table of renamed functions](https://github.com/lyxsus/ebo/blob/main/docs/migration.md#renamed-functions).

## Infer a leading type argument

The [funds example](https://github.com/lyxsus/ebo/blob/main/integration/platform/m44.ebo) declares `choose(T: Type, a: T, b: T, left: Bool): T`. Run `ebo apply integration/platform/m44.ebo choose '[2,4,false]'` to get 4. Passing a string for the second choice fails even when the first branch wins.

In a single positional group the first value must have the leading type variable as its direct annotation. Ebo evaluates it once. Scalars, IRIs, graphs, bytes, tuples and records with inferable fields can supply the type. The checker compares known scalar arguments and the evaluator enforces the resulting contract. Named calls, unresolved values and more complex generic relationships require explicit type arguments. An IRI alone cannot establish Person membership. Use graph-scoped checks for that.

## Inspect polymorphic functions and validate recursive data

Run `ebo inspect infer integration/platform/m44.ebo compose`. Variables shared between the two function arguments express the intermediate type. The checker, inspector and language server share a rank-one solver. It gives each closed definition fresh variables at each use and rejects infinite types such as `x(x)`. It supports positional applications, lambdas, products, homogeneous lists and arithmetic with known operand types. For example, the signature of `map(x => x - 1 / 2, [1,2])` is `List(Rational)`.

Use `ebo check --types` to see inferred signatures for local definitions. In `check --json`, `type` keeps the broad result kind, such as `List`. The `inferred` field contains the detailed signature when available. An `inferenceError` explains why a definition lacks one. A program can use dynamic types or heterogeneous lists, so a missing rank-one signature alone does not block execution. The ordinary diagnostics and deferred checks still apply. The inspector reports problems for the requested binding, and the evaluator checks actual calls.

In [the alternatives example](playground.html#scopes/variants.ebo), `"Self"` in a variant payload refers to the enclosing schema. Both construction and elimination check the selected branch down to depth 64. `refine` pairs a value with an RDF law IRI after a predicate succeeds. `checkRefinement` requires the same IRI and reruns the supplied predicate. A serialized receipt alone cannot establish the claim. Choose a trusted predicate when consuming external data.

Run `ebo inspect infer integration/platform/m44.ebo roster`. The example maps two RDF identifiers through a polymorphic status function. Its branches list the fields in opposite orders. Inference unifies them by label and reports `List((id: IRI, label: String))`. Try `inconsistent` in place of `roster` to see the incompatible fields rejected. The rule for `map` covers homogeneous lists and unary functions. The rule for `if` checks the selected alternative for a literal Boolean guard. For a dynamic guard it requires a Boolean condition and compatible alternatives.

## Compute shortest paths

Run `ebo test integration/general/algorithms.ebo` from the checkout. The queue holds a node key and total cost. Each visit settles the lowest-cost unsettled key. Negative weights return an error. The same module tests a dependency cycle, tagged handlers and a JSON expression tree.

The [collection module](https://github.com/lyxsus/ebo/blob/main/integration/general/stdlib/groups.ebo) groups in first-key order and preserves repeated rows within each group. Install it with `ebo package std DIR` and open the generated prelude. `groups::sortBy` evaluates each key once and uses a stable O(n log n) permutation over integer or string keys. `stats::covariance` and `stats::slope` accept equal-length paired samples.

`std::json::parseJson` keeps every number exact. `0.1` and `0.2` add up to `0.3`, and an integer can have any size. JSON `null` becomes [null](#fn-null), which you test with [isNull](#fn-isNull). A missing field is an error when you read it, so the two never mix. A repeated key is refused, because readers disagree on which value wins. `toJson` drops trailing zeros, so `1.10` comes back as `1.1`. The [parts shop example](https://github.com/lyxsus/ebo/tree/main/integration/openapi) checks a JSON reply against an OpenAPI contract.

Use `std::xml::parseXml` on UTF-8 documents up to 1 MiB, 64 levels and 65,535 events. The result preserves lexical prefixes and mixed child order. Comments and the declaration are discarded. DTDs and processing instructions fail. `std::xml::toXml` escapes attributes and text. The XML tree carries no RDF interpretation.

When the last thing a function does is call a function of the same module, Ebo reuses the evaluator frame. The call can sit in either arm of an `if`, at the end of a block, or both, and it can name its arguments. This covers functions with one group of parameters, such as `even` and `odd`, that have no return annotations or the same primitive one. Parameter checks still run at every jump, and there is no limit on the number of jumps. Other calls, and calls made while differentiating, use new space for each level.
