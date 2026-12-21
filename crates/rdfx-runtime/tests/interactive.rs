use oxrdf::{GraphName, NamedNode};
use rdfx_modules::{Program, Source};
use rdfx_runtime::{
    Ground,
    algebra::Plan,
    interactive::{
        Cards, Screen,
        actions::{Grant, Intent, Policy},
    },
    neural::{Execution, Frame, Model},
    program::{Engine, Value},
    reason::Regime,
    store::{Document, Edit, Store},
    view::{Data, View},
};
use std::{
    rc::Rc,
    sync::{Arc, Barrier},
};
use tempfile::tempdir;
const TTL: &str = include_str!("../../../examples/review.ttl");
const ROOT: &str = "https://example.org/review/";
fn id(s: &str) -> String {
    format!("{ROOT}{s}")
}
fn pattern(body: &str) -> Plan {
    let text = format!(":: = <{ROOT}>. p={body}.");
    let program = Program::link(Source::new("policy.rdfx", text), |_, _| unreachable!()).unwrap();
    let Value::Pattern(plan) = Engine::new(&program, &mut |_, _| unreachable!())
        .select("p")
        .unwrap()
    else {
        panic!()
    };
    plan
}
fn policy() -> Policy {
    Policy {
        scope: id("q"),
        predicate: id("assigned"),
        profile: Regime::Subclass,
        complete: Default::default(),
        eligible: pattern("pattern(?r){q optedIn ?r. ?r: Researcher.}"),
    }
}
fn init(store: &Store) -> Intent {
    let rev = store.initialize(Document::new("data.ttl", TTL)).unwrap();
    policy()
        .preview(&rev, "one", &vec![id("q"), id("bo")])
        .unwrap()
}
#[test]
fn same_intent_under_concurrent_delivery_has_one_durable_receipt() {
    let tmp = tempdir().unwrap();
    let store = Store::at(tmp.path());
    let request = init(&store);
    let gate = Arc::new(Barrier::new(4));
    let tasks: Vec<_> = (0..4)
        .map(|_| {
            let path = tmp.path().to_owned();
            let i = request.clone();
            let gate = gate.clone();
            std::thread::spawn(move || {
                let p = policy();
                let grant = Grant::approve(&i);
                gate.wait();
                p.deliver(&Store::at(path), &i, Some(&grant)).unwrap()
            })
        })
        .collect();
    let receipts: Vec<_> = tasks.into_iter().map(|t| t.join().unwrap()).collect();
    assert!(receipts.iter().all(|r| r == &receipts[0]));
    assert_eq!(store.head().unwrap().sequence, 1);
    let again = Store::at(tmp.path());
    let other = policy()
        .preview(&again.head().unwrap(), "two", &request.key.to_vec())
        .unwrap();
    assert_eq!(request.add, other.add);
    let r = policy()
        .deliver(&again, &other, Some(&Grant::approve(&other)))
        .unwrap();
    assert_eq!(r.sequence, 2);
    assert_eq!(
        receipts[0],
        policy()
            .deliver(&again, &request, Some(&Grant::approve(&request)))
            .unwrap()
    );
    assert_eq!(again.head().unwrap().sequence, 2);
    let mut collision = other;
    collision.id = request.id;
    assert!(
        policy()
            .deliver(&again, &collision, Some(&Grant::approve(&collision)))
            .unwrap_err()
            .message
            .contains("already used")
    );
}
#[test]
fn serialized_claim_changed_patch_and_new_policy_cannot_authorize_a_write() {
    let tmp = tempdir().unwrap();
    let store = Store::at(tmp.path());
    let i = init(&store);
    let mut json = serde_json::to_value(&i).unwrap();
    json["grant"] = true.into();
    assert!(serde_json::from_value::<Intent>(json).is_err());
    let grant = Grant::approve(&i);
    assert!(policy().deliver(&store, &i, None).is_err());
    let mut tampered = i.clone();
    tampered.add[1] = id("employer");
    assert!(policy().deliver(&store, &tampered, Some(&grant)).is_err());
    assert!(
        policy()
            .deliver(&store, &tampered, Some(&Grant::approve(&tampered)))
            .is_err()
    );
    let changed = Policy {
        eligible: pattern("pattern(?r){?r: Principal.}"),
        ..policy()
    };
    assert!(
        changed
            .deliver(&store, &i, Some(&grant))
            .unwrap_err()
            .message
            .contains("ineligible")
    );
    assert_eq!(store.head().unwrap().sequence, 0);
    store
        .apply(
            &i.base,
            "unrelated",
            Edit {
                add: Some(Document::new("delta.rdfx", "<urn:a> <urn:b> <urn:c>.")),
                ..Default::default()
            },
        )
        .unwrap();
    assert!(
        policy()
            .deliver(&store, &i, Some(&grant))
            .unwrap_err()
            .message
            .contains("still eligible")
    );
    assert_eq!(store.head().unwrap().sequence, 1);
}

fn cards() -> Cards {
    let graph = Data::load("review.ttl", TTL.as_bytes()).unwrap();
    let v = View::new(
        graph.into(),
        Regime::Subclass,
        GraphName::DefaultGraph,
        Default::default(),
    )
    .unwrap();
    Cards::new(Rc::new(v), policy().eligible, id("q")).unwrap()
}
fn columns() -> Vec<Ground> {
    ["graphs", "logic"]
        .iter()
        .map(|k| Ground::Iri(Arc::new(NamedNode::new(id(k)).unwrap())))
        .collect()
}
fn ranker(c: &Cards) -> Model {
    let mut m: Model =
        serde_json::from_str(include_str!("../../../examples/neural/scorer.json")).unwrap();
    m.expected.snapshot.clone_from(&c.render().base);
    m.weights = vec![1., -1.];
    m
}
#[test]
fn a_late_model_result_cannot_cross_instances_or_key_sets() {
    let v = cards();
    let plan = pattern("pattern(?r,?t){?w author ?r. ?w topic ?t.}");
    let mut m = ranker(&v);
    let req = v.prepare(&m, &plan, columns()).unwrap();
    let tape = m.forward(req.input(), Execution::Full).unwrap();
    let scores = tape.scores();
    let ranked = v.ranked(&req, scores).unwrap();
    assert_eq!(ranked.render().items.last().unwrap().key[1], id("bo"));
    let other = cards();
    assert_eq!(other.render().base, v.render().base);
    assert!(other.ranked(&req, scores).is_err());
    for field in 0..5 {
        let mut h = scores.header().clone();
        match field {
            0 => h.axes[0].swap(0, 1),
            1 => h.axes[0][0] = id("intruder"),
            2 => h.snapshot.push('x'),
            3 => h.revision.push('x'),
            _ => h.mask[0] = false,
        }
        let wrong = Frame::new(h, scores.values().to_vec()).unwrap();
        assert!(v.ranked(&req, &wrong).is_err());
    }
    m.expected.axes[0].swap(0, 1);
    let fallback = ranked.rank_or_fallback(Some(&m), &plan, columns());
    assert_eq!(fallback.render().items, v.render().items);
    assert!(fallback.render().ranking.contains("key order"));
}

#[test]
fn focus_selection_and_pending_are_independent_and_duplicate_keys_fail_atomically() {
    let mut state = Screen::default();
    let mut first = cards().render().clone();
    state.update(first.clone()).unwrap();
    let bo = first.items[0].key.clone();
    let cy = first.items[1].key.clone();
    state.focus(bo.clone()).unwrap();
    state.select(cy.clone()).unwrap();
    state.pending.insert("x".into(), bo.clone());
    let handle = state.handle(&cy);
    let mut duplicate = first.clone();
    duplicate.items[1].key = bo.clone();
    assert!(state.update(duplicate).is_err());
    assert_eq!(state.render(), Some(&first));
    first.items.remove(0);
    state.update(first).unwrap();
    assert!(state.focus.is_none());
    assert_eq!(state.selected.as_ref(), Some(&cy));
    assert_eq!(state.handle(&cy), handle);
    assert_eq!(state.pending["x"], bo);
}
