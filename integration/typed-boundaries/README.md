# Typed boundary fixture

The account example accepts JSON text. Each call parses a fresh value and
checks it once before use. No caller-supplied tag grants access to the
private mapping step. The exported Outcome record contains a status,
diagnostics and zero or one rows. It conveys no authority or provenance.

- `checkParameters` requires a tenant and permits an absent or nullable cursor.
- `mapResult` requires an id and a nonnegative balance. It preserves the
  difference between a missing label and an explicit null through `get`.
  An empty id passes the shape check and fails the separate mapping rule.
- `mapStrictResult` uses the closed profile and requires the nullable label.
- `inspectOptional` returns diagnostics only. The optional profile checks
  unsupported keywords and allows only the two declared schemas before
  calling the shared JSON Schema package's `problems` function.

Resolve this fixture from the repository root with the tests as the single
lock entry. The lock belongs to this directory.

```sh
ebo package fetch --offline integration/typed-boundaries/tests.ebo
ebo package fetch --locked --offline integration/typed-boundaries/tests.ebo
ebo test integration/typed-boundaries/tests.ebo
cargo test -p ebo-cli --test typed_boundaries
```

The Rust target also runs `duplicate.ebo` separately and expects a JSON
parser error at the duplicate id. This standalone fixture uses only std.
