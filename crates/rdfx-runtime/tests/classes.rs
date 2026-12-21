use rdfx_core::{Iri, Request, prepare};
use rdfx_runtime::Observation;
use rdfx_syntax::{Entry, parse};
use std::fmt::Write;

const PRELUDE: &str = r#":: = <urn:x:>. ctx = snapshot(load("graph.ttl"), infer: subclass)."#;
const PREFIX: &str = "@prefix : <urn:x:> . @prefix r: <http://www.w3.org/2000/01/rdf-schema#> . ";
const CLASSES: [&str; 3] = ["A", "B", "C"];

fn request(body: &str, columns: &str, key: &str) -> Request {
    let source =
        format!("{PRELUDE} p = pattern({columns}) {{ {body} }}. why(match(ctx, p), {key}).");
    prepare(&parse(&source, Entry::Program)).unwrap()
}

fn classes(view: &Observation, key: &[Iri]) -> Vec<String> {
    let proofs = view.explain(key);
    assert_eq!(proofs.len(), 1);
    let proof = &proofs[0];
    assert!(view.verify(key, proof));
    proof.paths[0]
        .iter()
        .map(|&i| {
            view.occurrence(i).unwrap()[2]
                .as_str()
                .strip_prefix("urn:x:")
                .unwrap()
                .to_string()
        })
        .collect()
}

// A shortest path among three classes has at most two edges. Enumerate
// those paths directly, independently of either traversal in the runtime.
fn shortest(mask: u16, target: usize) -> Option<Vec<&'static str>> {
    let edge = |i, j| (mask >> (3 + 3 * i + j)) & 1u16 == 1;
    let mut options = Vec::new();
    for (i, start) in CLASSES.iter().enumerate() {
        if mask & (1 << i) == 0 {
            continue;
        }
        if i == target {
            options.push(vec![*start]);
        }
        if edge(i, target) {
            options.push(vec![*start, CLASSES[target]]);
        }
        for (j, mid) in CLASSES.iter().enumerate() {
            if edge(i, j) && edge(j, target) {
                options.push(vec![*start, *mid, CLASSES[target]]);
            }
        }
    }
    options
        .into_iter()
        .min_by(|a, b| a.len().cmp(&b.len()).then_with(|| a.cmp(b)))
}

#[test]
fn fixed_and_variable_class_plans_agree_with_all_4096_three_class_graphs() {
    let wildcard = request("?s: ?class.", "?s, ?class", "s: s, class: A");
    let fixed = CLASSES.map(|c| request(&format!("?s: {c}."), "?s", "s: s"));
    for mask in 0u16..4096 {
        let mut ttl = PREFIX.to_string();
        // Emit in descending order to challenge the canonical tie-break.
        for i in (0..3).rev() {
            if mask & (1 << i) != 0 {
                write!(ttl, ":s a :{} . ", CLASSES[i]).unwrap();
            }
            for j in (0..3).rev() {
                if mask & (1 << (3 + i * 3 + j)) != 0 {
                    write!(ttl, ":{} r:subClassOf :{} . ", CLASSES[i], CLASSES[j]).unwrap();
                }
            }
        }
        let all = Observation::from_turtle(&wildcard, ttl.as_bytes()).unwrap();
        let mut expected_count = 0;
        for (target, req) in fixed.iter().enumerate() {
            let single = Observation::from_turtle(req, ttl.as_bytes()).unwrap();
            let expected = shortest(mask, target);
            assert_eq!(
                single.keys().len(),
                usize::from(expected.is_some()),
                "{ttl}"
            );
            if let Some(path) = expected {
                assert_eq!(classes(&single, req.selected()), path, "{ttl}");
                let key = &all.keys()[expected_count];
                assert_eq!(key[1].as_str(), format!("urn:x:{}", CLASSES[target]));
                assert_eq!(classes(&all, key), path, "{ttl}");
                expected_count += 1;
            }
        }
        assert_eq!(all.keys().len(), expected_count, "{ttl}");
        assert_eq!(all.witness_count(), expected_count, "{ttl}");
    }
}

#[test]
fn a_duplicate_origin_and_an_alternate_route_preserve_one_witness() {
    let plan = request("?s: T.", "?s", "s: s");
    let ttl = format!(
        "{PREFIX} :s a :A, :A . :A r:subClassOf :C, :B . :B r:subClassOf :T .
                      :C r:subClassOf :T . :T r:subClassOf :A ."
    );
    let view = Observation::from_turtle(&plan, ttl.as_bytes()).unwrap();
    assert_eq!(view.origins(0), Some(&[0, 1][..]));
    assert_eq!(view.origins(1), view.origins(0));
    assert_eq!(view.origins(100), None);
    assert_eq!(classes(&view, plan.selected()), ["A", "B", "T"]);
    let alternative = ttl.replace(":B r:subClassOf :T .", "");
    let revised = Observation::from_turtle(&plan, alternative.as_bytes()).unwrap();
    assert_eq!(view.keys(), revised.keys());
    assert_eq!(classes(&revised, plan.selected()), ["A", "C", "T"]);
    let direct = Observation::from_turtle(&plan, format!("{ttl} :s a :T .").as_bytes()).unwrap();
    assert_eq!(classes(&direct, plan.selected()), ["T"]);
}
