mod common;
use common::{example, failure, invoke, put, report, success};
use serde_json::json;

#[test]
fn query_answers_lower_without_collapsing_provenance() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let file = example("binary/lookup.ebo");
    let result = report(d, &file, &["run", "--checked", "--json"]);
    let rows = &result["values"]["table"]["source"];
    assert_eq!(rows["keys"], 4);
    assert_eq!(rows["witnesses"], 5);
    assert_eq!(
        result["values"]["answer"],
        json!(["https://example.org/toggle/on"])
    );
    assert_eq!(result["values"]["packed"], "09");
    assert_eq!(result["values"]["checked"], true);
    assert_eq!(
        result["observations"][0]["witnesses"]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    let summary = success(invoke(d, &file, &["run", "--checked"]));
    assert!(summary.contains("table · finite lookup · cases 4 · blocks 1 · 1 B"));
    let msg = success(invoke(d, &file, &["typecheck"]));
    assert!(msg.contains("0 static errors"));
    let sample = report(
        d,
        &example("binary/routes.ebo"),
        &["run", "--checked", "--json"],
    );
    assert_eq!(
        sample["values"]["compiled"]["layout"]["widths"],
        json!([1, 3])
    );
    assert_eq!(
        sample["values"]["test"],
        json!([true, [3, 0, 0, 2], [40, 10, 10, 30], [1, 6], true])
    );
}

#[test]
fn same_input_may_repeat_but_no_missing_or_multivalued_outputs() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let file = put(
        d,
        "test.ebo",
        r#"
        a=discoverTable([[0,1],[0,1],[1,2]],[2],[3]).
        test=[lookup(a,[1]),verifyTable(a,[[1,2],[0,1]]),verifyTable(a,[[0,2],[1,1]])].
    "#,
    );
    assert_eq!(
        report(d, &file, &["run", "--checked", "--json"])["values"]["test"],
        json!([[2], true, false])
    );
    for (src, needle) in [
        ("discoverTable([[0,1]],[2],[2])", "missing input [1]"),
        ("discoverTable([[0,0],[0,1]],[1],[2])", "nonfunctional"),
        ("discoverTable([[0,2]],[1],[2])", "outside declared axis"),
        ("discoverTable([[0,1]],[[0,0]],[2])", "duplicate RDF term"),
        ("discoverTable([[0,0,0]],[1],[2])", "arity"),
        (
            "lookup(discoverTable([[0,0]],[1],[1]),[1])",
            "outside declared axis",
        ),
        ("discoverGather([[0,1],[2,1]],[1])", "incompatible"),
    ] {
        let path = put(d, "invalid.ebo", &format!("test = {src}."));
        failure(invoke(d, &path, &["run", "--checked"]), needle);
    }
}

#[test]
fn lexical_rdf_identity_is_preserved_even_if_two_numeric_values_agree() {
    let dir = tempfile::tempdir().unwrap();
    let p = put(
        dir.path(),
        "terms.ebo",
        r#"
        :: = <https://example.org/table/>.
        xsd:: = <http://www.w3.org/2001/XMLSchema#>.
        data=graph { a { code "1"^^xsd::integer; result on }. b { code "01"^^xsd::integer; result off }. }.
        relation=match(snapshot(data),pattern(?key,?val){?r { code ?key; result ?val }.}).
        t=discoverTable(relation,[["1"^^xsd::integer,"01"^^xsd::integer]],[[off,on]]).
        test=[lookup(t,["1"^^xsd::integer]),lookup(t,["01"^^xsd::integer])].
    "#,
    );
    let r = report(
        dir.path(),
        &p,
        &["run", "--checked", "--json", "--select", "test"],
    );
    assert_eq!(
        r["values"]["test"],
        json!([
            ["https://example.org/table/on"],
            ["https://example.org/table/off"]
        ])
    );
}

#[test]
fn pending_type_obligations_cannot_become_a_lookup() {
    let tmp = tempfile::tempdir().unwrap();
    let file = put(
        tmp.path(),
        "promises.ebo",
        r#"
        :: = <urn:pending:>.
        data = graph { cy reads work. }.
        promised = pattern(?x: Researcher,?y) { ?x reads ?y. }.
        rows = match(snapshot(data), promised).
        t = discoverTable(rows, [[cy]], [[work]]).
    "#,
    );
    failure(
        invoke(tmp.path(), &file, &["run", "--json"]),
        "unresolved type obligations",
    );
}
