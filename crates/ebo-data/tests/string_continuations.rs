use ebo_data::Dataset;
use ebo_runtime::lang::format;
use ebo_syntax::{Entry, parse};
use oxrdf::{Literal, NamedNode, Triple, vocab::xsd};

fn term(name: &str) -> NamedNode {
    NamedNode::new(format!("urn:continued:{name}")).unwrap()
}

#[test]
fn explicit_strings_preserve_exact_bytes_language_datatype_and_real_newline() {
    let source = ":: = <urn:continued:>. xsd:: = <http://www.w3.org/2001/XMLSchema#>.\nA { p \"مرحبا 😀 \\\n    \\u0020world\\nnext\"; q \"hello \\\n    there\"@en; r \"first \\\n    second\"^^xsd::string; s \"line\\nnext\" }.";
    let exact = ":: = <urn:continued:>. xsd:: = <http://www.w3.org/2001/XMLSchema#>. A { p \"مرحبا 😀 \\u0020world\\nnext\"; q \"hello there\"@en; r \"first second\"^^xsd::string; s \"line\\nnext\" }.";
    for source in [source.to_owned(), source.replace('\n', "\r\n")] {
        let data = Dataset::parse(&source).unwrap();
        let reference = Dataset::parse(exact).unwrap();
        assert!(data.is_isomorphic_to(&reference));
        let graph = data.default_graph();
        assert!(graph.contains(&Triple::new(
            term("A"),
            term("p"),
            Literal::new_simple_literal("مرحبا 😀  world\nnext")
        )));
        assert!(graph.contains(&Triple::new(
            term("A"),
            term("q"),
            Literal::new_language_tagged_literal("hello there", "en").unwrap()
        )));
        assert!(graph.contains(&Triple::new(
            term("A"),
            term("r"),
            Literal::new_typed_literal("first second", xsd::STRING)
        )));
        assert!(graph.contains(&Triple::new(
            term("A"),
            term("s"),
            Literal::new_simple_literal("line\nnext")
        )));
        let formatted = format(&parse(&source, Entry::Dataset)).unwrap();
        assert!(
            Dataset::parse(&formatted)
                .unwrap()
                .is_isomorphic_to(&reference)
        );
        assert!(
            Dataset::parse(&data.to_ebo())
                .unwrap()
                .is_isomorphic_to(&reference)
        );
    }
}

#[test]
fn continued_directional_language_literal_is_exact() {
    let source = ":: = <urn:continued:>. A p \"ظا\\\n    هر\"@ar--rtl.";
    let explicit = ":: = <urn:continued:>. A p \"ظاهر\"@ar--rtl.";
    assert!(
        Dataset::parse(source)
            .unwrap()
            .is_isomorphic_to(&Dataset::parse(explicit).unwrap())
    );
}
