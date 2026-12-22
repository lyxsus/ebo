# A loopback HTTP/1.1 server in Ebo

[server.ebo](../integration/http/server.ebo) implements a small HTTP profile.
Its `start()` returns a read action with an empty buffer. Each
`step(buffer, event, chunk)` accepts a byte chunk, EOF or timeout and returns
a read action with the new buffer, a write-and-close action with the entire
reply, or a close action. Ebo frames requests, validates headers, routes
paths and writes the status line, headers and UTF-8 body. Content-Length
counts encoded bytes, including the trailing newline when present.

The [ebo-http executable](../crates/ebo-cli/src/bin/ebo-http.rs) embeds this
one source at build time. It evaluates the actions offline and supplies TCP
accept, read, write and close. It grants no source imports, file access or
outbound connections to the program. This route does not use tiny_http.
Rebuild after editing the Ebo source.

## Try two requests

From the Ebo repository root, run the following in one terminal.

```sh
cargo run --locked -p ebo-cli --bin ebo-http -- 8080 2
```

After it prints `127.0.0.1:8080`, run these in another terminal.

```sh
curl --noproxy '*' -i http://127.0.0.1:8080/
curl --noproxy '*' -I http://127.0.0.1:8080/health
```

Expect `Hello from Ebo!` and then a 200 response with Content-Length 3
and no body. The listener exits after two connections. Port 0 lets the OS
choose. The connection count defaults to one and accepts 1 through 64.

## Limits

This prototype serves one exchange per connection, sequentially, on IPv4
loopback only. It has no TLS or authentication. Any local client can
consume the connection budget. Keep it out of production.

* GET and HEAD support `/` and `/health`. Other supported path spellings
  return 404. Other well-framed methods return 405 with an Allow header.
  Paths accept ASCII letters, digits, slash, dot, underscore, tilde and
  hyphen. Query strings, escapes and absolute URLs are outside this subset.
* Require HTTP/1.1, CRLF, ASCII headers and a single Host field containing
  a simple hostname with an optional decimal port. An optional single
  Content-Length must be zero. Reject malformed requests, unsupported
  framing, Expect, Upgrade, Trailer and extra buffered bytes with 400.
  No request bodies, chunked encoding, pipelining or keep-alive.
* The request cap is 4,096 bytes including the final blank line, with up
  to 32 header fields. Exceeding either returns 431. A partial request at
  EOF returns 400. Empty EOF closes silently. A three-second read deadline
  yields 408. A disconnected peer may never receive a reply.
* The host limits transport input and output to 8 KiB each, applies a
  one-second socket write timeout and exits on 30 seconds of listener
  inactivity. After shutting down output it discards up to 64 KiB of
  queued input without waiting. Unbounded or continuing input can still
  cause a TCP reset.

## Verify

```sh
cargo run --locked -- test integration/http/server.ebo
cargo test --locked -p ebo-cli --test http_transport
```

The [raw TCP tests](../crates/ebo-cli/tests/http_transport.rs) launch the
binary on assigned loopback ports and exercise split delimiters, exact
response bytes, malformed input, size limits, EOF, timeouts and isolation
between connections.
