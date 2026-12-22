# Quickstart

Run a one-line program here, then use the native CLI to copy a text file and serve a greeting. The browser keeps files in memory. Only the local commands below touch your disk or open a socket.

## Say hello

Choose **Run**. Change the name in the string and run it again.

```ebo checked none result
result = "Hello, world!".
```

The period ends the definition. The viewer displays the value bound to `result`. On your machine, start at the root of a [local checkout](install.html#build-the-command-line-tool) in a Unix shell. Build the CLI once and run the same [hello.ebo](https://github.com/lyxsus/ebo/blob/main/examples/quickstart/hello.ebo) file.

```sh
cargo build --locked -p ebo-cli
target/debug/ebo run --checked --select result examples/quickstart/hello.ebo
```

Expect `result = "Hello, world!"`. The CLI prints the binding selected with `--select`.

## Copy a file

[copy.ebo](https://github.com/lyxsus/ebo/blob/main/examples/quickstart/copy.ebo) asks to read `input`. When the text arrives, it asks to create `output`. Each grant pairs a key with one operation and one path. Run this block in the same checkout.

```sh
tmp=$(mktemp -d)
printf 'Hello, files!\n' > "$tmp/input.txt"
target/debug/ebo io examples/quickstart/copy.ebo '"input"' \
  --grant Read input "$tmp/input.txt" \
  --grant Create output "$tmp/output.txt"
cat "$tmp/output.txt"
```

After the JSON receipts, look for `Hello, files!`. The extra quotes around `input` pass a JSON string through the shell. Try the `io` command again with the same paths. The host refuses to overwrite the file. [Inspect the read request in the playground](playground.html#quickstart/copy.ebo) without accessing your disk.

## Serve a greeting

[server.ebo](https://github.com/lyxsus/ebo/blob/main/examples/quickstart/server.ebo) exposes a handler for `GET /hello`. The dataset host authenticates requests and gives the handler a pinned graph. This example starts with an [empty named graph](https://github.com/lyxsus/ebo/blob/main/examples/quickstart/server-data.ebo) because the greeting needs no facts.

In one terminal, create a scratch database and a private token file. Port 0 asks the OS for an available port.

```sh
tmp=$(mktemp -d)
target/debug/ebo db commit "$tmp/hello.db" 0 examples/quickstart/server-data.ebo
(umask 077; openssl rand -hex 32 > "$tmp/token.txt")
printf 'Token file: %s\n' "$tmp/token.txt"
target/debug/ebo dataset serve "$tmp/hello.db" examples/quickstart/server.ebo 0 "$tmp/token.txt"
```

In a second terminal, replace `TOKEN_FILE` with the printed path and `URL` with the loopback URL including its port.

```sh
curl --noproxy '*' -H "Authorization: Bearer $(cat TOKEN_FILE)" URL/hello
```

```output
{"revision":1,"value":"Hello, world!"}
```

The host adds the revision. The [handler](playground.html#quickstart/server.ebo) supplies the greeting. Stop the host with **Ctrl-C** in the first terminal.

## Choose your next example

- [Serve inventory from a changing dataset](execution.html#serve-a-local-inventory-application) with the same authenticated `ebo dataset serve` command.
- [Implement HTTP in Ebo](http-server.html) with the separate `ebo-http` executable. It handles one bodyless GET or HEAD per connection. Start with the sequential default or [serve concurrent clients](http-server.html#serve-connections-concurrently) using `--async`. Ebo reads request bytes and builds the response. This local prototype has no authentication.
- [Query DBpedia](dbpedia.html) as a client, keep a tiny RDF snapshot and query it locally.
