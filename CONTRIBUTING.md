# Contributing to Ebo

Start with the [playground](https://lyxsus.github.io/ebo/playground.html)
or run `cargo run --locked -- check examples/review.ebo` with stable Rust.
For a bug report, include the smallest public input you can share, the exact
command, expected and observed output, commit, OS and `rustc -Vv`. Remove
credentials and private datasets. For a compiler change, add a regression
case and explain which behavior it protects. Include a rejection case when
changing proof validation.

## Compiler and release checks

From the repository root on Linux or macOS, use stable Rust, Python 3.11+
and a fresh temporary directory. Keep the checkout and toolchain fixed.

```sh
set -e
rustc -Vv
cargo -V
cargo test --locked -p ebo-code -p ebo-kernel
out=$(mktemp -d)
(
  if [ "$(uname -s)" = Darwin ]; then
    export RUSTFLAGS="${RUSTFLAGS:+$RUSTFLAGS }-C link-arg=-Wl,-S"
  fi
  for dir in first second; do
    cargo build --release --locked -p ebo-cli -p ebo-code --bin ebo --bin ebo-verify --target-dir "$out/$dir"
  done
)
python3 scripts/check_release.py "$out/first/release" "$out/second/release"
```

The macOS flag omits debug information at link time for these release
checks. On Apple silicon with Rust 1.97.1 and Apple ld 1267, default
builds in different directories produced identical scalar proofs but
different Mach-O UUIDs and signature bytes. Passing `-Wl,-S` kept the
UUID and signing enabled and made the files match. The subshell limits
the flag to the release comparison. Debug builds retain their symbols.

Both compilers must emit identical bytes for [the scalar example](examples/logic/scalar.ebo).
Each verifier must return true and reject a modified integer instruction
with the original proof. Compare the logged SHA-256 digests for each binary.
This checks repeatability on one host. It does not establish reproducibility
across machines, toolchains or operating systems. The [workflow](.github/workflows/compiler.yml)
does not publish binaries. Include the commit and workflow link in release notes.

## License

Original Ebo code and accompanying documentation are distributed under
the [MIT License](LICENSE). Third-party dependencies and assets retain
their respective licenses. Only submit material you have the right to
contribute under these terms.
