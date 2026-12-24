# Ebo in Lean

This directory has two parts. One [writes any Ebo program as Lean](#programs),
so that you can prove things about it. The other proves that two of
[Ebo's checkers](#checkers) are sound.

## Programs

```sh
cargo build --locked -p ebo-cli --bin ebo
cd lean
lake build
../target/debug/ebo proof lean ../examples/scopes/board.ebo > Board.lean
lake env lean Board.lean
```

**Any program that links has a Lean file. That does not make it verified.** The
file holds the program as data, and Lean proves only what it can compute from the
definitions here. Lean sorts every result into one of these:

| Result | Meaning |
| --- | --- |
| `answer`, `proved` | A theorem says that this is the value |
| `failed`, `proved` | A theorem says that Ebo must end with an error |
| `answer` | A function, which has no theorem |
| `unknown` | It needs something that is not defined here. The first such thing is named |
| `limit` | It did not end within 1,000 nested steps |

In the 171 example programs, 149 of 1,183 results are proved and 1,032 are
unknown. Most of those need tensors, rules, files or decimal numbers.

### What is defined

[Program.lean](Ebo/Program.lean) defines whole numbers, fractions, text,
Booleans and the operators on them; functions, recursion, blocks, `if`, lists,
tuples, records and loops; `count`, `map` and `iterate`; and the types `Int`,
`Bool` and `String`. It also says when each of these ends with an error.

[Rdf.lean](Ebo/Rdf.lean) defines RDF as Ebo has it:

- Two literals are equal if their spelling, datatype and language are equal. So
  `1` and `01` differ. Ebo lowers language tags before it compares them.
- A graph is a set of triples. `==` on graphs is equality of these sets and not
  isomorphism.
- A blank node belongs to the graph literal that contains it, so equal labels in
  two graphs are two nodes. `Graph.Isomorphic` is equality up to a renaming, and
  is proved to be an equivalence.
- A dataset is a default graph with named graphs. Its laws are proved, but no
  program uses it yet, because named graphs in a query are `unknown`.

[Match.lean](Ebo/Match.lean) defines queries as Ebo runs them, which is not how
SPARQL does:

- A pattern gives one witness for each assignment of all its variables. `keys` are
  its outputs without repetition, and `witness_count` counts the assignments.
- `&` multiplies witnesses, `|` adds them, `project` sums them, and `atLeast`
  counts a group once.
- `-` needs a snapshot in which the predicates on its right are closed. Without
  one, the result is `unknown`.
- An output that no fact binds, a wrong column and a capture that is no RDF term
  are errors. A variable without a value never reaches a result.

### What is proved

Each theorem holds for all inputs of the kind that it names, and uses no axiom
besides Lean's own three.

| Theorem | What it says |
| --- | --- |
| `Rdf.solve_iff` | `solve` finds a binding if and only if it extends the given one, makes every atom a triple of the graph, and binds no more than the atoms need |
| `Rdf.solve_nodup` | It finds no binding twice, in a graph without repeated triples |
| `Rdf.solve_same`, `Rdf.solve_rename` | The order of the triples and the names of blank nodes do not matter |
| `Rdf.Plan.mem_rows` | The rows of a plan with `&`, `\|`, `-`, `project` and `atLeast` are exactly the keys that its logical reading allows. It speaks about keys, not about the number of witnesses |
| `Program.answer_final` | A value or an error found without the host stays the same for every host and every higher step limit |
| `Program.translated`, in each file | The program is what [Syntax.lean](Ebo/Syntax.lean) computes from the syntax tree in the same file, its nodes are numbered without gaps, and every name leads to the innermost declaration around it |
| `Syntax.Certified.of_graph` | Such a program follows from its RDF syntax graph alone. `readFiles` computes the tree from any graph with the same triples, in any order |
| `Syntax.lookup_defs`, `index_unique` | The number of a definition leads to its own body and to no other |
| `Syntax.lexical_sound`, `find_here` | A name in a certified program leads to the nearest declaration of it, with nothing in between that could give the name |
| `Syntax.arrange_spec` | In a call with labels, each parameter gets exactly one argument, by its label or else by its place |
| `Syntax.decode_…` | One equation for each form of expression, such as `decode_binary`, and `decode_unknown` for all others |

`Program.translated` is the certificate of a translation. Lean's kernel checks it, so
[translate.ebo](translate.ebo) need not be trusted. A name that comes from
another file, from `...` or through a definition such as `lib = src::lib` is
taken as the linker resolved it.

To prove a property for all inputs, state it about `program.call`.
[Identities.lean](Ebo/Example/Identities.lean) does so for
[open.ebo](../integration/reflection/open.ebo).

```lean
theorem shifted_expanded (h : Host) (x : Int) :
    program.call h 10 Names.shifted [.int x] = program.call h 10 Names.expanded [.int x]
```

### Ebobo's rules

Ebobo, which generates graph programs, runs them as rules over tables of small
numbers. [RuleIr.lean](Ebo/RuleIr.lean) repeats the functions that match and join
rows there, and proves that they agree with `Match.lean`:

| Theorem | What it says |
| --- | --- |
| `RuleIr.matched_eq` | Sorting a table and searching it twice finds the rows with the wanted key, and no others, in tables below 16,384 rows |
| `RuleIr.derive_pattern` | The rule of a pattern gives the reference rows as numbers, in the same order and as often, or it refuses because a limit is exceeded |
| `RuleIr.mem_round` | After one round, a table holds its old rows and the keys of the patterns that write it, each once |

They hold for patterns with at most twelve variables and four outputs, if every
term has a number from 0 to 31 of its own and a table holds the triples of each
predicate. They do not cover the repetition of rounds, guards, or the steps that
read and paint a grid. They assume that `sortOrder` is a stable sort, that
`uniqueKeys` keeps each number once, and that the definitions here say what the Ebo
module does. `programs.py` tests the first two. The last was tested once, on 200
random rule programs against the module at commit 196cb8f, which is not public.

### What is tested

Nothing here is a proof about the Rust runtime. [programs.py](programs.py) tests
the definitions against it:

```sh
python3 lean/programs.py
```

It takes the programs in [cases](cases), the examples and random programs from
[generate.py](generate.py). For each it compares the syntax tree in the Lean file
with the graph that `ebo proof lean --graph` prints, every proved answer with
`ebo run`, and every proved error with an error of `ebo run`. A program that fails
while Lean has all of its answers is a problem, and so is the opposite. The report
counts the results that could not be compared.

### What stays trusted

- Lean's kernel, and the definitions in this directory as a description of Ebo.
- Ebo's parser and linker, which make the syntax graph. The test compares the graph
  with the tree, but does not check that the graph is right about the source.
- The Rust runtime, as far as the tests do not reach.
- Ebo stops at limits that the definitions lack, such as the size of a number.

## Checkers

Ebo accepts a conclusion when a small checker accepts its certificate. The
proofs here show that two of these checkers accept only true conclusions. They
use Lean 4.19.0 and no other library.

| Checker | Theorem | What it says |
| --- | --- | --- |
| [Proof kernel](../crates/ebo-kernel/src/lib.rs), concrete claim | `Kernel.check_sound` | In every model where the rules are valid and the facts hold, the goal holds, and so does every step |
| The same, as a derivation | `Kernel.check_derives` | The goal is derivable from the facts by the rules |
| Proof kernel, proposed rule | `Kernel.checkRule_sound` | The rule is valid in every model of the theory, for every choice of values for its slots |
| [`ebo-reflect --prove`](../crates/ebo-cli/src/bin/ebo-reflect/open.rs) | `Polynomial.check_sound` | Two expressions that agree on the checked grid agree on all integers |

[Audit.lean](Ebo/Audit.lean) fails the build when any theorem uses an axiom
besides Lean's standard `propext`, `Classical.choice` and `Quot.sound`. An
unfinished proof would show up there.

### Run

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

### What is compared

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

### What stays trusted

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
| [Ebo/Program.lean](Ebo/Program.lean) | What Ebo programs mean |
| [Ebo/Rdf.lean](Ebo/Rdf.lean) | Terms, graphs, datasets and isomorphism |
| [Ebo/Match.lean](Ebo/Match.lean) | Patterns and plans, and the proof that matching is sound and complete |
| [Ebo/RuleIr.lean](Ebo/RuleIr.lean) | Ebobo's joins, and the proof that they find what the reference finds |
| [Ebo/Syntax.lean](Ebo/Syntax.lean) | The syntax tree, the program that it means and the check of its names |
| [Ebo/Translation.lean](Ebo/Translation.lean) | What the certificate of a translation is worth |
| [Ebo/Answers.lean](Ebo/Answers.lean) | The commands `#certify` and `#answers` |
| [translate.ebo](translate.ebo) | Writes a program's graph as Lean |
| [cases](cases) | Programs that both must answer, both must fail, or Lean must leave open |
| [programs.py](programs.py), [generate.py](generate.py) | Compare Lean with `ebo run` |
| [Main.lean](Main.lean) | Reads cases and compares answers |
| [obligation.rs](../crates/ebo-runtime/src/obligation.rs) | Writes kernel cases |
| [kernel_cases.rs](../crates/ebo-runtime/examples/kernel_cases.rs) | Generates kernel cases |
