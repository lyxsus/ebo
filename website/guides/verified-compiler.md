# From an expression to instructions

Does a compiler have to be trusted just because it produced something that runs? Ebo’s small scalar compiler can send a proposed instruction sequence along with evidence for how it follows from the original expression.

## Trace a shared definition

```ebo scalar
twice = x + x.
x = 7.
twice * 3 == 42.
```

Run the example. The two reads of `x` refer to one definition. The verified result is `true`, with nine instructions and 31 proof steps. Inspect **Instructions** to see the program in execution order, then expand **Proof** to see the justification.

<!--visual:code-->

Change `x` to 8. A correctly compiled comparison can return `false`. Replace the 7 with `true` instead to see an [incompatible operand](playground.html#invalid).

## Keep the compiler and checker apart

```ebo
...std::logic::prelude.
compiler = src::"./logic/compiler.ebo".
source = "x = 7. x + x == 14.".
wire = compiler::build(source).
checked = verifyCode(source, wire).
result = executeCode(checked).
```

`build` produces an inert string. `verifyCode` checks the proposed artifact against the supplied source. Only the resulting checked value is suitable for execution. Try changing just the first argument of `verifyCode` to `"x = 8. x + x == 14."`. See why the source has to arrive independently.

The [compiler module](playground.html#logic/compiler.ebo) selects operations and connects operands with rules. [Query the emitted graph](playground.html#logic/emit.ebo) to see those decisions. An independent native process can repeat the [verification](#what-the-verifier-checks).

## Know the boundary

This compiler covers a typed scalar fragment with a fixed translation policy. It does not compile graph queries, neural programs or arbitrary processes to this instruction set. Those parts have [their own execution paths](architecture.html). A good proof always names precisely what was checked.
