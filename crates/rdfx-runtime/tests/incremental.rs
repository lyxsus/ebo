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

const POLICY: &str = "
    pool = pattern(?r) { q optedIn ?r. ?r: Researcher. }.
    work = pattern(?r, ?w) { ?w author ?r. ?w topic ?t. q topic ?t. }.
    enough = atLeast(work, 2, by: ?r, distinct: ?w).
    conflict = pattern(?r) { q author ?a. ?a employer ?org. ?r employer ?org. }.
    authors = pattern(?r) { q author ?r. }.
    goal = (pool & enough) - conflict - authors.";
const REVIEW: &str = "
    Fellow r::subClassOf Researcher.
    q {optedIn bo, eli; topic logic, graphs; author ada}.
    ada employer lab. bo: Fellow. eli: Researcher.
    b1 {author bo; topic logic, graphs}. b2 {author bo; topic logic}.
    e1 {author eli; topic graphs}. e2 {author eli; topic logic}.";

fn closed(data: Rc<Data>, predicates: &[&str]) -> Rc<View> {
    View::tracked(
        data,
        Regime::Subclass,
        GraphName::DefaultGraph,
        predicates
            .iter()
            .map(|p| std::sync::Arc::new(oxrdf::NamedNode::new(format!("urn:r:{p}")).unwrap()))
            .collect(),
    )
    .unwrap()
    .into()
}

fn review() -> Watch {
    Watch::new(
        closed(data(REVIEW).into(), &["author", "employer"]),
        plan(POLICY),
        &["?r".into()],
    )
    .unwrap()
}

#[test]
fn a_single_group_changes_while_its_key_survives_and_other_proofs_rebind() {
    let first = review();
    assert_eq!(first.strategy(), "partitioned");
    assert_eq!(first.input_count(), 4);
    assert_eq!(first.partition(), ["?r"]);
    assert_eq!(first.keys().len(), 2);
    assert!(Rc::ptr_eq(&first.current(), &first.current()));
    first.verify().unwrap();
    let bo = first.keys().next().unwrap().clone();
    let one = edit(&first, false, "b1 topic logic.");
    assert_eq!(one.changes().partitions_evaluated, 1);
    assert_eq!(one.changes().partitions_reused, 2); // Eli and the author-only group
    assert_eq!(one.changes().evidence.iter().collect::<Vec<_>>(), [&bo]);
    assert!(one.changes().removed.is_empty());
    assert_eq!(one.counts(), first.counts());
    let two = edit(&one, false, "b1 topic graphs.");
    assert!(two.changes().removed.contains(&bo));
    assert_eq!(two.counts().len(), 1);
    let rows = two.rows();
    let Some(rdfx_runtime::algebra::Reason::Count { groups, .. }) = rows.reason(&bo) else {
        panic!()
    };
    assert_eq!(groups.len(), 1);
    assert_eq!(groups.keys().next().unwrap().text(), "urn:r:b2");
    rows.visit_bodies(|step| {
        let Step::Body { snapshot, .. } = step else {
            panic!()
        };
        assert_eq!(snapshot.as_ref(), two.view().identity());
    });
    let zero = edit(&two, false, "b2 topic logic.");
    assert!(zero.changes().reason_changed.contains(&bo));
    assert!(
        matches!(zero.rows().reason(&bo),Some(rdfx_runtime::algebra::Reason::Count{groups,..}) if groups.is_empty())
    );
    let restored = edit(&zero, true, "b1 {topic graphs, logic}. b2 topic logic.");
    assert_eq!(restored.counts(), first.counts());
    let unrelated = edit(&restored, true, "unrelated has value.");
    assert_eq!(unrelated.changes().partitions_evaluated, 0);
    assert!(unrelated.changes().evidence.is_empty());
    let same = edit(&unrelated, false, "nothing has changed.");
    assert!(same.changes().facts.is_empty());
    assert_eq!(same.changes().partitions_evaluated, 0);
    first.verify().unwrap();
}

#[test]
fn completeness_changes_only_the_absence_obligation_and_real_conflicts_win() {
    use rdfx_runtime::algebra::Reason;
    let initial = review();
    let bo = initial.keys().next().unwrap().clone();
    let partial = initial
        .advance(closed(initial.view().data.clone(), &["author"]))
        .unwrap();
    partial.verify().unwrap();
    assert!(partial.changes().facts.is_empty());
    assert!(partial.changes().completeness_changed && partial.incomplete());
    assert_eq!(partial.changes().removed.len(), 2);
    assert!(
        matches!(partial.rows().reason(&bo),Some(Reason::Incomplete{missing,..}) if missing[0].as_str()=="urn:r:employer")
    );
    let author = edit(&partial, true, "q author bo.");
    assert!(author.changes().reason_changed.contains(&bo));
    assert!(
        matches!(author.rows().reason(&bo),Some(Reason::Excluded{pattern,..}) if pattern=="authors")
    );
    let lab = edit(&author, true, "bo employer lab.");
    assert!(
        matches!(lab.rows().reason(&bo),Some(Reason::Excluded{pattern,..}) if pattern=="conflict")
    );
    let restored = lab
        .advance(closed(lab.view().data.clone(), &["author", "employer"]))
        .unwrap();
    restored.verify().unwrap();
    assert!(!restored.incomplete());
    assert_eq!(restored.keys().len(), 1);
    assert!(!restored.changes().reason_changed.contains(&bo));
    let both = edit(&restored, false, "bo employer lab. q author bo.");
    assert_eq!(both.keys().len(), 2);
    assert!(both.changes().added.contains(&bo));
    assert!(both.advance(view(REVIEW, Regime::None)).is_err());
}

#[test]
fn alternative_type_support_and_duplicate_origins_reach_grouped_explanations() {
    let first = review();
    let bo = first.keys().next().unwrap().clone();
    let alt = edit(&first, true, "bo: Researcher.");
    assert!(alt.changes().evidence.contains(&bo));
    let single = edit(&alt, false, "bo: Fellow.");
    assert!(single.changes().evidence.contains(&bo));
    let second = Data::load("second.rdfx", format!("{NS}b2 topic logic.").as_bytes()).unwrap();
    let view = single.view();
    let data = view.data.add(&view.name, &second).unwrap();
    let dup = single
        .advance(view.revise(data.into()).unwrap().into())
        .unwrap();
    dup.verify().unwrap();
    assert_eq!(dup.witness_count(), 2);
    assert!(dup.changes().evidence.contains(&bo));
    let current = dup.rows();
    let mut seen = false;
    current.visit_bodies(|s| {
        if let Step::Body { paths, .. } = s {
            seen |= paths.iter().flatten().any(|a| a.origins.len() == 2);
        }
    });
    assert!(seen);
    let gone = edit(&dup, false, "bo: Researcher.");
    assert!(gone.changes().removed.contains(&bo));
    assert!(matches!(
        gone.rows().reason(&bo),
        Some(rdfx_runtime::algebra::Reason::Missing)
    ));
}

#[test]
fn repeated_groups_reordered_columns_and_cross_group_blockers_compare_to_fresh() {
    let sources = [
        "a=pattern(?r,?w,?t){?w author ?r. ?w topic ?t.}. b=project(a,?t,?w,?r). goal=atLeast(a|b,2,by:[?t,?r],distinct:?w).",
        "a=pattern(?r,?w){?w author ?r.}. c=atLeast(a,2,by:?r,distinct:?w). goal=project(c & a,?r).",
        "a=pattern(?r,?w){?w author ?r.}. b=pattern(?org){?r employer ?org.}. goal=a - b.",
        "a=pattern(?r,?w){?w author ?r.}. b=pattern(?w,?t){?w topic ?t.}. goal=project(a-b,?r).",
        "a=pattern(?r,?w){?w author ?r.}. b=pattern(?r){?r employer ?org.}. goal=atLeast(a-b,2,by:?r,distinct:?w).",
        "a=pattern(?r,?w){?w author ?r.}. goal=atLeast(a,2,by:?r,distinct:?w) & pattern(?r){q optedIn ?r.}.",
    ];
    for source in sources {
        let mut w = Watch::new(
            closed(data(REVIEW).into(), &["author", "employer", "topic"]),
            plan(source),
            &[],
        )
        .unwrap();
        w.verify().unwrap();
        for (add, body) in [
            (false, "b1 topic logic."),
            (true, "bo employer lab."),
            (false, "b2 author bo."),
            (false, "ada employer lab. bo employer lab."),
            (true, "b2 author eli. b1 topic logic."),
        ] {
            w = edit(&w, add, body);
        }
    }
}

#[test]
fn signature_obligations_explicitly_fall_back_and_can_be_discharged() {
    let goal = plan("goal=pattern(?s: R){q optedIn ?s.}.");
    let w = Watch::new(view("q optedIn a.", Regime::None), goal, &[]).unwrap();
    assert_eq!(w.strategy(), "reference");
    assert!(w.fallback().is_some() && w.unproven());
    w.verify().unwrap();
    let established = edit(&w, true, "a: R.");
    assert!(!established.unproven());
    assert_eq!(established.changes().evidence.len(), 1);
}

#[test]
fn repeated_group_proofs_share_storage_and_bound_the_expanded_observation() {
    let goal =
        plan("a=pattern(?r,?w){?w author ?r.}. c=atLeast(a,2,by:?r,distinct:?w). goal=c & a.");
    let w = Watch::new(
        view("b1 author bo. b2 author bo.", Regime::None),
        goal.clone(),
        &[],
    )
    .unwrap();
    let rows = w.current();
    let mut answers = rows.keys.values();
    let first = &answers.next().unwrap()[0][0];
    let second = &answers.next().unwrap()[0][0];
    assert!(matches!(first.as_ref(), Step::Group { .. }));
    assert!(Rc::ptr_eq(first, second));
    assert!(Rc::ptr_eq(&rows, &w.current()));
    w.verify().unwrap();
    let papers = (0..1024)
        .map(|i| format!("w{i} author bo. "))
        .collect::<String>();
    let error = Watch::new(view(&papers, Regime::None), goal, &[])
        .err()
        .unwrap();
    assert_eq!(error.code, "J001");
    assert!(error.to_string().contains("proof steps"));
}

#[test]
fn one_named_explanation_resolves_only_that_key_before_materialization() {
    let src = format!(
        "{NS} {POLICY} s=snapshot(graph {{ {REVIEW} }},infer:subclass,incremental:true,complete:[author,employer]). result=why(watch(s,goal),r:bo)."
    );
    let program = Program::link(Source::new("one.rdfx", src), |_, _| panic!()).unwrap();
    let Value::Explanation { rows, key, .. } = Engine::new(&program, &mut |_, _| panic!())
        .select("result")
        .unwrap()
    else {
        panic!()
    };
    assert_eq!(rows.keys.len(), 1);
    let all = review().rows();
    assert_eq!(all.keys.len(), 2);
    assert_eq!(rows.keys[&key].len(), all.keys[&key].len());
    assert!(
        rows.keys[&key][0]
            .iter()
            .any(|s| matches!(s.as_ref(),Step::Group {groups,..} if groups.len()==2))
    );
}

#[test]
fn parallel_consumers_share_only_the_exact_same_revision_edge() {
    let a = view("q optedIn bo.", Regime::None);
    let weak = Rc::downgrade(&a);
    let goal = plan("goal=pattern(?r){q optedIn ?r.}.");
    let next = view("q { optedIn bo, eli }.", Regime::None);
    let w = Watch::new(a.clone(), goal.clone(), &[]).unwrap();
    let first = w.advance(next.clone()).unwrap();
    assert!(!first.changes().reused_delta);
    let copy = Watch::new(a.clone(), goal.clone(), &[])
        .unwrap()
        .advance(next.clone())
        .unwrap();
    assert!(copy.changes().reused_delta);
    assert_eq!(copy.changes().added, first.changes().added);
    drop(w);
    drop(a);
    assert!(weak.upgrade().is_none());
    // Another predecessor of the same destination needs a different delta.
    let alternate = Watch::new(view("q optedIn eli.", Regime::None), goal, &[])
        .unwrap()
        .advance(next.clone())
        .unwrap();
    assert!(!alternate.changes().reused_delta);
    assert_ne!(alternate.changes().added, first.changes().added);
    assert!(alternate.advance(next).unwrap().changes().facts.is_empty());
    for watch in [first, copy, alternate] {
        watch.verify().unwrap();
    }
}
