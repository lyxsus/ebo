#[path = "../../../integration/record-algebra/support.rs"]
mod support;
use ebo_runtime::program::Value;
use support::{evaluate, rejects};

#[test]
fn parser_and_interaction_snapshots_remain_independent() {
    for (source, revision) in [
        (
            include_str!("../../../integration/record-algebra/parser-state.ebo"),
            4,
        ),
        (
            include_str!("../../../integration/record-algebra/interaction-state.ebo"),
            8,
        ),
    ] {
        let Value::Record(pair) = evaluate(source).unwrap() else {
            panic!()
        };
        let (Some(Value::Record(before)), Some(Value::Record(after))) =
            (pair.get("before"), pair.get("after"))
        else {
            panic!()
        };
        assert!(before.keys().eq(after.keys()));
        assert!(matches!(before.get("revision"),Some(Value::Integer(n)) if *n==revision));
        assert!(matches!(after.get("revision"),Some(Value::Integer(n)) if *n==revision+1));
        if revision == 4 {
            assert!(matches!(before.get("source"),Some(Value::String(s)) if s.as_str()=="draft"));
            assert!(matches!(after.get("source"),Some(Value::String(s)) if s.as_str()=="parsed"));
            assert!(matches!(after.get("diagnostic"), Some(Value::Null)));
        } else {
            assert!(matches!(before.get("message"), Some(Value::Null)));
            assert!(matches!(after.get("message"),Some(Value::String(s)) if s.as_str()=="saved"));
            assert!(
                matches!(after.get("selected"),Some(Value::String(s)) if s.as_str()=="item-17")
            );
        }
    }
}

#[test]
fn ordinary_law_and_value_fields_accept_null_but_unknown_keys_fail() {
    let result = evaluate(
        r#"result = std::collections::revise((law:"local",value:1),(value:std::json::null()))."#,
    )
    .unwrap();
    assert!(matches!(result,Value::Record(f) if matches!(f.get("value"),Some(Value::Null))));
    rejects(
        "result = std::collections::revise((value:1),(unknown:2)).",
        "unknown record update key",
    );
}

const PRELUDE: &str = r#"
    ...std::prelude.
    :: = <urn:contracts:>.
    positive(n) = n > 0.
    c = std::collections.
"#;

#[test]
fn refuse_revisions_of_or_into_receipts_even_with_extra_fields() {
    for expression in [
        "c::revise(refine(::positive,positive,1),(value:2))",
        r#"c::revise((law:"local",value:1,extra:true),(law: ::positive))"#,
        r#"c::revise((law: ::positive,value:1,extra:true),(law:"local"))"#,
    ] {
        rejects(
            &format!("{PRELUDE} result = {expression}."),
            "require explicit revalidation",
        );
    }
}

#[test]
fn reconstructed_receipts_still_require_the_predicate() {
    let source = |n: i64| {
        format!(
            r#"{PRELUDE}
        data = c::fromEntries([(key:"law",value: ::positive),(key:"value",value:{n})]).
        result = checkRefinement(::positive,positive,data).
    "#
        )
    };
    assert!(matches!(evaluate(&source(3)).unwrap(), Value::Integer(3)));
    rejects(&source(0), "refinement refuted");
    rejects(
        &format!(
            r#"{PRELUDE}
        data = c::revise((value:1),(value:0)).
        result = refine(::positive,positive,data::value).
    "#
        ),
        "refinement refuted",
    );
}

#[test]
fn revised_values_face_the_consumers_declared_contract() {
    rejects(
        r#"
        ...std::prelude.
        takeInt(x:Int) = x.
        data = std::collections::revise((value:1),(value:"bad")).
        result = takeInt(data::value).
    "#,
        "requires Int",
    );
}
