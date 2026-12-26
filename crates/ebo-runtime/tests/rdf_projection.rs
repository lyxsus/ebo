use ebo_modules::{Program, Source};
use ebo_runtime::program::{Engine, Value};

const IMPORTS: &str = "...std::prelude. ...std::rdf::prelude. ...std::collections. ...std::json.";
fn run(code: &str, document: &str) -> ebo_modules::Result<Value> {
    let source = Source::new("main", format!("{IMPORTS} {code}"));
    let p = Program::link(source, |_, path| {
        assert!(matches!(path, "src::left" | "src::right"));
        Ok(Source::new(path, document))
    })?;
    let mut deny = |_: &str, _: &str| panic!("unexpected host read");
    let mut engine = Engine::new(&p, &mut deny);
    Ok(engine.run_checked(Some("result"))?.values.pop().unwrap().1)
}

fn reflected(body: &str, output: &str, fuel: usize) -> String {
    let code = format!("{IMPORTS} pub read(g:Graph):{output}={body}.");
    format!(
        r#"...std::logic::prelude. p=reflect(parseProgram({})).
        result=invokeGraph(p,"read",[dataset(src::left)],(inputs:["Graph"],output:"{output}",fuel:{fuel}))."#,
        serde_json::to_string(&code).unwrap()
    )
}

fn check_both(body: &str, data: &str, expected: bool) {
    for code in [
        format!("g=dataset(src::left). result={body}."),
        reflected(body, "Bool", 10000),
    ] {
        let result = run(&code, data).unwrap();
        assert!(matches!(result,Value::Bool(v) if v == expected), "{code}");
    }
}

#[test]
fn inventory_retains_empty_headers_and_their_quoted_binding() {
    let input = r#"
        :: = <urn:t:>.
        review describes <<(room source <<(_:a links _:b)>>)>>.
        graph loans { book serial "-007"^^<http://www.w3.org/2001/XMLSchema#integer>. }.
        graph available {}.
        graph _:a {}.
        graph loans { book title "thé\u007F"@fr--ltr. }.
    "#;
    let body = r#"{
        es=graphEntries(g).
        assertedRows=triples(es[0]::graph).
        outer=termComponents(assertedRows[0]::object).
        inner=termComponents(outer::object).
        named=triples(es[1]::graph).
        amount=termComponents(named[0]::object).
        title=termComponents(named[1]::object).
        count(es)==4 & es[0]::kind=="default" & isNull(es[0]::name)
        & count(assertedRows)==1 & outer::kind=="triple" & inner::kind=="triple"
        & outer::subject==<urn:t:room> & inner::predicate==<urn:t:links>
        & es[1]::kind=="iri" & es[1]::name==<urn:t:loans> & count(named)==2
        & amount::kind=="literal" & amount::lexical=="-007"
        & amount::datatype==<http://www.w3.org/2001/XMLSchema#integer>
        & isNull(amount::language) & isNull(amount::direction)
        & title::language=="fr" & title::direction=="ltr" & title::lexical=="thé\u007F"
        & title::datatype==<http://www.w3.org/1999/02/22-rdf-syntax-ns#dirLangString>
        & es[2]::name==<urn:t:available> & count(triples(es[2]::graph))==0
        & es[3]::kind=="blank" & count(triples(es[3]::graph))==0
        & termComponents(es[3]::name)::kind=="blank"
        & termComponents(inner::subject)::value==es[3]::name
        & inner::object!=es[3]::name
    }"#;
    check_both(body, input, true);
    check_both(body, &input.replace("graph _:a", "graph _:b"), false);
}

#[test]
fn entries_keep_graph_scope_across_independent_loads_and_transfer() {
    let input = ":: = <urn:t:>. _:x p _:x. graph _:x { _:x p _:x. }.";
    let code = r#"
        es=graphEntries(dataset(src::left,src::right)).
        facts=triples(es[0]::graph).
        result=count(es)==3 & count(facts)==2 & es[1]::name!=es[2]::name
          & es[1]::name==facts[0]::subject & es[2]::name==facts[1]::subject
          & triples(es[1]::graph)[0]::object==es[1]::name
          & triples(es[2]::graph)[0]::object==es[2]::name.
    "#;
    assert!(matches!(run(code, input).unwrap(), Value::Bool(true)));
    let call =
        reflected("graphEntries(g)", "List", 1000).replace("result=invokeGraph", "es=invokeGraph");
    let code = format!(
        "{call} result=es[1]::name==triples(es[0]::graph)[0]::subject & es[1]::name==triples(es[1]::graph)[0]::object."
    );
    assert!(matches!(run(&code, input).unwrap(), Value::Bool(true)));
}

#[test]
fn quoted_children_remain_typed_at_each_level() {
    let data = r#":: = <urn:k:>. a p <<(b q <<(c r <<(d s <<(e t "e\u0301  )>> \" \\ "@ar--rtl)>>)>>)>>)>>."#;
    check_both(
        r#"{
        a=termComponents(triples(g)[0]::object).
        b=termComponents(a::object).
        c=termComponents(b::object).
        d=termComponents(c::object).
        raw=termComponents(d::object).
        id=termComponents(d::subject).
        count(triples(g))==1 & id::kind=="iri" & id::value==<urn:k:e>
        & b::predicate==<urn:k:r> & d::predicate==<urn:k:t>
        & raw::lexical=="e\u0301  )>> \" \\ " & raw::language=="ar" & raw::direction=="rtl"
    }"#,
        data,
        true,
    );
}

#[test]
fn projection_enforces_types_size_and_fuel() {
    let data = ":: = <urn:t:>. graph spare {}.";
    check_both(
        "count(graphEntries(g))==2 & count(triples(graphEntries(g)[0]::graph))==0",
        data,
        true,
    );
    for code in ["result=graphEntries(1).", "result=termComponents([])."] {
        let p = Program::link(
            Source::new("bad", format!("{IMPORTS} {code}")),
            |_, _| panic!(),
        )
        .unwrap();
        let diagnostics = ebo_runtime::static_check::analyze(&p).diagnostics;
        assert_eq!(diagnostics[0].1.code, "T001");
        assert_eq!(run(code, data).err().unwrap().code, "D004");
    }
    // Text that resembles a blank must still be a literal.
    check_both(r#"termComponents("_:label")::kind=="literal""#, data, true);
    let text = "x".repeat(65537);
    let code = format!("result=termComponents(\"{text}\").");
    assert!(
        run(&code, data)
            .err()
            .unwrap()
            .message
            .contains("byte budget")
    );
    let many = (0..240)
        .map(|i| format!("graph <urn:g{i}> {{}}. "))
        .collect::<String>();
    let low = reflected("count(graphEntries(g))", "Int", 120);
    assert!(
        run(&low, &many)
            .err()
            .unwrap()
            .message
            .contains("fuel exhausted")
    );
    assert!(matches!(
        run(&reflected("count(graphEntries(g))", "Int", 1000), &many).unwrap(),
        Value::Integer(241)
    ));
}
