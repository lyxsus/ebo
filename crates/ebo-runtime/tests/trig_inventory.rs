use ebo_data::{
    Dataset, ExportError, Format,
    RdfVersion::{V11, V12},
};
use ebo_runtime::view::Data;
use oxrdf::{
    BlankNode, GraphName, Literal, NamedNode, Triple,
    vocab::{rdf, xsd},
};

fn load(source: &str) -> Dataset {
    Data::load("input.trig", source.as_bytes()).unwrap().dataset
}
fn iri(value: &str) -> NamedNode {
    NamedNode::new(format!("urn:t:{value}")).unwrap()
}
fn name(value: &str) -> GraphName {
    iri(value).into()
}

#[test]
fn unasserted_iri_is_distinct_from_no_graph() {
    let expected = Dataset::from_quads([name("unset")], []);
    let actual = load("GRAPH <urn:t:unset> {}");
    assert!(actual.is_isomorphic_to(&expected));
    assert!(!actual.is_isomorphic_to(&load("{}")));
    assert_eq!(
        actual.export(Format::NQuads(V11)),
        Err(ExportError::EmptyNamedGraphs)
    );
    let text = actual.export(Format::TriG(V11)).unwrap();
    assert!(load(&text).is_isomorphic_to(&expected));
}

#[test]
fn blank_header_is_bound_to_the_same_quoted_node_in_one_load_only() {
    // Independently assemble the expected dataset from RDF values.
    let a = BlankNode::new("subject").unwrap();
    let b = BlankNode::new("object").unwrap();
    let quote = Triple::new(
        iri("entry"),
        iri("at"),
        Triple::new(a.clone(), iri("next"), b.clone()),
    );
    let q = Triple::new(iri("root"), iri("says"), quote).in_graph(GraphName::DefaultGraph);
    let named = Triple::new(b, iri("points"), a.clone()).in_graph(name("seen"));
    let expected = Dataset::from_quads([a.into(), name("seen")], [q, named]);
    let source = r#"PREFIX : <urn:t:>
        GRAPH _:x { # empty, but this blank is also a quoted subject
        }
        :root :says <<(:entry :at <<(_:x :next _:y)>>)>> .
        :seen { _:y :points _:x }
        _:x {}"#;
    let actual = load(source);
    assert!(actual.is_isomorphic_to(&expected));
    // Check the actual binding independently of the isomorphism routine.
    let (GraphName::BlankNode(header), graph) = actual.named_graphs().next().unwrap() else {
        panic!("expected a blank graph name");
    };
    assert_eq!(graph.triples().len(), 0);
    let row = actual
        .graph(&name("seen"))
        .unwrap()
        .triples()
        .next()
        .unwrap()
        .into_owned();
    assert_eq!(row.object, header.clone().into());
    let oxrdf::NamedOrBlankNode::BlankNode(other) = row.subject else {
        panic!("expected a blank subject")
    };
    assert_ne!(header, &other);
    assert!(actual.default_graph().contains(&Triple::new(
        iri("root"),
        iri("says"),
        Triple::new(
            iri("entry"),
            iri("at"),
            Triple::new(header.clone(), iri("next"), other)
        )
    )));
    assert!(!actual.is_isomorphic_to(&load(&source.replace("_:x {", "_:y {"))));
    assert_eq!(actual.merge(&load(source)).blank_count(), 4);
    assert_eq!(actual.merge(&actual).blank_count(), 2);
    let saved = actual.export(Format::TriG(V12)).unwrap();
    assert!(load(&saved).is_isomorphic_to(&expected));
}

#[test]
fn catalogue_follows_declarations_and_uses_the_prefixes_in_force() {
    let source = r#"BASE <https://example.org/a/> PREFIX x: <urn:t:>
        x:one { x:s x:p x:o }
        graph x:two { }  <empty> {}  x:three { x:s x:p x:o }
        x:two { x:s x:p x:o } x:one {}
        PREFIX x: <urn:other:> x:two {} BASE <https://example.org/b/> <empty> {}
        GRAPH [] {} [] { } {}"#;
    let actual = load(source);
    let headers = actual
        .graphs()
        .map(|(k, g)| {
            (
                match k {
                    GraphName::DefaultGraph => "default",
                    GraphName::NamedNode(n) => n.as_str(),
                    GraphName::BlankNode(_) => "blank",
                },
                g.triples().len(),
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        headers,
        [
            ("default", 0),
            ("urn:t:one", 1),
            ("urn:t:two", 1),
            ("https://example.org/a/empty", 0),
            ("urn:t:three", 1),
            ("urn:other:two", 0),
            ("https://example.org/b/empty", 0),
            ("blank", 0),
            ("blank", 0)
        ]
    );
    assert_eq!(actual.blank_count(), 2);
}

#[test]
fn comments_quotes_escapes_and_real_probe_shaped_data_are_unchanged() {
    let source = r##"PREFIX : <urn:t:>
        # GRAPH <urn:bogus> {}
        <urn:ebo:header> a <urn:ebo:header> .
        :s :p "x {} \" #", 'y {}', """a { # }
        GRAPH _:notAName {}""", '''z {}''' .
        <https://example.org/#key> { :s :p "0003"^^<http://www.w3.org/2001/XMLSchema#integer> }
        :a\#b { # ignore } <urn:bogus> {}
        }
        :c\'d {}"##;
    let d = load(source);
    assert_eq!(
        (d.named_graphs().len(), d.triple_count(), d.blank_count()),
        (3, 6, 0)
    );
    assert_eq!(d.graph(&name("a#b")).unwrap().triples().len(), 0);
    assert_eq!(d.graph(&name("c'd")).unwrap().triples().len(), 0);
    let probe = NamedNode::new("urn:ebo:header").unwrap();
    assert!(
        d.default_graph()
            .contains(&Triple::new(probe.clone(), rdf::TYPE, probe))
    );
    assert!(d.default_graph().contains(&Triple::new(
        iri("s"),
        iri("p"),
        Literal::new_simple_literal("a { # }\n        GRAPH _:notAName {}")
    )));
    let key = GraphName::NamedNode(NamedNode::new("https://example.org/#key").unwrap());
    assert!(d.graph(&key).unwrap().contains(&Triple::new(
        iri("s"),
        iri("p"),
        Literal::new_typed_literal("0003", xsd::INTEGER)
    )));
}

#[test]
fn errors_still_refer_to_the_original_input() {
    for input in [
        "<urn:g> {} bad:name {}",
        "GRAPH <urn:bad> { } <urn:x> {",
        "GRAPH {}",
    ] {
        let problem = oxttl::TriGParser::new()
            .for_slice(input.as_bytes())
            .find_map(Result::err)
            .unwrap();
        assert_eq!(
            Data::load("broken.trig", input.as_bytes()).unwrap_err(),
            format!("invalid TriG ({problem})")
        );
    }
}

#[test]
fn empty_blocks_do_not_change_collections_or_annotations() {
    let content = r#"PREFIX : <urn:t:>
        :graph { :a :b :c {| :source :book |} . :s :p ( _:x "a" [ :a :b ] ) }"#;
    let expected = load(content).merge(&Dataset::from_quads([name("empty")], []));
    let data = load(&format!("{content} :empty {{# comment\r}}"));
    assert!(data.is_isomorphic_to(&expected));
    let saved = data.export(Format::TriG(V12)).unwrap();
    assert!(load(&saved).is_isomorphic_to(&expected));
}

#[test]
fn checked_load_exposes_both_empty_names_and_the_quoted_binding() {
    use ebo_modules::{Program, Source};
    use ebo_runtime::program::{Engine, Value};

    let code = r#"...std::prelude. ...std::rdf::prelude. ...std::collections.
        es=graphEntries(load("case.trig")).
        q=termComponents(triples(es[0]::graph)[0]::object).
        lit=termComponents(q::object).
        result=count(es)==3 & es[0]::kind=="default"
         & es[1]::kind=="blank" & es[1]::name==q::subject
         & es[2]::kind=="iri" & es[2]::name==<urn:t:empty>
         & count(triples(es[1]::graph))==0 & count(triples(es[2]::graph))==0
         & lit::lexical=="a\u007F" & lit::direction=="rtl"."#;
    let source = r#"PREFIX : <urn:t:> _:x {} :empty {} :s :p <<(_:x :k "a\u007F"@fr--rtl)>> ."#;
    let p = Program::link(Source::new("main.ebo", code), |_, _| panic!()).unwrap();
    let mut read = |_: &str, path: &str| {
        assert_eq!(path, "case.trig");
        Ok(Source::new(path, source))
    };
    let report = Engine::new(&p, &mut read)
        .run_checked(Some("result"))
        .unwrap();
    assert!(matches!(report.values[0].1, Value::Bool(true)));
}
