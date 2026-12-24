# A compiler written in Ebo

Compile the [scalar example](../examples/logic/scalar.ebo) and check it in a
second process. Run from the repository root.

```sh
cargo build --locked --workspace
target/debug/ebo proof compile examples/logic/scalar.ebo > target/scalar.code
target/debug/ebo-verify examples/logic/scalar.ebo target/scalar.code
target/debug/ebo-verify examples/logic/scalar.ebo target/scalar.code --run
target/debug/ebo proof compile examples/logic/scalar.ebo | target/debug/ebo proof verify-code examples/logic/scalar.ebo - --run
target/debug/ebo run --checked --select answer examples/logic/emit.ebo
```

The first check returns a receipt for **9 instructions and 31 proof steps**.
Only the commands requesting execution compute the Boolean result `true`.
The two references to `x` have distinct registers and share one definition.

[Executable reflection](../integration/reflection/README.md) covers inert expression quotation, rebuilding scalar programs from RDF and replaying proofs of integer polynomial identities. The checker derives the required interpolation grid from both source functions.

## Follow the source

[compiler.ebo](../examples/logic/compiler.ebo) imports the
[scalar typing rules](../examples/logic/types.ebo). It selects opcodes,
routes operand and literal edges, and identifies the output using positive
rules over the reflected source. `concat` joins the two lists of rules in
order. `proveRule` derives a shorter rule for integer loads. `extend` installs
it in the compiler's plan. The sample uses the shortcut three times. Every
application expands back into the original typing and selection steps.

These operations can run inside an ordinary Ebo program in the same directory.

```ebo
...std::logic::prelude.
compiler = src::compiler.
text = "twice = x + x. x = 7. twice * 3 == 42.".
tree = parseSource(text).
compilation = compiler::compile(tree).
wire = assembleCode(tree, compilation).
checked = verifyCode(text, wire).
answer = executeCode(checked).
```

[emit.ebo](../examples/logic/emit.ebo) also queries the emitted graph.
`compiler::build(text)` produces an inert string. `compiler::check(text)`
returns a `VerifiedCode` value. Only a replay against the original source
constructs that value. Serializing a receipt gives no execution authority.
The CLI calls the embedded `build` function offline and verifies its bytes
before writing to stdout. Rebuilding the tool refreshes that embedded copy.

## What the verifier checks

`ebo-code/1` is a strict JSON object. Numbers in the following table are
zero-based. The [checker](../crates/ebo-code/src/lib.rs) admits six opcodes.

| Field | Contract |
| --- | --- |
| `format` | Exact wire version |
| `source` | SHA-256 of the caller's original source bytes |
| `policy` | SHA-256 of the checker's pinned [24 clauses](../crates/ebo-code/abi-v1.json) |
| `instructions` | One typed register per syntax occurrence in statement and preorder traversal order |
| `result` | Register of the document's final expression |
| `proof` | Ordered applications with `claim`, `rule` and `inputs` |

The checker re-parses the source and numbers the document root fact first.
For each occurrence it adds the kind, then target or left and right edges,
then the literal value if applicable. These are the only assumptions.
The ABI lists one clause per array with the head last and variables local
to that clause. Rule numbers come from this file. No extra rule, graph,
path or capability can arrive in a certificate.

Each instruction has a `sort` of `Int` or `Bool`. Its `op` contains one tag
and a payload. `LoadInt` and `LoadBool` take immediates. `Move` takes one
register. `Sum`, `Product` and `Equal` take an ordered pair. The checker
reconstructs each register's required type, opcode and immediate or operands,
then the document's result. That order defines claim numbers. Each claim
must be proved exactly once. Input numbers refer to the assumptions followed
by earlier proved lines in proof order. The [M16 kernel](proofs.md)
reconstructs each application. Even swapping two equal-valued operands
breaks the wiring claim.

After checking every register, the verifier checks for cycles and schedules
the dependencies. Execution evaluates the reachable registers once, including
forward references. Integer arithmetic is exact up to 65,536 bits per result.
An oversized intermediate stops execution. The proof remains a claim about
the code. Integers outside i64 are printed as decimal strings. Equality is
type-sensitive. A Boolean and an integer compare unequal.

## Scope and trust

The supported input is the [M18 scalar fragment](self-hosting.md#syntax-as-data).
Every definition needs a type, including unused bindings. Unknown cycles,
type errors, imports, host calls and unsupported syntax produce diagnostics.
Source size is limited to 64 KiB and 256 expression nodes. Certificates
are capped at 1 MiB. The ordinary bounded rule search can exhaust its
budget before a valid source reaches those limits.

The Rust bootstrap still resolves local names, runs the rule engine and
assembles records. The separate checker links the parser, source reader,
pinned ABI, claim decoder and logical kernel. It uses no rule search, compiler
or graph store. The parser is written in Ebo, so the checker also links the
evaluator and module loader that run it, and trusts them to read the source.
The register machine and integer library are trusted for execution.
The ABI is a reviewed specification of this lowering. A proof establishes
conformance to those clauses. It does not prove the ABI, parser or host
correct, authenticate the producer or allow the full Ebo compiler to
compile itself. The normal `run` command retains its existing behavior.

## Reproduce the checks

```sh
cargo tree --locked -p ebo-code --depth 1
cargo test --locked -p ebo-runtime --test compiler
uv run --locked python -m conformance.compare_compiler target/debug/ebo target/debug/ebo-verify
```

[Tests](../crates/ebo-runtime/tests/compiler.rs) compare the embedded
source policy to the pinned ABI, exercise reordering and sharing, corrupt
every proof line, and try to run unverified values. The [process comparison](../conformance/compare_compiler.py)
checks 104 programs against the native evaluator and an independent Python
calculation, then checks rejection of eight sources and seven artifacts.
These finite cases establish regression coverage for this fragment.
