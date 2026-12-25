# Ebo runtime feature profiles

The runtime defaults to the full interpreter and the existing native backends.
For an embedding that needs only graph queries, proof/explanation, editing,
reflection, external Ebo commands or CPU execution, opt out of hardware
backends at build time:

```toml
ebo-runtime = { path = "../ebo/crates/ebo-runtime", default-features = false }
```

A Git dependency can use the same `default-features = false` option. Selected
hardware features may be restored individually:

| Cargo feature | Adds |
| --- | --- |
| `jit` | Cranelift native numeric and compact-function code generation |
| `metal` | Direct macOS Metal computation and resident neural tensors |
| `webgpu` | WebGPU execution (including its platform-specific driver layer) and shader validation |

The default includes all three. A CPU-only build keeps the interpreter,
exact arithmetic, graph and neural CPU operations, public `Value` layout and
pure Rust/MSL/WGSL source emission. Neither the architecture nor a Cargo
feature implies a device selection: an explicit unavailable device is
refused, while `Auto` may fall back to the CPU with its existing receipt.
`Engine::try_enable_jit` and `Prepared::try_enable_jit` let an embedding check
for the optional JIT rather than hide an unavailable request. The original
`enable_jit`/native JIT implementation remain available in JIT-enabled native
builds. The WebAssembly dependency graph excludes native hardware backends.
