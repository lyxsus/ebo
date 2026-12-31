# Independent CPU reference replay

Build the candidate CLI, then run this checker from the Ebo root. Supply one
or more suite names after the binary to restrict a run.

```sh
cargo build --locked -p ebo-cli --bin ebo
cargo run --locked --manifest-path conformance/oracle/Cargo.toml -- target/debug/ebo
```

The Ebo workloads run in a disposable directory. The Rust host constructs
typed input declarations, launches the checked CPU CLI and verifies every
shape, signed code, packed byte and numerical leaf. It links no evaluator or
tensor implementation. The solver checks recompute the residuals,
orthogonality and triangular structure with scalar loops. They allow different
valid singular-vector signs and eigenbases.

The fixtures contain the inputs and independent answers for the original
deterministic cases. They were exported directly from the reference operands
while each original comparison passed on macOS arm64. Candidate outputs were
never copied into expected values. This suite replays the pinned experiments.
It does not rerun upstream libraries or generate fresh random cases.

| Suite | Source and seed | Scope | Float32 / Float64 tolerance |
| --- | --- | --- | --- |
| binary | SafeTensors 0.8.0 with NumPy 2.5.5 | 16 tensors, including NaN bits and empty shapes, plus three independently packed E183 carriers | exact |
| numerical | NumPy 2.5.5 default_rng 251226 | 24 rectangular, singular and positive definite systems | 5e-5 / 2e-11 |
| autodiff | PyTorch 2.15.0 CPU 270627 | 22 JVP, VJP, loss and adjoint comparisons | 4e-5 / 3e-10 |
| higher | PyTorch CPU 280628 | Eight Hessians, Jacobians, HVPs and three-step meta-gradients | 2e-4 / 2e-9 |
| training | PyTorch CPU 290629 | 32 SGD and AdamW steps with gradients and both moments | 1e-5 / 2e-12 |
| adapters | PyTorch CPU 300630 | Four exhaustive signed matrices, six adapter fits and four surrogate runs | 3e-5 / 3e-11 |
| causal_training | PyTorch CPU with explicit initial matrices | 33 states of the repository causal example, two losses, parameters, derivatives and moments | Float64 absolute 1e-10 and relative 1e-8 |

Unless specified, the same number applies to absolute and relative tolerance.
The Float64 autodiff suite also checks independent centered differences with
step 1e-5, absolute tolerance 2e-8 and relative tolerance 2e-7. For a new
fixture, compute reference values separately with the corresponding library,
review inputs and shapes, and add the case count to the driver. Never bless a
new candidate's own output as its reference.

The separate `atlas` suite computes the review policy, scalar SiLU derivatives
and two SGD updates afresh in [Ebo](workloads/atlas.ebo). The driver fetches
the vendored project offline in a fresh directory, checks seven timeline
revisions, compares optimized and direct calls, and replays all five replies.

The `transformers` suite uses locally initialized two-layer GPT-2 and Qwen3
models from Transformers 5.27.0 and PyTorch 2.15.0 with seeds 17 and 18.
The checkpoint configs record each architecture. GPT-2 keys omit the
`transformer.` prefix for the Ebo example. Eager evaluation with KV caching
disabled produced both five-token traces, including the changed final ID.
The CLI must match all three recorded states and the logits at Float32
absolute tolerance 1e-5 and relative tolerance 1.3e-6, and preserve every
top ID. The attention ablation and fractional-dimension refusal are live
negative controls.
