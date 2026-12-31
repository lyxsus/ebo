# ebo-json-schema consumer

[lib.ebo](lib.ebo) re-exports `ebo-json-schema` 0.1.3 for local compatibility. The implementation and API guide live in [ebo-registry](../../../ebo-registry/packages/ebo-json-schema/README.md). For the installed version, open `ebo-json-schema/0.1.3/README.md` in the standalone registry.

From Ebo's root, run `ebo package fetch --locked --offline packages/json-schema/lib.ebo` with `EBO_REGISTRY` set. In another application, use `ebo add schema --source pkg:ebo-json-schema --version '^0.1.3'` and import `packages::schema`.

### Offline validation cases

Run `sh packages/json-schema/verify.sh /path/to/JSON-Schema-Test-Suite --ebo target/release/ebo`
from the Ebo checkout. The harness checks the registry inventory and uses
the existing package lock in a temporary directory. [The cases](cases.ebo)
read the original JSON text, select compatible 2020-12 tests and report
unsupported dynamic references separately. Use upstream revision
`5010d028b8ad1ae1cce4ee85e495730cd38f374a` for the release comparison.
