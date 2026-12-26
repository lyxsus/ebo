use ebo_runtime as _;
use std::process::Command;
fn run(args: &[&str], ok: bool) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .args(args)
        .output()
        .unwrap();
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.status.success(), ok, "{log}");
    log
}
#[test]
fn directory() {
    assert!(run(&["test", "integration/platform/m43.ebo"], true).contains("7/7"));
    for (expr, msg) in [
        (
            r#"indexByKey([(k: 1, v: 1),(k: 1, v: 2)], "k")"#,
            "duplicate key",
        ),
        (
            "applyDelta(graph { a b c. },graphDelta(graph {},graph {}))",
            "stale graph base",
        ),
    ] {
        let temp = tempfile::tempdir().unwrap();
        let f = temp.path().join("reject.ebo");
        std::fs::write(
            &f,
            format!("...std::prelude. ...std::collections. :: = <urn:t:>. result = {expr}."),
        )
        .unwrap();
        let log = run(&["run", f.to_str().unwrap()], false);
        assert!(log.contains(msg), "{log}");
    }
}

#[test]
fn inference() {
    let file = "integration/platform/m44.ebo";
    assert!(run(&["test", file], true).contains("7/7"));
    let log = run(&["apply", file, "choose", r#"[1,"no",true]"#], false);
    assert!(log.contains("Int"), "{log}");
}

#[test]
fn materialization() {
    assert!(run(&["test", "integration/platform/m45.ebo"], true).contains("5/5"));
}

fn stream(entry: &str, key: &str, opt: &str, path: &str, success: bool) -> String {
    use std::{io::Write, process::Stdio};
    let mut child = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .args([
            "app",
            "stream",
            "integration/platform/m46.ebo",
            entry,
            "2",
            opt,
            path,
        ])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    writeln!(child.stdin.take().unwrap(), "{key:?}").unwrap();
    let out = child.wait_with_output().unwrap();
    let log = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(out.status.success(), success, "{log}");
    log.trim().to_string()
}
#[test]
fn handlers() {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("grants.json");
    let path = file.to_str().unwrap();
    let url = format!("http://{}/tasks", server.server_addr());
    std::fs::write(path,serde_json::json!({"Get":{"tasks":url},"Clock":{"today":true},"Process":{"lint":["/usr/bin/true"]}}).to_string()).unwrap();
    let responder = std::thread::spawn(move || {
        let req = server
            .recv_timeout(std::time::Duration::from_secs(30))
            .unwrap()
            .unwrap();
        assert_eq!(req.url(), "/tasks");
        req.respond(tiny_http::Response::from_string(
            r#"[{"@id":"urn:task:1","urn:title":"Review"}]"#,
        ))
        .unwrap()
    });
    let actual = stream("fetch", "tasks", "--handlers", path, true);
    responder.join().unwrap();
    assert_eq!(
        actual,
        stream(
            "fetch",
            "tasks",
            "--replies",
            "integration/platform/replies.json",
            true
        )
    );
    assert!(stream("fetch", "other", "--handlers", path, false).contains("grant"));
    assert!(
        stream("now", "today", "--handlers", path, true)
            .parse::<u64>()
            .unwrap()
            > 0
    );
    #[cfg(unix)]
    if std::path::Path::new("/usr/bin/true").exists() {
        assert_eq!(stream("check", "lint", "--handlers", path, true), "true");
    }
    std::fs::write(path, r#"{"Clock:today":false}"#).unwrap();
    assert!(stream("now", "today", "--replies", path, false).contains("reply type"));
}

fn matrix(target: &str) {
    let result = run(
        &[
            "device",
            "accelerate",
            "integration/platform/m47.ebo",
            "work",
            "--device",
            target,
        ],
        true,
    );
    let data: serde_json::Value = serde_json::from_str(&result).unwrap();
    assert_eq!(data["counts"], serde_json::json!([[1, 2], [1, 0]]));
    assert_eq!(data["shared"][1], "urn:tasks:t2");
    assert_eq!(data["checkedCells"], 4)
}
#[test]
fn keyed_join() {
    matrix("cpu");
    matrix("auto");
    assert!(
        run(
            &[
                "device",
                "accelerate",
                "integration/platform/m47.ebo",
                "wrong",
                "--device",
                "cpu"
            ],
            false
        )
        .contains("axis")
    );
}
#[cfg(target_os = "macos")]
#[test]
#[ignore = "needs Metal"]
fn metal_join() {
    matrix("metal")
}

#[test]
fn portable_board() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("board.json");
    let file = path.to_str().unwrap();
    let entry = "integration/board/main.ebo";
    let rdf = run(&["doc", entry, "--rdf"], true);
    let api = ebo_data::Dataset::parse(&rdf).unwrap();
    assert!(api.triple_count() > 12 && rdf.contains("workload") && !rdf.contains("\"contains\""));
    assert!(run(&["doc", "std::text::replace"], true).contains("Replace literal"));
    assert!(run(&["doc", "--rdf", "std"], true).contains("<urn:ebo:std:text#replace>"));
    run(&["package", "release", "integration/board", file], true);
    let expected = run(&["apply", entry, "workload", r#"[["R1"]]"#], true);
    assert_eq!(
        run(
            &["package", "invoke", file, "workload", r#"[["R1"]]"#],
            true
        ),
        expected
    );
    let content = std::fs::read_to_string(file).unwrap();
    assert!(content.contains("Review changes"));
    std::fs::write(file, content.replace("Review changes", "Altered")).unwrap();
    assert!(run(&["package", "invoke", file, "cards", "[]"], false).contains("integrity"));
    let d = dir.path().join("journal");
    let s = d.to_str().unwrap();
    let blocked = r#"{"id":"ship","base":0,"event":{"actor":"bo","id":"S1"}}"#;
    assert!(run(&["app", "state", entry, s, blocked], false).contains("prerequisite"));
    let req = r#"{"id":"review","base":0,"event":{"actor":"ada","id":"R1"}}"#;
    let first = run(&["app", "state", entry, s, req], true);
    assert_eq!(run(&["app", "state", entry, s, req], true), first);
    assert!(run(&["app", "state", entry, s, blocked], false).contains("stale"));
}

#[test]
fn type_schemes() {
    let p = "integration/platform/m44.ebo";
    assert!(run(&["inspect", "infer", p, "both"], true).contains("Tuple(Int, String)"));
    assert!(run(&["inspect", "infer", p, "invalid"], false).contains("infinite type"));
    assert!(run(&["apply", p, "forged", "[]"], false).contains("refinement refuted"));
}

#[test]
fn incremental_calls() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let out = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .current_dir(&root)
        .args([
            "inspect",
            "maintain",
            "integration/platform/m45.ebo",
            "remaining",
            "--verify",
        ])
        .stdin(std::fs::File::open(root.join("integration/platform/changes.jsonl")).unwrap())
        .output()
        .unwrap();
    assert!(out.status.success());
    let frames = String::from_utf8(out.stdout)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str::<serde_json::Value>(s).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(frames[1]["changed"], serde_json::json!([]));
    assert_eq!(frames[1]["recomputed"], serde_json::json!(["urn:ada"]));
    assert_eq!(frames[2]["removed"], serde_json::json!(["urn:bo"]));
}
#[cfg(target_os = "macos")]
#[test]
#[ignore = "uses Metal"]
fn resident() {
    let result = run(
        &[
            "device",
            "accelerate",
            "integration/platform/m47.ebo",
            "work,work,revised",
            "--device",
            "metal",
        ],
        true,
    );
    let writes = result
        .lines()
        .map(|line| {
            serde_json::from_str::<serde_json::Value>(line).unwrap()["inputWrites"]
                .as_u64()
                .unwrap()
        })
        .collect::<Vec<_>>();
    assert_eq!(writes, [12, 0, 1])
}

#[test]
fn histories() {
    use std::io::Write;
    use std::process::Stdio;
    let file = "integration/platform/m46.ebo";
    let pipe = |opts: &[&str], input: &str, ok: bool| {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ebo"))
            .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
            .args(["app", "stream", file, "fetch", "1"])
            .args(opts)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let out = child.wait_with_output().unwrap();
        assert_eq!(out.status.success(), ok);
        String::from_utf8(out.stdout).unwrap()
    };
    let record = [
        "--history",
        "record",
        "--contract",
        "integration/platform/feed-effects.json",
        "--replies",
        "integration/platform/replies.json",
    ];
    let log = pipe(&record, r#""tasks""#, true);
    let replay = ["--history", "replay"];
    assert!(pipe(&replay, &log, true).contains("Review"));
    pipe(&replay, &log.replacen("tasks", "wrong", 1), false);
    pipe(&record, r#""other""#, false);
    run(
        &["inspect", "limit", "0", file, "fetch", r#"["tasks"]"#],
        false,
    );
    run(
        &["inspect", "limit", "10000", file, "fetch", r#"["tasks"]"#],
        true,
    );
}

#[test]
fn web_plan() {
    let file = "integration/platform/m47.ebo";
    let page = run(
        &[
            "device",
            "accelerate",
            file,
            "reversed",
            "--device",
            "webgpu",
        ],
        true,
    );
    assert!(
        page.contains("dispatchWorkgroups")
            && page.contains("urn:tasks:ada")
            && !page.contains("__PLAN__")
    );
    assert!(run(&["device", "compare", file, "work", "cpu", "3"], true).contains("medianNs"));
}

#[test]
fn publish_board() {
    let d = tempfile::tempdir().unwrap();
    let args = [
        "package",
        "publish",
        "integration/board",
        d.path().to_str().unwrap(),
    ];
    run(&args, true);
    run(&args, false);
    let p = d.path().join("board/1.0.0");
    assert!(!p.join("tests").exists());
    assert!(
        run(
            &["apply", p.join("main.ebo").to_str().unwrap(), "cards", "[]"],
            true
        )
        .contains("R1")
    );
}

#[test]
#[ignore = "opens a loopback socket"]
fn authenticated_board() {
    use std::io::{BufRead, BufReader};
    let temp = tempfile::tempdir().unwrap();
    let users = temp.path().join("users");
    let ada = "a".repeat(32);
    let bo = "b".repeat(32);
    std::fs::write(&users, serde_json::json!({&ada:"ada",&bo:"bo"}).to_string()).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .args(["app", "serve", "integration/board/main.ebo"])
        .arg(temp.path().join("journal"))
        .args(["0", "--users"])
        .arg(users)
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    let addr = BufReader::new(child.stderr.take().unwrap())
        .lines()
        .next()
        .unwrap()
        .unwrap();
    struct Server(std::process::Child);
    impl Drop for Server {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let _server = Server(child);
    let send = |key: &str, base: usize, event: serde_json::Value| {
        let body = serde_json::json!({"id":"close","base":base,"event":event});
        match ureq::post(&addr)
            .set("Authorization", &format!("Bearer {key}"))
            .set("Content-Type", "application/json")
            .send_string(&body.to_string())
        {
            Ok(r) => r.status(),
            Err(ureq::Error::Status(s, _)) => s,
            Err(e) => panic!("{e}"),
        }
    };
    let review = serde_json::json!({"id":"R1"});
    assert_eq!(send("wrong", 0, review.clone()), 401);
    assert_eq!(
        send(&bo, 0, serde_json::json!({"id":"R1","actor":"ada"})),
        409
    );
    assert_eq!(send(&bo, 0, review.clone()), 409);
    assert_eq!(send(&ada, 0, review.clone()), 200);
    assert_eq!(send(&ada, 0, review), 200);
    let ship = serde_json::json!({"id":"S1"});
    assert_eq!(send(&bo, 0, ship.clone()), 409);
    assert_eq!(send(&bo, 1, ship), 200);
    let result = ureq::get(&format!("{addr}/?from=1"))
        .set("Authorization", &format!("Bearer {ada}"))
        .call()
        .unwrap()
        .into_string()
        .unwrap();
    assert_eq!(
        serde_json::from_str::<Vec<serde_json::Value>>(&result)
            .unwrap()
            .len(),
        2
    );
    drop(_server);
    let journal = temp.path().join("journal");
    assert!(
        run(
            &[
                "app",
                "state",
                "integration/board/main.ebo",
                journal.to_str().unwrap(),
                r#"{"id":"edit","base":2,"event":{"actor":"ada","id":"D1"}}"#
            ],
            false
        )
        .contains("authenticated journal")
    );
}

#[test]
fn resource_trace() {
    let file = "integration/general/read.ebo";
    let rdf = run(
        &["inspect", "effects", file, "scan", "--prove-reader"],
        true,
    );
    assert!(rdf.contains("step2: Close"));
    let d = tempfile::tempdir().unwrap();
    let f = d.path().join("bad.ebo");
    let text = include_str!("../../../integration/general/read.ebo");
    for (a, b) in [
        ("reply::handle", "42"),
        ("state: 1", "state: reply"),
        ("tag: \"Close\"", "tag: \"Done\""),
    ] {
        std::fs::write(&f, text.replace(a, b)).unwrap();
        run(
            &[
                "inspect",
                "effects",
                f.to_str().unwrap(),
                "scan",
                "--prove-reader",
            ],
            false,
        );
    }
}

#[test]
fn rdf_records() {
    let file = "integration/platform/m44.ebo";
    let ty = run(&["inspect", "infer", file, "roster"], true);
    assert!(ty.contains("List((id: IRI, label: String))"), "{ty}");
    run(&["inspect", "infer", file, "inconsistent"], false);
    assert!(run(&["apply", file, "test_roster", "[]"], true).contains("true"));
}

#[test]
fn programs_query_their_own_definitions() {
    let example = "examples/queries/program-map.ebo";
    let found = run(
        &["run", "--checked", "--select", "undescribed", example],
        true,
    );
    assert!(
        found.contains("\"plain\"") && !found.contains("slug"),
        "{found}"
    );
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("main.ebo");
    std::fs::write(
        &file,
        "{ load, match, snapshot } = std::rdf.\n{ reflect } = std::logic.\n\
         ebo:: = <urn:ebo:doc:>.\nread(p) = load(p).\n\
         kinds = pattern(?k) { ?f ebo::returns ?k. ?f ebo::requests <urn:ebo:std:rdf#load>. }.\n\
         rows = match(snapshot(reflect(src)), kinds).\n",
    )
    .unwrap();
    let rows = run(&["run", "--select", "rows", file.to_str().unwrap()], true);
    assert!(rows.contains("?k = \"Graph\""), "{rows}");
}

#[test]
fn inspect_and_check_report_one_inferred_signature() {
    let temp = tempfile::tempdir().unwrap();
    let f = temp.path().join("inference.ebo");
    std::fs::write(&f, "...std::prelude. answer = map(x => x - 1 / 2, [1,2]).").unwrap();
    let file = f.to_str().unwrap();
    let report: serde_json::Value =
        serde_json::from_str(&run(&["check", "--json", file], true)).unwrap();
    let items = report["bindings"].as_array().unwrap();
    let item = items
        .iter()
        .find(|b| b["binding"].as_str().unwrap().contains("answer"))
        .unwrap();
    assert_eq!(item["type"], "List");
    assert_eq!(item["inferred"], "List(Rational)");
    assert_eq!(
        run(&["inspect", "infer", file, "answer"], true).trim(),
        "answer: List(Rational)"
    );
    assert!(run(&["check", "--types", file], true).contains("List(Rational)"));
    std::fs::write(&f, "...std::prelude. a: Int = 1 - 2.5.").unwrap();
    let report: serde_json::Value =
        serde_json::from_str(&run(&["check", "--json", file], false)).unwrap();
    let bad = report["bindings"].as_array().unwrap().last().unwrap();
    assert_eq!(bad["inferenceError"]["code"], "T001");
    assert_eq!(
        bad["inferenceError"]["message"],
        report["diagnostics"][0]["message"]
    );
}
