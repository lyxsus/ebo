use oxrdf::GraphName;
use rdfx_modules::{Program, Source};
use rdfx_runtime::{
    algebra::{Plan, Step},
    incremental::{Delta, Watch},
    program::{Engine, Value},
    reason::Regime,
    validation,
    view::{Data, View},
};
use std::rc::Rc;

const NS: &str = ":: = <urn:r:>. r:: = <http://www.w3.org/2000/01/rdf-schema#>. o:: = <http://www.w3.org/2002/07/owl#>. ";
fn data(s: &str) -> Data {
    Data::load("fixture.rdfx", format!("{NS}{s}").as_bytes()).unwrap()
}
fn view(s: &str, profile: Regime) -> Rc<View> {
    View::tracked(
        data(s).into(),
        profile,
        GraphName::DefaultGraph,
        Default::default(),
    )
    .unwrap()
    .into()
}
fn plan(s: &str) -> Plan {
    let prog = Program::link(
        Source::new("query.rdfx", format!("{NS}{s}")),
        |_, _| panic!(),
    )
    .unwrap();
    let Value::Pattern(p) = Engine::new(&prog, &mut |_, _| panic!())
        .select("goal")
        .unwrap()
    else {
        panic!()
    };
    p
}
fn edit(w: &Watch, add: bool, s: &str) -> Watch {
    let v = w.view();
    let data = if add {
        v.data.add(&v.name, &data(s))
    } else {
        v.data.remove(&v.name, &data(s))
    }
    .unwrap();
    let next = w.advance(v.revise(data.into()).unwrap().into()).unwrap();
    next.verify().unwrap();
    next
}

#[test]
fn alternatives_do_not_multiply_answers_and_unsupported_cycles_retract() {
    let v = view(
        "a: A, B. A r::subClassOf C. B r::subClassOf C. C r::subClassOf D. D r::subClassOf C.",
        Regime::Subclass,
    );
    let w = Watch::new(v, plan("goal=pattern(?s){?s: D.}."), &[]).unwrap();
    assert!(w.changes().evidence.is_empty());
    let a = edit(&w, false, "a: A.");
    assert_eq!((a.witness_count(), a.changes().evidence.len()), (1, 1));
    assert_eq!(a.changes().inserted_witnesses, 0);
    let b = edit(&a, false, "a: B.");
    assert_eq!((b.witness_count(), b.changes().removed.len()), (0, 1));
    assert_eq!(b.view().facts().len(), 4);
    let c = edit(&b, true, "a: B.");
    let d = edit(&c, true, "a: D.");
    let e = edit(&d, false, "a: B.");
    let f = edit(&e, false, "a: D.");
    assert_eq!(
        (c.witness_count(), e.witness_count(), f.witness_count()),
        (1, 1, 0)
    );
    assert!(d.view().reused_facts() > 0);
    assert_eq!(w.witness_count(), 1);
    w.verify().unwrap();
}

#[test]
fn distinct_blank_scopes_equal_values_independent_origins_and_last_proof() {
    let w = Watch::new(
        view("a p b.", Regime::None),
        plan("goal=pattern(?s){?s p ?o.}."),
        &[],
    )
    .unwrap();
    let v = w.view();
    let delta = Data::load("external.rdfx", format!("{NS}a p b.").as_bytes()).unwrap();
    let next = w
        .advance(
            v.revise(v.data.add(&v.name, &delta).unwrap().into())
                .unwrap()
                .into(),
        )
        .unwrap();
    assert_eq!(next.changes().evidence.len(), 1);
    let rows = next.rows();
    let Step::Body { paths, .. } = rows.keys.values().next().unwrap()[0][0].as_ref() else {
        panic!()
    };
    assert_eq!(paths[0][0].origins.len(), 2);
    let b = edit(&next, true, "_:x p b.");
    let c = edit(&b, true, "_:x p b.");
    assert_eq!(c.keys().len(), 3);
    assert_eq!(edit(&c, false, "_:x p b.").keys().len(), 3);
    assert_eq!(edit(&c, false, "a p b.").keys().len(), 2);
}

#[test]
fn ontology_and_target_changes_are_visible_after_each_delta() {
    let shapes = view(
        "sh:: = <http://www.w3.org/ns/shacl#>. contact: sh::NodeShape {sh::targetClass R; sh::property {sh::path email; sh::minCount 1}}.",
        Regime::None,
    );
    let mut w = Watch::new(
        view("q optedIn bo.", Regime::Rdfs),
        plan("goal=pattern(?s){?s: R.}."),
        &[],
    )
    .unwrap();
    for (add, s, n, violations) in [
        (true, "optedIn r::range R.", 1, 1),
        (true, "bo email \"x\".", 1, 0),
        (true, "q optedIn cy.", 2, 1),
        (false, "optedIn r::range R.", 0, 0),
        (true, "cy: R.", 1, 1),
    ] {
        w = edit(&w, add, s);
        let report = validation::validate(w.view(), &shapes).unwrap();
        assert_eq!(
            (w.keys().len(), report.targets.len(), report.results.len()),
            (n, n, violations)
        );
    }
}

#[test]
fn alias_closure_is_grounded_only_in_remaining_assertions() {
    let p = plan("goal=pattern(?e){bo employer ?e.}.");
    for (s, remaining) in [("", 0), ("bo employer lab.", 2)] {
        let v = view(
            &format!("west o::sameAs lab. bo employer west. {s}"),
            Regime::OwlRl,
        );
        let w = Watch::new(v, p.clone(), &[]).unwrap();
        assert_eq!(w.keys().len(), 2);
        let corrected = edit(&w, false, "bo employer west.");
        assert_eq!(corrected.keys().len(), remaining);
        assert_eq!(w.keys().len(), 2);
        let d = data("west o::differentFrom lab.");
        let v = w.view();
        assert_eq!(
            v.revise(v.data.add(&v.name, &d).unwrap().into())
                .err()
                .unwrap()
                .code,
            "I001"
        );
    }
}

#[test]
fn private_slots_are_fresh_and_repeated_anchor_hits_are_counted_once() {
    let p =
        plan("a=pattern(?s){?s p ?v.}. b=pattern(?s,?v){?s q ?v.}. goal=project(a & a & b,?s).");
    let mut w = Watch::new(view("", Regime::None), p, &["?s".into()]).unwrap();
    for (add, s, n) in [
        (true, "x {p a,b; q c,d}.", 8),
        (true, "x p c.", 18),
        (false, "x p a.", 8),
        (true, "x q c.", 8),
        (false, "x {q c,d}.", 0),
    ] {
        w = edit(&w, add, s);
        assert_eq!(w.witness_count(), n);
        assert_eq!(w.counts().values().sum::<usize>(), usize::from(n != 0));
    }
    let p = plan("goal=pattern(?s){?s p ?s.}.");
    let v = view("a p x.", Regime::None);
    let w = Watch::new(v, p, &[]).unwrap();
    assert_eq!(edit(&w, true, "x p x.").witness_count(), 1);
}

#[test]
fn compare_changed_ontology_and_data_on_a_gray_code_walk() {
    let facts = [
        "a: A.",
        "A r::subClassOf B.",
        "B r::subClassOf C.",
        "C r::subClassOf A.",
        "x r::domain A.",
        "a x b.",
        "a o::sameAs c.",
    ];
    for profile in [Regime::Rdfs, Regime::OwlRl] {
        let mut v = view("", profile);
        let mut last = 0;
        for i in 1usize..=128 {
            let bits = (i % 128) ^ ((i % 128) >> 1);
            let mask = last ^ bits;
            let delta = data(facts[mask.trailing_zeros() as usize]);
            let raw = if bits & mask != 0 {
                v.data.add(&v.name, &delta)
            } else {
                v.data.remove(&v.name, &delta)
            }
            .unwrap();
            v = v.revise(raw.into()).unwrap().into();
            let fresh =
                View::tracked(v.data.clone(), profile, v.name.clone(), Default::default()).unwrap();
            assert!(
                Delta::between(&v, &fresh).unwrap().is_empty(),
                "{i} {profile:?}"
            );
            last = bits;
        }
    }
}
