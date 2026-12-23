use serde_json::{Value, json};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Output, Stdio},
};

const SOURCE: &str = include_str!("../../../examples/review.ebo");
const DATA: &str = include_str!("../../../examples/review.ttl");

fn verify(root: &Path, bytes: &[u8]) -> Output {
    let mut run = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .current_dir(root)
        .args(["proof", "verify", "case.ebo", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    run.stdin.take().unwrap().write_all(bytes).unwrap();
    run.wait_with_output().unwrap()
}
#[test]
fn independent_process_reloads_local_authority_and_checks_each_binding() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("case.ebo"), SOURCE).unwrap();
    fs::write(root.join("review.ttl"), DATA).unwrap();
    let issue = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .current_dir(root)
        .args(["proof", "issue", "case.ebo"])
        .output()
        .unwrap();
    assert!(issue.status.success(), "{:?}", issue.stderr);
    let ok = verify(root, &issue.stdout);
    assert!(ok.status.success());
    let receipt: Value = serde_json::from_slice(&ok.stdout).unwrap();
    assert_eq!(receipt["bindings"].as_array().unwrap().len(), 2);
    assert_eq!(receipt["steps"], 18);
    let original: Value = serde_json::from_slice(&issue.stdout).unwrap();
    let invalid = |p: Value| {
        let result = verify(root, &serde_json::to_vec(&p).unwrap());
        assert!(!result.status.success(), "{p}");
        assert!(result.stdout.is_empty());
    };
    for (pointer, replacement) in [
        ("/format", json!("ebo-proof/2")),
        ("/proofs", json!([])),
        ("/proofs/0", original["proofs"][1].clone()),
        ("/proofs/0/1", original["proofs"][1][1].clone()),
        ("/proofs/0/0/assume", json!(9999)),
        ("/proofs/0/4/apply/inputs", json!([4, 3])),
        ("/proofs/0/7/apply/rule", json!(3)),
        ("/proofs/0/7/apply/inputs", json!([0, 1, 4, 5])),
    ] {
        let mut corrupt = original.clone();
        *corrupt.pointer_mut(pointer).unwrap() = replacement;
        invalid(corrupt);
    }
    for extra in ["facts", "rules", "profile", "goal", "authority"] {
        let mut corrupt = original.clone();
        corrupt[extra] = json!("producer");
        invalid(corrupt);
    }
    let mut single = original.clone();
    single["proofs"].as_array_mut().unwrap().pop();
    // A positive certificate never claims to enumerate all witnesses.
    assert!(
        verify(root, &serde_json::to_vec(&single).unwrap())
            .status
            .success()
    );
    fs::write(
        root.join("review.ttl"),
        DATA.replace(":graphs, :logic .", ":graphs ."),
    )
    .unwrap();
    invalid(original.clone());
    fs::write(root.join("review.ttl"), DATA).unwrap();
    for edit in [
        SOURCE.replace("subclass", "none"),
        SOURCE.replace("w: b1", "w: b2"),
    ] {
        fs::write(root.join("case.ebo"), &edit).unwrap();
        invalid(original.clone());
        // Even rebinding the digest cannot change the permitted rules or query.
        let mut changed = original.clone();
        changed["source"] = json!(ebo_modules::content_id(edit.as_bytes()));
        invalid(changed);
    }
}

const LINKED: &str = r#"
:: = <urn:m:>.
g = graph { ada tag "x". ada tag "y"@en. _:k tag "x". _:k parent cy. cy blocked "z". ada parent bo. }.
extra = graph { ada grandparent cy. zed parent ada. }.
grand = theory([rule([[?x,parent,?y],[?y,parent,?z]],[?x,grandparent,?z])]).
great = theory([rule([[?x,grandparent,?y],[?y,parent,?z]],[?x,greatgrandparent,?z])]).
people = graph { ada parent bo. bo parent cy. cy parent di. ada parent eve. eve parent cy. }.
run = derive(snapshot(people), grand).
second: Derivation = derive(snapshot(conclusions(run)), great).
chained = evidenceFor(second, [ada, greatgrandparent, di]).
both = conclusions(run) | extra.
p = pattern(?a,?c) { ?a grandparent ?c. }.
mixed = why(match(snapshot(both), p | p), a: ada, c: cy).
literal = why(match(g, pattern(?a) { ?a tag "x". ?a parent ?b. }), a: ada).
flat = why(match(snapshot(both, complete: [parent, tag]), p - pattern(?a) { ?x parent ?a. ?x tag "q". }), a: ada, c: cy).
rows = why(match(both, p) - match(g, pattern(?a) { ?a blocked ?z. }), a: ada, c: cy).
kids = atLeast(pattern(?a,?b) { ?a parent ?b. }, 2, by: ?a, distinct: ?b).
count = why(match(people, kids), a: ada).
edited = why(match(remove(snapshot(people), graph { bo parent cy. }), pattern(?a,?b) { ?a parent ?b. }), a: ada, b: bo).

derivable = why(match(snapshot(both, complete: true), p - pattern(?a) { ?a grandparent zed. }), a: ada, c: cy).
compared = why(if(match(people, p) == match(both, p), match(people, p), match(both, p)), a: ada, c: cy).
partial = why(match(both, p), a: ada).
absent = why(match(both, p), a: di, c: di).
"#;

fn proof(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ebo"))
        .current_dir(root)
        .arg("proof")
        .args(args)
        .output()
        .unwrap()
}

/// Issue and check in two processes. Return the certificate and the receipt.
fn exchange(root: &Path, file: &str, name: &[&str]) -> (Value, Value) {
    let issue = proof(root, &[&["issue", file], name].concat());
    let error = String::from_utf8_lossy(&issue.stderr);
    assert!(issue.status.success(), "{name:?} {error}");
    let cert = root.join("cert.json");
    fs::write(&cert, &issue.stdout).unwrap();
    let check = proof(
        root,
        &[&["verify", file, cert.to_str().unwrap()], name].concat(),
    );
    let error = String::from_utf8_lossy(&check.stderr);
    assert!(check.status.success(), "{name:?} {error}");
    (
        serde_json::from_slice(&issue.stdout).unwrap(),
        serde_json::from_slice(&check.stdout).unwrap(),
    )
}

#[test]
fn linked_programs_replay_rules_literals_counts_and_exclusions() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("m.ebo"), LINKED).unwrap();
    let receipt = |name| exchange(root, "m.ebo", &[name]).1;

    let chained = receipt("chained");
    assert_eq!(chained["goal"][1], "urn:m:greatgrandparent");
    // Both sides of `p | p` give the same match, so one proof is enough.
    assert_eq!(receipt("mixed")["proofs"], 1);
    // Blank nodes get fresh labels in every process.
    assert_eq!(receipt("literal")["matches"][0][0]["b"], "urn:m:bo");
    assert_eq!(receipt("flat")["absences"], 1);
    assert_eq!(receipt("rows")["absences"], 1);
    assert_eq!(receipt("count")["matches"][0].as_array().unwrap().len(), 2);
    receipt("edited");

    for (name, message) in [
        ("derivable", "a rule or profile may add such facts"),
        ("compared", "compares graphs or rows"),
        ("partial", "name every column in why"),
        ("absent", "no positive witness"),
        ("people", "expected a why or evidenceFor result"),
    ] {
        let run = proof(root, &["issue", "m.ebo", name]);
        let error = String::from_utf8_lossy(&run.stderr);
        assert!(
            !run.status.success() && error.contains(message),
            "{name} {error}"
        );
        assert!(run.stdout.is_empty());
    }
    let unnamed = proof(root, &["issue", "m.ebo"]);
    assert!(String::from_utf8_lossy(&unnamed.stderr).contains("Give one why"));
}

#[test]
fn shipped_programs_have_replayable_proofs() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let tmp = tempfile::tempdir().unwrap();
    for (file, name) in [
        ("programs/dispatch.ebo", None),
        ("queries/shortlist.ebo", None),
        ("queries/what-if.ebo", None),
        ("queries/dataset.ebo", None),
        ("reasoning/inference.ebo", None),
        ("binary/lookup.ebo", None),
        ("logic/rules.ebo", Some("support")),
    ] {
        let file = format!("examples/{file}");
        let issue = proof(&root, &[&["issue", &file][..], name.as_slice()].concat());
        let error = String::from_utf8_lossy(&issue.stderr);
        assert!(issue.status.success(), "{file} {error}");
        let cert = tmp.path().join("cert.json");
        fs::write(&cert, &issue.stdout).unwrap();
        let args = ["verify", &file, cert.to_str().unwrap()];
        let check = proof(&root, &[&args[..], name.as_slice()].concat());
        assert!(check.status.success(), "{file}");
    }
    let path = proof(&root, &["issue", "examples/paths/people.ebo"]);
    assert!(String::from_utf8_lossy(&path.stderr).contains("path has no proof replay"));
}

#[test]
fn forged_linked_proofs_are_rejected() {
    let source = r#"
:: = <urn:job:>.
ctx = snapshot(load("staff.ttl"), complete: [busy, trainee]).
able = atLeast(pattern(?who, ?skill) { ?who knows ?skill. }, 2, by: ?who, distinct: ?skill).
why(match(ctx, able - pattern(?who) { ?who busy ?day. }), who: lee).
"#;
    let data = "@prefix : <urn:job:> . :lee :knows :wiring, :plumbing . \
                :tom :knows :wiring, :plumbing ; :busy :monday . :jo :knows :wiring .";
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(root.join("job.ebo"), source).unwrap();
    fs::write(root.join("staff.ttl"), data).unwrap();
    let (cert, receipt) = exchange(root, "job.ebo", &[]);
    assert_eq!(receipt["selected"], json!({"who": "urn:job:lee"}));
    let rejects = |cert: &Value, message: &str| {
        fs::write(root.join("bad.json"), cert.to_string()).unwrap();
        let run = proof(root, &["verify", "job.ebo", "bad.json"]);
        let error = String::from_utf8_lossy(&run.stderr);
        assert!(!run.status.success() && run.stdout.is_empty());
        assert!(error.contains(message), "{message}: {error}");
    };
    let steps = cert["proofs"][0].as_array().unwrap();
    let at = |kind: &str| steps.iter().position(|s| s.get(kind).is_some()).unwrap();
    let change = |place: usize, step: Value| {
        let mut bad = cert.clone();
        bad["proofs"][0][place] = step;
        bad
    };
    // One skill cannot be counted twice, and the terms must really differ.
    let one = steps[at("distinct")]["distinct"][0].clone();
    rejects(
        &change(at("distinct"), json!({"distinct": [one, one]})),
        "two different",
    );
    rejects(
        &change(at("distinct"), json!({"distinct": [0, 9999]})),
        "two different",
    );
    // Tom is busy, so an exclusion for Tom has a match.
    let mut busy = None;
    for id in 0..20 {
        fs::write(
            root.join("bad.json"),
            change(
                at("absent"),
                json!({"absent": {"exclusion": 0, "values": [id]}}),
            )
            .to_string(),
        )
        .unwrap();
        let run = proof(root, &["verify", "job.ebo", "bad.json"]);
        if String::from_utf8_lossy(&run.stderr).contains("an excluded match exists") {
            assert_eq!(busy.replace(id), None);
        }
    }
    assert!(busy.is_some());
    rejects(
        &change(0, json!({"assume": {"graph": 0, "fact": 99}})),
        "unknown fact",
    );
    rejects(
        &change(0, json!({"assume": {"graph": 7, "fact": 0}})),
        "unknown source graph",
    );
    rejects(
        &change(0, json!({"assume": {"graph": 0, "fact": 5}})),
        "proof rejected",
    );
    let mut extra = cert.clone();
    extra["rules"] = json!([]);
    rejects(&extra, "invalid proof");
    let mut twice = cert.clone();
    twice["proofs"] = json!([cert["proofs"][0], cert["proofs"][0]]);
    rejects(&twice, "duplicate witness");
    let mut old = cert.clone();
    old["format"] = json!("ebo-proof/1");
    rejects(&old, "expected ebo-proof/2");

    // The question belongs to the program and its data, not to the file.
    fs::write(
        root.join("staff.ttl"),
        format!("{data} :lee :busy :monday ."),
    )
    .unwrap();
    rejects(&cert, "changed since this proof was issued");
    fs::write(root.join("staff.ttl"), data).unwrap();
    for edit in [
        source.replace(", 2, by", ", 1, by"),
        source.replace("who: lee", "who: tom"),
        source.replace("?who busy ?day", "?who trainee ?day"),
    ] {
        fs::write(root.join("job.ebo"), edit).unwrap();
        rejects(&cert, "changed since this proof was issued");
    }
    let open = source.replace("busy, trainee", "trainee");
    fs::write(root.join("job.ebo"), open).unwrap();
    rejects(&cert, "complete for");
}
