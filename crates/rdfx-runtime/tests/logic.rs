use rdfx_modules::{Program, Source};
use rdfx_runtime::{
    program::{Engine, Report, Value},
    static_check,
};

fn deny(_: &str, path: &str) -> Result<Source, String> {
    panic!("unexpected load {path}")
}
fn program(src: &str) -> Program {
    Program::link(
        Source::new("logic.rdfx", format!(":: = <urn:x:>. {src}")),
        deny,
    )
    .unwrap()
}
fn run(src: &str) -> Report {
    let p = program(src);
    let checks = static_check::analyze(&p);
    assert!(checks.diagnostics.is_empty(), "{:?}", checks.diagnostics);
    Engine::new(&p, &mut deny).run_checked(None).unwrap()
}
fn value<'a>(r: &'a Report, name: &str) -> &'a Value {
    &r.values.iter().find(|(n, _)| n == name).unwrap().1
}
fn yes(r: &Report, name: &str) -> bool {
    let Value::Bool(v) = value(r, name) else {
        panic!("expected Bool")
    };
    *v
}

#[test]
fn variable_predicates_cycles_and_unseeded_rules() {
    let r = run(r#"
        s = snapshot(graph { a knows b. knows alias likes. likes alias knows. }).
        lift = rule([[?x,?p,?y],[?p,alias,?q]],[?x,?q,?y]).
        unsupported = rule([[?x,missing,?y]],[?x,missing,?y]).
        rules = theory([lift, unsupported]).
        d = derive(s,rules).
        found = evidenceFor(d,[a,likes,b]).
        valid = verifyEvidence(s,rules,[a,likes,b],found).
        absent = evidenceFor(d,[a,missing,b]).
        failed = verifyEvidence(s,rules,[a,missing,b],absent).
    "#);
    assert!(yes(&r, "valid"));
    assert!(!yes(&r, "failed"));
    let Value::Evidence(e) = value(&r, "absent") else {
        panic!()
    };
    assert_eq!(e.report()["status"], "unknown");
    let Value::Derivation(d) = value(&r, "d") else {
        panic!()
    };
    assert_eq!(d.report()["facts"], 4);
}

#[test]
fn explicit_authority_snapshot_and_goal_must_all_match() {
    let r = run(r#"
        s = snapshot(graph { a p b. }).
        other = snapshot(graph { a p b. }).
        policy = theory([rule([[?x,p,?y]],[?x,q,?y])]).
        d = derive(s,policy).
        goal = [a,q,b].
        e = evidenceFor(d,goal).
        right = verifyEvidence(s,policy,goal,e).
        wrong = verifyEvidence(s,policy,[a,p,b],e).
        stale = verifyEvidence(other,policy,goal,e).
        unauthorized = verifyEvidence(s,theory([]),goal,e).
        assertedProof = evidenceFor(d,[a,p,b]).
        raw = verifyEvidence(s,policy,[a,p,b],assertedProof).
    "#);
    assert!(yes(&r, "right") && yes(&r, "raw"));
    for n in ["wrong", "stale", "unauthorized"] {
        assert!(!yes(&r, n));
    }
}

#[test]
fn diamond_alternatives_keep_shared_nodes_and_disappear_on_retraction() {
    let r = run(r#"
        s = snapshot(graph { a { p b,c }. b p end. c p end. }).
        via = rule([[?x,p,?y],[?y,p,?z]],[?x,q,?z]).
        t = theory([via]).
        d = derive(s,t).
        fewer = derive(remove(s,graph { a p b. }),t).
        first = evidenceFor(d,[a,q,end]).
        second = evidenceFor(fewer,[a,q,end]).
        together = reflect(first) | reflect(second).
        root = pattern(?id) { ?e <urn:rdfx:logic:root> ?id. }.
        separate = match(snapshot(together),root).
    "#);
    for (name, count) in [("first", 2), ("second", 1)] {
        let Value::Evidence(e) = value(&r, name) else {
            panic!()
        };
        let data = e.report();
        let nodes = data["nodes"].as_array().unwrap();
        assert_eq!(nodes.len(), 2 * count + 1);
        assert_eq!(
            nodes.last().unwrap()["supports"].as_array().unwrap().len(),
            count
        );
    }
    let Value::Rows(rows) = value(&r, "separate") else {
        panic!()
    };
    assert_eq!(rows.keys.len(), 2);
}

#[test]
fn no_implicit_trust_private_capture_or_partial_closure() {
    for (source, part) in [
        ("r=rule([[?x,p,?y]],[?z,p,?x]).", "unbound"),
        ("r=rule(pattern(?x){?x p ?y.},[?x,q,?y]).", "private"),
        ("r=rule([[?x,p,?x + 1]],[?x,q,?x]).", "bare"),
        (
            "r=rule([[?x,p,?x]],[?x,q,?x]). t=theory([r,r]).",
            "duplicate",
        ),
        (
            "r=rule([[?x,p,?x]],[?x,q,?x]). t=theory([reflect(r)]).",
            "list of rules",
        ),
        (
            "d=derive(snapshot(graph { a p b. }, infer: subclass),theory([])).",
            "raw snapshot",
        ),
        (
            "d=derive(snapshot(graph { a p 1. }),theory([])).",
            "IRI triples",
        ),
        (
            "d=derive(snapshot(graph { a p b. }),theory([rule([[?x,p,?y]],[?x,q,?y])]),budget:0).",
            "budget exhausted",
        ),
    ] {
        let p = program(source);
        let err = Engine::new(&p, &mut deny).run(None).err().expect(source);
        assert!(format!("{err:?}").contains(part), "{source}: {err:?}");
    }
    for bad in [
        "r=rule([], [a,p,b]).",
        "r=rule([[a,p]], [a,p,b]).",
        "r=rule([[a,p,b]], [a,p]).",
        "r=derive(1,2).",
    ] {
        assert!(
            !static_check::analyze(&program(bad)).diagnostics.is_empty(),
            "{bad}"
        );
    }
}
