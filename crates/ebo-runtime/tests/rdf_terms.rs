use ebo_modules::{Program, Source};
use ebo_runtime::program::{Engine, Value};

const IMPORTS: &str =
    "...std::prelude. ...std::rdf::prelude. ...std::collections. ...std::json. rdf=std::rdf.";

fn run(code: &str) -> ebo_modules::Result<Value> {
    let program = Program::link(Source::new("main", format!("{IMPORTS} {code}")), |_, _| {
        panic!("unexpected source read")
    })?;
    let mut deny = |_: &str, _: &str| panic!("unexpected host read");
    let mut engine = Engine::new(&program, &mut deny);
    Ok(engine.run_checked(Some("result"))?.values.pop().unwrap().1)
}

#[test]
fn iri_literal_and_quoted_constructors_keep_rdf_term_values() {
    let code = r#"
        s=rdf::iri("urn:term:s"). p=rdf::iri("urn:term:p").
        a=rdf::literal("041",datatype:rdf::iri("http://www.w3.org/2001/XMLSchema#integer")).
        b=rdf::literal("41",datatype:rdf::iri("http://www.w3.org/2001/XMLSchema#integer")).
        lang=rdf::literal("colour",language:"en-gb").
        q=rdf::quoted(s,p,a).
        qa=termComponents(q)::object.
        la=termComponents(lang).
        result=termComponents(qa)::lexical=="041" & a!=b
          & la::lexical=="colour" & la::language=="en-gb".
    "#;
    assert!(matches!(run(code).unwrap(), Value::Bool(true)));
}

#[test]
fn invalid_iris_languages_and_quoted_positions_are_rejected() {
    for code in [
        r#"result=rdf::iri("relative/path")."#,
        r#"result=rdf::literal("x",language:"not a language tag")."#,
        r#"result=rdf::literal("x",datatype:"urn:not-an-iri-value")."#,
        r#"result=rdf::quoted(rdf::literal("x",language:"en"),rdf::iri("urn:p"),rdf::iri("urn:o"))."#,
        r#"result=rdf::quoted(rdf::iri("urn:s"),rdf::literal("p",language:"en"),rdf::iri("urn:o"))."#,
    ] {
        assert!(run(code).is_err(), "accepted invalid constructor: {code}");
    }
}

#[test]
fn nested_quoted_construction_has_an_explicit_limit() {
    let mut term = r#"rdf::iri("urn:leaf")"#.to_owned();
    for i in 0..40 {
        term = format!("rdf::quoted(rdf::iri(\"urn:s{i}\"),rdf::iri(\"urn:p\"),{term})");
    }
    assert!(run(&format!("result={term}.")).is_err());
}
