# Four independent live investigators

The [native fixture](../crates/ebo-runtime/examples/reactive_investigators.rs)
opens four instances of the [Ebo investigator](../integration/live/investigator.ebo)
with the sibling Ebobo investigation engine. Each instance owns a graph,
a subscription and its own state. The host supplies a synthetic observation
only after the owner requests that probe. The owners reuse input receipt IRIs
deliberately. An IRI alone cannot identify a particular owner's attempt.

## Execution and credit

1. Open each investigator with `Process::open_acknowledged`. Wait for
   capacity on the owner's result feed before admitting another
   input. A producer can hold a single pending decision. An unrelated
   owner uses a separate feed and can continue while this one is full.
2. Call `Process::begin` with the current base and a replacement message.
   Each round starts all eligible edits before any of them runs. Advance
   each edit with `step()` once per sweep. The two `live::map` functions
   decode and classify. The `live::start` handler accepts a decision.
3. Publish a keyed status notice to the result feed using a tracked view.
   Its subject is `urn:decision:<owner>:<revision>`. The status IRI is
   `urn:status:<status>`. The host keeps the decision record locally.
   The 4,096-byte limit covers the native notice batch. The investigator
   separately limits each payload and the accepted state to 65,536 bytes.
4. Await the native subscription, check both identities and the revision,
   then settle the exact attempt. Only `Receipt::Accepted` permits new
   downstream work. On worker failure, retry this delivery with a fresh
   token. The investigator's decision is already committed. Running the
   input again could duplicate work.
5. Confirm that the consumer accepted the expected revision and output.
   Return process credit using `process.acknowledge(&id)`. The fixture
   challenges each pending output with another edit before releasing it.
   All four owners also reject each other's delivery IDs at revision 1.

The investigator commit, publication to its result feed and downstream
acknowledgement are separate steps. This fixture checks in-memory delivery
retry after publication. It cannot recover an interruption between the
first two steps automatically. A surviving host can inspect the pending
delivery to reconcile it. Consumers of one shared feed would still share its
backpressure. See the [native producer and consumer API](reactive.md).

## Test schedule

| Owner | Input history for each case | Scheduled service |
| --- | --- | --- |
| a | Cache miss, source present | All 12 rounds |
| b | Cache hit | All 12 rounds |
| c | Cache miss, source absent | Round 0, then rounds 4 through 11 after delayed acknowledgement |
| d | Unknown cache response | Round 0, then rounds 6 through 8 after a failed consumer retries |

The host keeps the blocked producers' credit futures parked across other
owners' turns. Settlement, retry settlement and cancellation must wake
the appropriate producer once. Cancelling d after its fourth committed
decision leaves its consumer cursor at three. A late answer cannot advance
that cursor. The other owners continue for three more rounds.

At the first common revision, every owner rejects all three other owners'
delivery tokens. Owners a and b reject swapped probe replies and abort
edits after different map stages. Their next valid edit uses the same
base. Each valid settlement is replayed as a duplicate and challenged
with a conflicting record.

## Replay

Build from the Ebo root. On the shared research machine, run the native
example only inside the approved native ownership protocol. Its stdout
is the trace. Keep compiler and host diagnostics separate.

```sh
cargo build --locked --offline -p ebo-runtime --no-default-features --example reactive_investigators
EBO_REGISTRY=${EBO_REGISTRY:-../ebo-registry/registry}
target/debug/examples/reactive_investigators "$EBO_REGISTRY/ebo-investigation/0.1.0/engine.ebo" > trace.jsonl
sh scripts/check_live_investigators.sh trace.jsonl
```

The Rust fixture compares every output with a fresh ordinary serial process.
The [independent checker](../integration/live/replay.ebo) uses
Ebo to replay the scripted cases. The launcher requires jq and an Ebo executable on PATH (or EBO_BIN). It reconstructs probes,
observations, costs, decisions, last findings, credit and cancellation.
It requires the scheduled order and rejects thirteen altered traces.
The reference checks are finite tests. They do not prove general fairness.

The callback gap counts intervening scheduled steps while an owner stays
eligible. It excludes deliberately blocked rounds, adversarial injections
and the separate serial replay. A synchronous callback can still monopolize
wall time. The fixture adds no scheduler, network transport, persistent
resume or long-running service.
