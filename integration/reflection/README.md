# M61 · Check a transformation of the original square program

Run these commands from the Ebo repository root with Cargo dependencies cached.

```sh
cargo build --locked --offline -p ebo-cli --bin ebo --bin ebo-reflect
target/debug/ebo run --checked --offline --select c integration/reflection/square.ebo
target/debug/ebo run --checked --offline --select functions integration/reflection/inspect.ebo
target/debug/ebo-reflect integration/reflection/square.ebo c --graph > target/square-graph.ebo
target/debug/ebo-reflect integration/reflection/square.ebo c > target/square-proof.json
target/debug/ebo-reflect integration/reflection/square.ebo c --replay target/square-proof.json
```

The normal evaluator returns 16. [inspect.ebo](inspect.ebo) quotes the module with
`syntax(program)` and finds the function named square. The last command checks
the certificate against the exact original file and binding in a fresh process,
without running the optimizer. It returns a verified value of 16.

## Read the evidence

- The source digest and selected name bind the certificate to one observation.
  Rebuild after edits, including formatting changes.
- The linked reader specializes only the demanded definitions. Its RDF export
  uses the vocabulary `urn:ebo:resolved:`. Each node has an index, operation
  and byte start. References have a binder IRI. Both uses of x have the same
  binder and argument, but different occurrence IDs. The product has ordered
  left and right ports. The dependsOn relation supports reachability queries.
- [optimizer.ebo](../../examples/logic/optimizer.ebo) queries that RDF, reads
  typed ports, orders nodes by index and emits one scalar binding per node.
  Its fold proposes a checked integer result and a law at each occurrence.
  For square, the nine steps are literal, reference, parameter, parameter,
  product, inline, reference, literal and addZero. The selected result reduces
  to the scalar program `16.`. The original file stays unchanged.
- Both scalar programs go through the [Ebo compiler](../../examples/logic/compiler.ebo).
  The certificate's original field is the expanded scalar program. Its verified
  artifact has 14 instructions and 45 proof steps. The reduced artifact has one
  instruction and four proof steps. These counts include expansion overhead
  and make no speed claim.
- The [checker](../../crates/ebo-cli/src/bin/ebo-reflect/replay.rs) reconstructs
  every scalar binding's required operands from fresh source resolution,
  validates each reduction and the exact output literal, then calls the existing
  scalar verifier and compares both executions to the claim. Even a freshly
  certified scalar artifact for v2 * v2 in place of v2 * v3 fails the source
  correspondence check.

## Scope and trust

The checked observation is one closed integer binding. The current fragment
supports nonnegative decimal integer literals, local references, parentheses,
addition, multiplication and acyclic local functions with lexical parameter
binding. Inputs and intermediate results must fit signed 64-bit integers.
The reader caps source at 64 KiB, depth at 32 and specialization at 48 nodes.
The compiler and checker also enforce their existing budgets. Only plain
definition modules are admitted. No imports, external effects, recursion,
dynamic calls or open arguments are executed. An unused definition has no
result guarantee. Keep the source for reflection on the original syntax.

The optimizer is untrusted. Source parsing, linking and the bounded Rust
[specialization reader](../../crates/ebo-cli/src/bin/ebo-reflect/resolve.rs)
are shared between producer and replay. Replay checks the correspondence
against that reader, so bugs in the reader are a remaining trust assumption.
The CLI checks proofs without changing the kernel or scalar ABI.

## Quote, reconstruct and execute

`<<expr>>` preserves an expression as inert syntax. Names stay unresolved.
No environment, effects or grants are captured. Leave a space before a leading
parenthesis because `<<(... )>>` is RDF triple syntax. The same operation on
text is `parseExpression(text)`. Use `syntaxText(tree)` to recover the spelling.

```sh
printf '%s' '(2 + 3) * 4' > target/quote.txt
target/debug/ebo-reflect --quote target/quote.txt > target/q.ebo
target/debug/ebo-reflect --run-quote target/q.ebo
target/debug/ebo-reflect --run-graph target/square-graph.ebo
target/debug/ebo run --checked --select answer examples/logic/rebuild.ebo
```

[Quotation](../../examples/logic/quotation.ebo) sorts tokens by offset,
reparses the text and checks the entire reflected graph for isomorphism.
A stale tree fails even when its token text still parses. Execution uses
the verified closed scalar compiler and returns 20. Other syntax can be
inspected without being executable.

The last two commands return 16. The [handwritten graph](../../examples/logic/rebuild.ebo)
uses the same input twice. The optimizer reads ordered ports and rebuilds
scalar definitions in dependency order. Only data enters through the graph
file. Verifying this reconstructed program establishes its own result.
To establish correspondence with a specific source use source-bound replay.

For a reusable Ebo function, export the graph with
`ebo-reflect integration/reflection/square.ebo square --open-graph`.
Call `optimizer::functionFromGraph(g, 1)` on the loaded graph. Its first
node is input 0. The returned function consumes a list of coordinates.
Run `ebo run --checked --select samples examples/logic/rebuild.ebo` for
[9, 16, 25]. This Ebo interpreter checks graph structure and executes
arithmetic. The separate proof checker below establishes identities.

## Open functions

```sh
f=integration/reflection/open.ebo
target/debug/ebo-reflect "$f" shifted --open-graph
target/debug/ebo-reflect "$f" shifted --prove expanded > target/open.json
target/debug/ebo-reflect "$f" shifted --prove expanded --replay target/open.json
target/debug/ebo-reflect "$f" factored --prove distributed
# Expected rejection at x = 2, with 9 versus 7
target/debug/ebo-reflect "$f" shifted --prove coincidence
```

The Ebo optimizer computes a degree bound per positional input, taking
the maximum for addition and the sum for multiplication. It evaluates both
graphs on the product of the integer ranges 0 through each bound. The
[independent checker](../../crates/ebo-cli/src/bin/ebo-reflect/open.rs)
recomputes bounds, coverage and every value from the two resolved functions.
It needs three points for the shifted square and eight for distributivity.

For each variable, fixing all others on their grids gives a difference
polynomial of degree at most d with d+1 distinct roots. It vanishes
identically in that variable. Repeat with each remaining variable to extend
equality to every integer tuple. This proves the mathematical identity.
Machine overflow behavior and evaluation costs can differ. Replay refuses
overflow in its own arithmetic. Limits are 1–8 inputs, degree 32 per input
and 256 grid points total. Exceeding a budget leaves equality undecided.

This argument is [proved in Lean](../../lean/README.md) for a model of the
checker. Use `--export CERTIFICATE` in place of `--replay CERTIFICATE` to write
the question and the answer for the Lean checker.

## Tests

```sh
cargo test --locked --offline -p ebo-cli --test reflection --test proof --test self_host
cargo test --locked --offline -p ebo-runtime --test compiler
```

The [round-trip test](../../crates/ebo-cli/tests/reflection.rs) reverses the
RDF assertions, loads them in a plain Ebo module, finds one shared product
and eight transitive dependencies, and reproduces the same proof. Other tests
compare the ordinary evaluator and check altered bindings, forged proofs,
lexical shadowing, multiple calls and unsupported inputs.
