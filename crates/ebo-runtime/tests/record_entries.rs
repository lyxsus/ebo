#[path = "../../../integration/record-algebra/support.rs"]
mod support;
use ebo_runtime::program::Value;
use support::{evaluate, rejects};

#[test]
fn reverse_entries_round_trip_in_lexical_order() {
    let Value::List(rows) = evaluate(r#"
        c = std::collections.
        original = c::fromEntries([(key:"z", value:<urn:test:z>), (key:"a", value:std::json::null())]).
        copy = c::fromEntries(c::entries(original)).
        result = c::entries(copy).
    "#).unwrap() else { panic!() };
    let [Value::Record(a), Value::Record(z)] = rows.as_slice() else {
        panic!()
    };
    assert!(matches!(a.get("key"), Some(Value::String(k)) if k.as_str()=="a"));
    assert!(matches!(a.get("value"), Some(Value::Null)));
    assert!(matches!(z.get("key"), Some(Value::String(k)) if k.as_str()=="z"));
    assert!(matches!(z.get("value"), Some(Value::Iri(i)) if i.as_str()=="urn:test:z"));
    assert!(
        matches!(evaluate("result = std::collections::fromEntries([]).").unwrap(), Value::Record(f) if f.is_empty())
    );
}

#[test]
fn duplicate_and_malformed_rows_fail() {
    rejects(
        r#"k = "x". result = std::collections::fromEntries([(key:k,value:1),(key:"x",value:2)])."#,
        "repeated record entry key",
    );
    for row in [
        "1",
        "(key:1,value:2)",
        "(key:\"x\")",
        "(key:\"x\",value:2,extra:3)",
    ] {
        rejects(
            &format!("result = std::collections::fromEntries([{row}])."),
            "fromEntries expects",
        );
    }
}
