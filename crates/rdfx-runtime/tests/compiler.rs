use rdfx_code::{ABI, Artifact, Op, Row, Sort, verify};
use rdfx_modules::{Program, Source};
use rdfx_runtime::{
    compiler::{COMPILER, compile},
    program::{Engine, Value},
    self_host::TYPES,
    static_check,
};
use serde_json::{Value as Json, json};

const SAMPLE: &str = include_str!("../../../examples/logic/scalar.rdfx");

fn link(text: &str) -> Program {
    Program::link(Source::new("main.rdfx", text), |_, p| match p {
        "./compiler.rdfx" => Ok(Source::new("compiler.rdfx", COMPILER)),
        "./types.rdfx" => Ok(Source::new("types.rdfx", TYPES)),
        _ => panic!("unexpected module {p}"),
    })
    .unwrap()
}

fn select(program: &Program, name: &str) -> Result<Value, String> {
    let mut deny = |_: &str, p: &str| panic!("unexpected graph read {p}");
    Engine::new(program, &mut deny)
        .select(name)
        .map_err(|e| e.to_string())
}

fn run(text: &str) -> Json {
    let wire = compile(text).unwrap();
    verify(text, wire.as_bytes()).unwrap().execute().unwrap()
}

#[test]
fn producer_matches_independent_abi_and_replays_only_base_rules() {
    let program = link(COMPILER);
    assert!(static_check::analyze(&program).diagnostics.is_empty());
    let Value::Theory(t) = select(&program, "base").unwrap() else {
        panic!()
    };
    let rules = t
        .rules()
        .iter()
        .map(|c| {
            c.body()
                .iter()
                .chain([c.head()])
                .map(|r| r.each_ref().map(|part| part.text().to_owned()))
                .collect::<Vec<Row>>()
        })
        .collect::<Vec<_>>();
    let abi: Vec<Vec<Row>> = serde_json::from_str(ABI).unwrap();
    assert_eq!(abi, rules);
    assert_eq!(abi.len(), 24);
    let program = link(include_str!("../../../examples/logic/emit.rdfx"));
    let Value::Derivation(d) = select(&program, "compilation").unwrap() else {
        panic!()
    };
    assert_eq!(d.report()["shortcutFirings"], 3);
    let text = compile(SAMPLE).unwrap();
    assert_eq!(text, compile(SAMPLE).unwrap());
    let a: Artifact = serde_json::from_str(&text).unwrap();
    assert_eq!(a.instructions.len(), 9);
    assert_eq!(a.instructions[1].op, Op::Move(3));
    assert_eq!(a.instructions[2].op, Op::Move(3));
    assert_eq!(a.proof.len(), 31);
    assert!(a.proof.iter().all(|l| (l.rule as usize) < abi.len()));
    let code = verify(SAMPLE, text.as_bytes()).unwrap();
    assert!(code.receipt().get("value").is_none());
    assert_eq!(code.execute().unwrap(), true);
    assert_eq!(code.execute().unwrap(), true);
}

#[test]
fn rdfx_can_run_the_pipeline_but_only_a_verified_value_executes() {
    let program = link(
        r#"c=import("./compiler.rdfx").
        program=c::check("x=3. x*x+1.").
        answer=executeCode(program).
        twice=executeCode(c::check("x=9223372036854775807. x+x.")).
        large=twice == 9223372036854775807 + 9223372036854775807."#,
    );
    assert!(static_check::analyze(&program).diagnostics.is_empty());
    assert!(matches!(
        select(&program, "program"),
        Ok(Value::VerifiedCode(_))
    ));
    assert!(matches!(select(&program, "answer"), Ok(Value::Integer(10))));
    assert!(matches!(select(&program, "large"), Ok(Value::Bool(true))));
    for body in [
        r#"executeCode(c::build("3."))"#,
        r#"executeCode(c::compile(parseSource("3.")))"#,
        r#"executeCode(graph {})"#,
    ] {
        let p = link(&format!(r#"c=import("./compiler.rdfx"). result={body}."#));
        assert!(!static_check::analyze(&p).diagnostics.is_empty(), "{body}");
        assert!(select(&p, "result").is_err(), "{body}");
    }
    for body in [
        r#"verifyCode("3.",c::build("4."))"#,
        r#"assembleCode(parseSource("4."),c::compile(parseSource("3.")))"#,
    ] {
        let p = link(&format!(r#"c=import("./compiler.rdfx"). result={body}."#));
        assert!(select(&p, "result").is_err(), "{body}");
    }
}

#[test]
fn integer_arithmetic_is_exact_and_limits_are_separate_from_proof_validity() {
    assert_eq!(run("n=9223372036854775807. n+1."), "9223372036854775808");
    assert_eq!(run("x=5. (x*2 == x+x) == true."), true);
    assert_eq!(run("1 == true."), false);
    assert_eq!(run("3+2*4."), 11);
    assert_eq!(run("alias=x. x=003. alias."), 3);
    let mut text = "n0=2.".to_string();
    for i in 0..16 {
        text.push_str(&format!("n{}=n{i}*n{i}.", i + 1));
    }
    assert_eq!(run(&format!("{text} false.")), false);
    text.push_str("n16.");
    let code = verify(&text, compile(&text).unwrap().as_bytes()).unwrap();
    assert!(code.execute().unwrap_err().contains("65536 bits"));
}

#[test]
fn rejects_incomplete_typing_imports_and_effects_including_unused_bindings() {
    for src in [
        "x=true+1. 4.",
        "true*false.",
        "x=y. y=x. x.",
        "x=x. 0.",
        "missing.",
        "1/2.",
        "1+.",
        "x()=2. x.",
        "x=1. x=2. x.",
        r#"load("./private.ttl")."#,
        r#"mod=import("./private.rdfx"). 1."#,
    ] {
        assert!(compile(src).is_err(), "{src}");
    }
    assert!(compile("true+0.").unwrap_err().contains("ExpectedInt"));
    assert!(compile("x=x. x.").unwrap_err().contains("missing type"));
}

#[test]
fn disallows_substituting_operands_even_when_the_value_is_unchanged() {
    let wire = compile(SAMPLE).unwrap();
    let a: Artifact = serde_json::from_str(&wire).unwrap();
    let reject = |a: &Artifact| assert!(verify(SAMPLE, &serde_json::to_vec(a).unwrap()).is_err());
    for i in 0..a.instructions.len() {
        let mut corrupt = a.clone();
        let inst = &mut corrupt.instructions[i];
        inst.sort = match inst.sort {
            Sort::Int => Sort::Bool,
            Sort::Bool => Sort::Int,
        };
        reject(&corrupt);
    }
    for (i, op) in [
        (0, Op::Sum([2, 1])),
        (0, Op::Sum([1, 1])),
        (0, Op::Product([1, 2])),
        (1, Op::Move(0)),
        (1, Op::Move(u32::MAX)),
        (3, Op::LoadInt(8)),
        (3, Op::LoadInt(-7)),
        (3, Op::LoadBool(true)),
        (4, Op::Equal([5, 5])),
    ] {
        let mut corrupt = a.clone();
        corrupt.instructions[i].op = op;
        reject(&corrupt);
    }
    for i in 0..a.proof.len() {
        let mut corrupt = a.clone();
        corrupt.proof[i].rule = 24; // Proved shortcut is outside the ABI.
        reject(&corrupt);
        let mut corrupt = a.clone();
        corrupt.proof[i].inputs[0] = u32::MAX;
        reject(&corrupt);
        let mut corrupt = a.clone();
        corrupt.proof.remove(i);
        reject(&corrupt);
    }
}

#[test]
fn strict_wire_and_caller_owned_source() {
    let wire = compile(SAMPLE).unwrap();
    let base: Json = serde_json::from_str(&wire).unwrap();
    let reject = |v: &Json| assert!(verify(SAMPLE, &serde_json::to_vec(v).unwrap()).is_err());
    let changed = SAMPLE.replace("x = 7.", "x = 8.");
    assert!(verify(&changed, wire.as_bytes()).is_err());
    assert!(verify(&format!("{SAMPLE} "), wire.as_bytes()).is_err());
    let mut rebound = base.clone();
    rebound["source"] = json!(rdfx_modules::content_id(changed.as_bytes()));
    assert!(verify(&changed, &serde_json::to_vec(&rebound).unwrap()).is_err());
    for (path, value) in [
        ("/format", json!("rdfx-code/2")),
        ("/policy", json!("producer")),
        ("/result", json!(0)),
        ("/instructions", json!([])),
        ("/instructions/0", json!(["Int",{"Sum":[1,2]}])),
        ("/instructions/0/op", json!({"Sum":[1,2,3]})),
        ("/proof/0/inputs", json!([22])), // This line points to itself.
        ("/proof/1/inputs", json!([22, 8])),
        ("/proof/0/claim", base["proof"][1]["claim"].clone()),
        ("/proof/0/claim", json!(4294967295u32)),
        ("/proof/0/inputs", json!(vec![0; 33])),
    ] {
        let mut bad = base.clone();
        *bad.pointer_mut(path).unwrap() = value;
        reject(&bad);
    }
    for pointer in ["", "/instructions/0", "/proof/0"] {
        let mut bad = base.clone();
        bad.pointer_mut(pointer).unwrap()["rules"] = json!(["extra"]);
        reject(&bad);
    }
    assert!(
        verify(
            SAMPLE,
            wire.replacen('{', r#"{"format":"rdfx-code/1","#, 1)
                .as_bytes()
        )
        .is_err()
    );
    assert!(verify(SAMPLE, &vec![0; rdfx_code::MAX_BYTES + 1]).is_err());
    assert!(verify(SAMPLE, format!("{wire}null").as_bytes()).is_err());
}
