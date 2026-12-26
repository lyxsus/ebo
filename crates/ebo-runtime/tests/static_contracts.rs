//! Static checks must agree with evaluation without forcing a lazy arm.
use ebo_modules::{Program, Source};
use ebo_runtime::{
    program::Engine,
    static_check::{Analysis, analyze},
};

fn program(src: &str) -> Program {
    Program::link(
        Source::new("contracts.ebo", format!("...std::prelude. {src}")),
        |_, _| panic!(),
    )
    .unwrap()
}

fn checked(src: &str) -> Analysis {
    let p = program(src);
    let report = analyze(&p);
    assert!(
        report.diagnostics.is_empty(),
        "{src}: {:?}",
        report.diagnostics
    );
    Engine::new(&p, &mut |_, _| panic!()).select("a").unwrap();
    report
}

#[test]
fn visible_errors_are_reported_before_execution() {
    for (src, expected) in [
        ("a: Int = 1 - 2.5.", "T001"),
        ("a: Int = 2.0 - 1.", "T001"),
        ("a: Int = -0.0.", "T001"),
        ("a = when { 1: 2; otherwise: 3; }.", "K001"),
        ("a = if(1, 2, 3).", "K001"),
        ("a = map(x => typo(x), [1,2,3]).", "M003"),
        (
            r#"Outcome = (Success: Int, Failure: String). a = variant(Outcome, "Success", "bad")."#,
            "T001",
        ),
        (
            r#"Outcome = (Success: Int, Failure: String). a = variant(Outcome, "Unknown", 4)."#,
            "T004",
        ),
    ] {
        let p = program(src);
        let report = analyze(&p);
        let codes = report
            .diagnostics
            .iter()
            .map(|(_, d)| d.code)
            .collect::<Vec<_>>();
        assert_eq!(codes, [expected], "{src}");
    }
}

#[test]
fn both_operands_determine_the_scalar_sort() {
    for (expr, sort, kind) in [
        ("3 - 1 / 2", "Rational", "rational"),
        ("1 / 2 - 3", "Rational", "rational"),
        ("3 - 2", "Int", "integer"),
        ("1e0 - 1", "Decimal", "decimal"),
        ("-2.5 * 2", "Decimal", "decimal"),
        ("1 / 2 + 2.5", "Decimal", "decimal"),
        (r#""one" + "two""#, "String", "string"),
    ] {
        let p = program(&format!("a = {expr}."));
        let report = analyze(&p);
        assert!(
            report.diagnostics.is_empty(),
            "{expr}: {:?}",
            report.diagnostics
        );
        assert_eq!(report.bindings.last().unwrap().1, sort, "{expr}");
        let value = Engine::new(&p, &mut |_, _| panic!()).select("a").unwrap();
        assert_eq!(value.kind(), kind, "{expr}");
    }
    checked("a: Rational = 3 - 1 / 2.");
    assert!(!checked("a: Int = 3 - 2 / 2.").deferred.is_empty());
}

#[test]
fn lexical_calls_and_lazy_branches_remain_valid() {
    checked("inc(x) = x + 1. a = map(x => inc(x), [1,2]).");
    checked("a = map(x => map(y => x + y, [1]), [1,2]).");
    checked("a = when { true: 1; 2: 3; otherwise: 4; }.");
    checked("a = if(false, map(x => typo(x), [1]), 2).");
    checked(
        r#"T = (Ok: Int, Bad: String). a = if(false, variant(T, "Ok", "bad"), variant(T, "Ok", 3))."#,
    );
    assert!(
        !checked(r#"T = (Ok: Int, Bad: String). tag = "Ok". a = variant(T, tag, 1)."#)
            .deferred
            .is_empty()
    );
    assert!(
        !checked("f(b) = when { b: 1; 2: 3; otherwise: 4; }. a = f(true).")
            .deferred
            .is_empty()
    );
}

#[test]
fn a_lambda_can_call_a_captured_parameter_but_not_a_typo() {
    for prelude in ["", "...std::prelude. "] {
        let check = |expr: &str| {
            let src = Source::new("lexical.ebo", format!("{prelude}{expr}"));
            analyze(&Program::link(src, |_, _| panic!()).unwrap())
        };
        let valid = check("apply(f) = map(x => f(x), [1,2]).");
        assert!(valid.diagnostics.is_empty(), "{:?}", valid.diagnostics);
        let shadowed = check("a = map(f => f(1), []).");
        assert!(
            shadowed.diagnostics.is_empty(),
            "{:?}",
            shadowed.diagnostics
        );
        let bad = check("a = map(x => typo(x), [1,2]).");
        assert_eq!(bad.diagnostics.len(), 1);
        assert_eq!(bad.diagnostics[0].1.code, "M003");
    }
}

#[test]
fn inspector_and_type_reports_share_the_same_signatures_and_failures() {
    use ebo_runtime::static_check::{analyze_types, infer};
    for (src, expected) in [
        ("a: Int = 1 - 2.5.", Err("T001")),
        ("a = 3 - 1 / 2.", Ok("Rational")),
        ("a: Int = 3 - 2 / 2.", Ok("Int")),
        ("f(x: Rational) = x. a = f(1).", Ok("Rational")),
        (
            "f(x: Rational) = x. a = map(f,[1,2]).",
            Ok("List(Rational)"),
        ),
        ("i(x: Int) = x. a = i(2/2).", Ok("Int")),
        (r#"t(x: Term) = x. a = t("value")."#, Ok("Term")),
        ("a = if(false,typo(1),3).", Ok("Int")),
        ("a(f) = (f(1), f(1/2)).", Err("incompatible types")),
        ("a: Rational = 4.", Ok("Rational")),
        ("a = -2.5 * 2.", Ok("Decimal")),
        ("a = when { 1: 2; otherwise: 3; }.", Err("K001")),
        ("a = map(x => typo(x), [1,2,3]).", Err("M003")),
        (
            r#"Outcome = (Success: Int, Failure: String). a = variant(Outcome, "Success", "bad")."#,
            Err("T001"),
        ),
        (
            r#"Outcome = (Success: Int, Failure: String). a = variant(Outcome, "Success", 3)."#,
            Ok("(tag: String, value: Int)"),
        ),
        ("a = if(false, map(x => typo(x), [1]), 2).", Ok("Int")),
        ("a = when { true: 1; 2: 3; otherwise: 4; }.", Ok("Int")),
        ("a = map(x => x + 1, [1,2,3]).", Ok("List(Int)")),
        ("a = map(x => x - 1 / 2, [1,2,3]).", Ok("List(Rational)")),
        (
            "a = map(x => map(y => x + y, [1.5]), [1,2]).",
            Ok("List(List(Decimal))"),
        ),
        ("a(x: Int): Int = x + 1.", Ok("(Int) -> Int")),
        ("keep(x) = x. a = keep(1).", Ok("Int")),
        (
            r#"keep(x) = x. a() = (keep(1), keep("other"))."#,
            Ok("() -> Tuple(Int, String)"),
        ),
        (
            "a(f,g,x) = g(f(x)).",
            Ok("((T0) -> T1, (T1) -> T2, T0) -> T2"),
        ),
        ("a(x) = x(x).", Err("infinite type")),
        (
            "a(flag) = if(flag, (id: 1, x: 2), (id: 1, y: 3)).",
            Err("incompatible types"),
        ),
        (
            "bad: Int = false. a = (y: 1, x: true).",
            Ok("(x: Bool, y: Int)"),
        ),
    ] {
        let p = program(src);
        let id = p.module(0).locals["a"];
        let report = analyze_types(&p);
        let selected = infer(&p, id);
        assert_eq!(&selected, &report.schemes[&id], "{src}");
        match expected {
            Ok(t) => assert_eq!(selected.as_deref(), Ok(t), "{src}"),
            Err(reason) => assert!(
                selected.as_ref().is_err_and(|e| e.contains(reason)),
                "{src} {selected:?}"
            ),
        }
    }
}

#[test]
fn instantiation_also_refines_the_sort_before_a_contract_is_checked() {
    let p = program("keep(x) = x. v = keep(3). a: String = v.");
    let report = analyze(&p);
    assert!(report.bindings.contains(&(p.module(0).locals["v"], "Int")));
    assert_eq!(report.diagnostics[0].1.code, "T001");
}
