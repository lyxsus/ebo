//! Independent Boolean oracle over every directed graph on three labeled vertices.
use ebo_data::Dataset;
use ebo_modules::{Program, Source};
use ebo_runtime::{
    Ground,
    program::{Engine, Value, traversal::Relation},
    reason::Regime,
    view::{Data, View},
};
use oxrdf::{GraphName, NamedNode};
use std::{collections::BTreeSet, rc::Rc};

fn iri(i: usize) -> Ground {
    Ground::Iri(NamedNode::new(format!("urn:t:v{i}")).unwrap().into())
}
fn graph(mask: u16) -> Rc<Data> {
    let mut triples = String::from(":: = <urn:t:>. ");
    for i in 0..9 {
        if mask & (1 << i) != 0 {
            triples.push_str(&format!("v{} p v{}. ", i / 3, i % 3))
        }
    }
    Rc::new(Data::new(
        format!("mask/{mask}"),
        Dataset::parse(&triples).unwrap(),
    ))
}
fn oracle(mut a: u16, reflexive: bool) -> u16 {
    if reflexive {
        a |= 0b100010001
    }
    for k in 0..3 {
        for i in 0..3 {
            for j in 0..3 {
                if a & (1 << (i * 3 + k)) != 0 && a & (1 << (k * 3 + j)) != 0 {
                    a |= 1 << (i * 3 + j)
                }
            }
        }
    }
    a
}
fn observe(rel: &Relation, v: &View) -> u16 {
    let nodes = (0..3).map(iri).collect::<Vec<_>>();
    let mut mask = 0;
    for (pair, proofs) in &rel.evaluate(v, None).unwrap().keys {
        assert!(!proofs.is_empty());
        let (i, j) = (
            nodes.iter().position(|x| x == &pair[0]).unwrap(),
            nodes.iter().position(|x| x == &pair[1]).unwrap(),
        );
        if i != j {
            assert!(proofs.iter().all(|p| !p.is_empty()))
        }
        mask |= 1 << (3 * i + j);
    }
    mask
}
#[test]
fn exhaustive_finite_reachability_and_every_single_edge_edit() {
    let r = Rc::new(Relation::edge(
        NamedNode::new("urn:t:p").unwrap().into(),
        [None, None],
    ));
    let nodes = (0..3).map(iri).collect::<BTreeSet<_>>();
    let plus = r.reach(false, Some(nodes.clone())).unwrap();
    let star = r.reach(true, Some(nodes)).unwrap();
    let inverse = r.transpose().unwrap().reach(false, None).unwrap();
    let inputs = (0..512).map(graph).collect::<Vec<_>>();
    let mut answers = Vec::new();
    for (mask, g) in inputs.iter().enumerate() {
        let v = View::tracked(
            g.clone(),
            Regime::None,
            GraphName::DefaultGraph,
            BTreeSet::new(),
        )
        .unwrap();
        let observed = observe(&plus, &v);
        let expected = oracle(mask as u16, false);
        assert_eq!(observed, expected);
        assert_eq!(observe(&star, &v), oracle(mask as u16, true));
        let transposed = (0..9).fold(0, |m, i| m | ((expected >> i) & 1) << (i % 3 * 3 + i / 3));
        assert_eq!(observe(&inverse, &v), transposed);
        answers.push((v, observed));
    }
    for (mask, (v, _)) in answers.iter().enumerate() {
        for i in 0..9 {
            let new = mask ^ (1 << i);
            let revised = v.revise(inputs[new].clone()).unwrap();
            assert_eq!(observe(&plus, &revised), answers[new].1, "{mask} -> {new}")
        }
    }
}

#[test]
fn direct_feature_specialization_matches_ordinary_calls_after_renaming() {
    let text = r#"...std::tensor::prelude. ...std::rdf::prelude.
        :: = <urn:t:>. b age 7. a age 4.
        people = subjects(self,[::b,::a]).
        columns = src::f::{years, score}.
        X: Float64[people,[::score,::years]] = featurize(people,columns).
        evidence = cellEvidence(X,::b,::years)."#;
    let program = Program::link(Source::new("main", text), |_, _| {
        Ok(Source::new(
            "f",
            r#"
        :: = <urn:t:>. ...std::rdf::prelude.
        pub years(p) = p::age. pub score(p) = unique(p::age) * 2.
    "#,
        ))
    })
    .unwrap();
    let run = |fusion| {
        let mut read = |_: &str, _: &str| Err("unexpected read".to_owned());
        let mut engine = Engine::new(&program, &mut read);
        engine.set_fusion(fusion);
        let report = engine.run_checked(None).unwrap();
        let get = |k: &str| &report.values.iter().find(|(name, _)| name == k).unwrap().1;
        let Value::Labeled(t) = get("X") else {
            panic!()
        };
        let Value::Record(ev) = get("evidence") else {
            panic!()
        };
        let Value::List(witnesses) = &ev["paths"] else {
            panic!()
        };
        let [Value::Traversal(proof)] = witnesses.as_slice() else {
            panic!()
        };
        (
            t.positional().unwrap(),
            t.axes()
                .iter()
                .map(|x| x.as_ref().unwrap().keys().to_vec())
                .collect::<Vec<_>>(),
            proof.label.clone(),
            proof.witness_count(),
            proof.view.identity().to_string(),
        )
    };
    let fast = run(true);
    assert_eq!(fast, run(false));
    assert_eq!(fast.3, 1);
}
