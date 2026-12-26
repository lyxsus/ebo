# Ebo in three minutes

These examples use the same Ebo CLI you build from the repository root:

```sh
cargo build --locked -p ebo-cli
ebo=$PWD/target/debug/ebo
```

## Hello, world!

[hello.ebo](hello.ebo) needs only one binding:

```ebo
result = "Hello, world!".
```

Run it from the repository root:

```sh
$ebo run --checked --select result examples/quickstart/hello.ebo
# result = "Hello, world!"
```

The CLI displays the selected result. This is not an unrestricted `print` effect.

## Read and write a text file

[copy.ebo](copy.ebo) requests a text file and creates another containing the same text. The program names logical keys; the host grants access to exact file paths.

```sh
tmp=$(mktemp -d)
printf 'Hello, files!\n' > "$tmp/input.txt"
$ebo app io examples/quickstart/copy.ebo '"input"' \
  --grant Read input "$tmp/input.txt" \
  --grant Create output "$tmp/output.txt"
cat "$tmp/output.txt"
# Hello, files!
```

`io` prints receipts as JSON lines. `Create` refuses to overwrite an existing file; use a fresh output path each time. This example copies UTF-8 text, not arbitrary binary data. See the [typed providers guide](../../website/guides/execution.md#read-a-catalog-through-typed-providers) for the supported effects and bounds.

## A minimal HTTP server

[server.ebo](server.ebo) declares one route:

```ebo
pub hello(data, request) = "Hello, world!".
pub routes() = [(method: "GET", path: "/hello", handler: "hello")].
```

The native CLI hosts the HTTP listener and dispatches requests to Ebo functions. This host uses a database snapshot, even though the handler ignores it. [server-data.ebo](server-data.ebo) contains no assertions.

```sh
tmp=$(mktemp -d)
$ebo db commit "$tmp/hello.db" 0 examples/quickstart/server-data.ebo
(umask 077; openssl rand -hex 32 > "$tmp/token.txt")
printf 'Token file: %s\n' "$tmp/token.txt"
$ebo db serve "$tmp/hello.db" examples/quickstart/server.ebo 0 "$tmp/token.txt"
```

Port `0` selects a free port. The process prints a loopback URL and stays running. In a second terminal, replace `URL` and `TOKEN_FILE` with the two paths printed above:

```sh
curl --noproxy '*' -H "Authorization: Bearer $(cat TOKEN_FILE)" URL/hello
# {"revision":1,"value":"Hello, world!"}
```

Stop the server with Ctrl-C in the first terminal. This is a local JSON application server, not a public-facing web framework; the Rust host owns the socket, authentication and serialization. See the [application service guide](../../website/guides/execution.md#serve-a-local-inventory-application) for routes, state changes and limitations.

## Implement HTTP in Ebo

The [HTTP protocol example](../../docs/http-server.md) runs a different server. Start it with `cargo run --locked -p ebo-cli --bin ebo-http -- 8080 2`. Ebo reads byte chunks, parses requests and constructs replies. The TCP host supplies the sockets. Try GET / and HEAD /health on loopback. This example closes each connection after one exchange and has no database or authentication.
