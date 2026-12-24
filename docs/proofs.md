# Proof replay

M16 separates proposing a proof from accepting one. From the checkout, build
with `cargo build --locked` and try two independent processes.

```sh
target/debug/ebo proof issue examples/review.ebo > target/review.proof
target/debug/ebo proof verify examples/review.ebo target/review.proof
target/debug/ebo proof issue examples/review.ebo | target/debug/ebo proof verify examples/review.ebo -
```

The receipt shows Bo and b1, two distinct full bindings (graphs and logic),
and 18 steps. Removing the logic assertion changes the graph digest. Issue a
new certificate to see one binding. Removing the remaining matching topic
leaves no positive certificate. A failed search proves no negative claim.

## Current programs

The same commands accept linked programs with rules, inference, thresholds
and exclusions. They answer the program's only `why` statement. When there
are several, or the claim is an `evidenceFor` result, give its name.

```sh
target/debug/ebo proof issue examples/programs/dispatch.ebo > target/lee.proof
target/debug/ebo proof verify examples/programs/dispatch.ebo target/lee.proof
target/debug/ebo proof issue examples/logic/rules.ebo support > target/bo.proof
target/debug/ebo proof verify examples/logic/rules.ebo target/bo.proof support
```

These certificates use the format `ebo-proof/2`. The verifier evaluates the
program with symbolic snapshots. A rule program, an inferred view or a match
then stays a description, and no closure or query runs. The description
becomes one kernel theory with a separate relation for each graph, view and
row set. A fact that one snapshot supports cannot support another, and a
conclusion of one rule program can be a premise of the next.

| Supported | Notes |
| --- | --- |
| `snapshot` | All four `infer` profiles, `named` and `complete` |
| `add`, `remove`, `asserted` | Edits of source data, not of conclusions |
| `derive`, `conclusions`, `evidenceFor` | One rule program can read the conclusions of another |
| Graph union | Source graphs and conclusions |
| `match` with a pattern, `project` | Every column of `why` needs a value |
| Join, union and exclusion | Patterns and rows |
| `atLeast` | Thresholds up to 22 |
| `why` over a path | Fields, `edge`, patterns, `transpose`, `transitive`, `closure`, `subjects` and `view` with a shape |

`why` over a watch, cards or a calculation has no certificate yet.
Neither has `whyNot`. A program whose claim needs such an operation is
refused. So is one that compares two graphs or row sets, because their
contents are unknown during a symbolic run.

An exclusion needs more than Horn steps. The snapshot must be complete for
every excluded predicate, as in an ordinary query. The verifier then scans
the stated facts itself and rejects the certificate when it finds a match. It
refuses a predicate that a rule or profile could add, because a scan would
miss those facts. For that reason exclusions work with `infer: none`, and with
`infer: subclass` for any predicate except `rdf::type`.

A certificate for a path proves each known endpoint. It lists the edges
taken, and a closure adds one step for each of them.

```sh
target/debug/ebo proof issue examples/programs/outage.ebo > target/outage.proof
target/debug/ebo proof verify examples/programs/outage.ebo target/outage.proof
```

The receipt names the two affected services and the edges that lead to each.
It says that those edges exist, and nothing about further endpoints, field
types, the number of values or a declared carrier. Issuing does check these
contracts, and a path that breaks one gets no certificate. A shape that denies
a predicate also stops a proof that would read it. RDF lists, projected
fields, a view by class and a snapshot with `shapes` are not supported yet. A
path that starts in a plain graph is also evaluated while the program runs,
but the verifier accepts only the steps of the certificate.

The receipt lists the selected row, the pattern matches behind each proof,
the number of steps and the number of checked absences. It makes no claim
about type promises in a pattern signature, about further witnesses or about
the consistency of an OWL view. Issuing does check promises and consistency.

## Authority

This section describes the first format, for a single request over one Turtle
file. In both formats the caller chooses the program and its data, and the
certificate supplies steps only. For linked programs the trusted boundary also
includes the evaluation of ordinary values such as a threshold or a function
argument, the closed rule table of each profile and the scan for exclusions.

The caller chooses the source file. Its M1 request supplies the selected
row, pattern, relative graph path and inference profile. The CLI resolves
that path under the project root offline. The issuer uses the original
evaluator as a proof producer. The verifier parses the supplied source and
raw Turtle independently and never runs closure or the query engine.
The source and graph identifiers pin exact bytes, including comments.
They detect revision mismatch and do not authenticate an author.

The trusted boundary for a file-level claim includes the host, parsers,
symbol interning, request lowering, choice of axioms and kernel. A program
or a certificate cannot grant additional access. The current exchange
profile covers membership for positive M1 IRI queries. It makes no claim
about optional hints, completeness, shortest paths, arbitrary OWL,
arithmetic or validation. The M5 arithmetic and binder checks remain
separate. Each proof binds all private slots before projection. Two supplied
proofs for the same binding are rejected. Supplying one of two genuine
bindings proves the row, with a smaller set of reported witnesses.

## Wire format

`ebo-proof/1` is one JSON object with four required fields.

| Field | Meaning |
| --- | --- |
| format | Exact version string |
| source | Lowercase SHA-256 of the source bytes |
| graph | Lowercase SHA-256 of the Turtle bytes |
| proofs | Nonempty list of instruction arrays for the same selected row |

Instructions have zero-based indices local to an array. An instruction
`{"assume":9}` references the tenth raw Turtle occurrence. The instruction
`{"apply":{"rule":2,"inputs":[2,3]}}` applies subclass inheritance to the
conclusions of steps 2 and 3. Rule 0 joins the pattern atoms in source
order, rule 1 projects the public columns and rule 2 is available only in
the subclass profile. Each array ends in the selected answer. Rule bodies,
binding values, names, paths and grants are never supplied by the wire.

`ebo-proof/2` has the fields `format`, `question` and `proofs`. A certificate
for a path also has `endpoints`, the number of the reached term for each
proof. The question
is one SHA-256 over the lowered rules, source facts, terms, exclusions and
goal. A change to any of them invalidates the certificate. A comment or a
different folder does not. Blank nodes count by first occurrence. Besides
`apply`, there are three kinds of premises.

| Instruction | Meaning |
| --- | --- |
| `{"assume":{"graph":0,"fact":9}}` | The tenth fact of the first source graph |
| `{"distinct":[4,7]}` | Two terms that differ, used to count values |
| `{"absent":{"exclusion":0,"values":[4]}}` | No excluded match has these values |

The CLI caps certificate input at 4 MiB. There are at most 16,384 total
instructions per request. Unknown fields and versions fail closed.

## Kernel

[The independent Rust crate](../crates/ebo-kernel/src/lib.rs) has no
dependencies. Caller-owned integer symbols never cross contexts. Relation
identity includes arity. A rule is a conjunction of positive atoms with a
single range-restricted head. A constant and a slot with the same number
are distinct. The kernel reconstructs substitutions, enforces repeated
variables, checks all input arities and recomputes conclusions. Every
reference points backwards. Each step must contribute to the last one.
The graph can share earlier steps. Maximum width and slot count are 256.
A theory admits 16,384 rules and a replay admits 16,384 steps, with an
additional 1,048,576 atom/term work bound on theory validation and replay.

`Theory::check` accepts only ground goals and referenced ground premises.
`Theory::check_rule` checks a proposed rule with its body as assumptions
and its head as the goal. Claim slots stay rigid. Only slots belonging to
the rule being applied bind to actual arguments. Uniform substitution in
the claim therefore preserves each step by induction, even when two slots
are subsequently identified. This argument relies on the positive,
function-free fragment. It does not license negation, effects or arithmetic
identities. A proved rule does not mutate the theory.

A [Lean model of the kernel](../lean/README.md) has a machine-checked proof
that an accepted certificate implies its goal. `ebo proof export PROGRAM
CERTIFICATE [NAME]` writes the rules, facts, goal and steps that the kernel
received, with its answer, so that the Lean checker can decide them again.

[Kernel tests](../crates/ebo-kernel/tests/check.rs) cover symbolic
composition, all 256 binary assignments to an eight-position chain, shared
premises, limits and malformed references. [Process tests](../crates/ebo-cli/tests/proof.rs)
challenge evidence and authority across a fresh CLI invocation.

## Programs in Lean

`ebo proof lean PROGRAM` writes any linked program as a Lean file, with a proof
that the file follows from the program's syntax tree. Lean then proves the results
that it can compute, names what it does not define, and lets you prove properties
for all inputs. A Lean file alone does not mean that a program is verified. The
[Lean guide](../lean/README.md#programs) says what is proved, what is only tested
and what stays trusted.
