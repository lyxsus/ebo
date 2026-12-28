use ebo_modules::{Program, Source};
use ebo_runtime::program::{Engine, Value};

const IMPORTS: &str =
    "...std::prelude. ...std::rdf::prelude. ...std::collections. ...std::json. rdf=std::rdf.";

fn run(code: &str, input: &str) -> ebo_modules::Result<Value> {
    let program = Program::link(
        Source::new("main", format!("{IMPORTS} {code}")),
        |_, path| {
            assert!(matches!(path, "src::input" | "src::other"));
            Ok(Source::new(path, input))
        },
    )?;
    let mut deny = |_: &str, _: &str| panic!("unexpected host read");
    let mut engine = Engine::new(&program, &mut deny);
    Ok(engine.run_checked(Some("result"))?.values.pop().unwrap().1)
}

#[test]
fn graph_entries_round_trip_default_named_empty_and_shared_blank_graphs() {
    let input = r#"
        :: = <urn:entry:>.
        _:same p <<(_:same q "041"^^<http://www.w3.org/2001/XMLSchema#integer>)>>.
        graph <urn:entry:named> { _:same p <urn:entry:o>. }.
        graph <urn:entry:empty> {}.
        graph _:same {}.
    "#;
    let code = r#"
        before=dataset(src::input).
        after=rdf::fromGraphEntries(graphEntries(before)).
        entries=graphEntries(after).
        result=isomorphic(before,after)
          & count(entries)==4
          & entries[0]::kind=="default"
          & entries[2]::name==<urn:entry:empty>
          & count(triples(entries[2]::graph))==0
          & entries[3]::kind=="blank"
          & entries[3]::name==triples(entries[0]::graph)[0]::subject
          & entries[3]::name==triples(entries[1]::graph)[0]::subject.
    "#;
    assert!(matches!(run(code, input).unwrap(), Value::Bool(true)));
}

#[test]
fn invalid_entries_refuse_reconstruction_without_partial_results() {
    let code = r#"
        d=dataset(src::input).
        good=graphEntries(d)[0].
        bad=(kind:"iri",name:"relative",graph:good::graph).
        result=rdf::fromGraphEntries([good,bad]).
    "#;
    let error = run(code, ":: = <urn:entry:>. graph spare {}.")
        .err()
        .unwrap();
    assert_eq!(error.code, "D004");
    assert_eq!(error.message, "named graph entry requires an IRI name");
}

#[test]
fn independently_loaded_blank_scopes_remain_distinct() {
    let input = ":: = <urn:entry:>. _:local p _:local. graph _:local { _:local p _:local. }.";
    let code = r#"
        before=dataset(src::input,src::other).
        after=rdf::fromGraphEntries(graphEntries(before)).
        entries=graphEntries(after).
        result=isomorphic(before,after)
          & entries[1]::name!=entries[2]::name
          & triples(entries[1]::graph)[0]::subject==entries[1]::name
          & triples(entries[2]::graph)[0]::subject==entries[2]::name.
    "#;
    assert!(matches!(run(code, input).unwrap(), Value::Bool(true)));
}
