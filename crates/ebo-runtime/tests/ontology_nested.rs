use ebo_modules::{Profile, Program, Source};
use ebo_runtime::program::{Engine, Value};

fn deny(_: &str, path: &str) -> Result<Source, String> {
    panic!("unexpected host read: {path}")
}

#[test]
fn nested_property_is_exact_in_checked_graph_literal() {
    for profile in [Profile::Explicit, Profile::Legacy] {
        let source = r#"
            ...std::prelude.
            ...std::rdf::prelude.
            :: = <urn:local:>.
            rdfs:: = <http://www.w3.org/2000/01/rdf-schema#>.
            owl:: = <http://www.w3.org/2002/07/owl#>.
            rdf:: = <http://www.w3.org/1999/02/22-rdf-syntax-ns#>.
            import { comment } from rdfs.
            pub result = isomorphic(
                graph { class Person { property name as owl::DatatypeProperty -> Text { comment "x" }. }. },
                graph { Person: owl::Class. name: owl::DatatypeProperty { rdfs::domain Person; rdfs::range Text; rdfs::comment "x" }. }
            ).
        "#;
        let program = Program::link(
            Source::new("nested.ebo", source).with_profile(profile),
            deny,
        )
        .unwrap();
        let report = Engine::new(&program, &mut deny)
            .run_checked(Some("result"))
            .unwrap();
        assert!(matches!(&report.values[0].1, Value::Bool(true)));
    }
}
