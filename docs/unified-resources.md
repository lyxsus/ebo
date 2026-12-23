# One RDF class, several uses

Bo is a Fellow. Does the researcher policy apply to him? Can a form omit his workload? Does a missing workload mean zero? These questions depend on different pieces of evidence.

## Run the explicit version

From the Ebo checkout, run the [baseline](../integration/unified-resources/baseline.ebo) with a built CLI.

```sh
ebo run --checked --select report integration/unified-resources/baseline.ebo
ebo run --checked --select boWork integration/unified-resources/baseline.ebo
ebo run --checked --select adaWork integration/unified-resources/baseline.ebo
```

Expect two targets and no violations. The report traces Bo's selection through `Fellow rdfs::subClassOf Researcher`. Bo's workload is zero. Ada has no recorded workload in the complete graph, so the example uses its explicit fallback of two. Remove only Bo's age and rerun the report. Bo should still be selected and the required age should fail.

## Run the two-module example

Run `ebo run --checked --json integration/unified-resources/main.ebo`. The [entry point](../integration/unified-resources/main.ebo) imports [people.ebo](../integration/unified-resources/people.ebo). Inspect the output for the field IRIs and the separate four-triple proposal.

In `people.ebo`, declare the class once. A targeted shape adds schema knowledge without binding the name a second time.

```text
...std::rdf::prelude.
rdfs:: = <http://www.w3.org/2000/01/rdf-schema#>.

Person: rdfs::Class.
Researcher: rdfs::Class { rdfs::subClassOf Person }.
Fellow: rdfs::Class { rdfs::subClassOf Researcher }.
Organization: rdfs::Class.

shape Person {
    name: String;
    age: Int?
}.

shape Organization {
    name: String
}.

shape Researcher {
    employer: Organization;
    workload: Int?
}.

lab: Organization { name "Open Research Lab" }.
bo: Fellow { name "Bo"; age 31; employer lab; workload 0 }.
ada: Researcher { name "Ada"; age 25; employer lab }.
```

In `main.ebo`, select a schema and an inference profile. The proposed `shapes:` argument makes policy selection visible. Use a closed snapshot only when the application knows the selected graph is complete for these questions.

```text
...std::prelude.
...std::rdf::prelude.
...std::tensor::prelude.

people = src::people.
{ Researcher, bo } = people.

data = snapshot(people, shapes: schema(people), infer: rdfsClosure, complete: true).
member: at(data, Researcher) = bo.
person = view(Researcher, data[bo]).

office = person::employer::name.
report = validate(person).

team = subjects(data, Researcher).
profiles = team::{name, employer::{name}}.
X: Float32?[_, _] = team::{age, workload}.
```

The class and field IRIs come from the defining vocabulary. A selector in the consumer must preserve those keys. On the proposed interface, `office` is “Open Research Lab”. Inspect `X` by key. Ada has age 25 and an absent workload. Bo has age 31 and a present zero. Unknown or denied values cannot use the absence fallback.

## Compose contracts

```text
Named = shape { name: String }.
Employed = shape { employer: Organization+ }.

Employee: rdfs::Class.
shape Employee = Named & Employed.
```

`&` requires both contracts on the same subject. It never identifies two class IRIs. Use `shapeOf(T)` for structural reuse from the defining module. `T & shapeOf(T)` asks for membership and structural evidence together. A shape targeting a class does not create an ordinary public binding or grant access to an external service.

| Request | Evidence to retain |
| --- | --- |
| `at(data, Researcher)` | Class membership under the selected inference profile |
| `view(Researcher, data[bo])` | Graph context and applicable structure, with field checks on demand |
| `validate(person)` | Applicable shapes, focus nodes, constraints checked and violations |
| `editor(person)` | Field descriptors and presentation policy |
| `Researcher(id: ::cy, ...)` | A checked graph proposal with explicit identity and required inputs |

A successful report with zero targets cannot discharge a promise that Bo was checked. A constructor returns proposed facts. The caller still needs permission to persist them.

The [team example](../examples/paths/team.ebo) runs a conjunction. Use `identity(self)` for the logical module IRI and `location(self)` for the source location. Keep local paths private. `schema(self)` compiles targeted shapes separately from the asserted dataset. `validators(person)` returns the selected policy graph. `properties(person)` lists predicate IRIs, while `describe(person)` and `editor(person)` return advisory field metadata. `numericFields(person)` selects numeric predicates.

## Compare with standard RDF

Run `ebo run --checked --json integration/unified-resources/external.ebo`. The [external example](../integration/unified-resources/external.ebo) selects an OWL-RL snapshot and reads a separate shapes graph. Try changing the proposed age from 22 to 17. The constructor refuses the change. Use `data: data` to choose that snapshot explicitly. Without it the proposal uses the declaring module’s default graph with RDFS inference.

Focused validation requires a complete unrestricted view, class membership and actual coverage. Use `validate(data, policy)` to inspect all targets, including an empty report. Typed field projection supports direct class targets, property paths, simple types and counts. The integer minimum uses signed 128-bit comparisons. More complex SHACL paths can use the independent validation interface where supported. Unsupported typed shapes produce diagnostics. Constructors require an explicit fresh IRI, reject extra fields and yield a default graph delta. They do not persist or send it.

The separate [ontology](../integration/unified-resources/ontology.ttl), [SHACL shapes](../integration/unified-resources/shapes.ttl) and [data](../integration/unified-resources/data.ttl) form a 45-triple reference fixture. It has a **required** age of at least 18 and uses range inference for the employer. Its contract differs deliberately from the shorter syntax example.

Use OWL-RL closure over ontology and data, then validate against a fresh copy of the shapes graph. The baseline has two researchers. Try these changes independently.

| Change | Expected observation |
| --- | --- |
| Remove the Fellow subclass link | Only Ada remains targeted |
| Remove the employer range | Both employer class checks fail |
| Replace Bo's age with 17 | Bo fails the lower bound |
| Remove the target from that failing example | No focus nodes, so the report can conform without checking Bo |
| Add a second employer for Bo | Under OWL-RL equality materialization, both Bo and Ada fail the employer count |

A name, display order or widget choice can change independently of membership. Cache those observations separately. See [graph-bound paths](paths.md), [reasoning](reasoning.md) and [keyed tensors](keyed-features.md) for the existing interfaces.

## Check the numerical boundary

From the Ebo checkout, run the same contraction with two input orders.

```sh
ebo device compute integration/unified-resources/main.ebo colleagues '[false]' cpu
ebo device compute integration/unified-resources/main.ebo colleagues '[true]' metal
```

The matrix contains an employer edge for Ada and Bo. The lab has no employer. Each person shares the lab with two subjects including themselves. In Ada, Bo, lab order the counts are `[2, 2, 0]`. Reversing the keys gives `[0, 2, 2]`. Change the backend to `xla-cpu`, `cuda` or `tpu` when the matching JAX device is installed. Ebo verifies the counts with a cheap randomized check instead of repeating the product on the CPU. The device receives numerical buffers. RDF identity, inference and validation remain on the host.

Run `cargo test --locked -p ebo-cli --test unified` for the two-module example, constructor errors, policy edits and each individual deletion in the 45-triple fixture. The deletion test checks target counts, violation counts and malformed paths. It does not measure update latency.
