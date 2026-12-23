# Lean proofs about Ebo's checkers

Ebo accepts a conclusion when a small checker accepts its certificate. The
proofs here show that two of these checkers accept only true conclusions. They
use Lean 4.19.0 and no other library.

| Checker | Theorem | What it says |
| --- | --- | --- |
| [Proof kernel](../crates/ebo-kernel/src/lib.rs), concrete claim | `Kernel.check_sound` | In every model where the rules are valid and the facts hold, the goal holds, and so does every step |
| The same, as a derivation | `Kernel.check_derives` | The goal is derivable from the facts by the rules |
| Proof kernel, proposed rule | `Kernel.checkRule_sound` | The rule is valid in every model of the theory, for every choice of values for its slots |
| [`ebo-reflect --prove`](../crates/ebo-cli/src/bin/ebo-reflect/open.rs) | `Polynomial.check_sound` | Two expressions that agree on the checked grid agree on all integers |

[Audit.lean](Ebo/Audit.lean) fails the build when a theorem uses an axiom
besides Lean's standard `propext`, `Classical.choice` and `Quot.sound`. An
unfinished proof would show up there.

## Run

Install [Lean](https://lean-lang.org/install/). It reads the version from
`lean-toolchain`. Then, from the repository root:

```sh
(cd lean && lake build)
cargo build --locked -p ebo-cli --bins
cargo build --locked -p ebo-runtime --example kernel_cases
python3 lean/check.py
```

To check one certificate of your own program:

```sh
target/debug/ebo proof issue examples/review.ebo > target/review.proof
target/debug/ebo proof export examples/review.ebo target/review.proof > target/review.cases
lean/.lake/build/bin/ebo-lean-check target/review.cases
```

## What is compared

The theorems are about Lean definitions that follow the Rust code. They say
nothing about the Rust code by themselves. `check.py` runs both on the same
input and stops at the first difference:

- 16,016 generated kernel questions, half of them damaged on purpose, with both
  sides of the size and work limits. Every kind of error occurs. Rust and Lean
  must report the same error at the same step, or the same trace.
- Certificates of four example programs, as issued and with one wrong step.
- Two polynomial identities, as issued and with a wrong value, a missing or
  repeated point, a wrong degree or a false claim.

This is a test, not a proof that the two agree on every input.

## What stays trusted

- Everything before the kernel: the parser, the translation of a program into
  rules, facts and a goal, and the scan that finds no excluded match.
- The facts themselves. The theorems say what follows from them.
- Lean's kernel, for the theorems. The comparison also relies on Lean's
  compiler, on the Rust compiler and on the code that writes and reads cases.

Both checkers may refuse a true claim. The theorems do not cover completeness,
floating-point numbers, or the exact rational laws of `prove` and `orient`.

## Files

| File | Content |
| --- | --- |
| [Ebo/Kernel.lean](Ebo/Kernel.lean) | Kernel model and its proofs |
| [Ebo/Polynomial.lean](Ebo/Polynomial.lean) | Model of the grid check and its proof |
| [Main.lean](Main.lean) | Reads cases and compares answers |
| [obligation.rs](../crates/ebo-runtime/src/obligation.rs) | Writes kernel cases |
| [kernel_cases.rs](../crates/ebo-runtime/examples/kernel_cases.rs) | Generates kernel cases |
