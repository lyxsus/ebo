# Native release checklist

Use one record per candidate. Keep development builds separate from release
artifacts, even when they report the same version. The [manual workflow](../.github/workflows/installers.yml)
creates test bundles. Publication is a separate decision.

## Compatibility

| Target | Qualification |
| --- | --- |
| `aarch64-apple-darwin` | Required clean macOS run on Apple silicon |
| `x86_64-unknown-linux-gnu` | Required clean GNU/Linux run on x86-64 |
| `aarch64-unknown-linux-gnu`, `x86_64-apple-darwin` | Check separately before offering a binary for that target |

Record the actual OS version and processor of each runner. A passing container
test covers its userspace and architecture. It gives no minimum OS or glibc
version guarantee. On macOS distinguish the installer's ad hoc signature from
Developer ID signing, notarization and launching a quarantined download.

## GNU/Linux library checks

For each supported processor, record the native runner, kernel, glibc, linker
and Rust versions. A cross-compiled or emulated fixture cannot qualify a
native Ebo installation. Build on the intended baseline and run the actual
archive on every runtime for which compatibility is claimed.

Strict packaging runs `readelf -dW` on the CLI and library. It requires
dynamic dependencies and rejects RPATH, RUNPATH and paths in NEEDED or SONAME.
The separate C test host intentionally uses `$ORIGIN/../lib`. The packager
records defined dynamic exports with `nm` and requires `ebo_call_v1` and
`ebo_free_v1`. Review additional exports and system libraries for changes.

Check required and weak versioned symbols in both files with
`readelf --version-info`. Treat loader warnings as a failed compatibility
check even if the version command exits successfully. Run both version
flags, the starter, review and C host on the proposed minimum glibc.
Keep the raw package and the remapped build results separate.

## macOS library checks

Run `cargo test --locked --manifest-path scripts/native/Cargo.toml paths` for a small path and relocation
test. It builds temporary Rust fixtures, checks the generated panic location
and compares the CLI and library bytes across two directories. The negative
control strips debug information while retaining absolute source locations.
The full candidate still needs its own repeatability comparison.

For a native distribution, the Cargo build script sets the library ID to
`@rpath/libebo_ffi.dylib` at link time. Changing the ID only during installation
can leave different UUIDs, layout and signature bytes. The package check
verifies the ID before installation and again after extraction. Check that
`nm -gUj` includes both `_ebo_call_v1` and `_ebo_free_v1`. Only the functions
in `include/ebo.h` form the public C contract. Record additional exports
separately. Link a host with `-Wl,-rpath,@loader_path/../lib`, move the prefix,
and check it without any DYLD overrides.

Check two clean builds using the same paths policy, toolchain, SDK and signing
settings. Record both raw and installed hashes. Review any mismatch before
publishing. The path scan covers known home, checkout, Cargo, rustup, sysroot,
runner and output roots, including resolved aliases. It detects literal path
prefixes ending in slash, NUL or end of file. It cannot rule out arbitrary
private strings. Apple ld's `-S` removes debug map entries. Rust source names
in read-only data require the separate compiler remapping step.

## Freeze the inputs

- [ ] Choose a clean source revision after the active runtime, event and proof
  changes have been reconciled. Verify that every required new crate, script
  and example is present in the checkout. Record the full commit, workspace
  version and SHA-256 of `Cargo.lock`, `LICENSE` and `include/ebo.h`.
- [ ] Record `rustc -Vv`, `cargo -V`, `cc --version`, `uname -sm`, OS version
  and build flags. Locked Cranelift and Wasmtime dependencies declare a
  Rust 1.97.0 minimum. Use 1.97.1 for the native workflow.
- [ ] On each required host, use a clean checkout and an empty dependency
  cache with no private repositories or credentials. Run the
  [packaging commands](../CONTRIBUTING.md#package-native-tools). Record the
  workflow run, test outputs and both artifact filenames.
- [ ] Check the installed version, greeting, seven reviewer pairs, graph
  reconstruction and CPU checkpoint restoration. Check the two starter tests,
  answer 49 and C result 42 after relocation. Repeat the installation on a
  fresh runner without the build tree. Keep evidence from the same revision.

## Verify before executing

Use the verifier from a trusted checkout with Rust 1.97.1. Put one archive
and its checksum in `bundle`. Set `TARGET` to a triple above and obtain
`REVISION` and `SHA256` independently from the candidate record.

```sh
sh scripts/native.sh check bundle --inspect-target "$TARGET" \
  --revision "$REVISION" --sha256 "$SHA256"
```

This checks the exact filename, checksum, file set, executable permissions,
binary architecture, metadata and clean revision without running the tools.
For a development build omit `--revision` and inspect the reported revision
and dirty state. Only the clean check counts toward release.

On the matching host, omit `--inspect-target` to execute the guide and
load the shared library. Keep the revision and digest arguments. The
[installation guide](../website/guides/install.md#install-a-native-archive)
also works with standard shell utilities alone.

- [ ] Recompute SHA-256 on a separate machine after transfer. Record each
  archive's byte count, SHA-256 and full target plus the hashes of its CLI,
  library, header, license and `version.json`. Keep a trusted copy of the
  record separate from the downloads. A checksum beside the file detects
  corruption but cannot authenticate the publisher.
- [ ] Review the payload and dependencies for local paths, credentials and
  private material. The automated path scan checks known build prefixes only.
  Literal strings such as paths from Rust's `env!` can survive remapping.
  Reconcile third-party notices against the dependencies actually compiled
  for this revision and target before distributing the binaries.
- [ ] Review [compiler repeatability](../CONTRIBUTING.md#compiler-and-release-checks),
  proof checks, browser startup and recovery, examples and known limitations
  at this revision. Recheck any changed inputs. Repacking the same payload
  cannot demonstrate independent build reproducibility.
- [ ] Record the release decision and approval before tagging or publishing.
  If a tag changes metadata or archive bytes, qualify the actual tagged files
  and their final digests.
