# Proof replay

M16 separates proposing a proof from accepting one. From the checkout, build
with `cargo build --locked` and try two independent processes.

```sh
target/debug/rdfx proof issue examples/review.rdfx > target/review.proof
target/debug/rdfx proof verify examples/review.rdfx target/review.proof
target/debug/rdfx proof issue examples/review.rdfx | target/debug/rdfx proof verify examples/review.rdfx -
```

The receipt shows Bo and b1, two distinct full bindings (graphs and logic),
and 18 steps. Removing the logic assertion changes the graph digest. Issue a
new certificate to see one binding. Removing the remaining matching topic
leaves no positive certificate. A failed search proves no negative claim.

## Authority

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

`rdfx-proof/1` is one JSON object with four required fields.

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

The CLI caps certificate input at 4 MiB. There are at most 16,384 total
instructions per request. Unknown fields and versions fail closed.

## Kernel

[The independent Rust crate](../crates/rdfx-kernel/src/lib.rs) has no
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

[Kernel tests](../crates/rdfx-kernel/tests/check.rs) cover symbolic
composition, all 256 binary assignments to an eight-position chain, shared
premises, limits and malformed references. [Process tests](../crates/rdfx-cli/tests/proof.rs)
challenge evidence and authority across a fresh CLI invocation.
