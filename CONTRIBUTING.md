# Contributing to Ebo

Start with the [playground](https://lyxsus.github.io/ebo/playground.html)
or run `cargo run --locked -- check examples/review.ebo` with Rust 1.97 or newer.
For a bug report, include the smallest public input you can share, the exact
command, expected and observed output, commit, OS and `rustc -Vv`. Remove
credentials and private datasets. For a compiler change, add a regression
case and explain which behavior it protects. Include a rejection case when
changing proof validation.

## Ebo code style

- Name module test files `<module>.tests.ebo`. For example, use
  `dse-fobie-schema-patch.tests.ebo` for `dse-fobie-schema-patch.ebo`.
- Reserve spread imports for preludes such as `...std::prelude.` and
  `...std::rdf::prelude.`. For other modules, import only the names you use,
  for example `{ format, join } = std::text.`.

## Versions and releases

The Ebo workspace's [workspace.package] version in `Cargo.toml` is the single
source of the language and native distribution version. Every workspace crate
inherits it. `ebo --version` and `ebo -V` report the compiled package version;
the website and browser build derive it from the same Cargo workspace metadata.
The separate Python grammar tooling and editor extensions keep their own versions.

Use semantic versioning during 0.x development: bump patch for compatible fixes,
minor for new capabilities or breaking draft-language changes, and document the
compatibility impact. Prereleases may use `-alpha.N`, `-beta.N` or `-rc.N`.
A version in the manifest is not itself a released distribution. After the release
checks succeed, a deliberately created immutable Git tag `v<VERSION>` must match
the workspace version and an official release may attach the tested artifacts.
An untagged website build is labelled development; it records the source commit
in `version.json`. Do not retag or present an unverified build as a release.

## Package native tools

The manual [Native distributions workflow](.github/workflows/installers.yml)
targets Linux and macOS. It has read-only repository access.
The locked default CLI dependencies require at least Rust 1.97.0. The workflow
uses Rust 1.97.1. To match it locally, use a Git checkout, rustup, tar and a C compiler
available as `cc`. On macOS, install the command line developer tools.
On GNU/Linux, include a linker, development headers and GNU binutils
for `readelf` and `nm`.
Run at the repository root and choose a new output directory for each attempt.

```sh
rustup toolchain install 1.97.1 --profile minimal --no-self-update
export RUSTUP_TOOLCHAIN=1.97.1
cargo test --locked --manifest-path scripts/native/Cargo.toml
sh scripts/build_native.sh
sh scripts/native.sh package --check-paths --out target/native
sh scripts/native.sh check target/native
```

The [host tool](scripts/native) builds independently so a fresh runner can
verify an archive without the compiler checkout. The [candidate build](scripts/build_native.sh) uses
ThinLTO, one codegen unit and remapped paths. Review any existing `RUSTFLAGS`
and `CARGO_ENCODED_RUSTFLAGS` and use a shell where both are unset.
The packaging check rejects known local path prefixes in the CLI
and shared library. For a custom Cargo target directory, pass its native
`release` subdirectory via `--build`. Build for the host reported by `rustc -vV`.

The packager stages the platform installer in a temporary directory, adds
`LICENSE` and `version.json`, then [checks and unpacks the archive](website/guides/install.md#install-a-native-archive).
It creates a starter project away from the checkout, links the [C example](integration/general/embed.c)
against the extracted library and runs the cart and README checks with the
extracted CLI. The [installed CLI checks](scripts/check_installed.ebo) validate
the version, starter, greeting, review witnesses, graph rebuild and CPU training
results. Run `ebo test scripts/check_installed.ebo` for the fixture controls.
Only a passing archive and its SHA-256 file reach the output directory.

The workflow downloads each bundle on a fresh runner for the same OS and
architecture. Only the verifier, packaging helpers and installation guide are
checked out there. The verifier checks the digest, archive contents, target and
clean workflow revision before running the guide in a temporary home. It moves
the installation, compares the five file hashes and permissions with the archive
and checks both version flags for exact output and empty standard error.
It runs the starter with only the extracted tools on the search path
and calls the shared library directly. To repeat the revision check locally,
pass `--revision "$(git rev-parse HEAD)"` to `sh scripts/native.sh check target/native` for a
clean build.

Use the [native release checklist](docs/native-release.md) to record the
exact inputs and verify the archives against independent SHA-256 values.

Local and branch builds include `-dev.<revision>` in the name and `.dirty`
for a modified checkout. The revision describes the packaging checkout.
Build from the same clean revision before evaluating a candidate, since an
older binary can report the same version. A tag dispatch also checks the
workspace version, checkout commit, tag and working tree. Check the artifact
on each target platform before considering publication.

## Compiler and release checks

From the repository root on Linux or macOS, use Rust 1.97 or newer and a
fresh temporary directory. Keep the checkout and toolchain fixed.

```sh
set -e
rustc -Vv
cargo -V
cargo test --locked -p ebo-code -p ebo-kernel
cargo test --locked -p ebo-code --example check_release
out=$(mktemp -d)
(
  if [ "$(uname -s)" = Darwin ]; then
    export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-C link-arg=-Wl,-S"
  fi
  for dir in first second; do
    RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }--remap-path-prefix=$out/$dir=/ebo-target" \
      cargo build --release --locked -p ebo-cli --bin ebo --bin ebo-verify --target-dir "$out/$dir"
  done
)
cargo run --locked -p ebo-code --example check_release -- "$out/first/release" "$out/second/release"
```

Cranelift, which runs [hot functions as machine code](website/guides/execution.md#run-hot-functions-as-machine-code),
includes generated source from the target directory, and its panic messages
carry that path. `--remap-path-prefix` gives both builds the same one.

The macOS flag omits debug information at link time for these release
checks. On Apple silicon with Rust 1.97.1 and Apple ld 1267, default
builds in different directories produced identical scalar proofs but
different Mach-O UUIDs and signature bytes. Passing `-Wl,-S` kept the
UUID and signing enabled and made the files match. The subshell limits
the flag to the release comparison. Debug builds retain their symbols.

Cargo builds the [release checker](crates/ebo-code/examples/check_release.rs)
separately so neither candidate compiler runs the comparison itself.
Both compilers must emit identical bytes for [the scalar example](examples/logic/scalar.ebo).
Each verifier must return true and reject a modified integer instruction
with the original proof. The checker logs and compares each binary's SHA-256 digest.
This checks repeatability on one host. It does not establish reproducibility
across machines, toolchains or operating systems. The [workflow](.github/workflows/compiler.yml)
does not publish binaries. Include the commit and workflow link in release notes.

## Check the frontend against the grammar

Run from this repository with Python 3.12 and uv.

```sh
uv run --locked python grammar.py examples/data.ebo --start dataset
uv run --locked python grammar.py examples/review.ebo --tree
echo 'solve((?x in Int) & (?x ^ 2 == 9))' | uv run --locked python grammar.py --start expression --tree -
uv run --locked python -m unittest -v
cargo test --workspace --locked
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo build --locked
uv run --locked python compare_parsers.py target/debug/ebo
```

[ebo.lark](ebo.lark) is the machine-readable grammar. [grammar.py](grammar.py)
builds a strict LALR parser with a shared lexer and checks the restrictions on
binders described in [the language tour](docs/language.md#expressions-and-types). Import `parse(source, start="program")` to obtain a tree.
Use [test_grammar.py](test_grammar.py) and [syntax-cases.tsv](syntax-cases.tsv)
to reproduce the syntax checks. The comparison script runs every distinct
source and entry point seen by the reference tests through the Rust CLI.
It checks acceptance and verifies that formatting every accepted input keeps
the reference tree and reaches a stable result in one pass. Rust tests also
exercise precedence, exact text round trips, recovery, diagnostics and cache invalidation.

## Compare against the reference

The [conformance suite](conformance/README.md) includes a test-only Python
model of the [first program](docs/language.md#first-program). It reads a fixed host-provided dependency and prints
the projected keys and Bo's full witness paths as JSON. Its dependencies are
optional. Run these commands from the Ebo checkout.

```sh
cargo build --locked
cargo build --locked --release
sh conformance/process/compiler.sh target/debug/ebo target/debug/ebo-verify
uv run --locked --group conformance python -m conformance.request
uv run --locked --group conformance python -m conformance.compare_datasets target/debug/ebo
uv run --locked --group conformance python -m conformance.compare_evaluator target/debug/ebo
sh conformance/process/modules.sh target/debug/ebo
uv run --locked --group conformance python -m conformance.compare_reasoning target/debug/ebo
uv run --locked python -m conformance.compare_solving target/debug/ebo
uv run --locked --group conformance python -m conformance.compare_exchange target/debug/ebo
sh conformance/process/planning.sh target/debug/ebo
uv run --locked python -m conformance.compare_neural target/debug/ebo
uv run --locked --group conformance python -m conformance.compare_interactive target/debug/ebo
uv run --locked --group conformance python -m conformance.compare_discovery target/debug/ebo
uv run --locked --group conformance python -m conformance.compare_live target/debug/ebo
uv run --locked --group conformance python -m conformance.compare_execution target/release/ebo
sh conformance/process/representation.sh target/release/ebo
uv run --locked --group conformance python -m conformance.compare_distributed target/release/ebo
uv run --locked --group conformance python -m conformance.compare_device target/release/ebo
EBO_BIN=target/debug/ebo sh conformance/finite/check.sh
uv run --locked --group conformance --group parity python -m unittest discover -s conformance -p 'check_*.py'
```

Compare the [expected bindings](conformance/review.tsv) with the
[Rust build contract](docs/foundations.md). The [discovery study](docs/discovery.md)
explores which connections and summaries the compiler can derive.

## License

Original Ebo code and accompanying documentation are distributed under
the [MIT + NO CLAUDE License (MITNC-1.0)](LICENSE), a source-available license.
See Section 2(c) for the terms applicable to independent users. As a separate
contribution policy, do not use Claude to read, analyze, generate, review, or
modify contributions to Ebo. Third-party dependencies and assets retain their
respective licenses.
Only submit material you have the right to contribute under these terms.
