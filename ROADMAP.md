# Ebo roadmap

**White-box neurosemantic computation.** Ebo is a graph-native language for
reasoning, learning and verification. Its next milestones bring those
capabilities into long-lived, inspectable execution without compromising the
meaning of existing programs.

Ebo is currently in the **0.1 development series**. The version is defined in
[`Cargo.toml`](Cargo.toml); development builds are not published releases.
The targets below express dependencies and release criteria, not committed
release dates.

## 0.1.x — Public alpha and a dependable core

The current implementation includes a self-hosted frontend, RDF data and
pattern algebra, checked symbolic computation, graph reflection and executable
programs, numerical tensors, differentiation and low-rank training, and bounded
CPU/GPU execution. Existing [examples](examples/README.md),
[guides](https://lyxsus.github.io/ebo/) and
[conformance tests](conformance/README.md) describe the supported profiles and
limitations. These are not universal correctness or hardware coverage claims.

Priorities:

- Make a clean checkout, native CLI, browser playground and editor a consistent
  first experience, with visible versions, readable diagnostics and examples
  that reproduce their advertised results.
- Qualify portable builds and [native distributions](CONTRIBUTING.md#package-native-tools).
  Verify [installation from an archive](website/guides/install.md#install-a-native-archive)
  on clean Linux and macOS hosts. Keep the reference evaluator and
  independent verification paths clear. Publish only tested artifacts with
  exact version and source identity.
- Keep the syntax expressive, the formatter stable, and all generated programs
  readable. Preserve lexical scope and release local execution state on normal
  completion, error and cancellation.
- Consolidate the runtime into independently testable components. Make JIT,
  Metal and WebGPU optional without changing the default behavior or the
  meaning of CPU programs. Keep portable, restricted and full configurations
  distinctly verified.
- Expand the Lean model and translation/runtime correspondence where the
  supported fragment is incomplete. State clearly what is proved, tested,
  approximate or outside the current contract.

**Exit:** a new user can install and run the documented alpha examples; the
supported configurations and verification paths pass their declared checks;
version and compatibility information are reproducible from the checkout.

## 0.2 — Composable, controllable execution

Existing Ebo has finite dependency-driven parallel execution, checked queries,
revision watches, state transactions, process journals, typed observation,
streams, actor batches and resident sessions. Extend and unify these mechanisms
rather than create a separate execution architecture.

- First-class typed process and channel resources with stable identities,
  explicit activation, dependencies, bounded resource ownership and lifecycle
  inspection. Preserve pure expressions and lazy evaluation.
- A common event model over RDF: observations, accepted state transitions,
  results, errors and refusals linked to their actual revisions and causes.
- Cooperative pause, resume, cancel and checkpoint at supported safe points;
  no promise of arbitrary native kernel preemption or external cancellation.
- Typed subscriptions over graph patterns, building on `watch` and `advance`.
  Preserve changes in evidence as well as result keys; reconnect without silent
  loss or repeated effects.
- A bounded streaming contract across in-memory channels, files, HTTP and
  sockets. Explicit framing, authority, ordering, backpressure and observable
  gaps. Reuse ordinary composable functions for stream transformations.
- Apply the same contract to native neural token generation and training.
  Demonstrate throttling of actual computation, not only of displayed output;
  preserve supported optimizer/decoder continuation state.

**Exit:** demonstrate a real asynchronous pipeline across a graph subscription,
computation and I/O channel; independent verification establishes equal results
under serial and concurrent execution, rate limits bound production, and
cancellation/replay preserve resource and causal invariants.

## 0.3 — Persistent and interoperable execution

Keep the language and runtime independent of a particular database, interface
or application. Use versioned public interfaces and typed resources.

- Integrate with a separate durable RDF database through the generic runtime
  tool interface. Qualify atomic state revisions and event journal commits,
  snapshots, cursor-based replay and typed immutable artifact storage.
- Persist reusable program, model, operator, checkpoint and proof identities
  with explicit versions and contracts. Distinguish learned proposals from
  independently verified capabilities.
- Generalize execution placement while retaining the reference semantics.
  Test available backends on real hardware before claiming support; disclose
  precision, provenance and unavailable-device behavior.
- Keep rendering and UI clients outside the language. Enable reactive graph
  interfaces to consume deltas and address actual resources, with explicit
  authority for control actions.

**Exit:** an independently implemented client can inspect, resume and replay
an authorized running graph-backed workflow across process restarts, with
stable identity, verifiable results and no hidden application-specific logic
inside the language.

## Research frontier

These are research directions rather than promises for a numbered release:

- **Neurosemantic programs.** Compose symbolic and learned operators under
  explicit types, representations and independently checked result contracts.
- **Adaptive representation and program discovery.** Refine hypotheses from
  observations and counterexamples; measure predictive improvement, cost,
  retention and transfer on genuinely new tasks.
- **Learned composition.** Discover useful new architectures from existing
  operators. Check end-to-end capability and compare with the component models
  and matched controls, not merely successful wiring.
- **Meta-reasoning.** Learn how to choose observations, revise representations,
  acquire skills and allocate computation. Keep training and held evaluation
  separate, retain negative results, and do not conflate a scoped experiment
  with evidence of general recursive self-improvement.

Applications, research policies, persistent services and interface generation
belong in their own projects, not the Ebo language core. Ebo provides the
inspectable computation and verification foundation; application-specific
results do not automatically establish language guarantees.

## Release discipline

- Use semantic versions and exact source revisions. See
  [Contributing](CONTRIBUTING.md#versions-and-releases) for release policy.
- Preserve reproducible evidence for every supported profile; place reference
  behavior, optimized paths and their acceptance conditions side by side.
- Keep deprecated syntax, API or format changes explicit in the
  [migration guide](docs/migration.md).
- Document constraints honestly. Prioritize a smaller implementation that is
  coherent, elegant and verified over unqualified breadth.
