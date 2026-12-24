use ebo_data::{
    Dataset, ExportError, Format,
    RdfVersion::{V11, V12},
};
use ebo_runtime as _;
use oxrdf::{
    Dataset as Quads, GraphName, Literal, NamedNode, TermRef, Triple,
    dataset::CanonicalizationAlgorithm, vocab::xsd,
};
use oxttl::{NQuadsParser, NTriplesParser, TriGParser, TurtleParser};

const ALL: [&str; 10] = [
    include_str!("../../../examples/data.ebo"),
    include_str!("../../../examples/data/identity.ebo"),
    include_str!("../../../examples/data/itinerary.ebo"),
    include_str!("../../../examples/data/ontology.ebo"),
    include_str!("../../../examples/data/program.ebo"),
    include_str!("../../../examples/data/sources.ebo"),
    include_str!("../../../examples/names/defaults.ebo"),
    include_str!("../../../examples/neural/frame.ebo"),
    include_str!("../../../examples/ui/cards.ebo"),
    include_str!("../../../examples/ui/hypotheses.ebo"),
];

fn rebuilt(source: &str) -> Dataset {
    let first = Dataset::parse(source).unwrap();
    let written = first.to_ebo();
    assert_eq!(first.export(Format::Ebo).unwrap(), written);
    let second = Dataset::parse(&written).unwrap();
    assert!(first.is_isomorphic_to(&second), "{source}\n{written}");
    assert_eq!(second.to_ebo(), written);
    assert_eq!(Dataset::parse(source).unwrap().to_ebo(), written);
    second
}

fn check_standard(dataset: &Dataset, target: Format) {
    let mut expected: Quads = dataset
        .graphs()
        .flat_map(|(name, graph)| {
            graph
                .triples()
                .map(|triple| triple.into_owned().in_graph(name.clone()))
        })
        .collect();
    let text = dataset.export(target).unwrap();
    let bytes = text.as_bytes();
    let mut actual: Quads = match target {
        Format::TriG(_) => TriGParser::new()
            .for_slice(bytes)
            .map(Result::unwrap)
            .collect(),
        Format::NQuads(_) => NQuadsParser::new()
            .for_slice(bytes)
            .map(Result::unwrap)
            .collect(),
        Format::Turtle(_) => TurtleParser::new()
            .for_slice(bytes)
            .map(|t| t.unwrap().in_graph(GraphName::DefaultGraph))
            .collect(),
        Format::NTriples(_) => NTriplesParser::new()
            .for_slice(bytes)
            .map(|t| t.unwrap().in_graph(GraphName::DefaultGraph))
            .collect(),
        Format::Ebo => unreachable!(),
    };
    // This library exposes only quads, so catalogue tests are separate.
    expected.canonicalize(CanonicalizationAlgorithm::Unstable);
    actual.canonicalize(CanonicalizationAlgorithm::Unstable);
    assert_eq!(actual, expected, "{target:?}\n{text}");
}

#[test]
fn every_data_fixture_round_trips_independently_of_its_source() {
    for source in ALL {
        let dataset = rebuilt(source);
        check_standard(&dataset, Format::TriG(V12));
        if dataset.named_graphs().len() == 0 {
            check_standard(&dataset, Format::Turtle(V12));
            check_standard(&dataset, Format::NTriples(V12));
        }
        if dataset.named_graphs().all(|(_, g)| g.triples().len() != 0) {
            check_standard(&dataset, Format::NQuads(V12));
        }
    }
}

#[test]
fn json_escapes_language_tags_and_numeric_lexical_forms() {
    let data = rebuilt(
        r#"namespace "urn:x:".
        s { p + # sign and digits can be separated
            001, -0, 1.00, 01E+03, -0.1e-02, true, false, "not a number"^^<http://www.w3.org/2001/XMLSchema#integer>;
            name "a@b"@EN-us, "a@b"@en-US, "✍"@en--ltr;
            text "\"\\\/\b\f\n\r\t\u0000\u001f\u007F\uD83D\uDE03";
            other <https://example.org/თბილისი#x%23y> }."#,
    );
    assert_eq!(data.triple_count(), 12);
    let iri = |s: &str| NamedNode::new(format!("urn:x:{s}")).unwrap();
    let g = data.default_graph();
    for (lexical, datatype) in [
        ("+001", xsd::INTEGER),
        ("-0", xsd::INTEGER),
        ("1.00", xsd::DECIMAL),
        ("01E+03", xsd::DOUBLE),
        ("-0.1e-02", xsd::DOUBLE),
        ("true", xsd::BOOLEAN),
        ("false", xsd::BOOLEAN),
        ("not a number", xsd::INTEGER),
    ] {
        assert!(g.contains(&Triple::new(
            iri("s"),
            iri("p"),
            Literal::new_typed_literal(lexical, datatype)
        )));
    }
    let text = Literal::new_simple_literal("\"\\/\u{8}\u{c}\n\r\t\0\u{1f}\u{7f}😃");
    assert!(g.contains(&Triple::new(iri("s"), iri("text"), text)));
    for format in [
        Format::TriG(V12),
        Format::NQuads(V12),
        Format::Turtle(V12),
        Format::NTriples(V12),
    ] {
        check_standard(&data, format);
    }
}

#[test]
fn named_blanks_in_quotations_and_empty_graph_headers_share_output_labels() {
    let d = rebuilt(
        ":: = <urn:x:>. graph _:x {}. graph g { a p <<(_:x y <<(_:z p _:x)>>)>>. }. _:z p _:x.",
    );
    assert_eq!(d.blank_count(), 2);
    assert_eq!(d.triple_count(), 2);
    let text = d.export(Format::TriG(V12)).unwrap();
    assert!(text.contains("GRAPH _:b1 {}"));
    assert_eq!(text.matches("_:b1").count(), 4);
    assert_eq!(
        d.export(Format::NQuads(V12)),
        Err(ExportError::EmptyNamedGraphs)
    );
    let with_content =
        rebuilt(":: = <urn:x:>. graph _:x { _:x p <<(_:x y <<(_:z p _:x)>>)>>. }. _:z p _:x.");
    check_standard(&with_content, Format::NQuads(V12));
    check_standard(&with_content, Format::TriG(V12));
}

#[test]
fn refusal_prevents_silent_loss_in_every_restricted_target() {
    let named = rebuilt("graph <urn:empty> {}.");
    assert_eq!(named.to_ebo(), "graph <urn:empty> {}.\n");
    assert_eq!(
        named.export(Format::TriG(V11)).unwrap(),
        "GRAPH <urn:empty> {}\n"
    );
    for version in [V11, V12] {
        for format in [Format::NTriples(version), Format::Turtle(version)] {
            assert_eq!(named.export(format), Err(ExportError::NamedGraphs));
        }
        assert_eq!(
            named.export(Format::NQuads(version)),
            Err(ExportError::EmptyNamedGraphs)
        );
    }
    let quoted = rebuilt(":: = <urn:x:>. a p <<(a q b)>>.");
    let directed = rebuilt(r#":: = <urn:x:>. a label "بو"@ar--rtl."#);
    let old = rebuilt(":: = <urn:x:>. a p [_, a, a, {}].");
    for format in [
        Format::TriG(V11),
        Format::NQuads(V11),
        Format::Turtle(V11),
        Format::NTriples(V11),
    ] {
        assert_eq!(quoted.export(format), Err(ExportError::TripleTerms));
        assert_eq!(
            directed.export(format),
            Err(ExportError::DirectionalLiterals)
        );
        check_standard(&old, format);
    }
}

#[test]
fn shared_list_tails_and_cycles_are_preserved_as_explicit_triples() {
    let d = rebuilt(
        ":: = <urn:x:>. rdf:: = <http://www.w3.org/1999/02/22-rdf-syntax-ns#>.
        a p _:head. b p _:tail. _:head { rdf::first a; rdf::rest _:tail }.
        _:tail { rdf::first b; rdf::rest _:head }.",
    );
    assert_eq!(d.blank_count(), 2);
    assert_eq!(d.triple_count(), 6);
    assert_eq!(
        d.default_graph()
            .triples()
            .filter(|t| matches!(t.object, TermRef::BlankNode(_)))
            .count(),
        4
    );
    check_standard(&d, Format::TriG(V11));
}

#[test]
fn empty_documents_and_empty_graphs_have_distinct_semantics() {
    for source in ["", "# comment", "namespace x \"urn:x:\"."] {
        let d = rebuilt(source);
        assert_eq!(d.to_ebo(), "");
        assert_eq!(d.graphs().len(), 1);
    }
    let d = rebuilt("graph _:s {}. graph _:t {}. graph _:s {}.");
    assert_eq!(d.named_graphs().len(), 2);
    assert_eq!(d.triple_count(), 0);
}
