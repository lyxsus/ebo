use ebo_modules::{Profile, Program, Source};
use ebo_runtime::program::{Engine, Value};

fn deny(_: &str, path: &str) -> Result<Source, String> {
    panic!("unexpected host read: {path}")
}

#[test]
fn bare_alias_is_exact_in_graphs_and_iri_expressions() {
    for profile in [Profile::Explicit, Profile::Legacy] {
        let source = r#"
            ...std::prelude.
            ...std::rdf::prelude.
            :: = <https://schema.example.test/ns/core#>.
            rdfs:: = <http://www.w3.org/2000/01/rdf-schema#>.
            owl:: = <http://www.w3.org/2002/07/owl#>.
            import { comment } from rdfs.
            import { hasKey } from owl.
            pub result = comment == rdfs::comment & ::comment != comment &
                hasKey == owl::hasKey &
                isomorphic(
                    graph { class Address { comment "x"; hasKey [id]; ::comment "local" }. },
                    graph { Address: owl::Class { rdfs::comment "x"; owl::hasKey [id]; ::comment "local" }. }
                ).
        "#;
        let program =
            Program::link(Source::new("alias.ebo", source).with_profile(profile), deny).unwrap();
        let report = Engine::new(&program, &mut deny)
            .run_checked(Some("result"))
            .unwrap();
        assert!(matches!(&report.values[0].1, Value::Bool(true)));
    }
}

#[test]
fn nested_alias_is_lexical_and_does_not_change_explicit_default() {
    let source = r#"
        :: = <urn:local:>.
        pub result = {
            rdfs:: = <http://www.w3.org/2000/01/rdf-schema#>.
            import { comment } from rdfs.
            comment == rdfs::comment & ::comment != comment
        }.
    "#;
    let program = Program::link(
        Source::new("nested.ebo", source).with_profile(Profile::Explicit),
        deny,
    )
    .unwrap();
    let report = Engine::new(&program, &mut deny)
        .run_checked(Some("result"))
        .unwrap();
    assert!(matches!(&report.values[0].1, Value::Bool(true)));
}
