# ebo-openapi consumer

[lib.ebo](lib.ebo) re-exports `ebo-openapi` 0.3.1 for local compatibility. The implementation and API guide live in [ebo-registry](../../../ebo-registry/packages/ebo-openapi/README.md). For the installed version, open `ebo-openapi/0.3.1/README.md` in the standalone registry.

From Ebo's root, run `ebo package fetch --locked --offline packages/openapi/lib.ebo` with `EBO_REGISTRY` set. In another application, use `ebo add openapi --source pkg:ebo-openapi --version '^0.3.1'` and import `packages::openapi`.
