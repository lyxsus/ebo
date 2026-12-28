//! Independent acceptance suite for inline `if condition then yes else no`.
//!
//! These tests are intentionally ignored until parser and runtime integration
//! is complete. They exercise only public APIs and must be enabled as a group
//! for the conditional-inline qualification run.
use ebo_modules::{Program, Source};
use ebo_runtime::{
    exact::{Atom, Number},
    exchange::{Authority, Description},
    program::{Engine, Value},
    syntax_graph::ResourceSyntax,
};
use ebo_syntax::{Entry, parse};

fn program(body: &str) -> Program {
    Program::link(Source::new("conditional-inline.ebo", body), |_, path| {
        panic!("unexpected import {path}")
    })
    .unwrap()
}

fn select(source: &str, name: &str) -> Value {
    let p = program(source);
    Engine::new(&p, &mut |_, path| panic!("unexpected read {path}"))
        .select(name)
        .unwrap()
}

fn failure_code(source: &str, name: &str) -> &'static str {
    let p = program(source);
    Engine::new(&p, &mut |_, path| panic!("unexpected read {path}"))
        .select(name)
        .err()
        .expect("expected selected-branch failure")
        .code
}

#[test]
#[ignore = "G1-G5: run after parser and runtime integration"]
fn g1_new_and_legacy_forms_are_contextual_and_recoverable() {
    for (text, entry) in [
        ("if flag then yes else no", Entry::Expression),
        ("if(test, yes, no)", Entry::Expression),
        ("when { test: yes; otherwise: no; }", Entry::Expression),
        (
            "if flag then if ready then a else b else c",
            Entry::Expression,
        ),
        ("f((if flag then a else b) + 1)", Entry::Expression),
        ("f(x: if flag then a else b).", Entry::Program),
        ("[if x then yes else no for x in xs]", Entry::Expression),
        ("(x => if x then yes else no)", Entry::Expression),
        ("if = 1. then = 2. else = if + then.", Entry::Program),
        ("if { true => 1; else => 2 }", Entry::Expression),
    ] {
        let parsed = parse(text, entry);
        assert!(
            parsed.diagnostics.is_empty(),
            "{text}: {:?}",
            parsed.diagnostics
        );
        assert_eq!(parsed.root().to_string(), text);
    }

    let nested = (0..24).fold("true".to_owned(), |inner, _| {
        format!("if true then ({inner}) else false")
    });
    let parsed = parse(&nested, Entry::Expression);
    assert!(
        parsed.diagnostics.is_empty(),
        "deep nesting: {:?}",
        parsed.diagnostics
    );

    // Recovery must retain the following record field after a malformed arm.
    let malformed = parse("{ value: if x then ; kept: 7 }", Entry::Expression);
    assert!(!malformed.diagnostics.is_empty());
    assert!(malformed.root().to_string().contains("kept"));
}

#[test]
#[ignore = "G2: run after parser and runtime integration"]
fn g2_semantic_and_portable_rdf_preserve_ordered_conditional_arguments() {
    let source = "result = if ready then left else right.";
    let tree = ResourceSyntax::program(source).unwrap();
    let reflected = tree.reflect();
    let decoded = ResourceSyntax::from_program_graph(&reflected).unwrap();
    assert_eq!(decoded.text(), source);

    // Portable quotation must lower both spellings to the same ordered If IR.
    let quoted = |binding: &str| {
        let p = program(&format!("f(flag:Bool) = {binding}. d = decode(encode(f))."));
        let Value::Description(d) =
            Engine::new(&p, &mut |_, path| panic!("unexpected read {path}"))
                .select("d")
                .unwrap()
        else {
            panic!("expected description")
        };
        d
    };
    let inline = quoted("if flag then 1 else 2");
    let call = quoted("if(flag, 1, 2)");
    assert!(inline.alpha_equivalent(&call));
    assert!(
        Description::decode(&inline.encode())
            .unwrap()
            .alpha_equivalent(&inline)
    );
    let yes = inline
        .invoke(&Authority::exact(), &[Atom::Bool(true)])
        .unwrap();
    let no = inline
        .invoke(&Authority::exact(), &[Atom::Bool(false)])
        .unwrap();
    assert_eq!(
        yes.result.value(),
        Some(&Atom::Num(Number::from_integer(1.into())))
    );
    assert_eq!(
        no.result.value(),
        Some(&Atom::Num(Number::from_integer(2.into())))
    );
}

#[test]
#[ignore = "G3: run after parser and runtime integration"]
fn g3_original_spelling_and_digest_survive_source_projection() {
    let source = "result = if ready then left else right.";
    let tree = ResourceSyntax::program(source).unwrap();
    assert_eq!(tree.text(), source);
    let report = tree.report();
    assert_eq!(report["source"], source);
    let reflected = tree.reflect();
    let decoded = ResourceSyntax::from_program_graph(&reflected).unwrap();
    assert_eq!(decoded.text(), source);
    assert_eq!(decoded.report()["digest"], report["digest"]);

    let legacy = ResourceSyntax::program("result = if(ready, left, right).").unwrap();
    assert_ne!(legacy.report()["digest"], report["digest"]);
}

#[test]
#[ignore = "G4: run after parser and runtime integration"]
fn g4_selected_branch_laziness_covers_errors_io_and_suspended_arguments() {
    let source = r#"
        yes = if true then 41 else 1 / 0.
        no = if false then 1 / 0 else 42.
        yes_io = if true then 9 else load("unselected-yes.ttl").
        no_io = if false then load("unselected-no.ttl") else 10.
        force(x) = x.
        dormant = if true then 11 else force(1 / 0).
        reached = if false then 11 else force(1 / 0).
        selected_true_error = if true then 1 / 0 else 8.
        selected_false_error = if false then 8 else 1 / 0.
        result = yes + no.
    "#;
    assert!(matches!(select(source, "yes"), Value::Integer(41)));
    assert!(matches!(select(source, "no"), Value::Integer(42)));
    assert!(matches!(select(source, "yes_io"), Value::Integer(9)));
    assert!(matches!(select(source, "no_io"), Value::Integer(10)));
    assert!(matches!(select(source, "dormant"), Value::Integer(11)));
    assert_eq!(failure_code(source, "reached"), "K002");
    assert!(matches!(select(source, "result"), Value::Integer(83)));
    assert_eq!(failure_code(source, "selected_true_error"), "K002");
    assert_eq!(failure_code(source, "selected_false_error"), "K002");

    // Live handlers make state updates observable across events. Each
    // conditional must leave the dormant state arm unevaluated, then persist
    // the selected arm's state for the next event.
    let state_source = r#"
        ...std::prelude.
        ...std::rdf::prelude.
        live = std::live.
        :: = <urn:conditional-state:>.
        data = snapshot(graph {}, incremental:true).
        items = pattern(?p,?v) { ?p tag ?v. }.
        changes = live::subscribe(data,items,(initial:false)).
        handler(n,event) = (state:if event::initial then 1/0 else n+1, output:n).
        pub job = live::start(handler,changes,(state:0,maxEvents:2)).
    "#;
    let p = program(state_source);
    let mut deny = |_: &str, path: &str| panic!("unexpected read {path}");
    let (mut job, initial) =
        ebo_runtime::program::live::Process::open(&p, "job", &mut deny).unwrap();
    assert_eq!(initial, None);
    assert_eq!(
        job.apply(
            0,
            "<urn:conditional-state:item> <urn:conditional-state:tag> 1 .",
            ""
        )
        .unwrap(),
        Some(serde_json::json!(0))
    );
    assert_eq!(
        job.apply(
            1,
            "<urn:conditional-state:next> <urn:conditional-state:tag> 2 .",
            ""
        )
        .unwrap(),
        Some(serde_json::json!(1))
    );
}

#[test]
#[ignore = "G5: run after parser and runtime integration"]
fn g5_symbolic_conditions_leave_residuals_and_invalid_conditions_are_diagnosed() {
    // Reduction keeps a free condition symbolic and later specialization
    // evaluates only the selected arm.
    let symbolic = program(
        "choice = if ?p then 1 / ?x else ?y. residual = reduce(choice, x:0, y:5). result = reduce(residual, p:false).",
    );
    let Value::Residual(residual) = select_program(&symbolic, "residual") else {
        panic!("the unresolved condition must remain residual")
    };
    assert_eq!(residual.variables().into_iter().collect::<Vec<_>>(), ["?p"]);
    assert!(matches!(
        select_program(&symbolic, "result"),
        Value::Integer(5)
    ));

    let invalid = program("condition = 3. result = if condition then 1 else 0.");
    let analysis = ebo_runtime::static_check::analyze(&invalid);
    assert!(
        analysis
            .diagnostics
            .iter()
            .any(|(_, diagnostic)| diagnostic.code == "K001"),
        "expected K001 for a non-boolean condition: {:?}",
        analysis.diagnostics
    );
}

fn select_program(p: &Program, name: &str) -> Value {
    Engine::new(p, &mut |_, path| panic!("unexpected read {path}"))
        .select(name)
        .unwrap()
}
