use ebo_modules::{Program, Source};
use ebo_runtime::program::{Engine, Value};

fn run(source: &str) -> ebo_modules::Result<Value> {
    let p = Program::link(Source::new("main.ebo", source), |_, path| {
        panic!("unexpected import {path}")
    })?;
    Engine::new(&p, &mut |_, path| panic!("unexpected read {path}")).select("result")
}

#[test]
fn round_trip_scopes_and_lexical_forms() {
    let result = run(r#"
        ...std::prelude. ...std::rdf::prelude. :: = <urn:test:>.
        a = graph {
            _:same p <<(_:same q "041"^^<http://www.w3.org/2001/XMLSchema#integer>)>>.
            _:same q "colour"@en. _:same q "041"^^<http://www.w3.org/2001/XMLSchema#integer>. _:same q "41"^^<http://www.w3.org/2001/XMLSchema#integer>.
        }.
        b = graph { _:same q "colour"@en. }.
        copy = std::rdf::fromTriples(concat(triples(a),triples(b),triples(a))).
        result = isomorphic(copy,dataset(a,b)) & copy == dataset(a,b) & count(triples(copy)) == 5.
    "#).unwrap();
    assert!(matches!(result, Value::Bool(true)));
}

#[test]
fn invalid_and_oversize_inputs() {
    for (input, expected) in [
        (
            r#"[(subject: "urn:s", predicate: <urn:p>, object: <urn:o>)]"#,
            "subject",
        ),
        (
            r#"[(subject: <urn:s>, predicate: <urn:p>, object: "urn:o")]"#,
            "object",
        ),
        ("[(subject: <urn:s>, predicate: <urn:p>)]", "missing object"),
        ("[1 for i in std::nn::arange(16385)]", "fact budget"),
    ] {
        let err = run(&format!("result = std::rdf::fromTriples({input})."))
            .err()
            .expect("invalid input");
        assert!(err.message.contains(expected), "{err:?}");
    }
    let s = "x".repeat(4096);
    let err=run(&format!(r#"row = std::rdf::triples(graph {{ <urn:s> <urn:p> "{s}". }})[0]. result = std::rdf::fromTriples([row for i in std::nn::arange(256)])."#)).err().unwrap();
    assert!(err.message.contains("byte budget"), "{err:?}");
}

// Read only the two applications' actual formatting helpers and assemblers.
#[test]
#[ignore = "requires sibling ebobo and eboscope checkouts"]
fn application_parity() {
    for (path, end, parts, facts) in [
        (
            "ebobo/src/ebobo/research/active/graph.ebo",
            "ix(size)",
            r#"[str("A","label","Ada"),num("A","rank",7),link("A","next","B"),typ("A","Event")]"#,
            r#"<urn:ebobo:research:active:A> { <urn:ebobo:research:label> "Ada"; <urn:ebobo:research:rank> 7; <urn:ebobo:research:next> <urn:ebobo:research:active:B>; <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <urn:ebobo:research:Event> }."#,
        ),
        (
            "eboscope/src/eboscope/blank-app-v1/compose.ebo",
            "assemble(parts)",
            r#"[literal("A","label","Ada"),natural("A","rank",7),link("A","next","B"),typed("A","Event"),boolean("A","active",true)]"#,
            r#"<urn:eboscope:ux:A> { <urn:eboscope:ux:label> "Ada"; <urn:eboscope:ux:rank> 7; <urn:eboscope:ux:next> <urn:eboscope:ux:B>; <http://www.w3.org/1999/02/22-rdf-syntax-ns#type> <urn:eboscope:ux:Event>; <urn:eboscope:ux:active> true }."#,
        ),
    ] {
        let src =
            std::fs::read_to_string(format!("{}/../../../{path}", env!("CARGO_MANIFEST_DIR")))
                .unwrap();
        let helpers = src
            .split_once(end)
            .unwrap()
            .0
            .replace("kernel = src::\"kernel.ebo\".", "");
        let assembly = src
            .split_once("assemble(parts) = {")
            .unwrap()
            .1
            .split_once("\n}.")
            .unwrap()
            .0;
        let code = format!(
            "{helpers}\nassemble(parts) = {{{assembly}\n}}. partsInput = {parts}. typedInput = triples(graph {{ {facts} }})."
        );
        let mut times = [vec![], vec![]];
        for i in 0..5 {
            let p=Program::link(Source::new("fixture.ebo",format!("{code} oldGraph = assemble(partsInput). newGraph = std::rdf::fromTriples(typedInput).")),|_,path|panic!("{path}")).unwrap();
            let mut deny = |_: &str, _: &str| panic!("unexpected read");
            let mut e = Engine::new(&p, &mut deny);
            e.select("partsInput").unwrap();
            e.select("typedInput").unwrap();
            let mut graphs = [None, None];
            for j in [i % 2, 1 - i % 2] {
                let start = std::time::Instant::now();
                let Value::Graph(g) = e.select(["oldGraph", "newGraph"][j]).unwrap() else {
                    panic!()
                };
                times[j].push(start.elapsed().as_micros());
                graphs[j] = Some(g);
            }
            let [a, b] = graphs.map(|g| g.unwrap());
            assert!(a.dataset.is_isomorphic_to(&b.dataset));
            assert!(
                a.dataset
                    .default_graph()
                    .triples()
                    .all(|t| b.dataset.default_graph().contains(t))
            );
            assert_eq!(
                a.dataset.triple_count(),
                if path.starts_with("ebobo") { 4 } else { 5 }
            );
        }
        times.iter_mut().for_each(|t| t.sort());
        eprintln!(
            "{path} median us reflected {} native {}",
            times[0][2], times[1][2]
        );
    }
}
