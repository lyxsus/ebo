# Executable skill packages

A skill package carries a finite Ebo controller, its reference program, data,
contracts, provenance and testable evidence. The caller supplies an operation
bank and an input stream. The first profile supports deterministic gather
controllers over signed 64-bit payload vectors.

## Replay the extracted E183 controller

The [fixture](../crates/ebo-cli/tests/fixtures/e183/skill.json) contains an
[entry program](../crates/ebo-cli/tests/fixtures/e183/main.ebo) that imports
[a module](../crates/ebo-cli/tests/fixtures/e183/controller/tables.ebo) and
the [M21](binary.md) tensors. The [original](../crates/ebo-cli/tests/fixtures/e183/skill.ebo)
is retained verbatim as the reference. The example pin below was computed
from this complete fixture. Changing even whitespace changes the package ID.

```sh
cargo build --locked -p ebo-cli -p ebo-skill
d=crates/ebo-cli/tests/fixtures/e183
out=$(mktemp -d target/ebo-skills.XXXXXX)
p="$out/skill.ebob"
pin=448a1e93c6439a40762c633486543c8474150dd543cbf2fce1412111ce0fd14e
target/debug/ebo learn skill pack "$d/skill.json" "$p"
target/debug/ebo learn skill inspect "$p"
target/debug/ebo learn skill verify "$p" --expect "$pin"
target/debug/ebo-skill-verify "$p" --expect "$pin" --simulate "$d/bank.json" "$d/demo.json"
target/debug/ebo learn skill run "$p" --expect "$pin" --bank "$d/bank.json" --input "$d/demo.json"
target/debug/ebo learn skill unpack "$p" "$out/restored"
target/debug/ebo learn skill pack "$out/restored/skill.json" "$out/copy.ebob"
cmp "$out/copy.ebob" "$p"
```

The 9,319-byte package contains six files. The bank and demo input are
external. The [demo](../crates/ebo-cli/tests/fixtures/e183/demo.json)
starts in state `[0,0]`, runs 24 events and ends in `[0,3]`. All 24 state
and payload pairs match the recorded E183 demo. The output comparison
uses the SHA-256 of its compact JSON list of steps,
`09bda3ab866a770d227f24129a87f55c5c9f84e2687dda94b8a07dd8f04ed1e0`.
This exercises the extracted program. It makes no claim about the behavior
of a network on unseen inputs.

## What each check establishes

1. **Pack, inspect and verify** link all static imports offline. They check
   the canonical archive, file digests, origin digest, complete manifest,
   tensor inventory, callable signatures, finite domain and evidence bounds.
   They never execute the packaged source. A digest supplied by the same
   producer only establishes internal consistency. Obtain a pin from a
   trusted source before execution. No identity or signature is inferred.
2. **The standalone checker** has no dependency on the Ebo runtime.
   `--simulate` binds the bank and interprets the evidence table literally.
   The table is still a claim about the source.
3. **Run** requires a caller-supplied digest. It binds the bank, validates
   inputs and evaluates both Ebo programs in strict sessions. The sessions
   receive no graph reader, network handler, accelerator or neural authority.
   Every kernel result must match the table. Every turn on an index-tagged
   payload must match literal sequential gathers. Then every requested
   payload and next state is checked again before returning any steps.
   A function can branch on payload values, so a passing tag test alone
   cannot establish arbitrary-payload correctness. Execution has finite
   limits and provides no process isolation for hostile code.

## Construct another skill

Each root program exports `shape` (state cardinalities followed by the
event count), ordered `identifiers`, `probeSeed`, `probeCount`,
`kernel(state,event)` and `turn(bank,[state,payload],event)`.
The kernel returns `[nextState,actionSlots]`. A slot selects an operation
by its position in the ordered contract. Every action gathers a fresh
payload from the previous payload. Repeated indices are legal.

Use `ebo learn skill witness PROGRAM` to execute the reference kernel and emit
an `ebo-trace/1` table. Its rows enumerate state tuples in row-major order
with the event varying fastest. The [witness](../crates/ebo-cli/tests/fixtures/e183/kernel.json)
binds the reference digest and domain. Use `ebo learn skill contract BANK [PROBES]`
to construct the bank section from a reference [bank](../crates/ebo-cli/tests/fixtures/e183/bank.json).
PROBES is a JSON array of binary challenge vectors. The manifest records
the entry, original source, producing run, evidence path, domain, bank
contract and the path, key, dtype and shape of every imported tensor.

Each bank row has a unique unsigned 16-bit identifier and a vector of indices.
The full digest covers ASCII `ebo.gather.v1`, a zero byte, the vector width
and each index as an unsigned little-endian 64-bit integer. Reordering bank
rows preserves meaning. Changed content, ambiguous IDs, out-of-range
indices and different probe metadata fail binding. When challenges are
present the checker gathers every challenge, concatenates the output bytes,
and verifies that the first two big-endian bytes of SHA-256 reproduce
the original short identifier. E183 uses eight width-16 binary probes from
seed 72829. Storing the explicit bits avoids depending on the training
framework's generator. The seed is a declared provenance field.

## Wire profile

An EBOB v1 file starts with `45 42 4f 42 01 0d 0a 1a`, then the index
length as a little-endian u64, compact UTF-8 JSON, then raw blobs.
The index fields in order are `manifest`, `files` and `blobs`.
Files contain `path,sha256` in ascending path order. Blobs contain
`sha256,bytes` in ascending digest order. Each digest is 64 lowercase
hex digits. Equal files share a blob. Size and digest refer to exact bytes.
Canonical encoding follows these field orders with no whitespace.
No timestamps, absolute paths or implicit remote dependencies are included.

Imports resolve relative to their source within the manifest folder.
The v1 profile supports portable ASCII paths. It rejects symlinks, path
escapes, case aliases, special device names, collisions, unused blobs and
extra files. Unpack requires a fresh directory. Packages allow 512 files,
a 1 MiB index, 8 MiB per source, and 256 MiB of archive or expanded data.
Limits include 16 state axes, 65,536 cases, 64 actions per case, 4,096
bank operations, width 4,096 and 4,096 requested events. Separate product
limits bound replay and bank size. Larger profiles require explicit changes.

```sh
cargo test --locked -p ebo-skill
cargo test --locked -p ebo-cli --test skill
uv run --locked python -m conformance.compare_skill target/debug/ebo target/debug/ebo-skill-verify
```
