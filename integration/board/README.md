# Launch board

Static RDF defines owners, project tasks and prerequisites. The Ebo program reads shapes against that dataset. A separate journal stores closed task IDs. The source graph stays unchanged.

From the checkout root with the Ebo binary on PATH, use a fresh output directory.

```sh
out=$(mktemp -d)
ebo package fetch --locked --offline integration/board/main.ebo
ebo test integration/board
ebo doc integration/board/main.ebo --rdf > "$out/interface.ebo"
ebo package release integration/board "$out/board.json"
ebo package invoke "$out/board.json" workload '[["R1"]]'
ebo app state integration/board/main.ebo "$out/state" '{"id":"review","base":0,"event":{"actor":"ada","id":"R1"}}'
ebo app state integration/board/main.ebo "$out/state" '{"id":"ship","base":1,"event":{"actor":"bo","id":"S1"}}'
ebo app subscribe "$out/state" 0
```

After review, Ada has two points left and Bo has five. Shipping closes Bo’s five points. Try shipping before review in a separate journal. The program rejects the event. `ebo app serve integration/board/main.ebo "$out/state" 8181` exposes the same local transitions via GET and POST. The demo assumes trusted callers and a complete fixture. The actor field supplies no authentication. Offline bundle calls receive explicit state. Live state requires the source project and journal.

See [the playground edition](../../examples/scopes/board.ebo) for a single-file workload calculation.

## Distribute a board and sync edits

Build the standalone runner on the host and for WASI Preview 1. Both read a checked release on stdin. The WASI example uses Node 24 and needs the Rust target installed.

```sh
out=$(mktemp -d)
ebo package release integration/board "$out/board.json"
cargo build --locked -p ebo-runtime --bin ebo-runner
cargo build --locked -p ebo-runtime --bin ebo-runner --target wasm32-wasip1
target/debug/ebo-runner cards '[]' < "$out/board.json" > "$out/native"
node integration/board/wasi.mjs target/wasm32-wasip1/debug/ebo-runner.wasm cards '[]' < "$out/board.json" > "$out/wasi"
diff "$out/native" "$out/wasi"
ebo package publish integration/board "$out/registry"
ebo package fetch --registry "$out/registry" --locked --offline integration/board-consumer/main.ebo
ebo run --locked --offline --select afterReview integration/board-consumer/main.ebo
```

The separate consumer imports `workload` from `packages::board`. After R1 closes, Ada has two points left and Bo has five.

Both runners link embedded sources, recompute the digest and RDF interface of a release and evaluate offline. Source bundles also work. A digest alone does not authenticate a publisher. Local publication installs the manifest and reachable Ebo modules under `board/1.0.0` for `ebo package fetch --registry`. It requires a self-contained project with main.ebo, passing tests and a fresh version.

Run `ebo app serve integration/board/main.ebo "$out/journal" 8080 --users "$out/users.json"` with a private JSON object mapping independently generated random bearer tokens of at least 32 characters to board logins. Keep this file outside the published tree. All users can read the board. Supply `Authorization: Bearer TOKEN` on every request. Use a fresh journal for authenticated serving and restrict filesystem access. Reopening an authenticated journal for serving or edits requires the users file. The loopback server trusts the local operator.

POST `{"id":"close","base":0,"event":{"id":"R1"}}` as Ada with JSON content type. The server adds the actor and scopes retries to that actor. Bo can then submit S1 at base 1 with his own close ID. A client-supplied actor fails. GET `/?from=1` returns up to 128 receipts starting at revision 1. Continue at the last revision plus one. The client can preserve selection by task ID while refreshing after a conflict.

Editors can request `textDocument/foldingRange` for multiline syntax in open Ebo files.
