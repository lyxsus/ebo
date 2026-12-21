use rdfx_runtime::proof::{MAX_BYTES, Question};
use serde_json::{Value, json};

const SOURCE: &str = include_str!("../../../examples/review.rdfx");
const DATA: &str = include_str!("../../../examples/review.ttl");

#[test]
fn no_negative_certificate_or_implicitly_wider_policy() {
    let q = Question::parse(&SOURCE.replace("subclass", "none")).unwrap();
    assert!(q.issue(DATA.as_bytes()).is_err());
    assert!(q.verify(DATA.as_bytes(), &vec![0; MAX_BYTES + 1]).is_err());
    let explicit = DATA.to_string() + "\n:bo a :Researcher .\n";
    let proof = q.issue(explicit.as_bytes()).unwrap();
    assert_eq!(
        q.verify(explicit.as_bytes(), &proof)
            .unwrap()
            .bindings
            .len(),
        2
    );
}

#[test]
fn evidence_changes_with_same_selected_answer_and_old_proof_does_not_replay() {
    let q = Question::parse(SOURCE).unwrap();
    let old = q.issue(DATA.as_bytes()).unwrap();
    let less = DATA.replace(
        ":b1 :author :bo ; :topic :graphs, :logic",
        ":b1 :author :bo ; :topic :graphs",
    );
    assert!(q.verify(less.as_bytes(), &old).is_err());
    let updated = q.issue(less.as_bytes()).unwrap();
    let receipt = q.verify(less.as_bytes(), &updated).unwrap();
    assert_eq!(receipt.bindings.len(), 1);
    let mut fake: Value = serde_json::from_slice(&old).unwrap();
    fake["graph"] = json!(rdfx_modules::content_id(less.as_bytes()));
    assert!(
        q.verify(less.as_bytes(), &serde_json::to_vec(&fake).unwrap())
            .is_err()
    );
    for broken in ["{}", "null", "[]", "{\"format\":\"a\",\"format\":\"b\"}"] {
        assert!(q.verify(less.as_bytes(), broken.as_bytes()).is_err());
    }
}
