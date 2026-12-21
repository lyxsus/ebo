use rdfx_core::{Profile, Request, prepare};
use rdfx_runtime::{Observation, observe};
use rdfx_syntax::{Entry, parse};
use std::io;

const SOURCE: &str = include_str!("../../../examples/review.rdfx");
const TURTLE: &str = include_str!("../../../examples/review.ttl");
const GOLDEN: &str = include_str!("../../../conformance/review.tsv");
const BASE: &str = "https://example.org/review/";

fn plan(text: &str) -> Request {
    prepare(&parse(text, Entry::Program)).unwrap()
}

fn evaluate(text: &str, ttl: &str) -> Observation {
    Observation::from_turtle(&plan(text), ttl.as_bytes()).unwrap()
}

#[test]
fn all_review_keys_complete_bindings_and_proof_steps_match_the_golden_file() {
    let req = plan(SOURCE);
    let result = observe(&req, |resource| {
        assert_eq!(resource, "./review.ttl");
        Ok(TURTLE.as_bytes().to_vec())
    })
    .unwrap();
    assert_eq!(result.keys().len(), 7);
    assert_eq!(result.witness_count(), 9);
    assert!(result.unproven().is_empty());
    let mut actual = vec!["r\tw\tt\ttype_path".to_owned()];
    for key in result.keys() {
        for proof in result.explain(key) {
            assert!(result.verify(key, &proof));
            let [r, topic, work] = proof.values.as_slice() else {
                panic!("unexpected slots")
            };
            let classes: Vec<_> = proof.paths[2]
                .iter()
                .map(|&index| {
                    result.occurrence(index).unwrap()[2]
                        .as_str()
                        .strip_prefix(BASE)
                        .unwrap()
                })
                .collect();
            let names = [r, work, topic].map(|iri| iri.as_str().strip_prefix(BASE).unwrap());
            actual.push(format!("{}\t{}", names.join("\t"), classes.join(" ")));
        }
    }
    assert_eq!(actual.join("\n"), GOLDEN.trim_end());
}

#[test]
fn a_stable_key_can_lose_one_proof_before_disappearing() {
    let before = evaluate(SOURCE, TURTLE);
    let less = TURTLE.replace(
        ":b1 :author :bo ; :topic :graphs, :logic",
        ":b1 :author :bo ; :topic :graphs",
    );
    let after = evaluate(SOURCE, &less);
    let gone = evaluate(
        SOURCE,
        &less.replace(":b1 :author :bo ; :topic :graphs", ":b1 :author :bo"),
    );
    let none = evaluate(&SOURCE.replace("subclass", "none"), TURTLE);
    let bo = before.request().selected();
    assert_eq!(before.keys(), after.keys());
    assert_eq!(none.request().snapshot().profile.value, Profile::None);
    for (view, rows, witnesses, selected) in [
        (&before, 7, 9, 2),
        (&after, 7, 8, 1),
        (&gone, 6, 7, 0),
        (&none, 5, 6, 0),
    ] {
        assert_eq!(
            (
                view.keys().len(),
                view.witness_count(),
                view.explain(bo).len()
            ),
            (rows, witnesses, selected)
        );
    }
    assert_eq!(
        after.explain(bo)[0].values[1].as_str(),
        format!("{BASE}graphs")
    );
    assert!(
        gone.keys()
            .iter()
            .any(|key| key[1].as_str() == format!("{BASE}b2"))
    );
}

#[test]
fn proofs_cannot_be_moved_to_other_keys_or_snapshots_or_forged() {
    let view = evaluate(SOURCE, TURTLE);
    let key = view.request().selected();
    let witness = view.explain(key).remove(0);
    assert!(view.verify(key, &witness));
    assert!(!evaluate(SOURCE, TURTLE).verify(key, &witness));
    assert!(!view.verify(&view.keys()[1], &witness));
    assert!(!view.verify(&key[..1], &witness));
    for path in [
        vec![],
        vec![usize::MAX],
        vec![witness.paths[0][0]],
        vec![witness.paths[2][0]],
    ] {
        let mut forged = witness.clone();
        forged.paths[2] = path;
        assert!(!view.verify(key, &forged));
    }
    let mut wrong = witness.clone();
    wrong.values[1] = key[0].clone();
    assert!(!view.verify(key, &wrong));
    let mut short = witness.clone();
    short.paths.pop();
    assert!(!view.verify(key, &short));
    let mut invalid = witness.clone();
    invalid.paths[1].push(witness.paths[2][1]);
    assert!(!view.verify(key, &invalid));
}

#[test]
fn denied_reads_and_partial_or_unsupported_snapshots_cannot_produce_results() {
    let req = plan(SOURCE);
    let failure = observe(&req, |_| Err(io::ErrorKind::PermissionDenied.into()))
        .err()
        .unwrap();
    assert_eq!(failure.code, "E001");
    assert_eq!(failure.range, req.snapshot().resource.range);
    for suffix in [
        "<urn:incomplete>",
        "_:x :p :y .",
        ":x :p \"value\" .",
        ":x :p <relative> .",
    ] {
        let failure = Observation::from_turtle(&req, format!("{TURTLE}\n{suffix}").as_bytes())
            .err()
            .unwrap();
        assert_eq!(failure.code, "E002", "{suffix:?}");
        assert_eq!(failure.range, req.snapshot().resource.range);
    }
}
