use ebo_data::{Format, RdfVersion};
use ebo_modules::{Program, Source};
use ebo_runtime::{
    archive::{Archive, CONCLUSIONS, PROOFS},
    program::{Engine, Report, Value},
    static_check,
    view::Data,
};
use oxrdf::{GraphName, NamedNode, Term, vocab::rdf};

const POLICY: &str = "t = theory([rule([[?x,p,?y],[?y,p,?z]],[?x,q,?z])]).";
const ROWS: &str = "
    s = snapshot(graph { bo { wrote b1,b2 }. cy wrote c1. b1 { about x,y }. b2 about x. c1 about x. }).
    rows = match(s,pattern(?a,?w) { ?a wrote ?w. ?w about ?t. }).";

fn evaluate(src: &str, saved: Option<&str>) -> Result<Report, ebo_modules::Problem> {
    let src = format!(":: = <urn:x:>. meta:: = <urn:ebo:logic:>. {src}");
    let program = Program::link(Source::new("save.ebo", src), |_, _| panic!()).unwrap();
    let checks = static_check::analyze(&program);
    assert!(checks.diagnostics.is_empty(), "{:?}", checks.diagnostics);
    let mut read = |_: &str, path: &str| Ok(Source::new(path, saved.expect("unexpected load")));
    Engine::new(&program, &mut read).run_checked(None)
}
fn run(src: &str) -> Report {
    evaluate(src, None).unwrap()
}
fn value<'a>(r: &'a Report, name: &str) -> &'a Value {
    &r.values.iter().find(|(n, _)| n == name).unwrap().1
}
fn count(r: &Report, name: &str) -> usize {
    match value(r, name) {
        Value::Rows(rows) => rows.keys.len(),
        Value::Explanations { rows, selection } => rows.matching(selection).count(),
        _ => panic!("expected rows"),
    }
}
fn trig(value: &Value) -> String {
    let archive = Archive::new(value).unwrap();
    let text = archive
        .dataset
        .export(Format::TriG(RdfVersion::V12))
        .unwrap();
    let loaded = Data::load("saved.trig", text.as_bytes()).unwrap().dataset;
    assert_eq!(loaded.triple_count(), archive.dataset.triple_count());
    assert_eq!(loaded.blank_count(), archive.dataset.blank_count());
    text
}
fn named(iri: &str) -> GraphName {
    GraphName::NamedNode(NamedNode::new_unchecked(iri))
}

#[test]
fn why_explains_every_row_that_agrees_with_the_given_keys() {
    let r = run(&format!(
        "{ROWS} all=why(rows). bos=why(rows,a:bo). work=why(rows,w:c1). none=why(rows,a:di). one=why(rows,a:bo,w:b1)."
    ));
    for (name, n) in [("all", 3), ("bos", 2), ("work", 1), ("none", 0)] {
        assert_eq!(count(&r, name), n, "{name}");
    }
    let Value::Explanation { rows, key, .. } = value(&r, "one") else {
        panic!("a complete key selects one row")
    };
    assert_eq!(rows.keys.get(key).unwrap().len(), 2);
    for (src, part) in [
        ("bad=whyNot(rows,a:bo).", "missing key w"),
        ("bad=why(rows,z:bo).", "z"),
    ] {
        let e = evaluate(&format!("{ROWS} {src}"), None).err().unwrap();
        assert_eq!(e.code, "P001");
        assert!(e.message.contains(part), "{e}");
    }
}

#[test]
fn a_partial_key_over_a_watch_reports_open_exclusions() {
    let src = |complete: &str, key: &str| {
        format!(
            "s=snapshot(graph {{ a {{ wrote b; knows c }}. d wrote e. }},incremental:true{complete}).
            w=watch(s,pattern(?a,?w) {{?a wrote ?w.}} - pattern(?a) {{?a knows ?x.}}).
            y=why(w,{key})."
        )
    };
    let closed = run(&src(",complete:[knows]", "a:d"));
    assert_eq!(count(&closed, "y"), 1);
    let e = evaluate(&src("", "a:d"), None).err().unwrap();
    assert_eq!(e.code, "P004");
}

#[test]
fn reflected_answers_share_facts_and_link_each_to_its_statement() {
    let r = run(&format!(
        "{ROWS} g=snapshot(reflect(why(rows,a:bo))).
        rdf:: = <http://www.w3.org/1999/02/22-rdf-syntax-ns#>.
        explained=match(g,pattern(?e) {{?e meta::kind meta::Explanation.}}).
        witnesses=match(g,pattern(?v) {{?e meta::witness ?v.}}).
        facts=match(g,pattern(?f) {{?f meta::assertion ?i.}}).
        tied=match(g,pattern(?f) {{?f rdf::reifies <<(bo wrote b1)>>.}}).
        empty=reflect(why(rows,a:di)).
        counted=reflect(why(match(s,atLeast(pattern(?a,?w) {{?a wrote ?w.}},2,by:?a,distinct:?w)))).
        absent=reflect(why(match(s,pattern(?a) {{?a wrote ?w.}}),a:di))."
    ));
    // Two rows, three witnesses, two wrote facts and three about facts.
    for (name, n) in [
        ("explained", 2),
        ("witnesses", 3),
        ("facts", 5),
        ("tied", 1),
    ] {
        assert_eq!(count(&r, name), n, "{name}");
    }
    let has = |name: &str, kind: &str| {
        let Value::Graph(g) = value(&r, name) else {
            panic!()
        };
        let want: Term = NamedNode::new_unchecked(format!("urn:ebo:logic:{kind}")).into();
        g.dataset
            .default_graph()
            .triples()
            .any(|t| t.object == want.as_ref())
    };
    assert!(has("counted", "Count") && has("absent", "Unknown"));
    assert!(!has("empty", "Explanation") && !has("absent", "Witness"));
    for bad in ["reflect(whyNot(rows,a:di,w:b1))", "reflect(why(3*3))"] {
        let e = evaluate(&format!("{ROWS} bad={bad}."), None).err().unwrap();
        assert!(e.message.contains("reflect accepts why"), "{e}");
    }
}

#[test]
fn a_saved_derivation_keeps_every_quad_and_can_be_derived_again() {
    let r = run(&format!(
        "{POLICY} g = graph {{ a {{ p b,c }}. b p end. c p end. }}. d = derive(snapshot(g),t). all = reflect(d)."
    ));
    let Value::Graph(source) = value(&r, "g") else {
        panic!()
    };
    let archive = Archive::new(value(&r, "d")).unwrap();
    assert!(
        archive
            .dataset
            .default_graph()
            .triples()
            .eq(source.dataset.default_graph().triples())
    );
    assert_eq!(archive.conclusions, named(CONCLUSIONS));
    let conclusions = archive.dataset.graph(&archive.conclusions).unwrap();
    assert_eq!(conclusions.triples().len(), 1);
    let proofs = archive.dataset.graph(&archive.proofs).unwrap();
    let reified = |t: oxrdf::TripleRef| {
        proofs
            .triples()
            .any(|p| p.predicate == rdf::REIFIES && p.object == Term::from(t).as_ref())
    };
    let mut facts = source
        .dataset
        .default_graph()
        .triples()
        .chain(conclusions.triples());
    assert!(facts.all(reified));
    let supports = proofs
        .triples()
        .filter(|t| t.predicate.as_str() == "urn:ebo:logic:support")
        .count();
    assert_eq!(supports, 2);

    // Proof triples stay out of the default graph, which a rule can read.
    // Loading proves nothing, so the program derives and checks again.
    let text = trig(value(&r, "d"));
    assert_eq!(text, trig(value(&r, "d")));
    let again = evaluate(
        &format!(
            "{POLICY} s = snapshot(load(\"saved.trig\")). d = derive(s,t).
            ok = verifyEvidence(s,t,[a,q,end],evidenceFor(d,[a,q,end]))."
        ),
        Some(&text),
    )
    .unwrap();
    assert!(matches!(value(&again, "ok"), Value::Bool(true)));
    // An earlier save is source data now and is neither merged nor replaced.
    let second = Archive::new(value(&again, "d")).unwrap();
    assert_eq!(second.proofs, named(&format!("{PROOFS}:2")));
    let old = second.dataset.graph(&named(PROOFS)).unwrap();
    assert_eq!(old.triples().len(), proofs.triples().len());
}

#[test]
fn a_saved_answer_keeps_named_graphs_quotes_blanks_and_inferred_facts() {
    let source = r#"
        @prefix : <urn:x:> . @prefix rdf: <http://www.w3.org/1999/02/22-rdf-syntax-ns#> .
        @prefix rdfs: <http://www.w3.org/2000/01/rdf-schema#> .
        _:n a :Fellow ; :name "Bo"@en . :Fellow rdfs:subClassOf :Researcher .
        _:claim rdf:reifies <<( :a :p _:n )>> .
        :side { _:n :likes 1 . }  _:g { :a :p :b . }"#;
    let r = evaluate(
        "s=snapshot(load(\"source.trig\"),infer:subclass).
        y=why(match(s,pattern(?r) {?r: Researcher.})).",
        Some(source),
    )
    .unwrap();
    let archive = Archive::new(value(&r, "y")).unwrap();
    let original = Data::load("source.trig", source.as_bytes())
        .unwrap()
        .dataset;
    assert_eq!(original.triple_count(), 6);
    let kept = ebo_data::Dataset::from_quads(
        [],
        archive
            .dataset
            .graphs()
            .filter(|(n, _)| **n != archive.conclusions && **n != archive.proofs)
            .flat_map(|(n, g)| g.triples().map(|t| t.into_owned().in_graph(n.clone()))),
    );
    assert!(kept.is_isomorphic_to(&original));
    let conclusions = archive.dataset.graph(&archive.conclusions).unwrap();
    assert_eq!(conclusions.triples().len(), 1);
    trig(value(&r, "y"));
}

#[test]
fn only_an_established_result_can_be_saved() {
    let r = run(&format!(
        "{ROWS} {POLICY} none=why(rows,a:di). d=derive(snapshot(graph {{a p b.}}),t).
        unknown=evidenceFor(d,[a,q,b]). given=evidenceFor(d,[a,p,b])."
    ));
    for (name, part) in [
        ("none", "no matching rows"),
        ("unknown", "no proof"),
        ("rows", "why over rows"),
    ] {
        let e = Archive::new(value(&r, name)).err().unwrap();
        assert!(e.contains(part), "{e}");
    }
    assert!(Archive::new(value(&r, "given")).is_ok());
}

const FAMILY: &str = "
    g = graph { ada parent bo. bo parent cy. cy parent di. ada parent eve. eve parent cy. }.
    grand = theory([rule([[?x,parent,?y],[?y,parent,?z]],[?x,grandparent,?z])]).
    great = theory([rule([[?x,grandparent,?y],[?y,parent,?z]],[?x,greatgrandparent,?z])]).
    run = derive(snapshot(g),grand).
    later = derive(snapshot(conclusions(run)),great).
    old = pattern(?a,?c) { ?a grandparent ?c. }.";

fn lineage_of(v: &Value) -> serde_json::Value {
    use ebo_runtime::{logic, reason::Basis};
    let Value::Explanation { rows, key, .. } = v else {
        panic!()
    };
    let derivations = rows.keys.get(key).unwrap()[0][0]
        .body()
        .unwrap()
        .derivations();
    let steps = derivations[0].steps();
    let Basis::Asserted(a) = steps[0].1.basis() else {
        panic!()
    };
    assert!(logic::is_derived(a));
    logic::lineage_report(a)
}

#[test]
fn why_follows_a_conclusion_through_every_rule_program() {
    let r = run(&format!(
        "{FAMILY}
        one = why(match(snapshot(conclusions(run)),old),a:ada,c:cy).
        chain = why(match(snapshot(conclusions(later)),pattern(?a,?c) {{ ?a greatgrandparent ?c. }}),a:ada,c:di).
        both = why(match(snapshot(conclusions(run) | graph {{ ada grandparent cy. }}),old),a:ada,c:cy).
        named = why(match(add(snapshot(conclusions(run)),graph {{ kim likes tea. }}),old),a:ada,c:cy)."
    ));
    let supports = |v: &serde_json::Value| v["supports"].as_array().map_or(0, Vec::len);
    for name in ["one", "both", "named"] {
        let proof = lineage_of(value(&r, name));
        let facts = proof.as_array().unwrap();
        assert_eq!(facts.len(), 5, "{name}");
        let goal = facts.last().unwrap();
        // Two ways to be a grandparent, and a separate statement in one case.
        assert_eq!(supports(goal), 2);
        assert_eq!(goal.get("origins").is_some(), name == "both");
        assert!(facts[..4].iter().all(|f| f.get("origins").is_some()));
    }
    let chain = lineage_of(value(&r, "chain"));
    let rules: Vec<_> = chain.as_array().unwrap().iter().map(supports).collect();
    assert_eq!(rules, [0, 0, 0, 0, 2, 0, 1]);
}

#[test]
fn saving_keeps_the_proofs_of_earlier_rule_programs() {
    let r = run(&format!(
        "{FAMILY}
        answer = why(match(snapshot(conclusions(later)),pattern(?a,?c) {{ ?a greatgrandparent ?c. }})).
        both = why(match(snapshot(conclusions(run) | graph {{ ada grandparent cy. }}),old),a:ada)."
    ));
    let Value::Graph(source) = value(&r, "g") else {
        panic!()
    };
    let facts = |a: &Archive| a.dataset.graph(&a.conclusions).unwrap().triples().len();
    for (name, conclusions) in [("run", 3), ("later", 4), ("answer", 2)] {
        let archive = Archive::new(value(&r, name)).unwrap();
        let kept = archive.dataset.default_graph().triples();
        assert!(kept.eq(source.dataset.default_graph().triples()), "{name}");
        assert_eq!(facts(&archive), conclusions, "{name}");
        // Each firing names its own rule, since several theories can occur.
        let count = |p: &str| {
            let p = format!("urn:ebo:logic:{p}");
            let graph = archive.dataset.graph(&archive.proofs).unwrap();
            graph
                .triples()
                .filter(|t| t.predicate.as_str() == p)
                .count()
        };
        assert_eq!(count("ruleIndex"), count("support"));
        assert!(count("rule") > count("support"));
    }
    // A fact that a source also states stays with the source facts.
    let both = Archive::new(value(&r, "both")).unwrap();
    assert_eq!(both.dataset.default_graph().triples().len(), 6);
    assert_eq!(facts(&both), 0);
}
