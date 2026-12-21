use oxrdf::GraphName;
use rdfx_modules::{Program, Source};
use rdfx_runtime::{
    logic::{DEFAULT_BUDGET, Derivation, RulePlan, RuleProof},
    program::{Engine, Value},
    reason::Regime,
    self_host::RDFS,
    view::{Data, View},
};
use std::{collections::BTreeSet, rc::Rc};
const DISCOVERY: &str = include_str!("../../../examples/logic/discovery.rdfx");
fn program(src: &str) -> Program {
    Program::link(Source::new("main.rdfx", src), |_, p| {
        assert_eq!(p, "./rdfs.rdfx");
        Ok(Source::new("rdfs.rdfx", RDFS))
    })
    .unwrap()
}
fn deny(_: &str, p: &str) -> Result<Source, String> {
    panic!("unexpected read {p}")
}
fn view(edges: &[&str]) -> Rc<View> {
    let mut data = String::from(
        "@prefix : <urn:learn:> . @prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> . :z a :K ; :alias :Bogus . :K :near :Bogus . ",
    );
    for e in edges {
        data += &format!(":{} rdfs:subClassOf :{} . ", &e[..1], &e[1..]);
    }
    Rc::new(
        View::new(
            Rc::new(Data::load("input.ttl", data.as_bytes()).unwrap()),
            Regime::None,
            GraphName::DefaultGraph,
            BTreeSet::new(),
        )
        .unwrap(),
    )
}
#[test]
fn discovery_replays_on_every_held_graph_and_rejects_perfect_training_aliases() {
    let p = program(DISCOVERY);
    let mut reader = deny;
    let mut engine = Engine::new(&p, &mut reader);
    let Value::Theory(policy) = engine.select("base").unwrap() else {
        panic!()
    };
    let Value::RuleDiscovery(d) = engine.select("search").unwrap() else {
        panic!()
    };
    assert_eq!(d.results().len(), 30);
    let mut proved = 0;
    for proof in d.results() {
        let alias = proof
            .claim()
            .body()
            .iter()
            .any(|t| matches!(t[1].text(), "urn:learn:alias" | "urn:learn:near"));
        assert_eq!(proof.verify(&policy, proof.claim()), !alias);
        if alias {
            assert_eq!(proof.status(), "counterexample");
            let model = &proof.report()["counterexample"];
            assert!(
                !model["model"]
                    .as_array()
                    .unwrap()
                    .contains(&model["missing"])
            );
        } else {
            proved += 1;
        }
    }
    assert_eq!(proved, 4);
    let plan = RulePlan::from_search(policy.clone(), &d).unwrap();
    assert_eq!(plan.report()["shortcuts"].as_array().unwrap().len(), 3);
    let all = ["KL", "KM", "LK", "LM", "MK", "ML"];
    let mut totals = [0; 3];
    for mask in 0..68 {
        let edges = match mask {
            64 => vec!["KL", "LM", "MN"],
            65 => vec!["KL", "LM", "MN", "NO"],
            66 => vec!["KL", "KM", "LN", "MN"],
            67 => vec![],
            _ => all
                .into_iter()
                .enumerate()
                .filter_map(|(i, e)| (mask >> i & 1 == 1).then_some(e))
                .collect(),
        };
        let mut expected = BTreeSet::from(["K"]);
        for _ in 0..5 {
            for e in &edges {
                if expected.contains(&e[..1]) {
                    expected.insert(&e[1..]);
                }
            }
        }
        let source = view(&edges);
        let a = Derivation::run(source.clone(), policy.clone(), DEFAULT_BUDGET).unwrap();
        let b = Rc::new(Derivation::optimized(source.clone(), &plan, DEFAULT_BUDGET).unwrap());
        assert_eq!(
            a.rows().collect::<BTreeSet<_>>(),
            b.rows().collect::<BTreeSet<_>>()
        );
        let first = |v: &Derivation| {
            v.first_round()
                .filter(|t| t[1].as_str() == "urn:learn:member")
                .count()
        };
        totals[0] += first(&a);
        totals[1] += first(&b);
        for triple in b.rows().filter(|r| r[1].as_str() == "urn:learn:member") {
            totals[2] += 1;
            let target = triple[2].as_str().strip_prefix("urn:learn:").unwrap();
            assert!(expected.remove(target));
            let e = b.evidence(triple.clone());
            assert!(e.verify(&source, &policy, &triple));
            for step in e.report()["proof"].as_array().unwrap() {
                if let Some(rule) = step["apply"]["rule"].as_u64() {
                    assert!(rule < 2);
                }
            }
        }
        assert!(expected.is_empty());
    }
    assert_eq!(totals, [68, 157, 158]);
}

#[test]
fn no_extension_from_split_variables_foreign_profiles_or_exhaustion() {
    let p = program(
        r#":: = <urn:v:>.
        r = rule([[?x,p,?y],[?y,p,?z]],[?x,p,?z]).
        policy = theory([r]).
        longer = rule([[?x,p,?y],[?y,p,?z],[?z,p,?w]],[?x,p,?w]).
        split = rule([[?x,p,?y],[?z,p,?w]],[?x,p,?w]).
        proof = proveRule(policy,longer).
        yes = verifyRule(policy,longer,proof).
        no = verifyRule(policy,split,proof).
        inspect = snapshot(reflect(proof)).
        alternate = theory([]).
    "#,
    );
    let mut reader = deny;
    let mut e = Engine::new(&p, &mut reader);
    assert!(matches!(e.select("yes").unwrap(), Value::Bool(true)));
    assert!(matches!(e.select("no").unwrap(), Value::Bool(false)));
    assert!(matches!(e.select("inspect").unwrap(), Value::Snapshot(_)));
    let Value::Theory(policy) = e.select("policy").unwrap() else {
        panic!()
    };
    let Value::Theory(other) = e.select("alternate").unwrap() else {
        panic!()
    };
    let Value::RuleProof(proof) = e.select("proof").unwrap() else {
        panic!()
    };
    assert!(RulePlan::one(other, proof.clone()).is_err());
    let Value::Clause(split) = e.select("split").unwrap() else {
        panic!()
    };
    for (claim, budget, status) in [
        ((*split).clone(), DEFAULT_BUDGET, "counterexample"),
        (proof.claim().clone(), 0, "exhausted"),
    ] {
        let verdict = RuleProof::prove(policy.clone(), claim, budget).unwrap();
        assert_eq!(verdict.status(), status);
        assert!(RulePlan::one(policy.clone(), Rc::new(verdict)).is_err());
    }
}

#[test]
fn empty_search_budget_uses_base_rules_and_cannot_claim_discovery() {
    let p = program(&DISCOVERY.replace("label, templates).", "label, templates, budget: 0)."));
    let mut reader = deny;
    let mut e = Engine::new(&p, &mut reader);
    let Value::RuleDiscovery(d) = e.select("search").unwrap() else {
        panic!()
    };
    assert_eq!(d.report()["status"], "exhausted");
    assert!(d.results().is_empty());
    assert!(matches!(e.select("checked").unwrap(), Value::Bool(true)));
    let Value::Derivation(run) = e.select("fast").unwrap() else {
        panic!()
    };
    assert_eq!(run.report()["shortcutFirings"], 0);
}

#[test]
fn rule_synthesis_handles_shared_nonpath_constraints_and_rigid_constants() {
    let p = program(
        r#":: = <urn:a:>.
        base = theory([
            rule([[?w,author,?r],[?w,topic,?t],[q,topic,?t]],[?r,credit,?w]),
            rule([[?r,credit,?w]],[?w,qualified,?r])
        ]).
        data = snapshot(graph { b author bo. b topic logic. q topic logic. b label bo. }).
        shape = rule([[?w,?p,?r],[?w,?s,?t],[q,?s,?t]],[?w,qualified,?r]).
        search = discoverRules(base,data,label,[shape]).
        plan = extend(base,search).
        run = derive(data,plan).
        check = verifyEvidence(data,base,[b,qualified,bo],evidenceFor(run,[b,qualified,bo])).
        results = ruleResults(search).
    "#,
    );
    let mut reader = deny;
    let mut e = Engine::new(&p, &mut reader);
    assert!(matches!(e.select("check").unwrap(), Value::Bool(true)));
    let Value::List(v) = e.select("results").unwrap() else {
        panic!()
    };
    assert_eq!(v.len(), 1);
    let Value::Derivation(run) = e.select("run").unwrap() else {
        panic!()
    };
    assert_eq!(run.report()["shortcutFirings"], 1);
}
