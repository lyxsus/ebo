use ebo_modules::{Program, Source};
use ebo_runtime::{
    execution::{Access, Answer, Options, QueryPlan, Step},
    program::{Engine, Value},
    view::View,
};
use oxrdf::GraphName;
use std::rc::Rc;

fn fixture(rounds: usize, budget: usize, readable: Option<usize>) -> (Rc<QueryPlan>, Rc<View>) {
    let source = format!(
        r#"
        :: = <urn:test:>.
        ctx=snapshot(graph {{a {{p b; q c}}.}}).
        pair=pattern(?x) {{?x p b. ?x q c.}}.
        compiled=compileQuery(ctx,pair,[a],rounds:{rounds},budget:{budget}{}).
    "#,
        readable.map_or(String::new(), |x| format!(",readable:{x}"))
    );
    let program = Program::link(Source::new("test.ebo", source), |_, _| panic!()).unwrap();
    let mut read = |_: &str, _: &str| panic!();
    let mut engine = Engine::new(&program, &mut read);
    let Value::QueryPlan(plan) = engine.select("compiled").unwrap() else {
        panic!()
    };
    let Value::Snapshot(view) = engine.select("ctx").unwrap() else {
        panic!()
    };
    (plan, view)
}

#[test]
fn real_batches_match_reference_and_reject_forged_or_delayed_deliveries() {
    for rounds in [1, 2, 8] {
        let (plan, view) = fixture(rounds, 100, None);
        let mut total = 0;
        for mask in 0..4 {
            let input = plan.counterfactual(&view, mask).unwrap();
            let mut s = plan.start(&input, Access::local()).unwrap();
            let Step::Read(req) = s.poll().unwrap() else {
                panic!()
            };
            assert_eq!(s.poll().unwrap(), Step::Read(req.clone()));
            let reply = s.read(&req).unwrap();
            let mut bad = reply.clone();
            bad.values ^= req.batch;
            assert!(s.receive(bad).is_err());
            let mut stale = reply.clone();
            stale.request.revision.push('x');
            assert!(s.receive(stale).is_err());
            let mut wrong = reply.clone();
            wrong.request.plan.push('x');
            assert!(s.receive(wrong).is_err());
            assert!(s.receive(reply.clone()).unwrap());
            assert!(!s.receive(reply.clone()).unwrap());
            let result = s.finish().unwrap();
            assert!(!s.receive(reply).unwrap());
            assert_eq!(result.answer(), Some(&Answer::Member(mask == 3)));
            assert!(plan.verify(&input, &result).unwrap());
            assert!(!plan.verify(&view, &result).unwrap());
            assert_eq!(s.finish().unwrap(), result);
            total += result.reads();
        }
        assert_eq!(total, if rounds == 1 { 8 } else { 6 });
    }
}

#[test]
fn exhausted_search_and_read_limits_do_not_grant_access() {
    let (limited, view) = fixture(2, 0, None);
    let res = limited.execute(&view, Access::local()).unwrap();
    assert_eq!(res.status(), "fallback");
    assert!(limited.verify(&view, &res).unwrap());
    assert_eq!(
        limited.execute(&view, Access::default()).unwrap().status(),
        "residual"
    );
    let (impossible, _) = fixture(1, 100, Some(1));
    let res = impossible.execute(&view, Access::local()).unwrap();
    assert_eq!(res.status(), "denied");
    assert!(res.answer().is_none());
    let (plan, _) = fixture(2, 100, None);
    let denied = plan
        .execute(
            &view,
            Access {
                readable: 1,
                ..Access::local()
            },
        )
        .unwrap();
    assert_eq!(denied.status(), "denied");
    assert_eq!(denied.reads(), 1);
    assert!(denied.answer().is_none());
    let limit = plan
        .execute(
            &view,
            Access {
                limit: 1,
                ..Access::local()
            },
        )
        .unwrap();
    assert_eq!(limit.status(), "fallback");
    assert!(plan.verify(&view, &limit).unwrap());
    let mut cancelled = plan.start(&view, Access::local()).unwrap();
    let Step::Read(req) = cancelled.poll().unwrap() else {
        panic!()
    };
    let reply = cancelled.read(&req).unwrap();
    cancelled.cancel();
    assert!(cancelled.receive(reply).is_err());
    assert_eq!(cancelled.finish().unwrap().status(), "cancelled");
}

#[test]
fn identity_includes_data_even_when_source_labels_repeat() {
    let (plan, view) = fixture(2, 100, None);
    let mut changed = view.data.as_ref().clone();
    changed.dataset = ebo_data::Dataset::default();
    let new = View::new(
        changed.into(),
        view.profile,
        GraphName::DefaultGraph,
        view.complete.clone(),
    )
    .unwrap();
    assert_eq!(view.identity(), new.identity());
    assert_ne!(
        ebo_runtime::execution::revision(&view),
        ebo_runtime::execution::revision(&new)
    );
    let result = plan.execute(&view, Access::local()).unwrap();
    assert!(!plan.verify(&new, &result).unwrap());
    let reference = plan.execute(&new, Access::local()).unwrap();
    assert_eq!(reference.answer(), Some(&Answer::Member(false)));
}

#[test]
fn scopes_are_checked_before_requesting_bits() {
    let (plan, view) = fixture(1, 100, None);
    let other = View::new(
        view.data.clone(),
        ebo_runtime::reason::Regime::Subclass,
        GraphName::DefaultGraph,
        view.complete.clone(),
    )
    .unwrap();
    assert_eq!(
        plan.execute(&other, Access::default()).unwrap().status(),
        "residual"
    );
    let f = plan.execute(&other, Access::local()).unwrap();
    assert_eq!(f.reads(), 0);
    assert!(plan.verify(&other, &f).unwrap());
    // The public Rust constructor rejects duplicate variable positions.
    let program = Program::link(
        Source::new("test.ebo", ":: = <urn:test:>. pair=pattern(?x) {?x p b.}."),
        |_, _| panic!(),
    )
    .unwrap();
    let Value::Pattern(p) = Engine::new(&program, &mut |_, _| panic!())
        .select("pair")
        .unwrap()
    else {
        panic!()
    };
    let key = vec![ebo_runtime::Ground::Iri(
        oxrdf::NamedNode::new("urn:test:a").unwrap().into(),
    )];
    let options = Options {
        varying: Some(vec![plan.axes()[0].clone(); 2]),
        ..Options::default()
    };
    assert!(QueryPlan::compile(&view, &p, key, options).is_err());
}
#[test]
fn absence_evidence_survives_compilation_and_cannot_move_to_an_open_snapshot() {
    let source = r#"
        ...std::prelude.
        { compileQuery } = std::discovery.
        :: = <urn:plan:>.
        data = graph { a p b. }.
        all = snapshot(data, complete: true).
        open = snapshot(data).
        scoped = snapshot(data, complete: [(subject: ::a, predicate: ::banned)]).
        allowed = pattern(?x) { ?x p b. } - pattern(?x) { ?x banned b. }.
        vary = graph { a banned b. }.
        policy = compileQuery(all, allowed, [::a], varying: vary).
        partial = compileQuery(scoped, allowed, [::a], varying: vary).
    "#;
    let program = Program::link(Source::new("policy.ebo", source), |_, _| panic!()).unwrap();
    let mut read = |_: &str, _: &str| panic!();
    let mut engine = Engine::new(&program, &mut read);
    let Value::QueryPlan(plan) = engine.select("policy").unwrap() else {
        panic!()
    };
    let Value::QueryPlan(partial) = engine.select("partial").unwrap() else {
        panic!()
    };
    let Value::Snapshot(all) = engine.select("all").unwrap() else {
        panic!()
    };
    let Value::Snapshot(open) = engine.select("open").unwrap() else {
        panic!()
    };
    let Value::Snapshot(scoped) = engine.select("scoped").unwrap() else {
        panic!()
    };
    assert_ne!(partial.id(), plan.id());
    assert!(plan.check_scope(&open).is_err());
    assert!(plan.check_scope(&scoped).is_err());
    assert!(partial.check_scope(&open).is_err());
    assert!(matches!(
        partial.reference(&scoped).unwrap(),
        Answer::Unknown { .. }
    ));
    assert_ne!(
        ebo_runtime::execution::revision(&scoped),
        ebo_runtime::execution::revision(&open)
    );
    for mask in 0..=1 {
        let v = plan.counterfactual(&all, mask).unwrap();
        let r = plan.execute(&v, Access::local()).unwrap();
        assert_eq!(r.answer(), Some(&Answer::Member(mask == 0)));
        assert_eq!(r.answer(), Some(&plan.reference(&v).unwrap()));
        assert!(plan.verify(&v, &r).unwrap());
    }
}
