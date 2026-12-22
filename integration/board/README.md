# Launch board

Static RDF defines owners, project tasks and prerequisites. The Ebo program reads shapes against that dataset. A separate journal stores closed task IDs. The source graph stays unchanged.

From the checkout root with the Ebo binary on PATH, use a fresh output directory.

```sh
out=$(mktemp -d)
ebo fetch --locked --offline integration/board/main.ebo
ebo test integration/board
ebo doc integration/board/main.ebo --rdf > "$out/interface.ebo"
ebo release integration/board "$out/board.json"
ebo invoke "$out/board.json" workload '[["R1"]]'
ebo state integration/board/main.ebo "$out/state" '{"id":"review","base":0,"event":{"actor":"ada","id":"R1"}}'
ebo state integration/board/main.ebo "$out/state" '{"id":"ship","base":1,"event":{"actor":"bo","id":"S1"}}'
ebo subscribe "$out/state" 0
```

After review, Ada has two points left and Bo has five. Shipping closes Bo’s five points. Try shipping before review in a separate journal. The program rejects the event. `ebo serve integration/board/main.ebo "$out/state" 8181` exposes the same local transitions via GET and POST. The demo assumes trusted callers and a complete fixture. The actor field supplies no authentication. Offline bundle calls receive explicit state. Live state requires the source project and journal.

See [the playground edition](../../examples/scopes/board.ebo) for a single-file workload calculation.
