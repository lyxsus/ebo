# ebo-http consumer

[lib.ebo](lib.ebo) re-exports `ebo-http` 0.1.0 for local compatibility. The implementation and API guide live in [ebo-registry](../../../ebo-registry/packages/ebo-http/README.md). For the installed version, open `ebo-http/0.1.0/README.md` in the standalone registry.

From Ebo's root, run `ebo package fetch --locked --offline packages/http/lib.ebo` with `EBO_REGISTRY` set. In another application, use `ebo add http --source pkg:ebo-http --version '^0.1.0'` and import `packages::http`.

## Local qualification

The package test installs a fresh locked consumer from the local registry.
The Ebo consumer builds the requests. The [Ebo policy](qualification/policy.ebo)
checks the recorded requests, response bytes, repeated headers, connection
reuse and the replay schedule. A separate [native test host](qualification/src)
starts an ephemeral IPv4 loopback server, records sockets, enforces resource
limits and invokes the CLI or compiler. It has no dependency on the CLI under
test. The package has no runtime dependency on the host.

From the Ebo root, with a built CLI and the host dependencies cached, run

```sh
ebo test packages/http/tests.ebo
ebo test packages/http/qualification/policy.ebo
work=$(mktemp -d)
manifest=packages/http/qualification/Cargo.toml
cargo run --locked --offline --manifest-path "$manifest" -- package \
    --binary target/release/ebo --out "$work/package"
```

Use a fresh directory for each output. The default registry is the sibling
`ebo-registry/registry` directory. Set `EBO_REGISTRY` to use another local
installation. The test requires 44 GiB of free disk and serves synthetic
requests only. The first run without a network grant must fail locally, as
must all four malformed requests. The granted run tests a 256 KiB upload,
2 MiB response, JSON and HTTP error handling, and 24 requests on one socket.
The final probe must refuse a body over 64 MiB. `--skip-oversized` leaves
that control unqualified. `--legacy-header-duplication` checks a known older
build against the historical duplicate-header and unpooled-connection behavior.

## Native transport replay

The replay builds two small harnesses with rustc and existing compatible
release artifacts, then uses the same loopback fixture for both. The timed
region excludes the CLI and the Ebo policy. Use the same workspace and compiler
that produced the rlibs. Select one file explicitly if a glob matches more than
one runtime or ureq artifact. The deps directory also needs a single compatible
rlib for each of ebo_binary, serde, serde_json and url for the current grants
modules. In addition to the disk floor, the replay reserves 450 MiB for its
isolated builds.

```sh
cargo run --locked --offline --manifest-path "$manifest" -- replay \
    --runtime target/release/deps/libebo_runtime-*.rlib \
    --ureq target/release/deps/libureq-*.rlib \
    --binary target/release/ebo --out "$work/replay"
```

The default baseline is `2252ab741d83a6a52cc69d92ddcb52b7143ac894`.
Use `--baseline-rev` only for a trusted revision exposing the same historical
transport interface and defect. Each of four baseline/current/current/baseline
blocks checks the response body, header multiplicity, mark order and accepted
socket count. The two commands write separate `aggregate.json` receipts and
leave [the historical receipt](qualification/result.json) unchanged.
