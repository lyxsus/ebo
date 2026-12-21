# Reduction and exact solving

Start with the [shared calculation](../examples/math/reduction.rdfx).
The CLI can select a single binding and show the work that produced it.

```sh
cargo build --locked
target/debug/rdfx run --select answer examples/math/reduction.rdfx
target/debug/rdfx run --json examples/math/matrix.rdfx
target/debug/rdfx run --checked examples/queries/closure.rdfx
```

## Stop, inspect and resume

```text
score(x) = x * x.
z = score(?x).
total = z + z + ?y.
partial = reduce(total, x: 3).
answer = reduce(partial, y: 4).
why(answer).
```

The first reduction binds `?x` to 3. Both inputs of the first addition
point to the same multiplication, so it computes 9 once. The output is
`18 + ?y`. The second reduction sees just that expression and produces
22. Selecting `answer` still brings along both traces.

- A lexical parameter such as `x` refers to a value in the defining scope.
  A logical variable such as `?x` remains open. A named argument `x: 3`
  supplies its value. A duplicate or unused label is an error.
- `reduce(expr, ...)` supplies closed values and evaluates demanded work.
  With no bindings it can still fold closed terms and explain the steps.
  Copies of an expression retain node identity. A single trace can also
  reuse repeated pure arithmetic on the same inputs. Two different slots
  that happen to hold the same value remain separate. Lists and vectors
  can contain open subexpressions. A nested `reduce` in an unselected
  branch contributes no arithmetic or trace.
- `substitute(expr, ...)` can insert open expressions. It replaces the
  specified slots **simultaneously**. For example,
  `substitute(?x - ?y, x: ?y, y: ?x)` produces `?y - ?x`. A later reduction
  can supply either or both values. There is no portable encoding of an
  arbitrary closure in this profile.
- `if(p, a, b)` demands only the selected branch. `&`, `|` and `implies`
  short-circuit Boolean operands. A condition can itself be open. Substitution
  reaches suspended branches, and their requirements remain conditional.
  For example, `reduce(if(?p, 1 / 0, 7), p: false)` returns 7. Selecting
  the division raises K002. An open branch cannot grant permission to
  load a graph. Select the branch with a known condition or supply graph
  inputs before building the pure expression.
- Ordinary function calls support successive argument groups. In
  [open.rdfx](../examples/math/open.rdfx), `AtLeast(n)(x)` closes over `n`.
  Scalar parameter and return annotations persist as obligations. Even
  a function that ignores an argument cannot erase its type contract.

`why(3 * 3 + 2)` shows the product and sum. Use `reduce` to record work
inside a definition whose result will be referenced later. A cached plain
value alone cannot reconstruct arithmetic that was never traced. For RDF
rows, `why(rows, key: value)` and `whyNot` retain the
[graph explanation API](modules.md).

## One relation, several questions

```text
Square = pattern(?x: Int, ?y: Int) { ?y == ?x * ?x. }.
forward = solve(Square & (?x == 3)).
backward = solve(Square & (?y == 9)).
roots = solve(reduce(Square, y: 9)).
positive = solve(Square & (?y == 9) & (?x > 0)).
```

| Request | Answers |
| --- | --- |
| `forward` | `(?x = 3, ?y = 9)` |
| `backward` | `(-3, 9)` and `(3, 9)` |
| `roots` | `?x = -3` and `?x = 3` |
| `positive` | `(3, 9)` |

The equality inside `backward` keeps both coordinates public. The explicit
reduction in `roots` binds `?y` before solving. The solver substitutes
known coordinates throughout the conjunction, then replays each explicit
answer against the original request. [Run the example](../examples/math/constraints.rdfx).

An arithmetic pattern has only expression statements. Every free slot
must appear in its signature and every declared slot must occur in the
body. Statements conjoin. Scalar annotations constrain admissible
assignments. A triple pattern still uses the [RDF evaluator](modules.md)
and its [output promises](reasoning.md). Keep the two bodies separate.
For example, `count(match(view, p))` can supply a bound to an equation.

## Reading a result

`solve(goal)` requests a complete description. `witness(goal)` may stop
at the first verified assignment. Both retain the goal. Inspect `status`
before reading `answers`, even when it is an empty array.

| Status | Guarantee |
| --- | --- |
| `witness` | One verified assignment. No uniqueness claim. |
| `unique` | Exactly one assignment. A true closed goal has one empty assignment. |
| `finite` | All assignments in an explicitly represented finite answer. |
| `family` | All solutions described by an interval or by an origin and basis. A bounded interval can itself be finite. |
| `empty` | The goal has no satisfying assignment in the given domain. |
| `unsupported` | The available methods cannot establish the requested answer. |
| `exhausted` | A search or representation limit prevented completion. |
| `undefined` | The request demanded an undefined operation, such as division by zero. |

The last three statuses retain a residual and discard partial answer lists.
For example, `solve((?x in -1..1) & (1 / ?x == -1))` must discard the
candidate at -1 when it encounters zero. Place `?x != 0` **before** the
division to limit its domain. `solve(false)` instead completes with `empty`.

```text
goal = (?x in 1..3) & (?y in [1, 2, 3]) & (?x * ?y == 6).
one = witness(goal).
small = solve(goal, budget: 8).
complete = solve(small, budget: 9).
```

[Search](../examples/math/search.rdfx) needs nine candidates to establish
both ordered pairs. A retry uses the original goal with the new budget.
It starts a fresh search. A residual from an incomplete request can also
be reduced with concrete bindings.

Inspection mode prints incomplete requests. `run --checked` withholds the
entire output when a demanded search is unsupported, undefined or exhausted,
including a failed intermediate search in a retry. Use `--select` to avoid
forcing unrelated definitions. Open expressions with visible obligations,
proved emptiness and a refuted law returned for inspection are all legitimate
values. Calling `prove` explicitly requires proof.

## Solving methods

**Scalars.** Arithmetic on integers and rational fractions stays exact.
An open arithmetic slot defaults to `Rational`. State `?n in Int` to
require integral answers. Plain decimal arithmetic uses exact fractions
with a signed zero observation. Integer laws cannot consume decimal
values. There is no general IEEE floating-point execution policy.

**Bounds.** Affine comparisons in one variable form intervals with open
or closed endpoints and individual excluded points. Multiplying through
by a negative coefficient reverses the inequality. Integer bounds round
inward. The [threshold example](../examples/math/open.rdfx) gives 2 for
the separating threshold and retains `?n >= 3` for excluding everyone.

**Enumeration.** Inclusive integer ranges, lists of closed values, RDF
sets and `Bool` provide finite domains. Repeated list values contribute
one choice. The search visits variables in name order and checks the
whole conjunction on each tuple. Independent integer bounds can also
make a nonlinear search finite. For example, `?n ^ 3 == 8` over all
integers is outside the unbounded root solver. Adding `0 <= ?n` and
`?n < 4` gives a four-candidate search.

**Polynomials.** The univariate solver handles exact linear and quadratic
roots. It checks cancelled denominators against the preceding bounds.
A rational nonsquare has no rational square root. Over `Real` the same
request can need an unsupported irrational representation. The
[domains example](../examples/math/domains.rdfx) includes `±i` as pure
imaginary roots, and polynomial equality over one common prime field
`GF(p)` with `2 <= p <= 257`. General complex arithmetic, mixed fields
and arbitrary polynomial systems remain outside this fragment. Combining
finite and unbounded slots can also leave a residual when the solver
cannot establish a finite bound on the whole product.

**Linear systems.** Use a conjunction of affine equalities or
`M @ ?w == vec([...])`. The input may also be an explicit affine vector.
For `M @ vec([?v, ?v + 1])` the solver expands the two coordinates into
one unknown before elimination. The certificate describes this transformed
system and explicit assignments are replayed on the original product.
Rational elimination records each swap, nonzero
scaling and row addition. It replays the operations and checks every
pivot and the contradiction row before returning. A matrix contract
checks shape, distinct RDF axis keys and their order. `dropRows(M, k)`
drops the first `k` rows and their keys together.

| [Matrix request](../examples/math/matrix.rdfx) | Explanation |
| --- | --- |
| `forward` | The input `[1, 2]` gives `[5, 3, 3, 3]`. |
| `unique` | Both columns have pivots, yielding `[1, 2]`. |
| `family` | The remaining rows express the same equation. The solutions are `[3, 0] + t * [-1, 1]` over the rationals. |
| `impossible` | The fourth reduced row gives `0 = 1`. |

For scalar integer equations, a unique rational result must be integral.
When a rational basis would skip or add assignments, the solver changes
the integer parameter basis using Bézout coefficients. The two-column
changes have determinant one, so every integer assignment remains
representable. Each independent equation fixes a parameter or yields a
divisibility contradiction. The solver substitutes the resulting origin
and every direction into the original system. In JSON, `freeColumns`
refers to the rational pivot structure. The actual integer parameters
multiply the returned `basis` vectors.

## Proof obligations and directed rules

```text
law = forall(Rational, x => (x != 0) implies (x / x == 1)).
rule = orient(prove(law), forward).
pending = simplify(?n / ?n, rule).
answer = reduce(pending, n: 5).
```

1. `forall` on `Int` or `Rational` checks a univariate equality with an
   optional conjunction of affine assumptions. First it checks that the
   assumptions admit a value. It records all denominator conditions,
   including factors hidden by cancellation. It then compares polynomial
   normal forms or checks the sole admissible input.
2. A claim can be `proven`, `refuted`, `inconsistent`, `unsupported` or
   `exhausted`. A concrete failure can refute a conjecture. Passing a
   sample cannot certify an infinite domain. `forall` over an explicit
   list instead returns a Boolean for that list.
3. `prove` rechecks the expression before issuing a proof token. A
   [record about a law](../examples/compiler/laws.rdfx), a Boolean and
   an edited diagnostic cannot issue a token. `orient` accepts `forward`
   or `backward`. The input side must bind the quantified variable.
4. `simplify` performs one directed match at the root. Repeated positions
   in the input must bind the same expression. Here `pending` displays
   1, but still requires `?n in Rational` and `?n != 0`. Supplying zero
   fails with K005. No rule runs automatically or rewrites RDF identity.

[Guarded cancellation](../examples/compiler/guarded.rdfx) shows a pole at
1, the guarded proof, inconsistent assumptions and both discharges.

[Logic](../examples/math/logic.rdfx) compares total Boolean functions by
enumerating their input tables. The evaluator accepts up to eight explicit
`Bool` inputs in a final group. It also recognizes a direct final observer
application to one to three fixed Boolean arguments, including captures
from previous groups. For two arguments it compares all 16 Boolean
observers. General function equivalence is unsupported.

## Recursion and evidence

```text
:: = <urn:routes:>.
roads = graph { a next b. b next c. c next b. d next d. }.
step(s) = union(singleton(a), successors(roads, s, next)).
reachable = least(step).
all = solve(step(?s) == ?s).
```

`least` accepts a positive expression over constant RDF sets, its input,
`union` and `successors` on a fixed graph or snapshot. It starts with
the empty set and records the new nodes and a supporting path per new
node. The rounds add `a`, `b` and `c`, then stabilize. The disconnected
self-loop supplies no seed for `d`.

Solving the equation asks about *all* fixed points. It admits both
`{a,b,c}` and `{a,b,c,d}`. The solver first checks that every occurrence
of the recursive input lies beneath `successors` so that the outputs
are confined to a known finite set. It can then enumerate subsets
within budget. Unrestricted recursion and negative feedback have no
implicit semantics.

A two-column positive RDF pattern can replace the predicate. Its first
column supplies the source and its second the destination. The
[closure example](../examples/queries/closure.rdfx) carries the asserted
roads and the `rdfs7` derivations into the proof for each round.

## Inspecting the implementation

- [Engine](../crates/rdfx-runtime/src/program/computation.rs) captures
  lexical values and graph relations. The [pure kernel](../crates/rdfx-runtime/src/exact/mod.rs)
  accepts no host reader. `Expr::reduce` returns a trace and residual.
  `Expr::solve(limit, first)` returns a `Solution`. `Solution::verify`
  checks a complete assignment. `Elimination::verify` takes an independently
  supplied original augmented matrix.
- `run --json` preserves the previous `values` and `observations` fields.
  `reductions` records step IDs, dependencies, binding values, source
  sites, reuse and the result. Solver results include `status`, `complete`,
  `goal`, `fixed`, `answers`, `family`, `steps`, `method`, `spent`, `budget`,
  `certificate` and `residual`. Reattach `fixed` to every member of a
  symbolic family. Explicit answers already contain those coordinates.
- JSON row, column and step indices are zero-based. Text diagnostics use
  one-based source positions and row numbers. Exact fractions and integers
  outside signed 64-bit range are strings. Consumers requiring full
  precision must also preserve 64-bit JSON integers. The JSON trace is
  inspection data. Resume using the retained program value.
- The [editor](../editors/vscode/README.md#inspect-graph-evidence) shows
  results in opt-in hovers. Static checking remains offline.

## Diagnostics and limits

| Code | Meaning |
| --- | --- |
| K001 | Invalid binding, dimensions, domain, concrete operand or limit |
| K002 | Undefined operation such as division by zero or an invalid index |
| K003 | Unsupported request or an effect in a demanded pure residual |
| K004 | Search, expression, dimension or arithmetic limit reached |
| K005 | An unmet contract, unproved rule, mismatched direction or failed guard |

The default budget is 65,536 and the maximum is 1,048,576. Finite
enumeration charges one per candidate. Elimination charges column and
row work. Specialization charges fixed slots and the affine solver
charges intersected comparisons. `least` charges rounds including the
final stability check and separately limits work inside them. The
counter is specific to the chosen method. It is neither wall time nor a
machine instruction count.

The kernel bounds a residual to 80 levels and 32,768 expanded nodes,
numbers to 16,384 bits per numerator and denominator, polynomial
normalization to degree 32, and elimination to 256 equations and 128
unknowns. A solver obstacle retains the original goal when one is
available. An invalid call, a failed reduction or an interrupted `least`
gives a diagnostic. No partial fixed point is published as stable.

See the [independent comparisons](../conformance/README.md#m5-acceptance),
[runtime tests](../crates/rdfx-runtime/tests/solving.rs) and
[CLI tests](../crates/rdfx-cli/tests/solving.rs).
