use rdfx_modules::{Program, Source};
use rdfx_runtime::{
    program::{Engine, Value},
    self_host::{self, RDFS},
    static_check,
    syntax_graph::{Form, Syntax},
};
use std::{collections::BTreeSet, rc::Rc};

fn deny(_: &str, path: &str) -> Result<Source, String> {
    panic!("unexpected read {path}")
}

#[test]
fn six_source_rules_match_the_native_closure_on_256_graphs() {
    let entry = Source::new(
        "main.rdfx",
        r#"lib = import("./rdfs.rdfx").
        data = load("./case.ttl").
        native = snapshot(data, infer:rdfsClosure).
        derived = lib::infer(snapshot(data))."#,
    );
    let program = Program::link(entry, |_, p| {
        assert_eq!(p, "./rdfs.rdfx");
        Ok(Source::new("rdfs.rdfx", RDFS))
    })
    .unwrap();
    let edges = [
        ":A rdfs:subClassOf :B .",
        ":B rdfs:subClassOf :A .",
        ":B rdfs:subClassOf :C .",
        ":p rdfs:subPropertyOf :q .",
        ":q rdfs:subPropertyOf :r .",
        ":r rdfs:domain :A .",
        ":q rdfs:range :B .",
        ":x :p :y .",
    ];
    for mask in 0..256 {
        let mut data = String::from(
            "@prefix : <urn:case:> . @prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> . :x a :A . ",
        );
        for (i, edge) in edges.iter().enumerate() {
            if mask >> i & 1 == 1 {
                data.push_str(edge);
                data.push(' ');
            }
        }
        let mut loader = |_: &str, _: &str| Ok(Source::new("case.ttl", &data));
        let mut engine = Engine::new(&program, &mut loader);
        let Value::Snapshot(native) = engine.select("native").unwrap() else {
            panic!()
        };
        let Value::Derivation(d) = engine.select("derived").unwrap() else {
            panic!()
        };
        let expected: BTreeSet<_> = native
            .facts()
            .map(|fact| fact.triple.each_ref().map(|t| t.text().to_string()))
            .collect();
        let actual: BTreeSet<_> = d
            .rows()
            .map(|triple| triple.map(|n| n.as_str().to_string()))
            .collect();
        assert_eq!(expected, actual, "{mask}: {data}");
    }
}

fn analyze(src: &str) -> serde_json::Value {
    self_host::typecheck(&Rc::new(Syntax::parse(src).unwrap())).unwrap()
}
#[test]
fn agree_with_native_addition_and_equality_including_mixed_equality() {
    for a in ["1", "true"] {
        for b in ["2", "false"] {
            for op in ["+", "=="] {
                let text = format!("x={a}. y={b}. z=x {op} y. z.");
                let program = Program::link(Source::new("scalar.rdfx", &text), deny).unwrap();
                let native = static_check::analyze(&program);
                let checked = analyze(&text);
                assert_eq!(checked["ok"], native.diagnostics.is_empty(), "{text}");
                if native.diagnostics.is_empty() {
                    assert_eq!(checked["result"], native.bindings.last().unwrap().1);
                } else {
                    assert_eq!(checked["diagnostics"][0]["status"], "refuted");
                }
                assert_eq!(checked["evidence"]["status"], "proved");
            }
        }
    }
}

#[test]
fn each_occurrence_keeps_its_source_span_and_shared_target() {
    let text = "doubled = x + x. x = (21). doubled == 42.";
    let tree = Syntax::parse(text).unwrap();
    let x = tree.bindings()["x"];
    assert_eq!(tree.nodes()[x].form, Form::Integer(21));
    let references: Vec<_> = tree
        .nodes()
        .iter()
        .filter(|n| n.form == Form::Reference(x))
        .collect();
    assert_eq!(references.len(), 2);
    assert_ne!(references[0].id, references[1].id);
    for n in references {
        assert_eq!(&text[n.span[0] as usize..n.span[1] as usize], "x");
    }
    assert!(
        tree.reflect()
            .dataset
            .default_graph()
            .triples()
            .all(|t| !t.predicate.as_str().ends_with(":type"))
    );
    let r = analyze(text);
    assert_eq!(r["ok"], true);
    assert_eq!(r["result"], "Bool");
    assert_eq!(r["source"], tree.digest());
}
#[test]
fn cycles_remain_unknown_and_positive_errors_propagate() {
    let unknown = analyze("x = y. y = x. x.");
    assert_eq!(unknown["ok"], false);
    assert_eq!(unknown["diagnostics"][0]["status"], "unknown");
    assert!(unknown["evidence"].is_null());
    let invalid = analyze("x = false * 3. x == true.");
    assert_eq!(invalid["ok"], false);
    assert_eq!(invalid["diagnostics"].as_array().unwrap().len(), 3);
    assert!(
        invalid["diagnostics"]
            .as_array()
            .unwrap()
            .iter()
            .all(|d| d["reason"] == "ExpectedInt")
    );
    assert_eq!(analyze("true == 1.")["result"], "Bool");
    assert_eq!(analyze("unused = false + 2. 1.")["ok"], false);
}
#[test]
fn syntax_reader_never_executes_calls_or_imports() {
    for invalid in [
        "",
        "a = 1.",
        "1. 2.",
        "x=x. z.",
        "x=1. x=2. x.",
        "x(abc)=abc. x(1).",
        "x = import(\"./bogus.rdfx\"). x.",
        "load(\"../private.ttl\").",
        "foo().",
        "x: Int = 1. x.",
        "1.5.",
        "1 / 0.",
        "?n.",
        "1+2",
        "1e3.",
        "true && false.",
        "9223372036854775808.",
    ] {
        assert!(Syntax::parse(invalid).is_err(), "{invalid}");
    }
    assert!(Syntax::parse(&" ".repeat(65537)).is_err());
    let src = (0..256).map(|i| format!("v{i}=1. ")).collect::<String>() + "v0.";
    assert!(Syntax::parse(&src).is_err());
}
