use ebo_runtime as _;
use ebo_modules::{Profile, Program, Source};

fn deny(_: &str, path: &str) -> Result<Source, String> {
    panic!("unexpected host module read: {path}")
}

#[test]
fn alias_export_priority_is_independent_of_default_term_order() {
    for profile in [Profile::Explicit, Profile::Legacy] {
        for body in [
            "class A { ::comment \"local\"; comment \"imported\" }.",
            "class A { comment \"imported\"; ::comment \"local\" }.",
        ] {
            let source = format!(
                ":: = <urn:local:>. rdfs:: = <http://www.w3.org/2000/01/rdf-schema#>. import {{ comment }} from rdfs. {body}"
            );
            let program =
                Program::link(Source::new("alias.ebo", source).with_profile(profile), deny)
                    .unwrap();
            let terms = program.candidates(0, "comment");
            assert_eq!(terms.len(), 1);
            assert_eq!(
                terms[0].iri.as_ref().unwrap().as_str(),
                "http://www.w3.org/2000/01/rdf-schema#comment"
            );
            assert_eq!(program.modules().len(), 1);
        }
    }
}

#[test]
fn conflicting_bindings_and_inherited_aliases_refuse_without_host_reads() {
    for source in [
        "rdfs:: = <http://www.w3.org/2000/01/rdf-schema#>. import { comment } from rdfs. comment = 2.",
        "import { comment } from missing. result = 1.",
        "rdfs:: = <http://www.w3.org/2000/01/rdf-schema#>. import { comment } from rdfs. result = { comment = 2. comment }.",
        "rdfs:: = <http://www.w3.org/2000/01/rdf-schema#>. import { comment } from rdfs. result = { owl:: = <http://www.w3.org/2002/07/owl#>. import { comment } from owl. comment }.",
    ] {
        assert!(
            Program::link(
                Source::new("conflict.ebo", source).with_profile(Profile::Explicit),
                deny
            )
            .is_err(),
            "{source}"
        );
    }
}
