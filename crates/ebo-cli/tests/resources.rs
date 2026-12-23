use std::process::Command;
fn run(args: &[&str], ok: bool) -> String {
    let o = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .args(args)
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .output()
        .unwrap();
    assert_eq!(o.status.success(), ok, "{:?}", o);
    String::from_utf8(o.stdout).unwrap()
}
#[test]
fn atomic_versions() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("store");
    let file = path.to_str().unwrap();
    let data = "integration/platform/m49.ebo";
    run(&["db", "commit", file, "0", data], true);
    for (a, t) in [
        ("s", "<urn:library:ada>"),
        ("p", "<urn:library:borrows>"),
        ("o", "<urn:library:paper>"),
        ("g", "<urn:library:provenance>"),
    ] {
        assert!(run(&["db", "find", file, a, t], true).contains("urn:library:paper"));
    }
    run(&["db", "commit", file, "0", data], false);
    run(
        &["db", "commit", file, "1", "integration/platform/m44.ebo"],
        false,
    );
    assert!(run(&["db", "commit", file, "1", data], true).contains("\"added\":0"));
    run(&["db", "commit", file, "2", "examples/data.ebo"], true);
    assert_eq!(
        run(&["db", "show", file, "1"], true),
        include_str!("../../../integration/platform/m49.ebo")
    );
    assert!(run(&["db", "find", file, "s", "<urn:library:ada>"], true).is_empty());
}

#[test]
fn sparql_bags() {
    let d = tempfile::tempdir().unwrap();
    let db = d.path().join("store");
    let f = db.to_str().unwrap();
    run(
        &["db", "commit", f, "0", "integration/platform/m49.ebo"],
        true,
    );
    let rows = run(
        &[
            "db",
            "sparql",
            "query",
            f,
            "head",
            "integration/platform/m50.ebo",
        ],
        true,
    );
    assert_eq!(rows.matches("Transactions").count(), 2);
    let q = d.path().join("query.rq");
    let ask = |s: &str, ok| {
        std::fs::write(&q, s).unwrap();
        run(&["db", "sparql", "query", f, "1", q.to_str().unwrap()], ok)
    };
    assert!(ask("ASK { GRAPH <urn:library:provenance> { ?a ?b ?c } }", true).contains("true"));
    ask("DELETE WHERE {?s ?p ?o}", false);
}
#[test]
#[ignore = "loopback endpoint"]
fn federation() {
    use std::io::{BufRead, BufReader};
    let d = tempfile::tempdir().unwrap();
    let db = d.path().join("store");
    let f = db.to_str().unwrap();
    run(
        &["db", "commit", f, "0", "integration/platform/m49.ebo"],
        true,
    );
    let token = d.path().join("token");
    std::fs::write(&token, "x".repeat(32)).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .args(["db", "sparql", "serve", f, "1", "0", "--updates"])
        .arg(token)
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    struct Guard(std::process::Child);
    impl Drop for Guard {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let url = BufReader::new(child.stderr.take().unwrap())
        .lines()
        .next()
        .unwrap()
        .unwrap();
    let _guard = Guard(child);
    let change = |key: &str| match ureq::post(&url)
        .set("Authorization", &format!("Bearer {key}"))
        .set("Content-Type", "application/sparql-update")
        .set("If-Match", "\"1\"")
        .send_string("INSERT DATA { <urn:x> <urn:y> <urn:z> }")
    {
        Ok(r) => r.status(),
        Err(ureq::Error::Status(s, _)) => s,
        Err(e) => panic!("{e}"),
    };
    assert_eq!(change("wrong"), 403);
    assert_eq!(change(&"x".repeat(32)), 204);
    assert_eq!(change(&"x".repeat(32)), 412);
    assert!(run(&["db", "find", f, "s", "<urn:x>"], true).contains("urn:z"));
    assert_eq!(
        run(
            &[
                "db",
                "sparql",
                "client",
                &url,
                "integration/platform/m50.ebo"
            ],
            true
        )
        .matches("Transactions")
        .count(),
        2
    );
    let q = d.path().join("join.rq");
    std::fs::write(&q,format!("SELECT ?who ?name WHERE {{ ?who <urn:library:borrows> ?p . SERVICE <{url}> {{ ?p <urn:library:title> ?name }} }}")).unwrap();
    run(
        &["db", "sparql", "query", f, "1", q.to_str().unwrap()],
        false,
    );
    assert!(
        run(
            &["db", "sparql", "query", f, "1", q.to_str().unwrap(), &url],
            true
        )
        .contains("Transactions")
    );
}

#[test]
fn resources() {
    let file = "integration/platform/m51.ebo";
    let html = "integration/platform/catalog.html";
    let invoke = |mode: &str, path: &str, ok| {
        run(
            &[
                "app",
                "io",
                file,
                &format!("\"{mode}\""),
                "--grant",
                mode,
                "catalog",
                path,
            ],
            ok,
        )
    };
    let page = invoke("Html", html, true);
    assert!(
        page.contains("Transactions") && page.contains("Inference") && !page.contains("never run")
    );
    assert_eq!(invoke("Lines", html, true).lines().count(), 2);
    assert!(invoke("Dataset", "integration/platform/m49.ebo", true).contains("quads"));
    invoke("Dataset", file, false);
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("new");
    let f = path.to_str().unwrap();
    invoke("Create", f, true);
    invoke("Create", f, false);
    assert!(invoke("Read", f, true).contains("Catalog ready"));
    run(
        &["app", "io", file, "\"Read\"", "--grant", "Read", "other", f],
        false,
    );
}

#[test]
#[ignore = "opens a local HTML server"]
fn web_page() {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", server.server_addr());
    let worker = std::thread::spawn(move || {
        let r = server
            .recv_timeout(std::time::Duration::from_secs(30))
            .unwrap()
            .unwrap();
        r.respond(tiny_http::Response::from_string(include_str!(
            "../../../integration/platform/catalog.html"
        )))
        .unwrap();
    });
    let result = run(
        &[
            "app",
            "io",
            "integration/platform/m51.ebo",
            "\"Page\"",
            "--grant",
            "Page",
            "catalog",
            &url,
        ],
        true,
    );
    assert!(result.contains("Inference"));
    worker.join().unwrap();
}

#[test]
fn process_replay() {
    let d = tempfile::tempdir().unwrap();
    let a = d.path().join("a");
    let b = d.path().join("b");
    let (a, b) = (a.to_str().unwrap(), b.to_str().unwrap());
    let f = "integration/platform/m52.ebo";
    for path in [a, b] {
        run(&["app", "process", "start", f, path, "42"], true);
    }
    let log = run(&["app", "process", "schedule", f, "3", a, b], true);
    assert_eq!(log.matches("approved").count(), 2);
    for (base, key, reply) in [
        ("0", "approved", "true"),
        ("1", "other", "true"),
        ("1", "approved", "1"),
    ] {
        run(&["app", "process", "reply", f, a, base, key, reply], false);
    }
    let done = run(
        &["app", "process", "reply", f, a, "1", "approved", "true"],
        true,
    );
    assert!(done.contains("\"loans\":2"));
    assert_eq!(done, run(&["app", "process", "inspect", f, a], true));
    run(&["app", "process", "cancel", f, b, "1"], true);
    run(
        &["app", "process", "reply", f, b, "2", "approved", "true"],
        false,
    );
    run(
        &[
            "app",
            "process",
            "inspect",
            "integration/platform/m51.ebo",
            a,
        ],
        false,
    );
}

#[test]
fn adaptive() {
    use std::process::Stdio;
    let out = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .args([
            "learn",
            "discover",
            "integration/platform/m53.ebo",
            "cpu",
            "--edits",
        ])
        .stdin(Stdio::from(
            std::fs::File::open(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../integration/platform/m53.jsonl"
            ))
            .unwrap(),
        ))
        .output()
        .unwrap();
    assert!(out.status.success());
    let rows: Vec<serde_json::Value> = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|x| serde_json::from_str(x).unwrap())
        .collect();
    assert_eq!(rows[0]["totalReads"], 522);
    assert_eq!(rows[0]["positive"], 7);
    assert_eq!(rows[2]["result"]["answer"], false);
    assert_eq!(rows[3]["reused"], true);
    assert!(rows[4]["result"]["ask"].is_string());
}

#[test]
fn architecture() {
    let file = "integration/platform/m54.ebo";
    let result = run(
        &[
            "learn",
            "synthesize",
            file,
            "cpu",
            r#"["urn:ledger:addA","urn:ledger:removeA"]"#,
        ],
        true,
    );
    let v: serde_json::Value = serde_json::from_str(&result).unwrap();
    assert_eq!(v["trace"], serde_json::json!([false, true, false]));
    assert_eq!(v["circuit"]["gates"], 7);
    assert_eq!(v["messages"]["symbols"], 9);
    assert_eq!(v["verifiedTransitions"], 16);
    let rdf = run(&["learn", "synthesize", file, "cpu", "--rdf"], true);
    assert_eq!(rdf.matches(": Transition").count(), 16);
    assert!(rdf.contains("urn:ledger:removeB"));
    let decode = &v["messages"]["decode"];
    for m in 0..9 {
        for a in 0..4 {
            for s in 0..4 {
                let next = v["messages"]["append"][m][a].as_u64().unwrap() as usize;
                let x = decode[m][s].as_u64().unwrap();
                let expected = match a {
                    0 => x | 1,
                    1 => x | 2,
                    2 => x & 2,
                    _ => x & 1,
                };
                assert_eq!(decode[next][s], expected);
            }
        }
    }
    let temp = tempfile::tempdir().unwrap();
    let p = temp.path().join("small.ebo");
    std::fs::write(
        &p,
        r#"pub states() = ["urn:zero","urn:one"].
pub actions() = ["urn:swap"].
pub transition(s, a) = 1 - s.
pub observe(s) = true."#,
    )
    .unwrap();
    let report = run(&["learn", "synthesize", p.to_str().unwrap(), "cpu"], true);
    assert!(report.contains("\"classes\":[0,0]") && report.contains("fallback"));
    run(
        &["learn", "synthesize", file, "cpu", "[\"urn:wrong\"]"],
        false,
    );
}

#[test]
fn delta_history() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("db");
    let f = path.to_str().unwrap();
    let old = "integration/platform/return.ebo";
    let new = "integration/platform/checkout.ebo";
    run(
        &["db", "commit", f, "0", "integration/platform/m49.ebo"],
        true,
    );
    assert!(run(&["db", "patch", f, "1", old, new], true).contains("\"indexProbes\":12"));
    run(
        &["db", "patch", f, "2", "integration/platform/m49.ebo", "-"],
        false,
    );
    assert!(run(&["db", "find", f, "p", "<urn:library:borrows>"], true).contains(":bo>"));
    assert!(run(&["db", "find", f, "p", "<urn:library:borrows>", "1"], true).contains(":ada>"));
    run(&["db", "patch", f, "2", new, old], true);
    run(&["db", "restore", f, "3", "2"], true);
    assert!(run(&["db", "show", f, "head"], true).contains("pending"));
    assert!(run(&["db", "find", f, "p", "<urn:library:borrows>"], true).contains(":bo>"));
}

#[test]
fn update_and_translate() {
    let d = tempfile::tempdir().unwrap();
    let db = d.path().join("db");
    let f = db.to_str().unwrap();
    let ttl = d.path().join("loans.ttl");
    std::fs::write(&ttl,"@prefix lib: <urn:library:> . lib:ada lib:borrows lib:paper . lib:paper lib:title \"Transactions\" .").unwrap();
    let q = "integration/platform/loans.ebo";
    assert!(run(&["db", "sparql", "translate", q], true).contains("SELECT DISTINCT"));
    run(
        &["db", "sparql", "import", f, "0", ttl.to_str().unwrap()],
        true,
    );
    let u = [
        "db",
        "sparql",
        "update",
        f,
        "1",
        "integration/platform/transfer.ru",
    ];
    run(&u, true);
    run(&u, false);
    for (rev, reader) in [("1", "urn:library:ada"), ("2", "urn:library:bo")] {
        assert!(run(&["db", "sparql", "query", f, rev, q], true).contains(reader));
    }
}

#[test]
fn log_replay() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("new");
    let log = d.path().join("log");
    let f = path.to_str().unwrap();
    let l = log.to_str().unwrap();
    let p = "integration/platform/catalog-copy.ebo";
    let result = run(
        &[
            "app",
            "io",
            p,
            "\"catalog\"",
            "--grant",
            "Html",
            "catalog",
            "integration/platform/catalog.html",
            "--grant",
            "Create",
            "summary",
            f,
            "--record",
            l,
        ],
        true,
    );
    assert_eq!(std::fs::read_to_string(f).unwrap(), "Transactions");
    std::fs::remove_file(f).unwrap();
    assert_eq!(
        run(&["app", "io", p, "\"catalog\"", "--replay", l], true),
        result
    );
    assert!(!path.exists());
    run(&["app", "io", p, "\"other\"", "--replay", l], false);
    let text = std::fs::read_to_string(l).unwrap();
    std::fs::write(l, text.replace("Transactions", "Tampered")).unwrap();
    run(&["app", "io", p, "\"catalog\"", "--replay", l], false);
}

#[test]
fn replay_checks_stream_end() {
    let d = tempfile::tempdir().unwrap();
    let log = d.path().join("stream");
    let l = log.to_str().unwrap();
    let p = "integration/platform/m51.ebo";
    let original = run(
        &[
            "app",
            "io",
            p,
            "\"Lines\"",
            "--grant",
            "Lines",
            "catalog",
            "integration/platform/catalog.html",
            "--record",
            l,
        ],
        true,
    );
    let args = ["app", "io", p, "\"Lines\"", "--replay", l];
    assert_eq!(run(&args, true), original);
    let text = std::fs::read_to_string(l).unwrap();
    std::fs::write(l, text.lines().take(2).collect::<Vec<_>>().join("\n")).unwrap();
    run(&args, false);
}
#[test]
#[ignore = "opens a local POST receiver"]
fn post() {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let url = format!("http://{}/", server.server_addr());
    let worker = std::thread::spawn(move || {
        let mut r = server
            .recv_timeout(std::time::Duration::from_secs(30))
            .unwrap()
            .unwrap();
        assert_eq!(r.method(), &tiny_http::Method::Post);
        let mut body = String::new();
        r.as_reader().read_to_string(&mut body).unwrap();
        assert_eq!(body, "Catalog ready");
        r.respond(tiny_http::Response::from_string("received"))
            .unwrap();
    });
    let result = run(
        &[
            "app",
            "io",
            "integration/platform/m51.ebo",
            "\"Post\"",
            "--grant",
            "Post",
            "catalog",
            &url,
        ],
        true,
    );
    assert!(result.contains("received"));
    worker.join().unwrap();
}

#[test]
fn resident_branch() {
    use std::io::Write;
    use std::process::Stdio;
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("journal");
    let fork = d.path().join("fork");
    let f = path.to_str().unwrap();
    let b = fork.to_str().unwrap();
    let p = "integration/platform/monitor.ebo";
    run(&["app", "process", "start", p, f, "\"catalog\""], true);
    run(
        &["app", "process", "reply", p, f, "0", "catalog", "true"],
        false,
    );
    run(
        &[
            "app", "process", "fulfill", p, f, "0", "--grant", "Create", "catalog", b,
        ],
        false,
    );
    run(
        &[
            "app",
            "process",
            "fulfill",
            p,
            f,
            "0",
            "--grant",
            "Dataset",
            "catalog",
            "integration/platform/m49.ebo",
        ],
        true,
    );
    run(&["app", "process", "branch", p, f, "1", b], true);
    run(&["app", "process", "branch", p, f, "0", b], false);
    run(&["app", "process", "cancel", p, f, "1"], true);
    let mut child = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .args(["app", "process", "resident", p, b])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"{\"kind\":\"step\",\"base\":0}\n{\"kind\":\"step\",\"base\":1}\n")
        .unwrap();
    let result = child.wait_with_output().unwrap();
    assert!(result.status.success());
    let log = String::from_utf8(result.stdout).unwrap();
    assert!(log.contains("stale process revision") && log.contains("Done"));
    assert!(run(&["app", "process", "inspect", p, b], true).contains("\"assertions\":5"));
    assert!(run(&["app", "process", "inspect", p, f], true).contains("Cancelled"));
}

#[test]
fn batched_policy() {
    let plan = |file: &str, mode: &str, n: &str| {
        serde_json::from_str::<serde_json::Value>(&run(
            &["learn", "discover", file, "cpu", mode, n],
            true,
        ))
        .unwrap()
    };
    for (rounds, reads) in [("1", 2048), ("2", 896), ("8", 522)] {
        assert_eq!(
            plan("integration/platform/m53.ebo", "--rounds", rounds)["weightedCost"],
            reads
        );
    }
    assert_eq!(
        plan("integration/platform/weighted.ebo", "--policy", "2")["weightedCost"],
        16
    );
    let tmp = tempfile::tempdir().unwrap();
    let f = tmp.path().join("ambiguous.ebo");
    std::fs::write(&f,r#"pub questions() = ["urn:q"].
pub costs() = [1].
pub cases() = [(answers: [false], weight: 1, value: "Ada"), (answers: [false], weight: 1, value: "Bo")]."#).unwrap();
    assert_eq!(
        plan(f.to_str().unwrap(), "--policy", "1")["status"],
        "indistinguishable"
    );
}

#[test]
fn reset_discovery() {
    let file = "integration/platform/anonymous.ebo";
    let word = r#"["urn:ledger:addA","urn:ledger:addB","urn:ledger:removeA","urn:ledger:removeB"]"#;
    let model =
        |args: &[&str]| serde_json::from_str::<serde_json::Value>(&run(args, true)).unwrap();
    let learned = model(&["learn", "synthesize", file, "cpu", "--learn", "4", word]);
    let reference = model(&[
        "learn",
        "synthesize",
        "integration/platform/m54.ebo",
        "cpu",
        word,
    ]);
    for key in [
        "machine", "outputs", "trace", "messages", "circuit", "actions",
    ] {
        assert_eq!(learned[key], reference[key]);
    }
    assert_eq!(
        learned["learning"]["distinguish"].as_array().unwrap().len(),
        6
    );
    assert_eq!(learned["inverse"]["bits"], 1);
    assert_eq!(
        learned["schedules"]["final"],
        serde_json::json!([[0, 1], [2, 3]])
    );
    assert_eq!(learned["schedules"]["indexed"].as_array().unwrap().len(), 3);
    run(&["learn", "synthesize", file, "cpu", "--learn", "2"], false);
    run(
        &["learn", "synthesize", file, "cpu", "--learn", "16"],
        false,
    );
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("toggle.ebo");
    std::fs::write(
        &path,
        r#"pub actions() = ["urn:clear","urn:toggle","urn:set"].
 pub states() = ["urn:a","urn:b"].
 pub observe(i) = i == 1.
 pub transition(i,a) = [[0,0],[1,0],[1,1]][a][i]."#,
    )
    .unwrap();
    let result = model(&["learn", "synthesize", path.to_str().unwrap(), "cpu"]);
    assert_eq!(
        result["bank"]["words"],
        serde_json::json!([[0], [1], [0, 1]])
    );
}

// The commands and results in website/guides/saving.md.
#[test]
fn saved_proofs() {
    let dir = tempfile::tempdir().unwrap();
    let at = |name: &str| dir.path().join(name).to_str().unwrap().to_owned();
    for name in ["members.ebo", "cards.ebo", "check-cards.ebo"] {
        let source = format!(
            "{}/../../integration/general/{name}",
            env!("CARGO_MANIFEST_DIR")
        );
        std::fs::copy(source, at(name)).unwrap();
    }
    let (saved, check) = (at("saved.trig"), at("check-cards.ebo"));
    run(&["save", &at("cards.ebo"), "cards", &saved], true);

    // The source keeps its empty graph and quoted claim beside the new graphs.
    let trig = std::fs::read_to_string(&saved).unwrap();
    assert!(trig.contains("GRAPH <urn:library:pending> {}"));
    assert!(trig.contains("<<(<urn:library:bo> <urn:library:joined> <urn:library:north>)>>"));
    assert!(trig.contains("GRAPH <urn:ebo:logic:proofs> {"));
    // A shared file names its sources without the folders around them.
    assert!(trig.contains("\"members.ebo@"));
    assert!(!trig.contains(dir.path().to_str().unwrap()));

    let reasons = run(&["run", "--select", "reasons", &check], true);
    assert!(reasons.contains("?person = ::ada, ?branch = ::west"));
    assert!(reasons.contains("?person = ::bo, ?branch = ::east"));
    let checks = || run(&["run", "--select", "checks", &check], true);
    assert!(checks().contains("[true, true]"));
    let opening = "GRAPH <urn:ebo:logic:conclusions> {\n";
    let forged = "<urn:library:cy> <urn:library:has> <urn:library:libraryCard> .\n";
    std::fs::write(
        &saved,
        trig.replace(opening, &(opening.to_owned() + forged)),
    )
    .unwrap();
    assert!(checks().contains("[true, true, false]"));
}
