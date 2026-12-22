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

## Inspect a program as RDF

Open [quotation](playground.html#logic/quotation.ebo). The expression inside
`<< (2 + 3) * 4 >>` stays inert until the example reconstructs it from RDF,
checks its syntax graph and executes the verified scalar code. Change 4 to 5
and the answer changes from 20 to 25.

[Rebuild a product](playground.html#logic/rebuild.ebo) uses one input node on
both operand ports. With a value of 4 the result is 16. The
[optimizer](playground.html#logic/optimizer.ebo) also produces certificates
for open integer polynomials. The native command `ebo-reflect` independently
checks those certificates against both source functions.

## Replay an open function proof

In the product example, select `samples`. Ebo reconstructs a function from
the second graph and applies it to 3, 4 and 5. You should see `[9, 16, 25]`.
Those three examples show how to call the function. To prove an identity,
the checker must determine how many points suffice from the actual operations.

From the Ebo repository root, compare the shifted square with its expansion.

```sh
cargo build --locked -p ebo-cli --bin ebo-reflect
f=integration/reflection/open.ebo
target/debug/ebo-reflect "$f" shifted --prove expanded > target/open.json
target/debug/ebo-reflect "$f" shifted --prove expanded --replay target/open.json
```

Both polynomials have degree at most two. Their difference vanishes at
0, 1 and 2, so it vanishes for every integer. Replace `expanded` with
`coincidence` in the first proof command and omit the output redirection.
The checker reports 9 versus 7 at input 2. The proof concerns mathematical
integers. It makes no promise about overflow on a particular machine.
