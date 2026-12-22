# Discovering packed tables and gather plans

Begin with a relation and its finite input and output domains. Ebo can
check that every input has one result, derive a smaller representation
and verify the decoder by replay. The source remains available for
explanations, future edits and independent comparison.

## Compile a lookup in Ebo

```ebo
cells = UInt3[[0,0,0,5],[0,1,0,4],[1,0,1,5],[1,1,1,6]].
t: LookupTable = discoverTable(cells,[2,2],[2,8]).
test = [lookup(t,[1,1]), verifyTable(t,cells), toHex(tableBytes(t))].
```

A number `n` declares the axis `0..n` with the upper limit excluded. An
ordered list of distinct RDF terms can replace any number. The input
columns come first. Rows can come from a query, a list of tuples or an
integer matrix. Columns follow projection order. Unresolved obligations,
missing keys, out-of-domain terms and conflicting outputs fail explicitly.
Identical rows may repeat. Literal lexical forms retain RDF identity.

`lookup` returns a list in output order, including for a single field.
`verifyTable` compares a well-formed replacement relation on the declared
domains. It returns false for a changed function. Invalid relations still
raise a diagnostic. `tableBytes` concatenates the data blocks in the order
reported by the table. Decoding also needs the domain and block descriptors.

[The RDF example](../examples/binary/lookup.ebo) has four output keys
backed by five witnesses. The complete value table fits in one byte,
`09`. The two explanations of the first key remain observable on the
source rows. A lookup alone cannot reconstruct those proofs. Recheck or
rebuild after changing a snapshot.

```sh
cargo run --locked -- run --checked --json examples/binary/lookup.ebo
cargo run --locked -- run --checked --json examples/binary/routes.ebo
```

[The gather example](../examples/binary/routes.ebo) uses a repeated
index. For a bank of equal-width index vectors, `discoverGather(bank,actions)`
returns an unsigned tensor. Applying its indices once has the same effect
as applying all gathers in the given order. The producer traces each
output index backwards. The verifier propagates distinct tags forwards.
No inverse is needed. An empty schedule returns the identity map.

## Discover the E183 controller from its behavior

Build a [skill package](skills.md) and choose a budget of 544 payload
bytes and eight visits per state and event tuple. The source and bank
stay unchanged. The plan is a separate file that can be inspected or
discarded.

```sh
cargo build --locked -p ebo-cli -p ebo-skill
d=crates/ebo-cli/tests/fixtures/e183
out=$(mktemp -d target/ebo-discovery.XXXXXX)
p="$out/skill.ebob"
plan="$out/plan.json"
pin=448a1e93c6439a40762c633486543c8474150dd543cbf2fce1412111ce0fd14e
target/debug/ebo learn skill pack "$d/skill.json" "$p"
target/debug/ebo learn skill discover "$p" --expect "$pin" --bank "$d/bank.json" --uses 8 --bytes 544 --output "$plan"
target/debug/ebo learn skill verify-plan "$p" --expect "$pin" --bank "$d/bank.json" --plan "$plan"
target/debug/ebo-skill-verify "$p" --expect "$pin" --plan "$d/bank.json" "$plan" --simulate "$d/demo.json"
target/debug/ebo learn skill run "$p" --expect "$pin" --bank "$d/bank.json" --input "$d/demo.json" --plan "$plan"
```

The input axes are the two state variables and an event, each with
four values. The output has two next states followed by four operation
slots with eight possibilities each. The discoverer sees the full
64-row transition table and the domain. It receives no hint that the
two controllers can be separated.

| Representation | Data bytes | Records read per lookup |
| --- | ---: | ---: |
| One byte per field per case | 384 | 1 |
| Packed joint record | 128 | 1 |
| Individually projected fields | 32 | 6 |
| Two projected records | 32 | 2 |

The result has one block keyed by `[stateA,event]` for fields `[0,2,3]`
and one by `[stateB,event]` for fields `[1,4,5]`. Each has 16 one-byte
records. The low two bits encode the state. The next two three-bit
fields encode the actions. This is the same controller payload size
as the separately packed [M21 tensors](binary.md). The 16 bytes of
identifiers, bank maps, proof, headers and runtime objects are separate.

### What the search establishes

For each output domain of size `n`, allocate the smallest unsigned width
that can encode every ordinal. Singleton domains take zero bits. An axis
is essential if some pair of cases differing only on that axis gives
different outputs. Comparing each slice with its zero slice suffices
because the input domain is a complete Cartesian product. The union of
the essential axes of a field group is its smallest valid key. Dropping
any one of them would merge two different results.

Each candidate partitions the output fields into row-major blocks.
Within a block, records and fields follow each other from the least
significant bit of byte zero, with zero high padding at the very end.
Only the final byte of each block is rounded up. Minimize payload bytes
first, then the number of blocks. Up through ten output fields the
dynamic program covers every partition. The E183 search has 364
subproblem choices covering 203 complete partitions. For larger arities
compare a joint record with groups having identical dependencies and
report `allPartitions: false`. This family excludes arbitrary codecs,
formula synthesis and joint recoding of field values.

The table profile permits 1–17 input axes, 1–80 outputs, at most 65,536
inputs in the product and at most 65,536 values per axis. Ebo term axes
allow 131,072 declared values in each of the input and output lists in
total. Gather discovery allows widths through 65,536, up to 1,048,576
bank entries and up to 16,777,216 indexed schedule steps. The smaller
[skill limits](skills.md) also apply to packaged programs.

### Reuse and dispatch

`--uses` gives visits **per case** and defaults to one. `--bytes` defaults
to 16 MiB. The objective counts scalar indexed reads for the gather
schedule including cold construction of precomputed routes. Ties prefer
fewer bytes and then the displayed order. The cost excludes search,
checking, common controller reads, allocation and host overhead. It
does not predict wall time or peak memory.

| E183 dispatch | Controller + route bytes | Reads at 1 use | Reads at 8 uses |
| --- | ---: | ---: | ---: |
| Sequential | 32 | 4,096 | 32,768 |
| Direct | 544 | 5,120 | 12,288 |
| Route dictionary | 592 | 5,184 | 12,800 |

There are 64 distinct routes of 16 four-bit coordinates. Direct dispatch
adds 512 bytes. A dictionary also needs 64 six-bit codes here. Repeated
routes can make a dictionary worthwhile for other skills. At one visit
or a budget of 32 bytes, sequential wins. A budget of 31 bytes refuses
discovery. The reference still runs with `ebo learn skill run` without a plan.

### Evidence boundary

An `ebo-plan/1` JSON file binds a package digest and ordered bank
contract. It stores block axes, output positions, widths, lowercase hex
payloads and the selected dispatch. Direct routes are packed in case
order. Dictionary routes and their per-case codes have separate byte
boundaries. The receipt reports the digest and size of the canonical
JSON encoding separately from decoded payload bytes.

The standalone Rust checker depends on neither the optimizer nor the
Ebo evaluator. It validates every field, width, padding bit and dispatch
code, decodes all 64 reference rows and checks all 1,024 route
coordinates against sequential gathers. This proves substitution for
the finite table and bound gather maps on any matching payload. A
program can branch on actual values. Discovery also replays the source
and entry on the transition and tag fixtures. Running a plan adds full
comparison on the requested input before releasing the trace.

```sh
cargo test --locked -p ebo-runtime --test packing
cargo test --locked -p ebo-cli --test lookup --test skill
uv run --locked python -m conformance.compare_packing target/debug/ebo target/debug/ebo-skill-verify
```

[The Python check](../conformance/compare_packing.py) tests every
partition by trying input projections directly, then independently
decodes the packed records and routes and compares all 24 demo steps.
