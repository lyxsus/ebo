# Products, scopes and structural capabilities

Use parentheses to construct a value. Use braces for a lexical scope.
The period ends a declaration. A final expression in a computation block
has no period.

```ebo
...std::prelude.
Point = (x: Int, y: Int).
p: Point = (x: 3, y: 4).
tagged = (...p, label: "offset").
coords = tagged::{x, y}.
squared(x: Int, y: Int) = x * x + y * y.
result = squared(...coords).
geometry = {
    scale = 2.
    pub measure(p: Point) = {
        a = p::x * p::x.
        b = p::y * p::y.
        scale * (a + b)
    }.
}.
answer = geometry::measure(p).
```

`result` is 25 and `answer` is 50. Only `measure` is exposed by
`geometry`. The function closes over `scale`. A same-named binding at
the call site cannot capture it.

## Products and argument bundles

| Spelling | Meaning |
| --- | --- |
| `()` | Empty positional tuple |
| `(x)` | Grouping |
| `(x,)` | Single-element tuple |
| `(x, y)` | Ordered pair, with zero-based indexing |
| `(x: 3, y: 4)` | Named tuple, also called a record |
| `p::x`, `p::"x"`, `p::(key)` | Literal or computed member access |
| `p::{x, y}` | Closed projection retaining only the selected members |
| `{ x, y } = p.` | Bind those members locally |
| `(...p, tag: "A")` | Construct a record with an extra field |
| `f(p)` | Supply one value |
| `f(...p)` | Supply the tuple's positions or the record's named arguments |

Named products compare by key and value. A field label binds nothing on
its right. In `(x: x)` the second `x` comes from the surrounding scope.
Spreads are evaluated once. Repeating a label, including through spread,
is an error. Products keep either positions or labels. In a call, positional
arguments may precede labels. Each user parameter needs exactly one
argument. Built-ins keep their declared positional and option slots.

A record of types is a structural contract. `Point::x` is `Int`.
`p: Point` checks both required members. A record with an additional
`label` also satisfies `Point`. Project first to restrict the visible
surface. Positional tuples have fixed arity. The type of an RDF resource,
a [shape checked along a path](paths.md) and a SHACL validation report
answer different questions.

## Blocks, namespaces and lexical capture

```ebo
...std::prelude.
scale(k: Int) = {
    helper(x: Int): Int = x * k.
    pub name = "scale".
    pub apply(x: Int): Int = { y = helper(x). y }.
}.
Transform(A: Type, B: Type) = (apply: A -> B).
Named = (name: String).
double(x: Int): Int = x + x.
twice: Transform(Int, Int) & Named = scale(2).
use(f: Transform(Int, Int), x: Int) = f(x).
results = [use(double, 4), use(twice, 4), use(twice::{apply}, 4)].
```

The three answers are 8. An ordinary function supplies its own `apply`.
A record or namespace becomes callable through an explicit public `apply`.
A member called `predict` alone never makes the namespace callable.
`twice::{apply}` retains the private helper and captured `k` while hiding
`name`. Separate calls to `scale` can retain different factors.

A block of declarations creates a namespace. `{}` is the empty namespace.
It may contain static RDF and private declarations. `self` selects that
defining resource. A nested block returning an expression retains the
surrounding lexical `self`. Mixing `pub` and a final result is rejected.
`{ x = 1. x. }` diagnoses the stray period. See
[modules and the dataset facet](packages.md).

## Specify the call boundary

```ebo
...std::prelude.
Spec = (make: () -> Int, add: (Int, Int) -> Int, takePair: ((Int, Int),) -> Int).
impl: Spec = {
    pub make(): Int = 4.
    pub add(x: Int, y: Int): Int = x + y.
    pub takePair(pair: (Int, Int)): Int = pair[0] * pair[1].
}.
values = [impl::add(impl::make(), 3), impl::takePair((3, 4))].
```

The answers are 7 and 12. `() -> T` takes zero arguments. `(A, B) -> C`
takes two. `((A, B),) -> C` takes one pair. `A -> B -> C` uses successive
argument groups. A provider can accept a broader input type and produce
a narrower result type. For example `Rational -> Int` satisfies
`Int -> Rational`. The checker resolves public declarations, aliases,
products and a bounded fragment of closed type expressions. An identity
function can inherit its type from the requested signature. Annotate
other functions when their signatures must be inspected.

`typecheck` checks what it can establish statically. Application rechecks
annotated arguments and results. A contradiction such as a missing public
member or wrong arity fails. When the signature depends on a runtime
value or exceeds the search limit, the checker can leave an obligation.
The runtime refuses to claim an unverified signature. Inspect `run --json`
for successful checks and the source of a failed obligation.

## Keep four decisions separate

1. **Structure.** Does this value supply the requested members and call
   signatures? A fitted transform may hide training data behind `apply`.
2. **Meaning.** Does it satisfy the laws consumers need? A constant
   encoder and decoder can have the right types and fail round-trip
   equality. Two functions can agree on the forward values and have
   different derivatives. Run [both counterexamples](../examples/scopes/laws.ebo).
3. **Authority.** May the host supply an observation or deliver an intent?
   A field called `authorized` has no effect on the host. See [sessions](sessions.md).
4. **Cost.** Can the runtime safely avoid a computation? An equal
   candidate set alone says nothing about whether the workload changed.
   [Atlas](../integration/atlas/README.md#inspect-seven-revisions) shows
   one verified reason to reuse numerical output.

`require(condition, expression, message: "reason")` evaluates the guarded
expression only if the condition is established. Use it for a precondition
whose failure must stop the computation before an observation or a training
step. The internal [decision record](../crates/ebo-runtime/src/capability.rs)
tracks the requested observation, a realization when available, evidence,
assumptions, dependencies, outstanding obligations and an optional call
estimate. Refutation, unresolved evidence, blocked access, conflicting
evidence and an exhausted search have distinct outcomes. There is no
general solver for arbitrary behavioral laws.

## Run the examples

```sh
cargo build --locked -p ebo-cli --bin ebo
target/debug/ebo run --checked examples/scopes/products.ebo
target/debug/ebo run --checked examples/scopes/capabilities.ebo
target/debug/ebo run --checked examples/scopes/laws.ebo
target/debug/ebo run --checked examples/training/records.ebo
cargo test --locked -p ebo-cli --test scopes
```

[Named parameter trees](../examples/training/records.ebo) keep the
same field names in gradients and tangent arguments. The [training
guide](training.md) covers optimizer state and checkpoints.
