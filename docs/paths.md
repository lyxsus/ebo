# Graph-bound paths and relationships

Start with a resource or a selected graph. An IRI alone supplies no graph,
revision or inference policy. A graph-bound path carries all three, along
with the RDF keys it currently reaches and the evidence for each key.

## Keep the parent when projecting children

```ebo
...std::rdf::prelude.
:: = <https://example.org/>.

Address = shape { city: String }.
Organization = shape { name: String; address: Address? }.
Person = shape { email: String?; employer: Organization*; paper: IRI* }.
bo { employer lab, university; paper p1, p2, p3 }.
lab { name "Lab"; address { city "Tbilisi" } }.
university { name "University"; address { city "Paris" } }.

person = view(Person, self[::bo]).
cities = person::employer::address::city.
offices = person::employer::{name, city: address::city}.
profile = person::{email, paper, employer::{name, address::{city}}}.
contact = otherwise(person::email, "No email").
why(cities).
```

`offices` has two rows. Lab stays with Tbilisi and University with Paris.
`profile` keeps one parent, two employers, three papers and the missing
optional email. `city: address::city` evaluates the right-hand path from
the employer in the **current** row. No position in a list establishes a
relationship between a paper and an employer.

Move both offices to Tbilisi and `cities` has one endpoint with two
witnesses. Removing one office leaves Tbilisi and changes its evidence.
Use `known(cities)` for the currently known endpoints and `why(cities)`
for their derivations. Use [keyed mapping](keyed-features.md#compute-a-column)
over employers to count contributions by employer.

## Choose the view

`self[::bo]` and `data[::bo]` read the finite default graph of that
resource or graph. Explicit snapshots are open unless completeness is
declared. Use `named:` to select a named graph. Paths never join arbitrary
graphs by default.

```ebo
...std::rdf::prelude.
:: = <https://example.org/>.
schema:: = <https://example.org/schema/>.

graph live {
    bo { schema::employer lab; tags ["a", "b", "a"] }.
    lab name "Lab".
}.
Contact = shape {
    schema::employer: Cardinality(IRI, 1, 3);
    tags: List(String)
}.
directory = snapshot(self, named: ::live, complete: true).
personView = view(Contact, directory[::bo]).
employers = personView::employer.
same = personView::(schema::employer).
tagList = unique(personView::tags).
```

A bare selector uses the shape's spelling or the current default
vocabulary. `::(expr)` can select an explicit predicate IRI or apply a
relationship. Field names declared on a shape are closed for literal
selection. Specifying an IRI explicitly can read another property.
A shape is a contract, never an authority boundary.

| Field form | Allowed distinct values per source |
| --- | --- |
| `T` | Exactly one |
| `T?` | Zero or one |
| `T*` | Zero or more |
| `T+` | At least one |
| `Cardinality(T, min, max)` | Inclusive nonnegative integer bounds |
| `List(T)` | One RDF list head. Contents retain order and repetition. |

Fields are checked when followed, so a shape can refer recursively to
itself. A required missing field fails on a complete source. A present
extra value can refute an upper bound even on an open source. The upper
bound along a composition is at most the product of the two finite upper
bounds. Lower bounds account for paths converging on the same endpoint.
Fields describe a [graph observation](reasoning.md). Use `validate` for a
SHACL report. A [record contract](structures.md) checks a value's members.

## Ask only what the evidence supports

```ebo
...std::rdf::prelude.
:: = <https://example.org/>.
bo { employer lab, east }.
lab city "Paris".
partial = snapshot(self, complete: [::employer, (subject: ::lab, predicate: ::city)]).
cities = partial[::bo]::employer::city.
seen = known(cities).
any = exists(cities).
done = complete(cities).
howMany = count(cities).
only = unique(cities).
```

`seen` contains Paris. `any` is true. `done` is false because East could
supply another city. The other two bindings carry pending observations.
`complete: [predicate]` covers that predicate across the selected view.
The subject-specific declaration applies only to direct forward reads
for that subject. It cannot justify an inverse lookup or close every
intermediate in a composition. Completeness is a claim supplied by the
caller, separate from the inference profile.

| Observation | What justifies an answer |
| --- | --- |
| `known(p)` | Return currently materialized values. This can be empty while existence is established. |
| `complete(p)` | Check whether outstanding obligations remain. |
| `exists(p)` | A witnessed endpoint or supported OWL existential establishes true. False requires established absence. |
| `count(p)` | Count distinct endpoints when the path is valid and complete. |
| `unique(p)` | Extract one established endpoint. Multiplicity or established emptiness is invalid. |
| `otherwise(p, expr)` | Evaluate the fallback only on valid, complete emptiness. A present value must be unique. |
| `why(p)` | Show witnesses, checks, outstanding obligations and any existential evidence. |

[An OWL example](../examples/paths/open.ebo) proves an employer exists
using the supported `owl:onProperty` and `owl:someValuesFrom` form. It
cannot name the employer. No anonymous observation is invented to fill
a tensor. `view(S, path, denied: [p], unavailable: [q])` narrows the
view. Both states remain distinct from missing facts and invalid inputs.
Inspect `run --json` for unresolved observations. Use `--checked` to
fail on unmet checked contracts.

## Compose, reverse and close a binary relationship

```ebo
...std::rdf::prelude.
...std::relations::prelude::{transpose, transitive, closure}.
:: = <https://example.org/>.

lab parent school.
school parent university.
university parent federation.
island: Organization.

parentEdge = edge(::parent).
child = transpose(parentEdge).
grandparent = parentEdge @ parentEdge.
ancestor = transitive(parentEdge).
ancestorOrSelf = closure(parentEdge).
OrganizationShape = shape {
    parent: OrganizationShape*;
    children: OrganizationShape* = child;
    ancestors: OrganizationShape* = ancestor
}.
start = view(OrganizationShape, self[::lab]).
a = ancestor(start).
b = start::(ancestor).
c = start::ancestors.
pairs = match(self, ancestor).
islandPath = ancestorOrSelf(self[::island]).
```

`a`, `b` and `c` reach the same three organizations. The derived fields
add no triples. `pairs` has six ordered source–target keys. A pattern with
two exposed columns is also a relationship in that column order. Functions
can accept and return relationships. See the [library](../examples/paths/relations.ebo)
and [caller](../examples/paths/hierarchy.ebo).

- `r @ s` follows `r` then `s`. The intermediate term must be identical.
  The result keeps separate grounded witnesses for alternatives. An
  explicit `edge(p, source: T, target: U)` checks its endpoints. Incompatible
  declared axes fail. Numeric tensors retain matrix multiplication.
- `transpose(r)` swaps endpoints. A forward functional property can have
  many predecessors. Direction-specific guarantees are recomputed.
- `transitive(r)` follows one or more steps. `closure(r)` also includes
  the identity on the carrier. The default carrier includes incident
  endpoints and, for reflexive closure, subjects of the selected graph.
  Use `closure(r, carrier: [::a, ::b, ::c])` to include explicitly
  isolated elements. Observed edges outside that carrier fail.
- Reachability uses a finite positive relation and a bounded breadth-first
  search. A three-node cycle yields nine pairs including self-pairs.
  Evidence records a grounded prefix to each predecessor and the final
  edge. This is a finite explanation of reachability. It does not count
  every walk or enumerate every longer proof through a shared prefix.
  Nonpositive recursion, incompatible axes and exhausted budgets are
  diagnosed. Missing paths on an incomplete source remain unresolved.

## Reproduce

```sh
cargo build --locked -p ebo-cli --bin ebo
target/debug/ebo run --checked --json examples/paths/people.ebo
target/debug/ebo run --json examples/paths/open.ebo
target/debug/ebo run --checked --json examples/paths/hierarchy.ebo
cargo test --locked -p ebo-cli --test paths
cargo test --locked -p ebo-runtime --test relations
```

The tests compare compositions with explicit joins and check a diamond
after each retraction. An independent Boolean closure computes answers
on all 512 directed graphs on three labeled nodes. All 4,608 single-edge
edits are compared to fresh results.
