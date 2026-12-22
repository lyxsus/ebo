# Namespaces, modules and packages

An Ebo resource can supply a dataset, public declarations and source syntax.
You can load it without running its top-level expressions. The [standard library directory](https://lyxsus.github.io/ebo/std.html) lists the names in each built-in namespace. A package gives
resources names, an edition and a pinned dependency graph.

## Pick names explicitly

```ebo
{ Int } = std::types.
{ sum, map } = std::prelude.
square(x: Int) = x * x.
result = sum(map(square, [1, 2, 3])).
```

This program needs only three names. It returns 14. Use `...std::prelude.`
to open the common names, or combine the smaller domain preludes.
`...std::rdf::prelude.`, `...std::tensor::prelude.` and
`...std::nn::prelude.` work like ordinary namespace opens.

```ebo
...std::prelude.
math = {
    square(x) = x * x.
    pub energy(xs) = sum(map(square, xs)).
    pub distance(x, y) = square(x - y).
    pub answer = 42.
}.
subset = math::{energy, distance}.
...subset.
square(x) = 0.
result = energy([1, 2, 3]).
```

The result is still 14. The library's `square` is private and travels
with `energy`. The projection does not expose `answer`. Opening `subset`
brings just two names into scope.

| Declaration | Local effect | Public effect |
| --- | --- | --- |
| `nn = std::nn.` | Bind a namespace | Private |
| `Real = std::types::Float32.` | Alias the type constructor | Private |
| `{ gradient, jvp } = std::diff.` | Bind two explicit names | Private |
| `...std::diff::{gradient, jvp}.` | Open two candidates | Private |
| `pub f(x) = x.` | Define a function | Export `f` |
| `pub { f, Real }.` | Use existing bindings | Export them |
| `pub { predict } = src::inference.` | Bind a public name from a sibling | Re-export that declaration |
| `pub estimate = src::inference::predict.` | Bind a different spelling | Export `estimate` |
| `pub ...src::metrics::{energy, distance}.` | Open the selected names | Export both at this level |
| `pub api = src::metrics::{energy, distance}.` | Bind the projection | Export `api` as a nested namespace |

A projection is a value. It introduces no local names until opened or
destructured. A second projection or a computed lookup cannot recover
an omitted member. Projection checks selected names without evaluating
unrelated bodies. A prelude is an ordinary module containing re-exports.
See [the example prelude](../examples/scopes/prelude.ebo) and
[its caller](../examples/scopes/main.ebo).

**Resolution.** Search innermost scope first. A local explicit binding
wins over candidates from spreads. Two explicit declarations conflict.
Overlapping spreads can stay unused. A lookup requiring a unique member
reports conflicting origins and asks for qualification or a specific
binding. Import order never chooses the winner. Multiple paths to the
same declaration of the same instance merge. Equal results from two
different declarations do not merge. An OWL equivalence never aliases
two RDF identifiers in the linker.

Declarations are registered before their dependencies are resolved.
Grounded cyclic re-exports can converge. An alias cycle with no defining
value or a cycle of strict evaluations is diagnosed. The historical
[cycle examples](modules.md#cycles-and-instances) show public re-exports
and a deferred initialization cycle.

## Choose a resource

| Expression | Resolution |
| --- | --- |
| `std::diff::gradient` | Sealed standard library declaration |
| `src::metrics` | Logical sibling of the declaring file |
| `src::"./layers/attention.ebo"` | Exact file relative to the declaring source |
| `src::"../shared/utils.ebo"` | Parent-relative path within the allowed root |
| `project::models::qwen` | Logical path from this package's root |
| `src::<https://example.org/physics.ebo>` | Static HTTPS dependency, acquired by explicit fetch |
| `packages::nn2` | Dependency alias scoped to the current package |
| `host` | Host-facing declarations. Opening them grants no authority. |
| `self` | Lexically defining resource, including through re-exports |
| `weights::"model.embed_tokens.weight"` | One literal archive key, including the dots |
| `ns::(key)` | Computed selection on an available namespace |
| `<https://example.org/physics.ebo>` | An RDF IRI value. This expression does no I/O. |

Literal file and URL dependencies are discoverable during linking. A
computed key cannot add a filesystem root or network grant. Source-relative
references use the declaring file or URL, independent of the process working
directory. The first name in `src::metrics::cost` identifies a sibling
module, then `cost` selects its public member. For a file inside a folder
use `src::"./layers/attention.ebo"` or `project::layers::attention` from
the project root. A logical `project` path tries successive components
with `.ebo`, `.ttl`, `.nt` and `.safetensors`. After identifying a resource
it applies remaining selectors to public members. Ambiguous
stems require an exact literal or a manifest mapping. The normalizer checks
the canonical file against its root, including symlinks. A remote module
cannot import a local project file.

Logical stems and literal paths have separate identities. If `people.ebo`
and an extensionless Ebo source `people` coexist, `src::people` finds
the former and `src::"people"` the latter in either declaration order.
For `src::(key)`, a linked exact path takes priority over a linked
logical name. Computation cannot discover a new file. Projecting
`src::{people}` exposes only the logical name.

`:: = <https://example.org/>.` and `org:: = <urn:org:>.` define
vocabularies. `org::lab` expands to `<urn:org:lab>` by exact concatenation.
`pub ...org::{Researcher, Paper}.` exports just two names from that open
vocabulary. A module missing a member cannot mint an IRI. Keep graph
traversal explicit with [a bound subject](paths.md).

## Read only the facet you need

```ebo
...std::rdf::prelude.
people = {
    :: = <https://example.org/>.
    bo: Researcher.
    ada: Reviewer.
    hypothesis = graph { ada: Researcher. }.
    pub researchers = pattern(?person) { ?person: Researcher. }.
    pub find() = match(self, researchers).
}.
actual = dataset(people).
api = exports(people).
local = api::find().
external = match(people, api::researchers).
```

Only Bo matches. `dataset(people)` contains two assertions. Even a public
graph-valued definition would add no facts. The [file form](../examples/scopes/facets.ebo)
does the same with a [sibling resource](../examples/scopes/people.ebo).

- `syntax(resource)` returns the Ebo syntax. `exports(resource)` exposes
  the public interface. Neither operation reserves a member called
  `syntax` or `exports`. `...resource.` opens public names.
- `dataset(a, b)` and `dataset(...a, ...b)` retain the named graph
  catalogue, scoped blank nodes and source evidence. Repeated references
  to one instance share identities. Independent loads can have different
  blank-node scopes. `graph { ...g. }` requires a single graph. Use
  `selectGraph(resource)` for the default or `selectGraph(resource, iri)`
  for a named graph before spreading.
- `match`, `snapshot` and `validate` can read a resource as data.
  `snapshot(resource, named: iri)` selects its named graph. Reading an
  asserted dataset performs no inference on its own.
- `ebo data extract` reads the mixed file directly. It accepts concrete
  vocabularies, facts and named graphs, rejects unresolved assertions
  and skips definitions and top-level expressions. It does not fetch
  imports. The linker can stop at a dependency used solely for a static
  facet. It follows private aliases, including those in blocks, and
  recognizes the resolved facet operation through a custom prelude.
  Passing the resource to an unknown function or requesting its public
  code can require full linking.
  `ebo data export` and `ebo data roundtrip` keep the stricter dataset-only parser.

## Create a project and replay it offline

Run the following from the repository root. It creates a temporary
workspace under `target`. The dependency is a sibling of the application,
so the manifest explicitly declares its location.

```sh
cargo build --locked -p ebo-cli --bin ebo
ebo="$PWD/target/debug/ebo"
work=$(mktemp -d "$PWD/target/ebo-guide.XXXXXX")
mkdir "$work/geometry" "$work/demo"
cat > "$work/geometry/package.ebo" <<'EBO'
:: = <ebo:project/>.
project: Package { name "geometry"; version "1.2.3"; edition "2027"; entry "lib.ebo" }.
EBO
cat > "$work/geometry/lib.ebo" <<'EBO'
...std::prelude.
square(x) = x * x.
pub energy(xs) = sum(map(square, xs)).
EBO
(
    cd "$work/demo"
    "$ebo" add geo --source ../geometry --version '^1.0'
    echo '{ energy } = packages::geo. result = energy([1, 2, 3]).' > main.ebo
    "$ebo" package fetch --offline main.ebo
    "$ebo" data export --format trig package.lock.ebo
)
"$ebo" package fetch --locked --offline "$work/demo/main.ebo"
"$ebo" check --locked --offline "$work/demo/main.ebo"
"$ebo" run --checked --locked --offline --select result "$work/demo/main.ebo"
```

Expect 14. `add` edits `package.ebo` or creates it in the current
directory if no project exists. It performs no acquisition. `package fetch`
links dependencies without executing code and writes `package.lock.ebo`.
The [Atlas package](../integration/atlas/package.ebo) and [its public
consumer](../integration/atlas-consumer/main.ebo) are a larger example
with generated locks and a vendored transitive dependency.

## Manifest and sources

`package.ebo` is a closed data document. This example shows source kinds
and the mapping syntax. The URLs and package names below are illustrative.

```text
:: = <ebo:project/>.
project: Package {
    name "example"; version "0.1.0"; edition "2027"; entry "lib.ebo";
    dependencies [nn2, nn3, policy, physics, stats]; mappings [model]
}.
nn2: Dependency { source <pkg:neural>; version "^2" }.
nn3: Dependency { source <pkg:neural>; version "^3" }.
policy: Dependency { source "./vendor/policy"; version "~1.2" }.
physics: Dependency { source <https://example.org/physics/package.ebo>; version ">=1.0 <2" }.
stats: Dependency { source "https://example.org/stats.git"; revision "v1.3.1"; version "1.3.1" }.
model: Mapping { source "./weights/model.safetensors" }.
```

The package name, semantic version and edition are required. Dependency
packages default to `lib.ebo`, then `main.ebo`, when no entry is specified.
The root lock records the **CLI entry** used by `package fetch`. It can differ
from the public library entry. A single lock describes one root entry.
A standalone file dependency without a manifest has synthetic version
`0.0.0`. Omit the version or use `*` for that form.

- A registry is a directory supplied with `--registry DIR` or
  `EBO_REGISTRY`. Store manifests in `DIR/name/version/package.ebo`.
  Resolution checks the directory name and version against the manifest.
  `ebo add geo` defaults to `pkg:geo`.
- A local path is relative to the declaring package. The project can
  explicitly opt into a sibling. Transitive file references stay in
  their own package root. A Git source uses a local repository or HTTPS.
  `--revision REF` selects a commit, tag or branch at acquisition. The
  lock records the resolved commit. The reader inspects Git objects
  without executing a build script.
- Network acquisition requires `ebo package fetch --allow-network FILE`. A URL
  can name a manifest or a standalone module. Standalone scripts with
  literal URL selectors can use `package fetch` without a manifest. Checking,
  formatting and editor navigation never go online. The language server
  works with the documents currently open in the editor.
- A bare three-part version is exact. `=1.2.3` is also exact.
  `^0.2.3` stops before `0.3.0` and `^0.0.3` before `0.0.4`.
  `~1.2` stops before `1.3.0`. Comparators intersect. `2.*` admits
  stable 2.x versions. Prereleases require an explicit compatible
  prerelease comparator for that release. Registry candidates are tried
  in descending order with a bounded search over declared dependencies.
  Aliases allow different major versions in one project.

## Replay and update

`package.lock.ebo` is queryable RDF. It records the resolver and standard
library versions, package editions and entries, manifest digests, precise
source identities, Git revisions, dependency aliases, import edges and
SHA-256 pins for acquired resources. If a direct URL and a package
refer to the same document, they must agree on its digest, even when
updating. Workspace source stays editable.
A lock verifies its linked dependencies. It is neither a source archive
nor a signature. Keep the project files and review the lock together.

| Command | Behavior |
| --- | --- |
| `ebo package fetch FILE` | Resolve from available sources and write a deterministic lock. |
| `ebo package fetch --locked --offline FILE` | Reconstruct missing cache entries from matching vendored, local Git or local registry bytes and verify the exact graph. Supply the registry path if needed. |
| `ebo package fetch --locked --allow-network FILE` | Allow missing pinned remote bytes to be acquired. The digest must match. |
| `ebo package fetch --update --allow-network FILE` | Allow a reviewed change to an existing URL pin during resolution. |
| `ebo run --locked --offline FILE` | Verify before running. No dependency resolution, network or cache population. |

Cache files live under `.ebo/cache` keyed by content digest. A missing or
changed cached value, changed local package, incompatible version, stale
entry or removed import fails closed in locked mode. Investigate unexpected
changes before regenerating pins. `--offline` alone prevents network I/O.
Use `--locked` as well to require an existing lock. `--update` conflicts
with `--locked` and `--offline`.

## Compatibility and tools

Use edition `"2027"` for explicit built-ins and private declarations.
`--explicit` selects the same rules for an individual source. A standalone
source using the new module, product, block or shape forms selects explicit
resolution automatically. Old programs retain their compatibility profile.
`--legacy` or edition `"legacy"` keeps implicit standard names and the
older export convention. If both a legacy module and an explicit module
import the same auto-profile dependency, explicit resolution applies
regardless of import order. Give legacy package dependencies their own
edition. [Legacy imports](modules.md) remain valid.

```sh
target/debug/ebo package link examples/scopes/main.ebo
target/debug/ebo doc examples/scopes/main.ebo
target/debug/ebo check --explicit examples/scopes/explicit.ebo
target/debug/ebo data extract --format trig examples/scopes/people.ebo
cargo test --locked -p ebo-cli --test scopes --test packages --test lsp
cargo test --locked -p ebo-runtime --test facets
```
