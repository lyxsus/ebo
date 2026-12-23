mod common;
use common::*;
use ebo_modules::content_id;
use serde_json::{Value, json};
use std::fs;
use tempfile::tempdir;

#[test]
fn review_examples_keep_answer_keys_and_explanations_separate() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    let run = |p: &str| report(dir, &example(p), &["run", "--json"]);
    let doc = run("queries/witnesses.ebo");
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
    let doc = run("queries/shortlist.ebo");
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
    let output = success(invoke(dir, &example("queries/shortlist.ebo"), &["run"]));
    for s in [
        "?w = ::c1",
        "1 distinct ?w, need 2",
        "?org = ::lab",
        "excluded by colleague",
    ] {
        assert!(output.contains(s), "{output}");
    }
    for p in [
        "queries/dataset.ebo",
        "queries/what-if.ebo",
        "queries/certain.ebo",
        "names/traversal.ebo",
        "names/templates.ebo",
        "names/instances.ebo",
        "names/shadow.ebo",
        "compiler/reuse.ebo",
    ] {
        run(p);
    }
    let doc = run("compiler/reuse.ebo");
    for (name, keys, count) in [("once", 7, 9), ("twice", 7, 13)] {
        assert_eq!(doc["values"][name]["keys"].as_array().unwrap().len(), keys);
        assert_eq!(doc["values"][name]["witness_count"], count);
    }
}

#[test]
fn link_and_doc_are_inert_and_imports_resolve_at_their_owner() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    put(dir, "ebo.json", "{}");
    let top = put(
        dir,
        "app/source.ebo",
        r#"
        :: = <urn:caller:>.
        tools = import("../lib/tools.ebo").
        alias = tools.
        use(ns) = ns::logic::pick(::thing).
        rows = match(tools::ctx, use(alias)).
    "#,
    );
    put(
        dir,
        "lib/tools.ebo",
        r#"
        logic = import("./logic.ebo").
        ctx = snapshot(load("./facts.ttl")).
        ignored = load("never-read.ttl").
        why(noSuchQuery).
    "#,
    );
    put(
        dir,
        "lib/logic.ebo",
        r#":: = <urn:predicate:>.
        # Find every owner.
        pick(item) = pattern(?owner) { ?owner has $item. }.
    "#,
    );
    put(dir, "facts.ttl", "not the module's graph");
    let docs = success(invoke(dir, &top, &["doc"]));
    assert!(docs.contains("Find every owner.") && docs.contains("pick(item)"));
    let linked = report(dir, &top, &["package", "link", "--json"]);
    assert_eq!(linked["modules"].as_array().unwrap().len(), 3);
    let err = failure(invoke(dir, &top, &["run"]), "R003");
    assert!(err.contains("tools.ebo:") && err.contains("facts.ttl"));
    put(
        dir,
        "lib/facts.ttl",
        "<urn:a> <urn:predicate:has> <urn:caller:thing> .",
    );
    let doc = report(dir, &top, &["run", "--json"]);
    assert_eq!(doc["values"]["rows"]["keys"], json!([["urn:a"]]));
    let direct = put(
        dir,
        "app/direct.ebo",
        r#"
        import {ctx, logic} from "../lib/tools.ebo".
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
    let explicit = "names/cycle-a.ebo";
    for key in ["Fellow", "Researcher", "b::a::Researcher"] {
        assert!(success(run(explicit, key)).contains("https://example.org/people/"));
    }
    let message = failure(run(explicit, "strict"), "M006");
    assert!(message.contains("cycle-a.ebo:") && message.contains("cycle-b.ebo:"));

    // Keep the deferred alias diagnostics exercised on the legacy profile.
    let cycle = "../conformance/data/legacy/cycle-a.ebo";
    let linked = report(dir.path(), &example(cycle), &["package", "link", "--json"]);
    let exports = &linked["modules"][0]["exports"];
    assert_eq!(exports["Researcher"]["status"], "unique");
    assert_eq!(exports["openAlias"]["status"], "ungrounded");
    assert_eq!(exports["strict"]["status"], "deferred");
    assert!(
        success(run(cycle, "b::a::Researcher")).contains("https://example.org/people/Researcher")
    );
    for (key, code) in [("strict", "M006"), ("openAlias", "M005")] {
        let err = failure(run(cycle, key), code);
        assert!(err.contains("cycle-a.ebo:") && err.contains("cycle-b.ebo:"));
    }
    let c = "names/collisions.ebo";
    let err = failure(run(c, "ambiguous::Researcher"), "M004");
    for origin in [
        "people.ebo:",
        "shadow.ebo:",
        "collisions.ebo:",
        "elsewhere/Researcher",
    ] {
        assert!(err.contains(origin), "{err}");
    }
    let resolved = success(run(c, "same::Researcher"));
    assert!(resolved.contains("https://example.org/people/Researcher"));
    let missing = failure(run(c, "a::Unknown"), "M003");
    assert!(missing.contains("people.ebo"));
}

#[test]
fn missing_evidence_exclusion_and_unknown_absence_are_observable() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    let src = put(
        dir,
        "test.ebo",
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
    failure(invoke(dir, &src, &["run", "--checked", "--json"]), "P004");
    let doc: Value = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(doc["values"]["rows"]["keys"], json!([]));
    for (i, expected) in ["incomplete", "excluded", "missing_positive_evidence"]
        .iter()
        .enumerate()
    {
        assert_eq!(doc["observations"][i]["reason"]["kind"], *expected);
    }
    let hints = invoke(dir, &example("queries/hints.ebo"), &["run", "--json"]);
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
    let demo = example("queries/remote.ebo");
    success(invoke(root, &demo, &["check", "--syntax"]));
    failure(invoke(root, &demo, &["package", "link"]), "missing SHA-256");
    let main = put(
        root,
        "app.ebo",
        r#"dep = import("https://example.invalid/x.ebo"). a = dep::y::Answer."#,
    );
    let remote = r#"y = import("./y.ebo")."#;
    let child = "Answer = <urn:answer>.";
    let pins = json!({"imports":{
        "https://example.invalid/x.ebo":content_id(remote.as_bytes()),
        "https://example.invalid/y.ebo":content_id(child.as_bytes()),
    }});
    put(root, "ebo.json", &pins.to_string());
    let cache = |text: &str| format!(".ebo/cache/{}.ebo", content_id(text.as_bytes()));
    failure(invoke(root, &main, &["package", "link"]), "offline");
    put(root, &cache(remote), remote);
    let missing = failure(invoke(root, &main, &["package", "link"]), "offline");
    assert!(missing.contains("imported at") && missing.contains("app.ebo:"));
    put(root, &cache(child), child);
    let output = report(root, &main, &["run", "--json"]);
    assert_eq!(output["values"]["a"], "urn:answer");
    put(root, &cache(child), "Answer = <urn:forged>.");
    failure(
        invoke(root, &main, &["package", "link"]),
        "SHA-256 mismatch",
    );
}

#[test]
fn local_reader_rejects_path_traversal_and_load_never_executes_code() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    let outside = put(dir, "secret.ebo", "secret = <urn:x>.");
    let entry = put(dir, "project/main.ebo", r#"dep = import("../secret.ebo")."#);
    failure(
        invoke(dir, &entry, &["package", "link"]),
        "inside the project root",
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, dir.join("project/escape.ebo")).unwrap();
        fs::write(&entry, r#"dep = import("./escape.ebo")."#).unwrap();
        failure(
            invoke(dir, &entry, &["package", "link"]),
            "inside the project root",
        );
    }
    fs::write(&entry, r#"g = load("./program.ebo")."#).unwrap();
    put(
        dir,
        "project/program.ebo",
        r#"dependency = import("./missing.ebo")."#,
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
        "main.ebo",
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

#[test]
fn origins_survive_edits_that_drop_most_of_a_graph() {
    let dir = tempdir().unwrap();
    let root = dir.path();
    let main = put(
        root,
        "main.ebo",
        r#"
        :: = <urn:x:>.
        few = snapshot(load("all.ttl") - load("most.ttl")).
        edited = remove(add(few,graph { s1 p back. }),graph { s2990 p o2990. }).
        found = pattern(?s,?o) { ?s p ?o. }.
        rows = match(edited, found).
        why(rows,s:s2999,o:o2999). why(rows,s:s1,o:back).
    "#,
    );
    let fact = |i: usize| format!("<urn:x:s{i}> <urn:x:p> <urn:x:o{i}> .\n");
    let all: String = (0..3000).chain([2999]).map(fact).collect();
    put(root, "all.ttl", &all);
    put(root, "most.ttl", &(0..2990).map(fact).collect::<String>());
    let doc = report(root, &main, &["run", "--json"]);
    let origin = |i: usize| &doc["observations"][i]["witnesses"][0][0]["origins"][0][0];
    assert_eq!(doc["values"]["rows"]["witness_count"], 10);
    assert_eq!(origin(0)["events"], json!([3000, 3001]));
    assert_eq!(origin(1)["ranges"].as_array().unwrap().len(), 1);
}
