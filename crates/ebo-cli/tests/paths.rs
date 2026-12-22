mod common;
use common::*;
use serde_json::{Value, json};
use std::path::Path;
use tempfile::tempdir;

fn run(dir: &Path, source: &str) -> Value {
    let entry = put(
        dir,
        "entry.ebo",
        &format!("...std::rdf::prelude. ...std::relations::prelude. :: = <urn:test:>. {source}"),
    );
    report(dir, &entry, &["run", "--json"])
}
#[test]
fn paths_do_not_zip_or_cross_nested_parents() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    let r = report(
        dir,
        &example("paths/people.ebo"),
        &["run", "--checked", "--json"],
    );
    let p = &r["values"]["profile"]["values"][0];
    assert_eq!(p["paper"]["values"].as_array().unwrap().len(), 3);
    assert_eq!(p["employer"]["values"].as_array().unwrap().len(), 2);
    assert_eq!(p["email"]["status"], "absent");
    assert_eq!(r["values"]["email"], "No email");
    let offices = &r["values"]["offices"]["values"];
    for (idx, label, city) in [(0, "Lab", "Tbilisi"), (1, "University", "Paris")] {
        assert_eq!(offices[idx]["name"]["values"], json!([label]));
        assert_eq!(offices[idx]["city"]["values"], json!([city]));
        assert_eq!(
            p["employer"]["values"][idx]["address"]["values"][0]["city"]["values"],
            json!([city])
        );
    }
    let r = report(
        dir,
        &example("paths/hierarchy.ebo"),
        &["run", "--checked", "--json"],
    );
    let v = &r["values"];
    assert_eq!(v["allPairs"]["keys"].as_array().unwrap().len(), 6);
    assert_eq!(v["twoSteps"]["keys"][0], v["twoJoins"]["keys"][0][0]);
    assert_eq!(
        v["isolated"]["values"],
        json!(["https://example.org/island"])
    );
    for k in ["viaCall", "viaSelector", "viaShape"] {
        assert_eq!(v[k]["keys"], v["viaCall"]["keys"]);
        assert_eq!(v[k]["witness_count"], 3)
    }
}

#[test]
fn complete_and_open_observations_do_not_invent_values() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    let owl = report(dir, &example("paths/open.ebo"), &["run", "--json"]);
    assert_eq!(owl["values"]["employed"], true);
    assert_eq!(owl["values"]["which"]["status"], "existential");
    assert_eq!(owl["values"]["missing"]["status"], "unknown");
    assert_eq!(
        owl["observations"][0]["existence_evidence"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let r = run(
        dir,
        r#"
        Person = shape { email: String?; employer: IRI* }.
        school = graph { bo employer a. bo employer b. a city "Paris". bo email "x". bo email "y". }.
        open = snapshot(school, complete: [::employer]).
        path = open[::bo]::employer::city.
        yes = exists(path).
        seen = known(path).
        exact = count(path).
        one = unique(path).
        finished = complete(path).
        invalid = otherwise(view(Person, school[::bo])::email, 1 / 0).
        denied = otherwise(view(Person, school[::bo], denied: [::email])::email, 1 / 0).
        unavailable = otherwise(view(Person, school[::bo], unavailable: [::email])::email, 1 / 0).
        present = otherwise(school[::a]::city, 1 / 0).
        missing = otherwise(view(Person, school[::a])::email, "ok").
        inverse = transpose(edge(::city))(open[::a]).
    "#,
    );
    let v = &r["values"];
    assert_eq!(v["yes"], true);
    assert_eq!(v["seen"], json!(["Paris"]));
    assert_eq!(v["finished"], false);
    for name in ["one", "exact", "inverse"] {
        assert_eq!(v[name]["status"], "unknown")
    }
    for name in ["invalid", "denied", "unavailable"] {
        assert_eq!(v[name]["status"], name)
    }
    assert_eq!(v["denied"]["keys"], json!([]));
    assert_eq!(v["missing"], "ok");
    assert_eq!(v["present"], "Paris");
}

#[test]
fn keyed_paths_retain_both_witnesses_after_projection_and_one_after_a_retraction() {
    let t = tempdir().unwrap();
    let d = t.path();
    let v = run(
        d,
        r#"
        g = graph { bo employer a. bo employer b. a city "Tbilisi". b city "Tbilisi". }.
        before = snapshot(g, complete: true, incremental: true).
        after = remove(before, graph { bo employer a. }).
        firstPath = before[::bo]::employer::city.
        nextPath = after[::bo]::employer::city.
        city = unique(nextPath).
        employer = pattern(?who, ?org) { ?who employer ?org. }.
        location = pattern(?org, ?city) { ?org city ?city. }.
        composed = employer @ location.
        lowered = composed(before[::bo]).
        explicit = match(before, pattern(?city) { ::bo employer ?org. ?org city ?city. }).
        why(firstPath).
        why(nextPath).
    "#,
    );
    let r = &v["values"];
    assert_eq!(r["city"], "Tbilisi");
    assert_eq!(r["firstPath"]["keys"], r["nextPath"]["keys"]);
    assert_ne!(r["firstPath"]["snapshot"], r["nextPath"]["snapshot"]);
    for field in ["firstPath", "lowered", "explicit"] {
        assert_eq!(r[field]["witness_count"], 2)
    }
    assert_eq!(r["explicit"]["keys"][0], r["lowered"]["keys"]);
    assert_eq!(r["nextPath"]["witness_count"], 1);
    assert_eq!(
        v["observations"][0]["witnesses"][0]
            .as_array()
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        v["observations"][1]["witnesses"][0]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn relationship_closure_terminates_keeps_grounds_and_retracts() {
    let t = tempdir().unwrap();
    let d = t.path();
    let r = run(
        d,
        r#"
        base = graph { a p b. a p c. b p d. c p d. solo: Person. }.
        s0 = snapshot(base, incremental: true, complete: true).
        s1 = remove(s0,graph { a p b. }).
        s2 = remove(s1,graph { a p c. }).
        e = edge(::p).
        t = transitive(e).
        f = closure(e).
        first = match(s0,t).
        second = match(s1,t).
        third = match(s2,t).
        ground = f(s0[::solo]).
        empty = t(s0[::solo]).
        cycle = match(graph { a p b. b p c. c p a. },t).
        explicit = match(graph { a p b. },closure(e, carrier: [::a,::b,::c])).
        why(first, source: ::a, target: ::d).
        why(second, source: ::a, target: ::d).
        whyNot(third, source: ::a, target: ::d).
    "#,
    );
    let v = &r["values"];
    assert_eq!(v["ground"]["keys"], json!(["urn:test:solo"]));
    assert_eq!(v["empty"]["keys"], json!([]));
    assert_eq!(v["cycle"]["keys"].as_array().unwrap().len(), 9);
    assert_eq!(v["explicit"]["keys"].as_array().unwrap().len(), 4);
    for (idx, n) in [(0, 2), (1, 1)] {
        assert_eq!(
            r["observations"][idx]["witnesses"]
                .as_array()
                .unwrap()
                .len(),
            n
        )
    }
    assert_eq!(r["observations"][2]["present"], false);
}
#[test]
fn contracts_are_directional_and_lists_stay_ordered() {
    let t = tempdir().unwrap();
    let d = t.path();
    let v = run(
        d,
        r#"
    schema:: = <urn:org:>.
    Shape = shape { schema::employer: Cardinality(IRI, 1, 3); tags: List(String) }.
    graph live {
        lab { name "Lab" }.
        bo { schema::employer lab; tags ["a","b","a"] }.
    }.
    named = snapshot(self, named: ::live, complete: true).
    boView = view(Shape, named[::bo]).
    literal = boView::employer.
    qualified = boView::(schema::employer).
    tagValues = unique(boView::tags).
    employers = edge(schema::employer).
    reverse = transpose(employers).
    employees = reverse(named[::lab]).
    plain = match(self, employers).
    empty = snapshot(self, complete: true).
    "#,
    );
    let v = &v["values"];
    assert_eq!(v["literal"]["keys"], v["qualified"]["keys"]);
    assert_eq!(v["literal"]["min"], 1);
    assert_eq!(v["literal"]["max"], 3);
    assert!(v["employees"]["max"].is_null());
    assert_eq!(v["employees"]["keys"], json!(["urn:test:bo"]));
    assert_eq!(v["plain"]["keys"], json!([]));
    assert_eq!(v["tagValues"], json!(["a", "b", "a"]));
    for (bad, reason) in [
        ("a = shape { p: String; p: Int }.", "duplicate shape field"),
        ("a = shape { p: Cardinality(String, 2, 1) }.", "cardinalit"),
        ("a = shape { p: String* = 3 }.", "derived field"),
        (
            "r = edge(::p, target: Int) @ edge(::p, source: String).",
            "incompatible relationship axes",
        ),
        (
            "r = transitive(edge(::p, source: String, target: Int)).",
            "incompatible relationship axes",
        ),
    ] {
        let entry = put(
            d,
            "bad.ebo",
            &format!("...std::rdf::prelude. ...std::relations::prelude. :: = <urn:test:>. {bad}"),
        );
        let r = invoke(d, &entry, &["typecheck"]);
        assert!(
            !r.status.success()
                && format!(
                    "{} {}",
                    String::from_utf8_lossy(&r.stdout),
                    String::from_utf8_lossy(&r.stderr)
                )
                .contains(reason),
            "{bad}: {r:?}"
        );
    }
    for (bad, reason) in [
        (
            "S = shape { name: String }. x = view(S, self[::x])::name.",
            "G003",
        ),
        (
            "x = view(shape { p: Int }, graph { x p \"2\". }[::x])::p.",
            "G003",
        ),
        ("x = ::bob::name.", "M007"),
        ("x = edge(::p)(::bob).", "G001"),
        ("x = closure(pattern(?x) { ?x: Person. }).", "G002"),
        (
            "p = pattern(?x,?y) { ?x parent ?y. }. q = pattern(?x,?y) { ?x stop ?y. }. x = transitive(p - q).",
            "G002",
        ),
    ] {
        let entry = put(
            d,
            "bad.ebo",
            &format!("...std::rdf::prelude. ...std::relations::prelude. :: = <urn:test:>. {bad}"),
        );
        failure(invoke(d, &entry, &["run", "--checked"]), reason);
    }
}
