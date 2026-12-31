# ebo-llm consumer

[lib.ebo](lib.ebo) re-exports `ebo-llm` 0.2.0 for local compatibility. The implementation and API guide live in [ebo-registry](../../../ebo-registry/packages/ebo-llm/README.md). For the installed version, open `ebo-llm/0.2.0/README.md` in the standalone registry.

From Ebo's root, run `ebo package fetch --locked --offline packages/llm/lib.ebo` with `EBO_REGISTRY` set. In another application, use `ebo add llm --source pkg:ebo-llm --version '^0.2.0'` and import `packages::llm`.
