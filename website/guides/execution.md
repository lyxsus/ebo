# Run a plan and check its answer

A yes or no about one paper can take less work than listing all its supporting topics. Ebo lets you name that difference before asking the compiler for a read plan.

## Same inputs, different questions

```ebo
...std::discovery::prelude.
...std::rdf::prelude.
:: = <https://example.org/review/>.
query = src::"./queries/library.ebo".
ctx = snapshot(load("./review.ttl"), infer: subclass,
               complete: [::author, ::employer]).
p = query::works(::q).
member = compileQuery(ctx, p, [::bo, ::b1]).
countProofs = compileQuery(ctx, p, [::bo, ::b1], observe: "witnesses").
edited = remove(ctx, graph { b1 topic logic. }).
stillHere = answer(execute(member, edited)).
before = answer(execute(countProofs, ctx)).
after = answer(execute(countProofs, edited)).
```

Bo still appears. The number of supporting topics falls from 2 to 1. A membership plan can stop after finding one match. A witness plan has to distinguish the two cases.

**Try a change.** Remove `graphs, logic` together. The same question about membership now gives a different answer. Compare this with [watching the full query](exchange.html).

## See the fallback

```ebo
...std::discovery::prelude.
plans = src::"./compiler/execute.ebo".
limited = execute(plans::decide, plans::ctx, limit: 0).
result = answer(limited).
checked = verifyExecution(plans::decide, plans::ctx, limited).
```

Zero optimized reads leave the reference evaluator to decide. It returns `accepted`. Remove `, limit: 0` and compare the execution record. The decision is the same but the way it was obtained has changed.

A plan is a value you can inspect. It records which facts may vary, permitted observations and resource limits. The [full policy example](playground.html#compiler/execute.ebo) shows what happens after an unexpected fact changes the scope.

## Ask for something else

A rejection message can distinguish insufficient work from a conflict of interest. Compiling a membership bit alone can discard this information. Use the decision observation when a user needs the reason. For a different kind of plan, [execute a weighted mean](playground.html#neural/merge.ebo) and inspect what has to stay fixed.

## Ordered streams and explicit replies

```sh
cd integration/general
ebo app stream events.ebo price 3 --replies rates.json < events.jsonl
```

[The example](https://github.com/lyxsus/ebo/tree/main/integration/general) prices incoming orders using a named rate. A handler returns `(tag: "Ask", key: ..., state: ...)` or `(tag: "Done", value: ...)`. The host answers from the supplied JSON object and calls `resume(state, reply)`. Missing replies stop the batch. No network access is granted. Keep the source, inputs and replies fixed to replay.

A standalone module runs with 1–16 workers. Each worker links the same source once. A batch holds at most one input per worker. Rows are limited to 1 MiB and 64 transitions. Output is ordered. Earlier batches remain visible if a later batch fails. The host waits for active calls before returning.

## Inspect effects and consume a reader

```sh
cd integration/general
ebo inspect effects read.ebo scan
printf '"orders"\n' | ebo app stream read.ebo scan 1 --read orders=events.jsonl --timeout-ms 5000
```

The [reader](https://github.com/lyxsus/ebo/blob/main/integration/general/read.ebo) requests a key. The caller chooses its file. Each task may hold one reader and must close it before Done. ReadLine consumes the current handle and returns `(handle, line, eof)` with a fresh generation. Reusing a stale handle fails. Cancellation drops live readers. Inspecting a program grants no access. The effect report walks linked calls and literal action tags, reports unresolved callees and uses * for computed keys. It is advisory.

Use `--cancel-file PATH` to stop at a transition when a marker appears. Failure cancels sibling tasks. Deadlines are cooperative between transitions and batches. They cannot interrupt a blocked stdin read or a native call already running.

## Read a JSON-LD feed with a named grant

Run the offline fixture from the checkout root.

```sh
printf '"tasks"\n' | target/debug/ebo app stream integration/platform/m46.ebo fetch 2 --replies integration/platform/replies.json
target/debug/ebo inspect effects integration/platform/m46.ebo fetch
```

The program receives a UTF-8 response and parses the task document. It leaves JSON-LD expansion to the consumer. A keyed reply supplies the same observation for each use of a key. To use live handlers instead, pass `--handlers grants.json`. A host could grant `{"Get":{"tasks":"http://127.0.0.1:8080/tasks"},"Clock":{"today":true},"Process":{"lint":["/usr/bin/true"]}}`.

The host fixes URLs and process arguments. HTTP GET accepts a successful response up to 1 MiB and refuses redirects. Clock returns Unix seconds. Process returns success with cleared environment and disconnected standard streams. Grant only trusted, bounded executables. They inherit the working directory and OS permissions. Cancellation targets the direct child only. GET and Process timeouts are capped at ten seconds. Keyed replies override grants. A missing grant fails closed. For offline tests omit grants entirely.

## Replay a feed without credentials

Run these commands at the repository root. The result contains the RDF identifier `urn:task:1`.

```sh
printf '"tasks"\n' | ebo app stream integration/platform/m46.ebo fetch 1 --contract integration/platform/feed-effects.json --replies integration/platform/replies.json --history record > feed.jsonl
ebo app stream integration/platform/m46.ebo fetch 1 --history replay < feed.jsonl
ebo inspect limit 5000 integration/platform/m46.ebo fetch '["tasks"]'
```

A contract lists permitted requests such as `Get:tasks` or `Clock:*`. It narrows live grants. Recording captures actual effects, ordered requests and replies, the entry digest and result. Protect histories like the source data. Replay checks the trace including consumed reader generations without acquiring resources. It verifies consistency, so authenticate the file separately when its origin matters. The limit command interrupts an isolated apply process after a wall clock budget in milliseconds and releases stdout only on success. Stream deadlines are cooperative.

### Prove a staged reader before granting access

```sh
ebo inspect effects integration/general/read.ebo scan --prove-reader > trace.ebo
printf '"data"\n' | ebo app stream integration/general/read.ebo scan 1 --read data=integration/general/orders.json
```

Try the same proof with `badStart` to see an invalid handle rejected before access. The first command inspects the action records and specializes each `if(stage == integer, …, …)` in `resume`. It emits RDF with a source digest and an ordered list of steps. Only the current reply can supply a live handle. The check requires a single open, zero or more reads, a close and a final result within 64 actions. It rejects handle capture in state, computed actions and unsupported control flow. It checks lifetime along successfully delivered transitions. File availability and handler failures remain runtime concerns. Recompute the trace from the trusted source when verifying it.

## Versioned RDF database

To see how a database works inside, [read one written in Ebo](claims-database.html).

`ebo db commit` replaces a complete dataset at a checked base revision. Zero starts a new database. Supply the previous revision for each subsequent commit. A stale base or malformed dataset leaves the previous revision intact.

```sh
ebo db commit library.db 0 integration/platform/m49.ebo
ebo db find library.db p '<urn:library:borrows>'
ebo db show library.db 1
```

A redb transaction stores the source bytes and updates four ordered indexes. Find takes an exact RDF term under `s`, `p`, `o` or `g` and streams current quads as JSON arrays. Use `DEFAULT` for the default graph. Show accepts a revision number or `head` and preserves comments and empty graphs. Blank labels are snapshot-local. Commit scans the current index and the new dataset, writing only changed entries. Historical queries reparse the source. Each process opens the database exclusively. Indexed keys have a 64 KiB limit.

### Atomic RDF patches and recovery

```sh
ebo db patch library.db 1 integration/platform/return.ebo integration/platform/checkout.ebo
ebo db find library.db p '<urn:library:borrows>' 1
ebo db restore library.db 2 1
```

Patch takes a checked base, a deletion dataset and an insertion dataset. Use `-` for either empty side. The example transfers a loan and adds a provenance statement in twelve index probes. Missing deletions, overlap and stale bases abort the transaction. A separate file cannot identify existing blank nodes for deletion. Use a full replacement for those changes.

Patched revisions keep the two deltas. Historical lookup and show reconstruct from the preceding full snapshot, preserving empty named graphs. Restore commits a new full snapshot and retains all previous revisions.

## Query a pinned RDF snapshot

For an example with public data, [query DBpedia about Berlin](dbpedia.html), import the result and query the saved graph locally.

Use the library from the database example. The Ebo function returns SPARQL text. A `VALUES` clause deliberately produces two rows for one borrower. The engine keeps both.

```sh
ebo db sparql query library.db 1 integration/platform/m50.ebo
ebo db sparql serve library.db 1 8080
```

In another terminal run `ebo db sparql client http://127.0.0.1:8080/sparql integration/platform/m50.ebo`. The client uses SPARQL JSON for SELECT and ASK. The loopback server accepts GET query parameters and raw SPARQL POST, returning N-Triples for graph queries. It loads the chosen snapshot once and rejects updates. Use a trusted local environment. Query costs and response sizes can be large.

Local `query` accepts a plain query file or an Ebo `query()` entry. Append an exact endpoint URL for each permitted SERVICE target. The server has no such grants. Federated requests can share query terms with the named endpoints. Oxigraph translates queries over an in-memory copy of the selected revision. Keep RDF term identity and result multiplicity separate when consuming rows.

### Translate patterns and commit SPARQL updates

```sh
ebo db sparql translate integration/platform/loans.ebo
ebo db sparql update library.db 3 integration/platform/transfer.ru
ebo db sparql query library.db 4 integration/platform/loans.ebo
```

These commands follow the restore example. Positive untyped patterns, joins, projections and unions use SELECT DISTINCT at each boundary. Raw SELECT retains bags. The client also accepts N-Triples graph results. `ebo db sparql import DB BASE FILE.ttl` replaces a snapshot using the RDF format indicated by its extension. Imports and updates materialize Oxigraph terms, which can normalize typed literals. Keep the original source revision for lexical evidence.

For trusted local writers append `--updates TOKEN_FILE` to serve. Supply a private random token of at least 32 characters. POST `application/sparql-update` with a matching Bearer token and `If-Match: "1"` for revision one. The server validates the candidate dataset and commits against the pinned base before switching snapshots. Failed and stale requests leave the previous view in place. Reads remain accessible to local clients.

## Read a catalog through typed providers

The program requests a logical key. The host selects one provider and one exact target. A different request fails before access. The two headings in the local fixture are Transactions and Inference.

```sh
ebo app io integration/platform/m51.ebo '"Html"' --grant Html catalog integration/platform/catalog.html
ebo app io integration/platform/m51.ebo '"Dataset"' --grant Dataset catalog integration/platform/m49.ebo
```

`Read` returns text. `Dataset` checks data-only Ebo. `Lines` streams independent observations in order with a 1 MiB line limit. `Get` returns HTTP text and `Page` extracts CSS matches just like local `Html`. Both require a fixed HTTP(S) URL, reject redirects and never execute page scripts. Treat returned text as untrusted. Whole documents are bounded to 8 MiB. `Create` installs new text without overwriting an existing file. Creation precedes the continuation, so a continuation failure cannot undo it.

Each output row contains the result of `resume(state, reply)` and an RDF receipt for the observed value. Ordinals identify rows within this invocation. Digests cover JSON values, and establish neither source authenticity nor future freshness.

### Chain observations and replay without grants

```sh
ebo app io integration/platform/catalog-copy.ebo '"catalog"' --grant Html catalog integration/platform/catalog.html --grant Create summary summary.txt --record receipts.jsonl
ebo app io integration/platform/catalog-copy.ebo '"catalog"' --replay receipts.jsonl
```

Start in a directory with fresh output names. The Ebo continuation returns a Request for the next operation. Only the live host can map each kind and key to a target. This example copies the first heading, Transactions, and records both replies. Replay checks module digests, requests, ordinals and value digests without accessing the original targets. Authenticate the file independently and protect its contents. An interrupted recording may contain a prefix and external effects cannot be rolled back.

A chain has up to 64 nonstreaming requests. Lines is a terminal streaming provider with a recorded end marker. List returns sorted UTF-8 directory names. Bytes returns up to 1 MiB as unsigned integers. Post requires a separate grant for an exact URL and sends UTF-8 plain text. Do not grant it to untrusted code.

## Resume a loan review

A process starts with an Ebo action. A scheduling round advances each yielded journal by one transition. `Ask` waits for a typed observation and preserves an explicit continuation. The loan count comes from an RDF pattern in the program.

```sh
ebo app process start integration/platform/m52.ebo review.log 42
ebo app process schedule integration/platform/m52.ebo 3 review.log
ebo app process inspect integration/platform/m52.ebo review.log
ebo app process reply integration/platform/m52.ebo review.log 1 approved true
```

The approved result contains batch 42 and two loans. Try `cancel` with the current revision instead of replying. Cancellation is terminal. A second journal can join the same schedule by appending its path. Each log advances independently. Recovery replays the entire journal under the pinned module digests and appends one atomic redb record. No live grants survive. Protect journal access because replay checks consistency and the operator supplies observations.

Programs expose `start(input)`, `advance(state)` and `resume(state, answer)`. Use portable JSON values and Bool, Int or String requests. Scheduling is cooperative with up to 4096 slots per invocation. A single step has an 8 MiB checkpoint limit. There is no rollback of external actions.

### Branch journals and retain a live continuation

```sh
p=integration/platform/monitor.ebo
ebo app process start "$p" monitor.log '"catalog"'
ebo app process fulfill "$p" monitor.log 0 --grant Dataset catalog integration/platform/m49.ebo
ebo app process branch "$p" monitor.log 1 alternative.log
ebo app process cancel "$p" monitor.log 1
printf '{"kind":"step","base":1}\n' | ebo app process resident "$p" alternative.log
```

The original is cancelled. The branch finishes with five assertions in three graphs. An Observation request can be fulfilled only at its current revision with a matching read grant. Its logged value and digest support replay without the original file. Grants and target paths are never copied into the event. Protect the journal because observations can contain sensitive data.

Branch verifies the original log and copies an inclusive prefix to a fresh destination. Resident holds the writer lock, links and verifies once, then prints its initial state and consumes JSONL step, inspect, reply or cancel events with a base revision. Each accepted transition is committed before the response. Stale events report an error without advancing. Closing stdin releases the lock. Read failures leave the request pending and a retry can repeat the read.

## Discover an adaptive RDF observation plan

`ebo learn discover integration/platform/m53.ebo cpu --edits < integration/platform/m53.jsonl` evaluates all 256 possible input assignments against an Ebo graph pattern. Each question IRI denotes a specific source fact. Alternatives on a shared topic preserve the paper identity. There are seven positive assignments.

The planner contracts a matrix of single-fact answer changes against outcome classes. Choose `metal`, `xla-cpu`, `cuda` or `tpu` instead of `cpu` to run this part on an explicit backend. Ebo verifies each result with a randomized check that costs far less than another multiplication. The CPU then minimizes expected reads over all adaptive binary question trees and replays the chosen plan on every assignment. Uniform independent inputs and unit costs give 522 reads across 256 cases. A fixed batch needs all eight facts.

Supply one JSON object per edit. Boolean entries establish a value and null withdraws it. A determined result keeps an inclusion-minimal supporting set. Otherwise the planner reports the next question. The third edit reuses the negative answer. The fourth reopens it. This finite profile takes one to eight distinct question IRIs. It assumes every assignment is legal and observes only Boolean membership. It does not authorize acquisition or preserve proof counts.

### Optimize correlated observations with a round budget

`ebo learn discover integration/platform/m53.ebo cpu --rounds 2` asks batches of questions. Under the same uniform inputs, one round costs eight reads on average, two rounds cost 3.5 and eight rounds cost 2.0390625. The search considers every nonempty subset of remaining varying questions, then specializes each continuation to the surviving cases.

`ebo learn discover integration/platform/weighted.ebo cpu --policy 2` supplies a correlated family via `cases()` and prices via `costs()`. Checking authorization costs one. In the three tenths of cases where it succeeds, eligibility costs another two. This averages 1.6 instead of paying nine for the combined result.

Cases carry Boolean answers in question order, a positive integer weight and an observable JSON value. Costs and weights are bounded to one million and there are at most 256 cases and eight questions. The device computes pairwise answer overlap. Equal answers with conflicting outputs yield two distinguishing case indices. The CPU checks the chosen tree and weighted cost against every supplied row. Branch labels encode yes answers by their original bit positions. Unlisted cases have no guarantee.

## Synthesize a finite RDF controller

`ebo learn synthesize integration/platform/m54.ebo cpu '["urn:ledger:addA","urn:ledger:removeA"]'` returns the observation trace `[false,true,false]`. A graph pattern asks whether either loan is present. Four snapshots and four edits are supplied explicitly. The compiler discovers a representation from their full transition and observation tables.

- Partition refinement merges states only when every continuation preserves the visible Boolean. All four ledger states remain distinguishable. The checker verifies every transition through the quotient. The last argument starts at the first declared state.
- At four classes and four instructions, search all 576 state and opcode encodings. Each output tree has a budget of four AND, OR or XOR gates with free inputs and constants. This ledger needs seven gates in total under that cost model. Ebo executes the selected circuit after replaying all 16 transitions. Other sizes or exhausted gate searches use the table.
- A chunk of edits acts on any incoming state. Nine distinct transformations suffice for the ledger, so four fixed-width bits identify a chunk. `append` computes the outgoing message, `decode` applies it. Intermediate traces are outside this summary. Commuting pairs preserve final state only.
- Up to 16 states, 16 actions and 4096 chunk transformations are supported. Exceeding the message limit yields a lower bound. The report does not establish the original implementation or a hardware speedup.

Store the synthesized transition graph as data and ask which edits return to the empty ledger.

```sh
ebo learn synthesize integration/platform/m54.ebo cpu --rdf > controller.ebo
ebo db commit controller.db 0 controller.ebo
ebo db sparql query controller.db 1 integration/platform/controller.rq
```

Choose `metal` for Apple GPUs or `xla-cpu`, `cuda` or `tpu` for JAX execution. The device projects transition incidence onto the discovered classes. A randomized check covers every cell without repeating the product. Synthesis and graph evaluation run on CPU. Requested hardware must be available.

### Recover a controller from reset probes

The [anonymous ledger](https://github.com/lyxsus/ebo/blob/main/integration/platform/anonymous.ebo) exports only `actions()` and `probe(word)`. Each call starts empty, applies zero-based action indices and asks whether any RDF loan exists. Pass action IRIs on the command line.

```sh
ebo learn synthesize integration/platform/anonymous.ebo cpu --learn 4 '["urn:ledger:addA","urn:ledger:addB","urn:ledger:removeA","urn:ledger:removeB"]'
```

Assume deterministic reset behavior with at most `N` reachable states. Refining the observation partition can split it at most `N-1` times. Ebo compares all continuations through that length and explores one prefix per distinct signature. It replays the probe cache and returns access words and a separating suffix per pair. Here 1,109 distinct probes recover four classes and the same seven-gate controller. A false bound can hide behavior beyond the probes. A detected contradiction fails, as does exceeding 65,536 suffixes or probes. `N` ranges from 1 to 16. Learned state IRIs are local labels. Use `--rdf` instead of a word to export the inferred graph.

- `bank` tries subsets of up to eight supplied actions in increasing cardinality. Breadth-first composition finds shortest replacement words with free identity. A search beyond 4,096 transformations reports budget exhaustion.
- `schedules` groups commuting action positions and checks reordered execution from every class. Two stages preserve final state here. Three keep each indexed Boolean reply because the last removal can change the answer.
- `inverse` numbers predecessors per action and target. Keeping the action, target and one extra bit here recovers the prior class. This measures information, without estimating hardware cost.

## Commit an Ebo decision against an RDF revision

Start with one item and its named audit graph. In a fresh directory under the checkout, use a new database path each time.

```sh
ebo db commit stock.db 0 integration/general/stock.ebo
ebo db read stock.db head integration/general/reservations.ebo available '{}'
ebo db write stock.db 1 integration/general/reservations.ebo reserve '{}'
ebo db write stock.db head integration/general/reservations.ebo reserve '{}'
```

Functions receive the pinned dataset and a JSON argument. Reads return a portable value. A write returns `(commit: false, value: reason)` or `(commit: true, value: reply, delete: removals, insert: additions)`. Only the host can publish the two graph deltas. A stale writer fails even when its query returned available. Repeating at the new head reports sold out. The full dataset is loaded per snapshot. The write transaction checks the whole revision and updates touched index entries.

## Watch a bounded RDF history in parallel

`ebo db watch stock.db 1 head integration/general/reservations.ebo reorder 4` pins the ending revision before starting. Each ordinary Ebo function invocation receives the dataset and its revision. Four workers can evaluate four different snapshots concurrently. The host reads one batch at a time, waits for every result and emits ordered JSON lines. Each line includes the revision even when the value stays unchanged. A failed batch emits no partial results. Resume at the next unread revision. The first line of each run has `changed: true`.

This finite replay uses standalone modules and fresh evaluation. For live maintenance of individual joins use `db watch`.

## Reuse bytecode across snapshots

Run `ebo db replay stock.db 1 head integration/general/reservations.ebo forecast`. Each line reports the revision, result and number of newly compiled blocks. Ebo retains instructions for this linked program and creates a fresh evaluation context per revision. It checks every portable result against independent execution through the ordinary evaluator before printing. A previously unseen branch may need new blocks. Built-ins still share their Rust implementations across both paths.

## Compose accelerated joins inside a function

`ebo device compute integration/general/dispatch.ebo totals '[true]' metal` runs two ordinary `contract` expressions. The first sums item occurrences by depot. The second tests membership before summing distinct kinds. Expect `[3,1]` items and `[2,1]` kinds. Try `cpu`, `xla-cpu`, `cuda` or `tpu` with the corresponding runtime installed. XLA targets require the JAX bridge described in the accelerator guide.

The host supplies the device at invocation. It checks aligned binary matrices, verifies each device result with a randomized check that costs far less than another multiplication, then passes the counts to subsequent Ebo expressions. Scope is Natural and Boolean matrix products with at most 2²² cells per matrix and 2²⁷ products. Provenance and explicit reference operations stay on CPU. At least one eligible contraction must execute. Metal shares a buffer session within a call. XLA reuses a process within a call.

## Serve a local inventory application

Try the [one-route Quickstart](quickstart.html#serve-a-greeting) first. In both examples the dataset host handles HTTP and Ebo handles the application logic. In the [standalone protocol example](http-server.html), Ebo also parses the request and assembles the response bytes.

The [reservations module](https://github.com/lyxsus/ebo/blob/main/integration/general/reservations.ebo) exports a list of routes. Run `ebo db serve stock.db integration/general/reservations.ebo 0 TOKEN_FILE` after creating the stock database. Provide a private file with a random bearer token of at least 32 visible ASCII characters. Port zero chooses a free port. Use the printed loopback address.

Send `Authorization: Bearer …` with every request. `GET /stock` returns the current availability and an ETag. To reserve or release the single demonstration unit, POST `{}` as `application/json` to `/reserve` or `/release` with that ETag in `If-Match` and a unique `Idempotency-Key`. A commit or a refusal based on a stale revision returns 412. Retrying the same approved request with the original revision returns the saved receipt. A changed approved proposal under that key returns 409.

This local server trusts the loaded module and the configured bearers. It evaluates and commits one request at a time, after reading its whole body. A stalled upload therefore holds up only its own connection. There is no upload timeout. Successful writes store input, proposed deltas, result and receipt in the same database transaction. Keep the database private. A fresh business refusal consumes its key and saves the response without advancing the RDF revision. Stale and unauthorized requests do not consume keys. The example assumes one item, one borrower and complete input. It has no public deployment or multi-tenant isolation.

### Follow an order through fulfillment

The [warehouse application](https://github.com/lyxsus/ebo/blob/main/integration/general/orders.ebo) adds a three-unit catalog, named supplier graph and irreversible shipment in the example policy. Run from the checkout.

```sh
ebo db commit warehouse.db 0 integration/general/warehouse.ebo
ebo db write warehouse.db 1 integration/general/orders.ebo reserve '{"unit":"kit2"}'
ebo db write warehouse.db 2 integration/general/orders.ebo fulfill '{"unit":"kit2"}'
ebo db replay warehouse.db 1 head integration/general/orders.ebo stock
```

Expect three available units initially. One becomes reserved and then shipped. Two remain available. The HTTP host can serve this same module with `/fulfill` in addition to the three earlier routes. The policy assumes a trusted starting catalog, a closed snapshot and a single operator. It records shipment in RDF only.

## Indexed decisions

On a fresh database, reserve one subject and check its recorded reservations.

```sh
ebo db commit stock.db 0 integration/general/stock.ebo
ebo db decide stock.db 1 s '<urn:stock:unit>' integration/general/reservations.ebo reserve '{}'
ebo db slice stock.db head s '<urn:stock:unit>' integration/general/reservations.ebo occupied '{}'
```

The function sees only matching quads across graphs. Use s, p, o or g with the exact stored term spelling. Empty graph declarations and blank-node scopes require the full dataset. Both delta graphs must stay inside the selected partition. An older base is accepted only if the entire matching set is unchanged. A concurrent change after selection still fails the commit check. Use full reads for cross-partition invariants. Current reads use the index, while historical comparisons and writes may process full snapshots.

## Following committed changes

Run `ebo db follow stock.db 1 10 5000 integration/general/reservations.ebo monitor 0`. The linked handler receives a snapshot, revision and previous JSON state. This example counts occupied observations across up to ten revisions, waiting five seconds for each next revision. Return `(state: next, value: output)` and optionally `stop: true`. Each flushed line includes the next cursor and state. Save both together and resume with the same database history and module. A slow pipe applies backpressure. After interruption replay from the last saved line. Concurrent file access can require retry. Use idempotent downstream handling.

## Keeping bytecode resident

Run `ebo db session stock.db integration/general/reservations.ebo checked` and send one JSON array per line.

```json
["1","shortfall",4]
["head","shortfall",6]
```

Each request supplies a revision string, public handler and argument. The host links once, reads a fresh snapshot and returns the revision, value, count of newly compiled blocks and comparison status. Use `vm` instead of `checked` to skip the independent evaluation. Both are read-only. Close stdin to unload the program. Errors terminate the session. Each line including its terminator must fit in 64 KiB.

## Tiled RDF contractions

[Inspect an automatic dependency plan](parallel.html) to see which definitions can run together. Try the RDF orders example in the Playground and compare its result with the local worker trace.

On a Mac, [serve RDF counts with Metal](http-server.html#serve-rdf-counts-with-metal) to see a checked product inside an async HTTP request. The example counts three requested items and two product types from two orders.

Run `ebo device compute integration/general/dispatch.ebo totals '[true]' metal` or substitute `cpu`, `xla-cpu`, `cuda` or `tpu`. The two products should yield items [3,1] and kinds [2,1]. The XLA targets require JAX with the requested backend. The process stays alive across tiles and products within this call. Shapes repeat through the JIT cache. Each block has at most 256 entries along each axis. Dense host buffers remain bounded at 2²² cells per matrix and 2²⁷ total products per contraction. Partial counts are summed before Boolean projection. The CPU verifies the counts without repeating the product and keeps RDF evidence. The tiles field counts partial products, not hardware dispatches.

## Restricting service routes

The token file can contain one token or the following policy format. Replace both placeholders with independent random secrets of at least 32 visible ASCII characters. Keep the file private and restart to rotate credentials.

```text
ebo-access-v1
[
  {"name":"audit","token":"REPLACE_AUDIT","routes":["GET /shipments"]},
  {"name":"desk","token":"REPLACE_DESK","routes":["GET /stock","POST /reserve"]}
]
```

Use this policy with `integration/general/orders.ebo`. The audit principal can count shipped units while the desk principal can reserve stock. Both see the same underlying database. A stable principal name scopes retry keys across token rotation. Switching from single-token mode changes this scope. Drain pending requests before switching. The server recomputes the proposal against the original revision before matching a saved decision. A changed proposal conflicts. Shipments describe RDF state only. No carrier receives messages.

## Joining query results

Run `ebo apply integration/general/supply.ebo report '[]'`. Two orders match the same kit. The cable has no supplier. The result is 14 at two units per match and ten per missing order. The installed `relations` module preserves occurrences in `pairs` and `without`, while `common` and `delta` use distinct membership. These are nested scans for small complete lists. The `numerics` module supplies length-checked dot products, matrix-vector products and descending-coefficient polynomial evaluation.

## Reusing a partition after edits

After committing stock.db at revision 1, run `ebo db patch stock.db 1 - integration/general/other.ebo`. A slice for `<urn:stock:unit>` at base 1 can now prove freshness from the last touched revision of its subject prefix. Each patch updates stamps for all four permutations in the write transaction. A touched prefix, an old database without stamps or an interrupted tracking history falls back to exact snapshot comparison. This permits remove-and-restore histories. Stamp storage scales with distinct terms ever touched.

## Scheduling keyed actors

Run `ebo app actors integration/general/supply.ebo quote 3 integration/general/mail.json`. The scheduler partitions a finite batch by actor key. Each desk computes charges from the same RDF order graph. Replies [28,17,42] follow input order even when the desks run concurrently. Each message supplies a destination and body. The handler receives the prior state and body and returns a record with state and value. Reuse the final states with a new messages array. Unknown recipients or failed handlers abort the batch without publishing partial results. Use 1–16 workers and at most 65,536 messages. Keep source files fixed during loading. This scheduler has no network delivery or implicit side effects.

## Native scalar executables

Run `ebo device native integration/general/native.ebo ./cost` with a trusted local rustc, then run `./cost`. The scalar example fixes the two counts from the supply join and prints 14. Rebuild if those inputs change. The compiler checks its register proof against source, lowers demanded registers to Rust and tests the resulting executable against the exact interpreter before creating a new output file. Existing paths are never overwritten. This backend covers closed scalar loads, copies, equality, sums and products with checked signed 128-bit intermediates. Graph queries stay in the runtime.

### Compile one function with inputs

Add a function name to compile it alone. The program takes the inputs when it runs, so new inputs need no rebuild.

```sh
ebo device native examples/math/score.ebo ./score score
./score 0.8 3 1 true
printf '0.8 3 1 true\n0.2 40 0 false\n' | ./score -
```

The first run prints 0.6264512254107879, the value the virtual machine gives. With `-` the program reads one row of inputs per line and prints one answer per line. A row that fails prints `error` and the reason, the other rows still run, and the exit status is 1.

Parameters need a `Float64`, `Float32`, `Int` or `Bool` annotation, and the result has one of these types. The body can use arithmetic, comparisons, `&`, `|`, `implies`, `!`, `min`, `max`, `Float32`, `Float64`, `exp`, `log`, `signbit`, both forms of `if`, blocks, constants of the module and calls to other functions that do not call themselves. Anything else is refused with its place in the source. Two refusals are common. Dividing two integers gives an exact fraction, so write `Float64(n) / 10`. Multiplying an integer input by a decimal is exact too, so write `Float64(0.1) * n`.

Before creating the file, the command runs 512 fixed rows through both the virtual machine and the native program. They cover edge values, the numbers written in the function and their neighbours. Every value must have the same bits and every failure the same place, code and message. The receipt counts both. This is a test, not a proof. The one permitted difference is an integer that needs more than 128 bits: the virtual machine continues exactly and the native program stops with C002. `exp` and `log` come from the platform's math library, so compile on the kind of machine that will run the program.

### Run hot functions as machine code

The same functions can run as machine code inside Ebo, without rustc.

```sh
printf '0.8 3 1 true\n0.2 40 0 false\n' | ebo device jit examples/math/score.ebo score
ebo device jit examples/math/score.ebo score --check
```

The first command answers one row per line. The second compares the 512 fixed rows with the virtual machine. Whole numbers take 64 bits here. A row that needs more runs in the virtual machine, so its answer stays exact, and the report on standard error counts such rows.

`ebo inspect vm FILE FUNCTION JSON_ARRAY --jit` lets the virtual machine choose. After 16 calls with the same argument types, a function is compiled for those types. That also covers parameters without an annotation. A function that cannot be compiled keeps running in the virtual machine, and the report gives the reason. When machine code meets a failure, the virtual machine repeats the call and explains it as usual.

`ebo run` and the local services do the same without being asked. A report from `ebo run` lists every type check that passed, so there a function is compiled only if it calls no other function, reads no module definition and has no annotation inside its body. `--reference` keeps the plain evaluator.

To see how much of your code compiles, and what stops the rest:

```sh
ebo device coverage examples
```

The report counts functions that compile as written and functions that would compile under some choice of scalar types.

### Run many rows in one GPU kernel

On a Mac, one Metal kernel can compute a `Float32` function for many rows at once.

```sh
printf '0.8 3 1 true\n0.2 40 0 false\n' | ebo device gpu examples/math/rank.ebo rank
ebo device gpu examples/math/rank.ebo rank --check
```

All rows of the input share one dispatch, up to 4194304 rows. Apple GPUs have no `Float64`, so a function that uses it is refused. `exp`, `log` and floating powers are refused too, because Metal only approximates them.

The kernel marks each row it cannot answer exactly: a whole number beyond 64 bits, a result that is infinite, not a number or below the smallest normal `Float32`, or a failure. The virtual machine computes the marked rows, and the report on standard error counts both kinds. `--check` compares 32768 fixed rows with the virtual machine in one launch. Sums, products and quotients still rely on the GPU rounding them as IEEE arithmetic requires, so run `--check` on the Mac you will use.

### Ship a program as one file

```sh
ebo package build examples/math/score.ebo ./score-app --executable
./score-app score '[0.8,3,1,true]'
./score-app score - --report
```

The file is a copy of the Ebo executable with the program and the sources it imports appended. It needs no installed Ebo, no sources and no compiler, so it can move to another machine of the same platform. On macOS the command signs the copy ad hoc with `codesign`. To distribute it, sign it again with your own identity. It runs the virtual machine and switches hot numeric functions to machine code. The program gets no files, graphs or network. Binary and RDF resources cannot be packaged yet. With `-` it reads one JSON array of arguments per line and `--report` then says what was compiled. A JSON number for a parameter written as `Float64` becomes that type.

## Reusing accelerator sessions

Run `ebo device compute integration/general/dispatch.ebo totals - xla-cpu < integration/general/products.jsonl`. A dash accepts one argument array per line and flushes one response per call. The process retains the linked program, compiled blocks and selected Metal or XLA worker across calls. Replace the target with `metal`, `cuda` or `tpu` on a host with that backend. Ebo verifies every product and resets per-call counters. Device failure stops the stream. Input lines are limited to 1 MiB. EOF releases the session.

## Separating tenant storage and recovering shipment work

In an access-policy entry, set `"database":"north.db"` to pin the principal to an existing database beside the policy file. The host resolves paths at startup and rejects directory components and links escaping that directory. An omitted database uses the command-line database. For isolation give each tenant its own database and keep policy files and database directories under administrator control. The program and decision thread remain shared. Application request threads are capped at 64. Place this loopback service behind an ingress that enforces deadlines, TLS and request limits.

The orders example records shipped units and exposes unacknowledged items through `GET /pending`. Allow a trusted consumer that route and `POST /ack`. Deduplicate by tenant and unit, process the item, then post `{"unit":"kit2"}` with the pending ETag and a new retry key. After an interrupted response, repeat the same request. After a stale revision, read pending again. An acknowledged unit stays shipped. This example assumes one lifetime shipment per unit. It provides retryable work without contacting a carrier.
