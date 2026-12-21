use rdfx_modules::content_id;
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    process::{Command, Output},
};
use tempfile::tempdir;

fn example(path: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../examples")
        .join(path)
}
fn invoke(dir: &Path, path: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_rdfx"))
        .current_dir(dir)
        .args(args)
        .arg(path)
        .output()
        .unwrap()
}
fn success(out: Output) -> String {
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.stderr.is_empty());
    String::from_utf8(out.stdout).unwrap()
}
fn failure(out: Output, code: &str) -> String {
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    let err = String::from_utf8(out.stderr).unwrap();
    assert!(err.contains(code), "expected {code} in {err}");
    err
}
fn report(dir: &Path, path: &Path, args: &[&str]) -> Value {
    serde_json::from_str(&success(invoke(dir, path, args))).unwrap()
}
fn put(dir: &Path, name: &str, text: &str) -> PathBuf {
    let path = dir.join(name);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(&path, text).unwrap();
    path
}

#[test]
fn review_examples_keep_answer_keys_and_explanations_separate() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    let run = |p: &str| report(dir, &example(p), &["run", "--json"]);
    let doc = run("queries/witnesses.rdfx");
    let rows = &doc["values"];
    let expected = |names: &[&str]| {
        Value::Array(
            names
                .iter()
                .map(|s| json!([format!("https://example.org/review/{s}")]))
                .collect::<Vec<_>>(),
        )
    };
    assert_eq!(rows["same"]["keys"], expected(&["bo", "cy"]));
    assert_eq!(
        rows["separate"]["keys"],
        expected(&["bo", "cy", "di", "eli"])
    );
    let doc = run("queries/shortlist.rdfx");
    assert_eq!(doc["values"]["rows"]["keys"], expected(&["bo", "eli"]));
    let why = &doc["observations"];
    assert_eq!(why[0]["present"], true);
    let paths = &why[0]["witnesses"][0][0]["paths"];
    assert_eq!(paths[1].as_array().unwrap().len(), 2);
    let cy = &why[1]["reason"];
    assert_eq!(
        (cy["count"].as_u64(), cy["required"].as_u64()),
        (Some(1), Some(2))
    );
    assert_eq!(cy["groups"][0]["value"], "https://example.org/review/c1");
    assert_eq!(cy["groups"][0]["witnesses"].as_array().unwrap().len(), 2);
    let di = &why[2]["reason"];
    assert_eq!(di["kind"], "excluded");
    assert_eq!(di["pattern"], "colleague");
    assert_eq!(
        di["witnesses"][0][0]["bindings"]["?org"],
        "https://example.org/review/lab"
    );
    let output = success(invoke(dir, &example("queries/shortlist.rdfx"), &["run"]));
    for s in [
        "?w = c1",
        "1 distinct ?w, need 2",
        "?org = lab",
        "excluded by colleague",
    ] {
        assert!(output.contains(s), "{output}");
    }
    for p in [
        "queries/dataset.rdfx",
        "queries/what-if.rdfx",
        "queries/certain.rdfx",
        "names/traversal.rdfx",
        "names/templates.rdfx",
        "names/instances.rdfx",
        "names/shadow.rdfx",
        "compiler/reuse.rdfx",
    ] {
        run(p);
    }
    let doc = run("compiler/reuse.rdfx");
    for (name, keys, count) in [("once", 7, 9), ("twice", 7, 13)] {
        assert_eq!(doc["values"][name]["keys"].as_array().unwrap().len(), keys);
        assert_eq!(doc["values"][name]["witness_count"], count);
    }
}

#[test]
fn link_and_doc_are_inert_and_imports_resolve_at_their_owner() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    put(dir, "rdfx.json", "{}");
    let top = put(
        dir,
        "app/source.rdfx",
        r#"
        :: = <urn:caller:>.
        tools = import("../lib/tools.rdfx").
        alias = tools.
        use(ns) = ns::logic::pick(::thing).
        rows = match(tools::ctx, use(alias)).
    "#,
    );
    put(
        dir,
        "lib/tools.rdfx",
        r#"
        logic = import("./logic.rdfx").
        ctx = snapshot(load("./facts.ttl")).
        ignored = load("never-read.ttl").
        why(noSuchQuery).
    "#,
    );
    put(
        dir,
        "lib/logic.rdfx",
        r#":: = <urn:predicate:>.
        # Find every owner.
        pick(item) = pattern(?owner) { ?owner has $item. }.
    "#,
    );
    put(dir, "facts.ttl", "not the module's graph");
    let docs = success(invoke(dir, &top, &["doc"]));
    assert!(docs.contains("Find every owner.") && docs.contains("pick(item)"));
    let linked = report(dir, &top, &["link", "--json"]);
    assert_eq!(linked["modules"].as_array().unwrap().len(), 3);
    let err = failure(invoke(dir, &top, &["run"]), "R003");
    assert!(err.contains("tools.rdfx:") && err.contains("facts.ttl"));
    put(
        dir,
        "lib/facts.ttl",
        "<urn:a> <urn:predicate:has> <urn:caller:thing> .",
    );
    let doc = report(dir, &top, &["run", "--json"]);
    assert_eq!(doc["values"]["rows"]["keys"], json!([["urn:a"]]));
    let direct = put(
        dir,
        "app/direct.rdfx",
        r#"
        import {ctx, logic} from "../lib/tools.rdfx".
        p = logic::pick(<urn:caller:thing>).
        result = match(ctx,p).
    "#,
    );
    let doc = report(dir, &direct, &["run", "--select", "result", "--json"]);
    assert_eq!(doc["values"]["result"]["keys"], json!([["urn:a"]]));
}

#[test]
fn grounded_names_survive_cycles_and_unrelated_strict_initialization() {
    let dir = tempdir().unwrap();
    let run = |path: &str, key: &str| {
        invoke(
            dir.path(),
            &example(path),
            &["run", "--select", key, "--json"],
        )
    };
    let cycle = "names/cycle-a.rdfx";
    let linked = report(dir.path(), &example(cycle), &["link", "--json"]);
    let exports = &linked["modules"][0]["exports"];
    assert_eq!(exports["Researcher"]["status"], "unique");
    assert_eq!(exports["openAlias"]["status"], "ungrounded");
    assert_eq!(exports["strict"]["status"], "deferred");
    assert!(
        success(run(cycle, "b::a::Researcher")).contains("https://example.org/people/Researcher")
    );
    for (key, code) in [("strict", "M006"), ("openAlias", "M005")] {
        let err = failure(run(cycle, key), code);
        assert!(err.contains("cycle-a.rdfx:") && err.contains("cycle-b.rdfx:"));
    }
    let c = "names/collisions.rdfx";
    let err = failure(run(c, "ambiguous::Researcher"), "M004");
    for origin in [
        "people.rdfx:",
        "shadow.rdfx:",
        "collisions.rdfx:",
        "elsewhere/Researcher",
    ] {
        assert!(err.contains(origin), "{err}");
    }
    let resolved = success(run(c, "same::Researcher"));
    assert!(resolved.contains("https://example.org/people/Researcher"));
    let missing = failure(run(c, "a::Unknown"), "M003");
    assert!(missing.contains("people.rdfx"));
}

#[test]
fn missing_evidence_exclusion_and_unknown_absence_are_observable() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    let src = put(
        dir,
        "test.rdfx",
        r#"
        :: = <urn:t:>.
        view = snapshot(graph { a p b. c p d. c q e. }).
        pool = pattern(?r) { ?r p ?x. }.
        denied = pattern(?r) { ?r q ?y. }.
        rows = match(view,pool - denied).
        whyNot(rows,r:a). whyNot(rows,r:c). whyNot(rows,r:f).
    "#,
    );
    let out = invoke(dir, &src, &["run", "--json"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("P004"));
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["values"]["rows"]["keys"], json!([]));
    for (i, expected) in ["incomplete", "excluded", "missing_positive_evidence"]
        .iter()
        .enumerate()
    {
        assert_eq!(doc["observations"][i]["reason"]["kind"], *expected);
    }
    let hints = invoke(dir, &example("queries/hints.rdfx"), &["run", "--json"]);
    assert_eq!(hints.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&hints.stderr).contains("E004"));
    let doc: Value = serde_json::from_slice(&hints.stdout).unwrap();
    assert_eq!(
        doc["observations"][0]["unproven"][0]["value"],
        "https://example.org/review/cy"
    );
}

#[test]
fn a_pinned_remote_module_links_offline_only_with_verified_bytes() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let demo = example("queries/remote.rdfx");
    success(invoke(root, &demo, &["check"]));
    failure(invoke(root, &demo, &["link"]), "missing SHA-256");
    let main = put(
        root,
        "app.rdfx",
        r#"dep = import("https://example.invalid/x.rdfx"). a = dep::y::Answer."#,
    );
    let remote = r#"y = import("./y.rdfx")."#;
    let child = "Answer = <urn:answer>.";
    let pins = json!({"imports":{
        "https://example.invalid/x.rdfx":content_id(remote.as_bytes()),
        "https://example.invalid/y.rdfx":content_id(child.as_bytes()),
    }});
    put(root, "rdfx.json", &pins.to_string());
    let cache = |text: &str| format!(".rdfx/cache/{}.rdfx", content_id(text.as_bytes()));
    failure(invoke(root, &main, &["link"]), "offline");
    put(root, &cache(remote), remote);
    let missing = failure(invoke(root, &main, &["link"]), "offline");
    assert!(missing.contains("imported at") && missing.contains("app.rdfx:"));
    put(root, &cache(child), child);
    let output = report(root, &main, &["run", "--json"]);
    assert_eq!(output["values"]["a"], "urn:answer");
    put(root, &cache(child), "Answer = <urn:forged>.");
    failure(invoke(root, &main, &["link"]), "SHA-256 mismatch");
}

#[test]
fn local_reader_rejects_path_traversal_and_load_never_executes_code() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    let outside = put(dir, "secret.rdfx", "secret = <urn:x>.");
    let entry = put(
        dir,
        "project/main.rdfx",
        r#"dep = import("../secret.rdfx")."#,
    );
    failure(invoke(dir, &entry, &["link"]), "inside the project root");
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, dir.join("project/escape.rdfx")).unwrap();
        fs::write(&entry, r#"dep = import("./escape.rdfx")."#).unwrap();
        failure(invoke(dir, &entry, &["link"]), "inside the project root");
    }
    fs::write(&entry, r#"g = load("./program.rdfx")."#).unwrap();
    put(
        dir,
        "project/program.rdfx",
        r#"dependency = import("./missing.rdfx")."#,
    );
    let error = failure(invoke(dir, &entry, &["run"]), "R003");
    assert!(!error.contains("cannot link"));
    assert!(outside.exists());
}

#[test]
fn duplicate_occurrences_remain_inspectable_across_graph_edits() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let main = put(
        root,
        "main.rdfx",
        r#"
        :: = <urn:x:>.
        source = load("input.ttl").
        initial = snapshot(source).
        revised = remove(initial,graph { a p c. }).
        owners = pattern(?who) { ?who p b. }.
        a1 = match(revised, owners).
        a2 = match(snapshot(graph { a p b. a p b. }), owners).
        why(a1,who:a). why(a2,who:a).
    "#,
    );
    put(root, "input.ttl", "@prefix : <urn:x:> . :a :p :b, :c, :b .");
    let doc = report(root, &main, &["run", "--json"]);
    let origin = |i: usize| &doc["observations"][i]["witnesses"][0][0]["origins"][0][0];
    for name in ["a1", "a2"] {
        assert_eq!(doc["values"][name]["witness_count"], 1);
    }
    assert_eq!(origin(0)["events"], json!([1, 3]));
    let ranges = origin(1)["ranges"].as_array().unwrap();
    assert_eq!(ranges.len(), 2);
    assert_ne!(ranges[0], ranges[1]);
    let text = fs::read_to_string(main).unwrap();
    for pair in ranges {
        let (start, end) = (
            pair[0].as_u64().unwrap() as usize,
            pair[1].as_u64().unwrap() as usize,
        );
        assert_eq!(&text[start..end], "b");
    }
}
