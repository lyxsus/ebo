# Ontology declarations are RDF facts

The contextual declaration forms let a vocabulary be written compactly without creating a separate type system or changing RDF identity. They are available in data files and static program graph facets, including named graphs. They do not authorize I/O, validate instances, select an inference profile or persist anything.

See [declarations](../examples/ontology/declarations.ebo) and the [explicit RDF equivalent](../examples/ontology/explicit.ebo).

## Enumerated datatype

    enum Role = ["reader", "editor"].

Lowers to the exact graph of:

    Role: rdfs::Datatype { owl::oneOf ["reader", "editor"] }.

The explicit equals sign distinguishes sugar from an ordinary RDF fact. The nonempty list contains literals only, in source order; its cells use rdf:first/rdf:rest and rdf:nil exactly as an ordinary Ebo collection. A repeated literal stays a repeated list position. This is not the same graph as two direct repeated owl:oneOf objects, or a SHACL sh:in constraint. A class whose members are named resources can still be expressed in ordinary RDF with a class and an RDF list; it is not the literal datatype-enum sugar.

## Constrained datatype

    datatype Slug: xsd::string {
        xsd::pattern "[A-Z]+";
        xsd::minLength 1;
        xsd::maxLength 64
    }.

Lowers to:

    Slug: rdfs::Datatype {
        owl::onDatatype xsd::string;
        owl::withRestrictions [
            { xsd::pattern "[A-Z]+" },
            { xsd::minLength 1 },
            { xsd::maxLength 64 }
        ]
    }.

Each facet is one separate fresh blank node in a real RDF list. The initial supported forms are explicitly limited to xsd:string with xsd:length/minLength/maxLength (nonnegative integer literals) or xsd:pattern (string literal), and xsd:integer/xsd:decimal with xsd:minInclusive/maxInclusive/minExclusive/maxExclusive (supported integer/decimal literal lexical forms, including arbitrary length without machine-number truncation). Integer bases require integer facet values; decimal bases allow integer or decimal. Duplicated facets, unknown bases/facets and unsupported literal kinds fail closed. The loader does not execute the XML Schema regular expression, solve contradictory restrictions, or prove OWL DL well-formedness; it generates the shown RDF form. Explicit RDF remains available for broader vocabulary patterns and OWL datatype-definition structures.

## Class and property declaration blocks (V2)

    class Person.
    class Researcher: Person {
        rdfs::comment "Researcher";
        owl::hasKey [identifier]
    }.
    property employer as owl::ObjectProperty: Researcher -> Organization.

Equivalent RDF:

    Person: owl::Class.
    Researcher: owl::Class {
        rdfs::subClassOf Person;
        rdfs::comment "Researcher";
        owl::hasKey [identifier]
    }.
    employer: owl::ObjectProperty {
        rdfs::domain Researcher;
        rdfs::range Organization
    }.

In this unpublished V2, the default class type is owl::Class; the earlier experimental V1 used rdfs::Class and is archived separately. The explicit declaration `class Person as rdfs::Class.` selects rdfs::Class exactly instead. Default properties are rdf:Property. A comma-separated explicit `as` list replaces the default entirely: `property key as rdf::Property, owl::FunctionalProperty.` emits precisely those two rdf:type assertions. All explicit type IRIs use normal lexical resolution; there is no type guessing.

Both parent and annotation body are optional. The body is the ordinary Ebo RDF fields grammar, including multiple values, blank objects and RDF lists. Multiple comma-separated parents, domains and ranges give independent assertions, not a union or a hidden constraint. The optional property colon/arrow header uses only rdfs:domain and rdfs:range. To use schema:domainIncludes, schema:rangeIncludes, or a one-sided range, put them explicitly in the body. See [declaration blocks](../examples/ontology/blocks.ebo) and their [explicit RDF equivalent](../examples/ontology/blocks-explicit.ebo).

The existing default vocabulary declaration remains unchanged:

    :: = <https://schema.example.test/ns/core#>.
    class Address: Resource.

The two bare IRI names expand to the exact default prefix followed by Address or Resource; `::Address` is the same explicit default reference. Qualified names resolve as usual. No namespace lookup is a network fetch.

Ambiguous multiword heads such as `rdfs class Person.` and `object property employer.` remain ordinary RDF triples. The contextual `as` marker disambiguates the type selection without stealing those facts.

## Compatibility and evidence

Only the new contextual heads are recognized. enum/class/datatype/property remain ordinary identifiers in other contexts: ordinary facts, variable bindings, graph patterns, named vocabulary references and existing shape declarations are unchanged. The parser is lossless; the loader records generated statement origins and standard list-cell provenance. Standard vocabulary IRIs emitted by the sugar are canonical regardless of aliases. User-authored base datatype and facet names are resolved through the ordinary namespace mechanism.

Do not rewrite existing repeated-property ontology data into enum or datatype sugar without an RDF-isomorphism comparison: a repeated object is not a list. Use ordinary RDF shapes or explicit validation/selected inference separately.

## Named RDF term imports (V3)

    :: = <https://schema.example.test/ns/core#>.
    rdfs:: = <http://www.w3.org/2000/01/rdf-schema#>.
    owl:: = <http://www.w3.org/2002/07/owl#>.

    import { comment } from rdfs.
    import { hasKey } from owl.

    class Address: Resource {
        comment "A mailing address";
        hasKey [street, postcode];
        ::comment "A local annotation"
    }.

These declarations choose exact named RDF terms from a declared vocabulary; they do not load a module, dereference a URL, add triples, or introduce a runtime effect. The existing quoted-source module import, such as `import { item } from "module.ebo".`, retains its different semantics. Bare imported names resolve before the default vocabulary, while `::comment` explicitly names the default term and `rdfs::comment` still resolves the named prefix. The declarations are scope-wide; an undeclared prefix or conflicting named import/local binding fails closed. In nested scopes inherited aliases cannot be silently replaced.

A bare imported term also denotes that exact IRI in an expression. A named alias owns its bare module export spelling when used as an RDF term, regardless of source ordering; an explicit default RDF reference with the same spelling remains in the graph but does not replace that bare export. This is not an OWL equivalence assertion.

See [imported terms](../examples/ontology/imported.ebo) and [their exact explicit equivalent](../examples/ontology/imported-explicit.ebo). Legacy direct repeated owl:oneOf values and annotation-bearing datatype restriction nodes remain ordinary explicit RDF until a separately proven shorthand preserves their exact graph.

## Nested property declaration blocks (V4)

    class Person {
        comment "A person";
        property name as owl::DatatypeProperty -> xsd::string {
            comment "Display name"
        }.
        property address {
            schema::domainIncludes Person;
            schema::rangeIncludes Address
        }.
    }.

An arrow in a nested declaration is exactly shorthand for the top-level `property name as owl::DatatypeProperty: Person -> xsd::string { comment "Display name" }.` The enclosing class is the one explicit RDFS domain, and comma-separated ranges are separate RDFS range assertions. A nested property without an arrow requires an annotation body and has no implicit domain or range: the second declaration above is precisely `property address { schema::domainIncludes Person; schema::rangeIncludes Address }.` The schema predicates remain exactly as authored. An empty or annotation-only grouping body is also permitted and contributes no hidden domain. Use a top-level declaration for explicitly multiple domains or shared property definitions; nesting never creates a private member or changes its globally resolved IRI.

Inside a class body ordinary fields use the existing semicolon separator. Each nested property declaration terminates with its own dot, including the last before the class closing brace; the ordinary field immediately before a nested declaration requires a semicolon. Following a nested declaration, a field or another declaration can appear directly. `property name` as an ordinary predicate/object field, and `property { ... }` as an ordinary blank-object field, retain their existing graph semantics. No change is made to graph identity, alias/default namespace resolution, explicit type lists, or inference. See [nested declarations](../examples/ontology/nested.ebo) and the [exact explicit RDF equivalent](../examples/ontology/nested-explicit.ebo).
