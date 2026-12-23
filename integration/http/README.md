# Count items in RDF orders over HTTP

One depot needs two kits and one cable. Should the response say two or three?
The answer depends on what you count. The example returns both counts from
one RDF graph. It runs locally on a Metal-capable Mac.

Start at the Ebo repository root. In one terminal, build the embedded
program and serve four connections on loopback.

```sh
cargo run --locked -p ebo-cli --bin ebo-http -- --async --metal 8080 4
```

After the address appears, use another terminal.

```sh
curl --noproxy '*' -i http://127.0.0.1:8080/depot/a
curl --noproxy '*' -i http://127.0.0.1:8080/depot/b
curl --noproxy '*' -i http://127.0.0.1:8080/depot/c
curl --noproxy '*' -i http://127.0.0.1:8080/health
```

The first request can take a few seconds while Metal initializes.

```json
{"checked":true,"contractions":2,"device":"metal","result":{"depot":"a","items":3,"kinds":2},"tiles":2}
```

Depot B returns one item and one kind. Depot C returns 400. Health returns
200 and `ok`. A HEAD request runs the same checks and returns only headers.
Omit `--metal` for the original server, where the depot paths return 404.

## Follow the data

1. [server.ebo](server.ebo) frames and parses the bytes.
   [depot-server.ebo](depot-server.ebo) checks the requested key and retains
   it with the HEAD flag while the connection waits. Clients cannot supply
   source code, function names, file paths or device choices.
2. [depot.ebo](depot.ebo) selects the depot and builds two keyed matrices
   from RDF on the CPU. Row A is `[1,1,0]` over orders. The orders have
   product rows `[1,1]`, `[1,0]` and `[0,1]` over kit and cable.
3. The worker runs two checked products on Metal. Natural counts give
   `[2,1]`. Boolean membership gives `[true,true]`. Ebo sums the rows on
   the CPU. Each distinct order–product edge counts once. Repeating an
   identical RDF assertion does not add a unit.
4. The runtime verifies both products with a randomized check
   that costs far less than another multiplication. Ebo also
   queries the RDF graph independently, counting order–product pairs before
   and after projecting away the order. Only agreement yields a checked 200.
   The server serializes the result in Ebo.

## Check each path

```sh
cargo build --locked -p ebo-cli --bin ebo
target/debug/ebo apply integration/http/depot.ebo reference '["a"]'
target/debug/ebo device compute integration/http/depot.ebo answer '["a"]' metal
target/debug/ebo test integration/http/server.ebo
target/debug/ebo test integration/http/depot.ebo
target/debug/ebo test integration/http/depot-server.ebo
cargo test --locked -p ebo-cli --bin ebo-http --test http_transport
cargo test --locked -p ebo-cli --bin ebo-http --test http_transport metal -- --ignored --nocapture --test-threads=1
```

The last command requires Metal and loopback sockets. One test starts the
shipping binary and compares both HTTP responses to the standalone RDF
query. The other uses a test-only gate in the same reactor after the first
real Metal tile. While the second product is pending it checks health,
busy and invalid responses and verifies that the first socket has no reply.
It releases the worker and checks both results. This proves the reactor
can progress with work outstanding. It measures neither kernel overlap
nor throughput.

## Boundaries

The [worker](../../crates/ebo-cli/src/bin/ebo-http/jobs.rs) admits one
job at a time. A second submission gets 503. The response deadline is
15 seconds including cold device startup. A timeout returns 504, discards
the private reply and leaves the slot occupied until the worker finishes.
Timeout does not cancel submitted GPU work. A device failure returns 503.
There is no CPU fallback. An independent RDF mismatch returns 500.
An unresponsive worker can keep the compute route unavailable. Health
runs on the reactor, as do parsing and the tiny final reference query.

The [transport limits](../../docs/http-server.md#limits) still apply.
This is a local example with a fixed graph and no authentication.
