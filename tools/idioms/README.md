# Read-only B01 and B03 inventory

The CLI integration target includes inventory.rs by path. Cargo discovers
the target automatically. The owner can run these commands from the Ebo root
after the native build gate opens.

```sh
cargo test -p ebo-cli --test idioms
EBO_IDIOM_FILES=/absolute/path/to/manifest cargo test -p ebo-cli --test idioms inventory_manifest -- --ignored --exact --nocapture
```

Supply one absolute entry path per line. Duplicate canonical paths, empty
manifests and link failures fail the run. The standalone manifest runner
accepts self-contained entries with standard imports. For project imports,
W11 should pass its linked Program to discovery::inventory once per entry,
preserving the source profile and import graph. The pass reads module zero
only. It never evaluates consumers or writes replacements. Keep the source
digest and half-open byte span with each review proposal.

The pass recognizes complete top-level helper bodies only. It verifies the
local binding ID, exact arity and parameter references, and Program::native
for sortOrder, arange and count. A single generator binds the projected
variable and equality's left operand. The right operand must remain a
different parameter. The parser represents == and > as Compare tokens.
A call to an equality helper cannot satisfy that check. Nested scopes,
computed operands, additional guards, swapped equality, constant projections
and exactly-one tests are outside this inventory.

The inventory fixture expects B01 for ix and opened and B03 for has.
These are structural candidates. The historical 155 and 132 occurrences
had a broader scope. No current cross-project total follows from this fixture.

## Qualification limits

B03 requires evidence about all callers. The existing debug CLI returned
true for a matching record in the original helper and K001 for membership.
A Float32 tensor produced P001 and K001 respectively. Keep unsupported,
mixed and unproven domains out of migration, even when a sample agrees.
B01 retains the original range call. Paired tests cover zero, ordinary
lengths, negative input, 2^24 + 1 and the largest signed 64-bit integer.
Only the owner with a memory lease should run the exact maximum test.

```sh
cargo test -p ebo-cli --test idioms maximum_range_length -- --ignored --exact
```

Consumer changes remain gated on G01 and bootstrap qualification.
