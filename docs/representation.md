# M13 · Derive a representation from observations and edits

[Set operations](../examples/compiler/represent.rdfx) · [Query state](../examples/compiler/retain.rdfx) · [Reference comparison](../conformance/compare_representation.py)

```sh
cargo build --release --locked
bin=target/release/rdfx
$bin run --checked examples/compiler/represent.rdfx
$bin run --checked examples/compiler/retain.rdfx
$bin run --json --select future examples/compiler/retain.rdfx
```

## Two sets of size one

If the only question is the size of a four-key set, five answers suffice.
Allow inserting an arbitrary key, and the two singleton sets `[west]` and
`[east]` can diverge. Inserting `west` gives sizes one and two. Each of
the 16 sets now needs a distinct state.

```rdfx
domain = [west, east, north, lab].
live = represent(domain, observe: ["size"], complete: true, edits: "mutable").
example = distinguish(live, [west], [east]).
before = buildIndex(live, [west, west]).
after = updateIndex(before, [["add", north]], base: indexRevision(before)).
currentSize = size(after).
checked = verifyIndex(after, [north, west]).
```

Declare the domain once in canonical enumeration order. A duplicate
domain key is an error. Repeated assertions in an input set or repeated
additions are idempotent. The `contains`, `size` and `enumerate` operations
require the corresponding observation. Restrict reads with
`contains: [west, lab]` and the compiler can forget other keys when the
remaining contract allows it. The input does not promise occurrence count
or insertion order. A request for a sequence fails.

Declare `complete: false` for partial knowledge. A known key has a positive
answer. A missing key remains unknown. The index report shows a lower
bound on size and the known enumeration when requested. Exact operations
that lack completeness fail. The four edit policies are `snapshot`,
`insert`, `remove` and `mutable`. An update produces a new register and a
revision derived from the previous stamp and each operation, including
no-ops. A stale base is rejected. A stamp carries no authority.

## Apply the same search to RDF

`represent(countPlan)` inherits the M10 count consumer and its assertion
edits, including the distinction between aliases and OWL equality.
`represent(queryPlan, edits: "mutable")` uses the M12 observer's variable
assertions, guards and answers. It requires a full assertion contract.
Initialize with a snapshot, then update with pairs such as
`["remove", graph { b1 topic logic. }]`. Every triple must be in the
variable domain. These are pure counterfactual updates to an index.
They never write to the source graph.

`answer(index)` reads a resolved scalar decision. `verifyIndex` checks the
physical register against fresh encoding and, for a query, evaluates the
original pattern. Different histories can have the same register. Check
the base revision separately. The plan and the input snapshot must be
trusted by the caller.

## Derivation and selection

The implementation exhausts at most eight variable keys. It partitions
input masks by current output, then repeatedly splits a class whenever
some allowed edit sends its members to different classes. At stability
each edit has a single well-defined transition per class. Induction on
future edit sequences proves sufficiency. Two different classes have
a finite distinguishing sequence by construction. Breadth-first search
on class pairs finds a shortest such sequence. This gives minimal
deterministic state count within the declared observation and operations.

For the reviewer decision, six answers suffice in an immutable snapshot.
All 256 states are needed with arbitrary insertions and deletions.
Removing one topic separates two snapshots in which Bo was eligible. Changing the inference profile or an undeclared fact requires
a new contract. Provenance, gradients and elapsed time are outside this
observation.

The compiler checks five executable layouts on every mask and every
permitted one-step transition. The physical program can keep additional
distinctions.

| Strategy | Register and decoder |
| --- | --- |
| `bitmap` | All variable flags and a label lookup |
| `index` | Length and sorted positions of present keys |
| `quotient` | A minimal class number, transitions and output dictionary |
| `residual` | Only essential flags and a reduced decision graph |
| `predictor` | A one-bit majority predictor with an exact exception lookup |

The predictor is fitted exhaustively. All errors require explicit
corrections. It makes no claim about new domains. `strategy: "auto"`
chooses the smallest layout-specific program plus packed worst-case
payload for `copies` records. Ties follow the table order. Specify
`maxBits` for a hard per-record bound. Impossible bounds and unsupported
contracts report a diagnostic. JSON shows every candidate, costs,
refinement sizes and the distinguishing edits when available.

`packIndex` actually encodes and decodes a batch. The least significant
bit is first. Unused high bits must be zero. Decoding rejects impossible
codes, unsorted or repeated positions, truncated data and trailing bytes.
Retain the plan ID and record count alongside the payload. The shared
contract, key dictionary, revision stamps, allocation overhead and transport
framing are excluded from the byte objective. This is a storage estimate
with a real payload check. It does not predict CPU time. Rust callers can
use `visit` to validate up to a million packed records before observing any
answer. Materializing helpers cap the batch at 4,096 records.

## Independent checks

```sh
cargo test --workspace --locked
uv run --locked --group conformance python -m conformance.compare_representation target/release/rdfx
```

The comparison enumerates every possible final assignment per bit,
including leaving it untouched. It counts distinct signatures over all
such continuations independently of partition refinement. It also
decodes the packed four-key payloads and checks 512 reviewer records
against the M11 decision oracle.
