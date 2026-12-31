use std::process::Command;
fn run(args: &[&str], ok: bool) -> String {
    let out = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .args(args)
        .output()
        .unwrap();
    assert_eq!(
        out.status.success(),
        ok,
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8(if ok { out.stdout } else { out.stderr })
        .unwrap()
        .trim()
        .into()
}
#[test]
fn tagged() {
    let p = "integration/general/arithmetic.ebo";
    assert_eq!(run(&["apply", p, "double", "[21]"], true), "42");
    let mut a = [
        "apply",
        p,
        "factorial",
        r#"[{"n":5,"acc":1}]"#,
        "--steps",
        "6",
    ];
    assert_eq!(run(&a, true), "120");
    a[5] = "5";
    assert!(run(&a, false).contains("exhausted"));
}
#[test]
fn ledger() {
    let p = "integration/general/ledger.ebo";
    let a = "@integration/general/orders.json";
    assert_eq!(run(&["apply", p, "balance", a], true), "475");
    assert_eq!(run(&["apply", p, "alerts", a], true), r#"["Bo"]"#);
    assert_eq!(run(&["apply", p, "balance", "[[]]"], true), "0");
    run(&["apply", p, "balance", "[null]"], false);
}
#[test]
fn ordered_stream() {
    for n in ["1", "3"] {
        let out = Command::new(env!("CARGO_BIN_EXE_ebo"))
            .current_dir(concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../integration/general"
            ))
            .args([
                "app",
                "stream",
                "events.ebo",
                "price",
                n,
                "--replies",
                "rates.json",
            ])
            .stdin(
                std::fs::File::open(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../integration/general/events.jsonl"
                ))
                .unwrap(),
            )
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        assert_eq!(out.stdout, b"250\n225\n375\n");
    }
}
#[test]
fn register_profile() {
    let p = "integration/general/cost.ebo";
    let out = run(&["inspect", "profile", p, "quote", "[[3,2],[10,4]]"], true);
    let j: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(j["values"], serde_json::json!([36, 240]));
    assert_eq!(j["backend"], "register");
    assert_eq!(j["folded"], 1);
    assert!(j["shared"].as_u64().unwrap() > 0);
    assert!(run(&["inspect", "profile", p, "clamp", "[[-1]]"], true).contains("reference"));
    run(
        &[
            "inspect",
            "profile",
            p,
            "quote",
            "[[9223372036854775807,2]]",
        ],
        false,
    );
}
#[test]
fn inventory() {
    let dir = tempfile::tempdir().unwrap();
    let base = [
        "app",
        "state",
        "integration/general/inventory.ebo",
        dir.path().to_str().unwrap(),
    ];
    let submit = |s: &str, ok| run(&[&base[..], &[s]].concat(), ok);
    let a = r#"{"id":"a","base":0,"event":3}"#;
    let first = submit(a, true);
    assert!(first.contains("\"available\":7"));
    submit(r#"{"id":"b","base":0,"event":2}"#, false);
    submit(r#"{"id":"a","base":1,"event":2}"#, false);
    submit(r#"{"id":"b","base":1,"event":8}"#, false);
    assert_eq!(run(&base, true), first);
    assert!(submit(r#"{"id":"b","base":1,"event":5}"#, true).contains("\"reorder\":true"));
    assert_eq!(submit(a, true), first);
}
#[test]
fn starter() {
    let d = tempfile::tempdir().unwrap();
    let project = d.path().join("receipts");
    run(&["new", project.to_str().unwrap()], true);
    run(&["new", project.to_str().unwrap()], false);
    for args in [
        vec!["test"],
        vec!["check"],
        vec!["run", "--select", "answer"],
        vec!["inspect", "bench", "main.ebo", "square", "[7]", "2"],
    ] {
        let o = Command::new(env!("CARGO_BIN_EXE_ebo"))
            .current_dir(&project)
            .args(&args)
            .output()
            .unwrap();
        assert!(
            o.status.success(),
            "{args:?}: {}",
            String::from_utf8_lossy(&o.stderr)
        );
    }
    std::fs::write(project.join("main.ebo"), "pub test_failure() = false.").unwrap();
    run(&["test", project.join("main.ebo").to_str().unwrap()], false);
}
#[test]
fn portable() {
    let tmp = tempfile::tempdir().unwrap();
    let out = tmp.path().join("app.json");
    let file = out.to_str().unwrap();
    run(
        &[
            "package",
            "build",
            "integration/general/arithmetic.ebo",
            file,
        ],
        true,
    );
    run(
        &[
            "package",
            "build",
            "integration/general/arithmetic.ebo",
            file,
        ],
        false,
    );
    let raw = std::fs::read_to_string(&out).unwrap();
    assert!(!raw.contains(env!("CARGO_MANIFEST_DIR")));
    assert_eq!(
        run(&["package", "invoke", file, "double", "[4]"], true),
        "8"
    );
    std::fs::write(file, raw.replace("ebo-source/1", "ebo-source/2")).unwrap();
    run(&["package", "invoke", file, "double", "[4]"], false);
}
#[test]
fn finite_properties() {
    assert!(run(&["test", "integration/general/properties.ebo"], true).contains("2/2"));
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("p.ebo");
    std::fs::write(
        &path,
        "...std::prelude. pub property_small(x: Int) = x * x < 9.",
    )
    .unwrap();
    assert!(run(&["test", path.to_str().unwrap()], false).contains("input 3"));
}
#[test]
fn closed_variants_and_generics() {
    run(&["test", "integration/general/generic.ebo"], true);
    let sample = include_str!("../../../examples/scopes/variants.ebo");
    let d = tempfile::tempdir().unwrap();
    let src = d.path().join("sample.ebo");
    let p = src.to_str().unwrap();
    std::fs::write(p, sample).unwrap();
    assert!(run(&["run", "--checked", "--select", "result", p], true).contains("42"));
    std::fs::write(p, sample.replace("Failure: recover", "Other: recover")).unwrap();
    assert!(run(&["check", p], false).contains("missing"));
    std::fs::write(p, sample.replace(", 21)", ", \"wrong\")")).unwrap();
    run(&["run", "--checked", "--select", "result", p], false);
    std::fs::write(
        p,
        "...std::prelude. id(T: Type,x:T):T=x. answer=id(Int,\"wrong\").",
    )
    .unwrap();
    run(&["check", p], false);
}
#[test]
fn installed_source() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("stdlib");
    run(&["package", "std", dir.to_str().unwrap()], true);
    run(&["package", "std", dir.to_str().unwrap()], false);
    let file = tmp.path().join("app.ebo");
    std::fs::write(
        &file,
        "...src::\"./stdlib/prelude.ebo\". pub test_stats() = stats::variance([1,3]) == 1. pub test_install() = groups::sortBy([3,1,2], x => x)[0] == 1. pub test_covariance() = stats::covariance([1,3],[2,4]) == 1.",
    )
    .unwrap();
    run(&["test", file.to_str().unwrap()], true);
    run(&["test", "integration/general/formats.ebo"], true);
    run(
        &[
            "run",
            "--checked",
            "--select",
            "result",
            "examples/scopes/logs.ebo",
        ],
        true,
    );
}
#[test]
fn resources() {
    use std::io::Write;
    use std::process::Stdio;
    let source = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../integration/general/read.ebo"
    );
    let run_reader = |file: &str, opts: &[&str]| {
        let mut p = Command::new(env!("CARGO_BIN_EXE_ebo"))
            .args(["app", "stream", file, "scan", "2"])
            .args(opts)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // A refused program may exit before it reads its input.
        if let Err(e) = writeln!(p.stdin.take().unwrap(), "\"x\"") {
            assert_eq!(e.kind(), std::io::ErrorKind::BrokenPipe);
        }
        p.wait_with_output().unwrap()
    };
    let grant = format!("x={source}");
    let ok = run_reader(source, &["--read", &grant]);
    assert!(ok.status.success());
    assert_eq!(
        String::from_utf8(ok.stdout).unwrap().trim(),
        "\"...std::prelude.\""
    );
    assert!(!run_reader(source, &[]).status.success());
    assert!(!run_reader(source, &["--timeout-ms", "0"]).status.success());
    assert!(
        !run_reader(source, &["--cancel-file", source])
            .status
            .success()
    );
    let tmp = tempfile::tempdir().unwrap();
    let bad = tmp.path().join("bad.ebo");
    std::fs::write(
        &bad,
        std::fs::read_to_string(source)
            .unwrap()
            .replace("reply::handle", "1"),
    )
    .unwrap();
    let out = run_reader(bad.to_str().unwrap(), &["--read", &grant]);
    assert!(String::from_utf8_lossy(&out.stderr).contains("consumed reader"));
    let summary = run(&["inspect", "effects", source, "scan"], true);
    assert!(summary.contains("Close:*") && summary.contains("Open:*"));
}
#[test]
fn bytecode() {
    let file = "integration/general/closures.ebo";
    let j: serde_json::Value = serde_json::from_str(&run(
        &["inspect", "vm", file, "fee", "[2,[1,3,5]]", "--trace"],
        true,
    ))
    .unwrap();
    assert_eq!(j["value"], serde_json::json!([3, 5, 7]));
    for k in ["branch", "closure", "binary", "call"] {
        assert!(j["instructions"][k].as_u64().unwrap() > 0)
    }
    assert!(j["allocatedSlotBytes"].as_u64().unwrap() > 0);
    run(&["inspect", "vm", file, "safe", "[0]"], true);
}

#[test]
fn atomic_accounts() {
    let t = tempfile::tempdir().unwrap();
    let d = t.path().to_str().unwrap();
    let mut a = vec!["app", "transaction", "integration/general/accounts.ebo", d];
    a.push(r#"{"id":"a","base":0,"event":[{"store":"A","event":-3},{"store":"B","event":3}]}"#);
    let first = run(&a, true);
    assert!(first.contains(r#""A":7,"B":13"#));
    assert_eq!(first, run(&a, true));
    a[4] = r#"{"id":"b","base":1,"event":[{"store":"A","event":100},{"store":"B","event":-100}]}"#;
    assert!(run(&a, false).contains("overdraft"));
    assert_eq!(first, run(&a[..4], true));
    assert_eq!(first, run(&["app", "subscribe", d, "1"], true));
    assert_eq!(run(&["app", "subscribe", d, "0"], true).lines().count(), 2);
}

#[test]
fn developer_tools() {
    let p = "integration/general/cart.ebo";
    let report = run(&["inspect", "coverage", p], true);
    let total_line = include_str!("../../../integration/general/cart.ebo")
        .lines()
        .position(|line| line.starts_with("pub total("))
        .expect("cart declares total")
        + 1;
    let coverage = report
        .lines()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find(|v| v.get("lineHits").is_some())
        .expect("coverage report");
    assert!(
        coverage["lineHits"][format!("0:{total_line}")]
            .as_u64()
            .is_some_and(|hits| hits > 0)
            && report.contains("2/2 passed"),
        "{report}"
    );
    let t = tempfile::tempdir().unwrap();
    let file = t.path().join("fail.ebo");
    std::fs::write(
        &file,
        "...std::prelude.\npub property_list_bad(xs) = count(xs) < 2.",
    )
    .unwrap();
    assert!(run(&["test", file.to_str().unwrap()], false).contains("shrunk [0,0]"));
    let mut child = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .args([
            "inspect",
            "debug",
            concat!(
                env!("CARGO_MANIFEST_DIR"),
                "/../../integration/general/cart.ebo"
            ),
            "total",
            "[[1,2]]",
        ])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    use std::io::Write;
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"step\nstack\ncontinue\n")
        .unwrap();
    let result = child.wait_with_output().unwrap();
    let out = String::from_utf8(result.stdout).unwrap();
    assert!(
        result.status.success() && out.matches("opcode").count() == 2 && out.ends_with("3\n"),
        "{out}"
    );
}

#[test]
fn general_algorithms() {
    let p = "integration/general/algorithms.ebo";
    assert!(run(&["test", p], true).contains("7/7"));
    assert_eq!(run(&["apply", p, "odd", "[2001]"], true), "true");
    assert!(
        run(
            &[
                "apply",
                p,
                "distances",
                r#"[[{"source":0,"target":1,"weight":-1}],0]"#
            ],
            true
        )
        .contains("negative edge")
    );
}
#[test]
fn rdf_stock() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("stock");
    let db = file.to_str().unwrap();
    let p = "integration/general/reservations.ebo";
    run(
        &["db", "commit", db, "0", "integration/general/stock.ebo"],
        true,
    );
    let op = |mode, rev, f, ok| run(&["db", mode, db, rev, p, f, "{}"], ok);
    assert!(op("write", "1", "reserve", true).contains("reserved"));
    assert!(op("write", "1", "reserve", false).contains("stale"));
    assert!(op("write", "head", "reserve", true).contains("sold out"));
    assert!(op("read", "1", "available", true).contains("\"value\":1"));
    assert!(op("read", "head", "available", true).contains("\"value\":0"));
    assert!(op("read", "head", "release", false).contains("nonportable"));
    assert!(op("write", "2", "release", true).contains("released"));
    assert!(run(&["db", "show", db, "3"], true).contains("urn:stock:audit"));
}
#[test]
fn ordered_snapshots() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("stock");
    let db = file.to_str().unwrap();
    let p = "integration/general/reservations.ebo";
    run(
        &["db", "commit", db, "0", "integration/general/stock.ebo"],
        true,
    );
    for f in ["reserve", "release"] {
        run(&["db", "write", db, "head", p, f, "{}"], true);
    }
    let replay = |n| run(&["db", "watch", db, "1", "head", p, "reorder", n], true);
    let serial = replay("1");
    assert_eq!(serial, replay("3"));
    assert_eq!(
        serial
            .lines()
            .map(|l| l.contains("\"value\":true"))
            .collect::<Vec<_>>(),
        [false, true, false]
    );
    run(&["db", "watch", db, "1", "head", p, "reorder", "0"], false);
}
#[test]
fn revision_code() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("stock");
    let db = file.to_str().unwrap();
    let p = "integration/general/reservations.ebo";
    run(
        &["db", "commit", db, "0", "integration/general/stock.ebo"],
        true,
    );
    for f in ["reserve", "release"] {
        run(&["db", "write", db, "head", p, f, "{}"], true);
    }
    let lines = run(&["db", "replay", db, "1", "head", p, "forecast"], true);
    let rows: Vec<serde_json::Value> = lines
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert!(rows[0]["newBlocks"].as_u64().unwrap() > 0);
    assert_eq!(rows[2]["newBlocks"], 0);
    assert_eq!(
        rows.iter()
            .map(|r| r["value"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        [0, 10, 0]
    );
}
#[test]
fn embedded_contractions() {
    let p = "integration/general/dispatch.ebo";
    let result = run(&["device", "compute", p, "totals", "[true]", "cpu"], true);
    let j: serde_json::Value = serde_json::from_str(&result).unwrap();
    assert_eq!(j["contractions"], 2);
    assert_eq!(j["value"], serde_json::json!({"items":[3,1],"kinds":[2,1]}));
    run(
        &["device", "compute", p, "totals", "[true]", "missing"],
        false,
    );
    run(
        &[
            "device",
            "compute",
            "integration/general/algorithms.ebo",
            "even",
            "[2]",
            "cpu",
        ],
        false,
    );
}
use ebo_host::ChildGuard as Service;
fn serve(db: &str, module: &str, token: &std::path::Path) -> (Service, String) {
    use std::io::{BufRead, BufReader};
    let mut child = Service(
        Command::new(env!("CARGO_BIN_EXE_ebo"))
            .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
            .args(["db", "serve", db, module, "0"])
            .arg(token)
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let url = BufReader::new(child.0.stderr.take().unwrap())
        .lines()
        .next()
        .unwrap()
        .unwrap();
    (child, url)
}
#[test]
#[ignore = "loopback inventory service"]
fn inventory_http() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("stock");
    let db = file.to_str().unwrap();
    let token = d.path().join("key");
    std::fs::write(&token, "x".repeat(32)).unwrap();
    run(
        &["db", "commit", db, "0", "integration/general/stock.ebo"],
        true,
    );
    let start = || serve(db, "integration/general/reservations.ebo", &token);
    let auth = format!("Bearer {}", "x".repeat(32));
    let write = |url: &str, key: &str, body: &str| match ureq::post(&format!("{url}/reserve"))
        .set("Authorization", &auth)
        .set("If-Match", "\"1\"")
        .set("Idempotency-Key", key)
        .set("Content-Type", "application/json")
        .send_string(body)
    {
        Ok(r) => (r.status(), r.into_string().unwrap()),
        Err(ureq::Error::Status(code, _)) => (code, String::new()),
        Err(e) => panic!("{e}"),
    };
    let (child, url) = start();
    assert!(matches!(
        ureq::get(&format!("{url}/stock")).call(),
        Err(ureq::Error::Status(403, _))
    ));
    let first = write(&url, "one", "{}");
    assert_eq!(first.0, 200);
    drop(child);
    let (_child, url) = start();
    assert_eq!(write(&url, "one", "{}"), first);
    assert_eq!(write(&url, "one", "[42]").0, 409);
    assert_eq!(write(&url, "two", "{}").0, 412);
    let get = ureq::get(&format!("{url}/stock"))
        .set("Authorization", &auth)
        .call()
        .unwrap();
    assert_eq!(get.header("ETag"), Some("\"2\""));
    assert!(get.into_string().unwrap().contains("\"value\":0"));
}

#[test]
fn warehouse_lifecycle() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("orders");
    let db = file.to_str().unwrap();
    let p = "integration/general/orders.ebo";
    run(
        &["db", "commit", db, "0", "integration/general/warehouse.ebo"],
        true,
    );
    let change = |f| {
        run(
            &["db", "write", db, "head", p, f, r#"{"unit":"kit2"}"#],
            true,
        )
    };
    assert!(change("fulfill").contains("reservation required"));
    assert!(change("reserve").contains("reserved"));
    assert!(change("reserve").contains("unavailable"));
    assert!(change("fulfill").contains("shipped"));
    assert!(change("release").contains("already shipped"));
    let trace = run(&["db", "replay", db, "1", "head", p, "stock"], true);
    assert_eq!(trace.lines().count(), 3);
    assert!(trace.lines().last().unwrap().contains("\"shipped\":1"));
    assert!(run(&["db", "show", db, "3"], true).contains("urn:dispatch:sources"));
}

#[test]
fn warehouse_refusals() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("orders");
    let db = file.to_str().unwrap();
    let p = "integration/general/orders.ebo";
    run(
        &["db", "commit", db, "0", "integration/general/warehouse.ebo"],
        true,
    );
    let write = |rev, f, input, ok| run(&["db", "write", db, rev, p, f, input], ok);
    for f in ["reserve", "release", "fulfill"] {
        for input in [r#"{"unit":"nope"}"#, r#"{"unit":3}"#] {
            assert!(write("1", f, input, true).contains("unknown unit"));
        }
    }
    let unit = r#"{"unit":"kit2"}"#;
    write("1", "reserve", unit, true);
    assert!(write("2", "reserve", unit, true).contains("unavailable"));
    write("2", "release", unit, true);
    // Revision 2 would refuse, but the unit is available again at revision 3.
    assert!(write("2", "reserve", unit, false).contains("stale revision"));
    assert!(write("3", "reserve", unit, true).contains("reserved"));
}

#[test]
#[ignore = "loopback warehouse service"]
fn warehouse_http() {
    use std::{io::Write, net::TcpStream, time::Duration};
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("orders");
    let db = file.to_str().unwrap();
    let token = d.path().join("key");
    std::fs::write(&token, "x".repeat(32)).unwrap();
    run(
        &["db", "commit", db, "0", "integration/general/warehouse.ebo"],
        true,
    );
    let (_child, url) = serve(db, "integration/general/orders.ebo", &token);
    let auth = format!("Bearer {}", "x".repeat(32));
    let host = url.strip_prefix("http://").unwrap();
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(10))
        .build();

    // Bodies above 1 KiB are not buffered by the HTTP library. One client may
    // write and stalls, the other is rejected with its body still unsent.
    let _stalled: Vec<_> = [auth.as_str(), "Bearer wrong"]
        .into_iter()
        .map(|auth| {
            let mut socket = TcpStream::connect(host).unwrap();
            write!(
                socket,
                "POST /reserve HTTP/1.1\r\nHost: {host}\r\nAuthorization: {auth}\r\n\
                 If-Match: \"1\"\r\nIdempotency-Key: stalled\r\n\
                 Content-Type: application/json\r\nContent-Length: 4096\r\n\r\n{{"
            )
            .unwrap();
            socket
        })
        .collect();
    std::thread::sleep(Duration::from_millis(300));

    let stock = agent
        .get(&format!("{url}/stock"))
        .set("Authorization", &auth)
        .call()
        .unwrap();
    assert_eq!(stock.header("ETag"), Some("\"1\""));
    let post = |f: &str, rev: u64, key: &str, unit: &str| match agent
        .post(&format!("{url}/{f}"))
        .set("Authorization", &auth)
        .set("If-Match", &format!("\"{rev}\""))
        .set("Idempotency-Key", key)
        .set("Content-Type", "application/json")
        .send_string(&format!(r#"{{"unit":"{unit}"}}"#))
    {
        Ok(r) => (r.status(), r.into_string().unwrap()),
        Err(ureq::Error::Status(code, r)) => (code, r.into_string().unwrap()),
        Err(e) => panic!("{e}"),
    };
    let unknown = post("reserve", 1, "a", "nope");
    assert_eq!(unknown.0, 200);
    assert!(unknown.1.contains("unknown unit"));
    let first = post("reserve", 1, "b", "kit2");
    assert_eq!(first.0, 200);
    assert!(post("reserve", 2, "c", "kit2").1.contains("unavailable"));
    assert_eq!(post("release", 2, "d", "kit2").0, 200);
    assert_eq!(post("reserve", 2, "e", "kit2").0, 412);
    // A saved receipt still answers a retry against its original revision.
    assert_eq!(post("reserve", 1, "b", "kit2"), first);
    assert_eq!(post("reserve", 1, "a", "nope"), unknown);
    assert_eq!(post("reserve", 1, "a", "kit2").0, 409);
    drop(_child);
    let other = d.path().join("other.db");
    run(
        &[
            "db",
            "commit",
            other.to_str().unwrap(),
            "0",
            "integration/general/warehouse.ebo",
        ],
        true,
    );
    let roles = serde_json::json!([{"database":"other.db","name":"reader","token":"x".repeat(32),"routes":["GET /stock"]},{"name":"writer","token":"y".repeat(32),"routes":["POST /reserve"]}]);
    std::fs::write(&token, format!("ebo-access-v1\n{roles}")).unwrap();
    let (_server, url) = serve(db, "integration/general/orders.ebo", &token);
    let req = agent
        .post(&format!("{url}/reserve"))
        .set("Authorization", &auth);
    assert!(matches!(req.call(), Err(ureq::Error::Status(403, _))));
    assert_eq!(
        agent
            .get(&format!("{url}/stock"))
            .set("Authorization", &auth)
            .call()
            .unwrap()
            .header("ETag"),
        Some("\"1\"")
    );
    assert!(
        agent
            .get(&format!("{url}/stock"))
            .set("Authorization", &auth)
            .call()
            .is_ok()
    );
}

#[test]
fn partition_decisions() {
    let dir = tempfile::tempdir().unwrap();
    let name = dir.path().join("db");
    let db = name.to_str().unwrap();
    let p = "integration/general/reservations.ebo";
    run(
        &["db", "commit", db, "0", "integration/general/stock.ebo"],
        true,
    );
    let patch = dir.path().join("other.ebo");
    std::fs::write(&patch, "<urn:x> <urn:p> 1.").unwrap();
    run(
        &["db", "patch", db, "1", "-", patch.to_str().unwrap()],
        true,
    );
    let call =
        |op: &str, key: &str, fun: &str, ok| run(&["db", op, db, "1", "s", key, p, fun, "{}"], ok);
    assert!(call("slice", "<urn:stock:unit>", "available", true).contains("\"matched\":2"));
    assert!(
        run(
            &[
                "db",
                "decide",
                db,
                "head",
                "p",
                "<http://www.w3.org/1999/02/22-rdf-syntax-ns#type>",
                p,
                "reserve",
                "{}"
            ],
            false
        )
        .contains("outside")
    );
    assert!(call("decide", "<urn:stock:unit>", "reserve", true).contains("\"revision\":3"));
    assert!(call("decide", "<urn:stock:unit>", "reserve", false).contains("stale index slice"));
    assert!(call("decide", "<urn:stock:factory>", "reserve", true).contains("false"));
}

#[test]
fn follow_resume() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("db");
    let db = file.to_str().unwrap();
    let p = "integration/general/reservations.ebo";
    run(
        &["db", "commit", db, "0", "integration/general/stock.ebo"],
        true,
    );
    run(&["db", "write", db, "1", p, "reserve", "{}"], true);
    let follow = |start: &str| {
        run(
            &["db", "follow", db, start, "3", "10", p, "monitor", "0"],
            true,
        )
    };
    let all = follow("1");
    assert_eq!(all.lines().count(), 2);
    assert_eq!(all.lines().last(), follow("2").lines().next());
    assert!(all.contains(r#""state":1"#));
}

#[test]
fn resident_blocks() {
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("db");
    let db = file.to_str().unwrap();
    run(
        &["db", "commit", db, "0", "integration/general/stock.ebo"],
        true,
    );
    for policy in ["vm", "checked"] {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ebo"))
            .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
            .args([
                "db",
                "session",
                db,
                "integration/general/reservations.ebo",
                policy,
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(
                br#"["1","shortfall",4]
["head","shortfall",6]
"#,
            )
            .unwrap();
        let o = child.wait_with_output().unwrap();
        assert!(o.status.success());
        let rows: Vec<serde_json::Value> = std::str::from_utf8(&o.stdout)
            .unwrap()
            .lines()
            .map(|s| serde_json::from_str(s).unwrap())
            .collect();
        assert_eq!(rows[0]["value"], 3);
        assert_eq!(rows[1]["value"], 5);
        assert_eq!(rows[1]["checked"], policy == "checked");
        assert_eq!(rows[1]["newBlocks"], 0);
    }
}

#[test]
fn tiled_shared_axis() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("tiles.ebo");
    let keys = (1..=257)
        .map(|n| format!("::o{n}"))
        .collect::<Vec<_>>()
        .join(",");
    let src = include_str!("../../../integration/general/dispatch.ebo")
        .replace("[::o1, ::o2, ::o3]", &format!("[{keys}]"))
        .replace("o3 {", "o257 {");
    std::fs::write(&file, src).unwrap();
    let result = run(
        &[
            "device",
            "compute",
            file.to_str().unwrap(),
            "totals",
            "[true]",
            "cpu",
        ],
        true,
    );
    let j: serde_json::Value = serde_json::from_str(&result).unwrap();
    assert_eq!(j["tiles"], 4);
    assert_eq!(j["value"], serde_json::json!({"items":[3,1],"kinds":[2,1]}));
}

#[test]
fn supply() {
    assert_eq!(
        run(
            &["apply", "integration/general/supply.ebo", "report", "[]"],
            true
        ),
        "14"
    );
}

#[test]
fn partition_restore() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("db");
    let db = path.to_str().unwrap();
    run(
        &["db", "commit", db, "0", "integration/general/stock.ebo"],
        true,
    );
    let other = "integration/general/other.ebo";
    run(&["db", "patch", db, "1", "-", other], true);
    let slice = |ok| {
        run(
            &[
                "db",
                "slice",
                db,
                "1",
                "s",
                "<urn:stock:other>",
                "integration/general/reservations.ebo",
                "occupied",
                "{}",
            ],
            ok,
        )
    };
    assert!(slice(false).contains("stale"));
    run(&["db", "patch", db, "2", other, "-"], true);
    assert!(slice(true).contains(r#""matched":0"#));
}

#[test]
fn mailboxes() {
    let exec = |n| {
        run(
            &[
                "app",
                "actors",
                "integration/general/supply.ebo",
                "quote",
                n,
                "integration/general/mail.json",
            ],
            true,
        )
    };
    let one = exec("1");
    assert_eq!(one, exec("3"));
    assert!(one.contains("[28,17,42]"));
}

#[test]
fn native_scalar() {
    let dir = tempfile::tempdir().unwrap();
    for (file, expected) in [
        ("integration/general/native.ebo", "14"),
        ("examples/logic/scalar.ebo", "true"),
    ] {
        let path = dir.path().join(expected);
        let result = run(&["device", "native", file, path.to_str().unwrap()], true);
        assert!(result.contains("verified"));
        assert_eq!(
            Command::new(&path).output().unwrap().stdout,
            format!("{expected}\n").as_bytes()
        );
    }
}

#[test]
fn native_function_takes_inputs() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("score");
    let args = [
        "device",
        "native",
        "examples/math/score.ebo",
        path.to_str().unwrap(),
        "score",
    ];
    let receipt: serde_json::Value = serde_json::from_str(&run(&args, true)).unwrap();
    assert_eq!(receipt["compared"]["rows"], 512);
    assert!(run(&args, false).contains("File exists"));
    let one = |args: &[&str]| Command::new(&path).args(args).output().unwrap();
    let out = one(&["0.8", "3", "1", "true"]);
    assert_eq!(out.stdout, b"0.6264512254107879\n");
    for bad in [&["0.8", "3", "1"][..], &["inf", "3", "1", "true"]] {
        let out = one(bad);
        assert!(!out.status.success() && out.stdout.is_empty());
    }
}

#[test]
fn hot_functions_run_as_machine_code() {
    use std::io::Write;
    let receipt = run(
        &[
            "device",
            "jit",
            "examples/math/score.ebo",
            "score",
            "--check",
        ],
        true,
    );
    let receipt: serde_json::Value = serde_json::from_str(&receipt).unwrap();
    assert_eq!(receipt["compared"]["rows"], 512);

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("cube.ebo");
    std::fs::write(
        &file,
        "{ Int } = std::prelude.\ncube(n: Int): Int = n * n * n.\ncubes(xs) = [cube(x) for x in xs].\n",
    )
    .unwrap();
    let file = file.to_str().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .args(["device", "jit", file, "cube"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"3\n9223372036854775807\nx\n")
        .unwrap();
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    let lines = text.lines().collect::<Vec<_>>();
    assert_eq!(
        lines[..2],
        [
            "27",
            "784637716923335095224261902710254454442933591094742482943"
        ]
    );
    assert!(lines[2].starts_with("error n must be Int"));
    let report = String::from_utf8(out.stderr).unwrap();
    assert!(report.contains(r#""nativeRows":1"#) && report.contains(r#""vmRows":1"#));

    let numbers = serde_json::json!([(0..40).collect::<Vec<_>>()]).to_string();
    let hybrid = run(&["inspect", "vm", file, "cubes", &numbers, "--jit"], true);
    assert!(hybrid.contains(r#""compiled":["cube(Int)"]"#) && hybrid.contains("59319"));
}

#[test]
fn gpu_refuses_what_a_shader_cannot_compute_exactly() {
    for flags in [&[][..], &["--webgpu"]] {
        let mut args = vec!["device", "gpu", "examples/math/score.ebo", "score"];
        args.extend(flags);
        assert!(run(&args, false).contains("no Float64"));
    }
}

#[test]
fn run_uses_machine_code_without_changing_the_report() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("hot.ebo");
    std::fs::write(
        &file,
        "{ Int } = std::prelude.
{ arange } = std::nn.
double(x: Int): Int = x * 2.
poly(x) = x * x * x - 3 * x + 7.
wide(x) = x * x * x * x * x * x * x * x * x * x * x * x.
a = [double(i) for i in arange(40)].
b = [poly(i) for i in arange(40)].
c = [wide(i * 1000) for i in arange(40)].
",
    )
    .unwrap();
    let file = file.to_str().unwrap();
    // Every check line stays, and rows beyond 64 bits stay exact.
    let fast = run(&["run", file], true);
    assert_eq!(fast, run(&["run", "--reference", file], true));
    assert!(fast.contains("double = 30 · established as Int"));

    let report = run(&["device", "coverage", "examples/math"], true);
    let report: serde_json::Value = serde_json::from_str(&report).unwrap();
    assert!(report["compileAsWritten"].as_u64().unwrap() >= 7);
    assert!(report["compileForSomeScalarTypes"].as_u64() >= report["compileAsWritten"].as_u64());
}

#[test]
fn program_packaged_as_one_executable() {
    use std::io::Write;
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("app");
    let args = [
        "package",
        "build",
        "examples/math/score.ebo",
        path.to_str().unwrap(),
        "--executable",
    ];
    run(&args, true);
    assert!(run(&args, false).contains("File exists"));
    // It runs away from the checkout, without the sources.
    let start = |args: &[&str]| {
        Command::new(&path)
            .current_dir(dir.path())
            .args(args)
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped())
            .spawn()
            .unwrap()
    };
    let one = |args: &[&str]| start(args).wait_with_output().unwrap();
    assert_eq!(
        one(&["score", "[0.8,3,1,true]"]).stdout,
        b"0.6264512254107879\n"
    );
    assert!(
        String::from_utf8(one(&[]).stdout)
            .unwrap()
            .contains("score(match, days")
    );
    assert!(!one(&["missing", "[]"]).status.success());

    let mut child = start(&["score", "-", "--report"]);
    let mut input = child.stdin.take().unwrap();
    for _ in 0..40 {
        writeln!(input, "[0.8,3,1,true]").unwrap();
    }
    writeln!(input, "[1]").unwrap();
    drop(input);
    let out = child.wait_with_output().unwrap();
    assert!(!out.status.success());
    let text = String::from_utf8(out.stdout).unwrap();
    let lines = text.lines().collect::<Vec<_>>();
    assert_eq!(lines.len(), 41);
    assert!(lines[..40].iter().all(|l| *l == "0.6264512254107879"));
    assert!(lines[40].contains("takes 4 arguments"));
    let report = String::from_utf8(out.stderr).unwrap();
    assert!(report.contains(r#""nativeCalls":25"#), "{report}");
}

/// Publishing compares values and failures with the virtual machine, so each
/// receipt here also states that both agree on every row.
#[test]
fn native_functions_agree_with_the_virtual_machine() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("cases.ebo");
    std::fs::write(
        &file,
        "...std::prelude.
...std::math.
w = 0.1 + 0.2.
g: Float64 = exp(Float64(1)) * 2.
sq(x) = x * x.
lazy(a: Float64): Float64 = { t = u * a. u = a + 1. unused = 1 / (a - a). u / t }.
gates(a: Float64, b: Bool): Bool = a > 0 & (b | 1 / a < 0.5) | !b.
whole(a: Int, b: Int): Int = a * b * a - max(a, 3) ^ 3 + -b.
power(a: Float64, n: Int): Float64 = a ^ n + log(a) * g.
mixed(a: Float64, n: Int): Float64 = a * if(n > 3, 0.25, 0) + sq(a) + sq(3) + n * 2 + w.
arms(a: Float64): Float64 = if { a > 1 => a; a < 0 => 0 - a; else => Float64(0) }.
fraction(a: Int): Rational = a / 2.
kinds(a: Float64): Float64 = if(a > 1, a, 1).
loop(a: Float64): Float64 = loop(a).
decimal(a: Int): Float64 = 0.5 * a.
open(a) = a.
items(a: Float64): Float64 = [a][0].
",
    )
    .unwrap();
    let file = file.to_str().unwrap();
    let dir = &dir;
    let compile = &|name: &str, ok| {
        let path = dir.path().join(name);
        run(
            &["device", "native", file, path.to_str().unwrap(), name],
            ok,
        )
    };
    std::thread::scope(|scope| {
        for name in ["lazy", "gates", "whole", "power", "mixed", "arms"] {
            scope.spawn(move || {
                let receipt: serde_json::Value =
                    serde_json::from_str(&compile(name, true)).unwrap();
                let compared = &receipt["compared"];
                let outside = compared["outsideNativeIntegers"].as_u64().unwrap();
                assert_eq!(outside > 0, name == "whole", "{name}");
                assert!(compared["sameValue"].as_u64().unwrap() > 300, "{name}");
                let errors = compared["sameError"].as_u64().unwrap();
                assert_eq!(errors > 0, name != "whole" && name != "arms", "{name}");
            });
        }
    });
    let out = Command::new(dir.path().join("whole"))
        .args(["9223372036854775807", "9223372036854775807"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8(out.stderr).unwrap().contains("[C002]"));

    // The same functions built without rustc. Whole numbers beyond the
    // machine's are answered exactly by the virtual machine instead.
    for name in ["lazy", "gates", "whole", "power", "mixed", "arms"] {
        let path = dir.path().join(format!("{name}-cranelift"));
        let args = ["device", "native", file, path.to_str().unwrap(), name];
        let receipt = run(&[&args[..], &["--backend", "cranelift"]].concat(), true);
        let receipt: serde_json::Value = serde_json::from_str(&receipt).unwrap();
        assert_eq!(receipt["backend"], "cranelift");
        assert_eq!(receipt["compared"]["outsideNativeIntegers"], 0, "{name}");
        if name == "whole" {
            let out = Command::new(&path)
                .args(["9223372036854775807", "9223372036854775807"])
                .output()
                .unwrap();
            assert!(out.status.success(), "{out:?}");
        }
        std::fs::remove_file(path).unwrap();
    }
    for (name, reason) in [
        ("fraction", "exact fraction"),
        ("kinds", "different types"),
        ("loop", "recursive"),
        ("decimal", "exact decimal"),
        ("open", "annotation"),
        ("items", "not a scalar"),
        ("missing", "no function named"),
    ] {
        assert!(compile(name, false).contains(reason), "{name}");
        assert!(!dir.path().join(name).exists());
    }
}

#[test]
fn persistent_compute() {
    let out = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
        .args([
            "device",
            "compute",
            "integration/general/dispatch.ebo",
            "totals",
            "-",
            "cpu",
        ])
        .stdin(std::fs::File::open("../../integration/general/products.jsonl").unwrap())
        .output()
        .unwrap();
    assert!(out.status.success());
    let rows: Vec<serde_json::Value> = std::str::from_utf8(&out.stdout)
        .unwrap()
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[0]["value"], rows[2]["value"]);
    assert_eq!(rows[1]["value"], serde_json::json!([2, 1]));
    assert_eq!(rows[2]["blocks"], 0);
    assert_eq!(rows[2]["contractions"], 2);
}

#[test]
fn shipment_outbox() {
    let d = tempfile::tempdir().unwrap();
    let path = d.path().join("db");
    let db = path.to_str().unwrap();
    run(
        &["db", "commit", db, "0", "integration/general/warehouse.ebo"],
        true,
    );
    let step = |op: &str, f: &str| {
        run(
            &[
                "db",
                op,
                db,
                "head",
                "integration/general/orders.ebo",
                f,
                r#"{"unit":"kit2"}"#,
            ],
            true,
        )
    };
    assert!(step("write", "acknowledge").contains("no pending"));
    step("write", "reserve");
    step("write", "fulfill");
    let queued = step("read", "pending");
    assert!(queued.contains("kit2"));
    assert_eq!(queued, step("read", "pending"));
    assert!(step("write", "acknowledge").contains("acknowledged"));
    assert!(step("read", "pending").contains("[]"));
    assert!(step("write", "acknowledge").contains("no pending"));
}

#[test]
fn split_divides_text_and_substream_derives_streams() {
    let dir = std::env::temp_dir().join(format!("ebo-names-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("names.ebo");
    let path = file.to_str().unwrap();
    std::fs::write(
        &file,
        "...std::prelude. ...std::text. ...std::random. ...std::tensor::prelude.
         parts = split(lower(\"A B\"), \" \").
         key = random(7).
         result = [join(parts, \"-\"), substream(key, 1) == substream(key, 1), substream(key, 1) == substream(key, 2)].",
    )
    .unwrap();
    assert_eq!(
        run(&["run", "--checked", "--select", "result", path], true),
        r#"result = ["a-b", true, false]"#
    );
    std::fs::write(&file, "x = std::text::split(\"a\", \"\").").unwrap();
    run(&["run", path], false);
    for old in [
        "text::splitText",
        "math::least",
        "nn::cat",
        "tensor::lower",
        "encoding::utf8",
    ] {
        std::fs::write(&file, format!("f = std::{old}.")).unwrap();
        run(&["run", path], false);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn min_mirrors_max_and_count_measures_lists_and_tensors() {
    let dir = std::env::temp_dir().join(format!("ebo-min-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("numbers.ebo");
    let path = file.to_str().unwrap();
    let eval = |source: &str, ok: bool| {
        std::fs::write(
            &file,
            format!("...std::prelude. ...std::nn::prelude. ...std::diff. {source}"),
        )
        .unwrap();
        run(&["run", "--checked", "--select", "r", path], ok)
    };
    assert_eq!(
        eval(
            "r = [min([3, -1, 2]), min(4, 7), max(4, 7), min(1/2, 0.25), min(Float64(2), 3), min([Float64(2), 1])].",
            true
        ),
        r#"r = [-1, 4, 7, 0.25, 2.0, 1.0]"#
    );
    assert_eq!(
        eval(
            "r = [count([1, 1]), count(Float32[[1, 2, 3], [4, 5, 6]]), toList(gradient(x => sum(x * count(x)), Float64[1, 2]))].",
            true
        ),
        "r = [2, 2, [2.0, 2.0]]"
    );
    assert_eq!(
        eval(
            "r = [gradient(x => min(x, 3), 2.0), gradient(x => min(x, 3), 4.0)].",
            true
        ),
        "r = [1.0, 0.0]"
    );
    assert!(
        eval("r = gradient(x => min(x, 0), 0.0).", false).contains("min has different derivative")
    );
    assert!(eval("r = min([]).", false).contains("min of an empty list"));
    assert!(eval("r = std::discovery::size([1, 2]).", false).contains("size"));
    for old in ["length", "fold"] {
        eval(&format!("r = std::prelude::{old}."), false);
    }
    assert_eq!(
        eval("step(s, i) = s + i. r = iterate(0, 4, step).", true),
        "r = 6"
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn json_keeps_exact_numbers_and_null() {
    let dir = std::env::temp_dir().join(format!("ebo-json-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("json.ebo");
    let path = file.to_str().unwrap();
    let eval = |source: &str, ok: bool| {
        std::fs::write(&file, format!("...std::prelude. ...std::json. {source}")).unwrap();
        run(&["run", "--checked", "--select", "r", path], ok)
    };
    let text = |json: &str| serde_json::to_string(json).unwrap();
    // Text that is already in canonical form comes back unchanged.
    for json in [
        "null",
        "[]",
        "{}",
        "[1.1,-0.05,-0.0,2.0,2,9223372036854775808,-9223372036854775809]",
        r#"{"a":[{"b":null},"x,]}\"\\\n é"],"c":{"d":true,"e":false}}"#,
        "0.1000000000000000055511151231257827",
    ] {
        let source = format!("r = toJson(parseJson({0})) == {0}.", text(json));
        assert_eq!(eval(&source, true), "r = true", "{json}");
    }
    let spaced = text(" { \"a\" : [ 1.10 , 25e-1, 1E2 ] , \"b\" : -0 } ");
    assert_eq!(
        eval(&format!("r = toJson(parseJson({spaced}))."), true),
        r#"r = "{\"a\":[1.1,2.5,100.0],\"b\":0}""#
    );
    // Sums stay exact, and null equals only itself.
    let sum = text("[0.1,0.2]");
    let offer = text(r#"{"price":null}"#);
    assert_eq!(
        eval(
            &format!(
                "n = parseJson({sum}). price = parseJson({offer})::price. \
                 r = [n[0] + n[1] == 0.3, isNull(price), price == null(), isNull(0), isNull(\"\")]."
            ),
            true
        ),
        "r = [true, true, true, false, false]"
    );
    assert!(eval(&format!("r = parseJson({offer})::cost."), false).contains("cost"));
    for (json, message) in [
        (r#"{"id":1,"id":2}"#, "repeats the key"),
        (r#"[{"a":1,"\u0061":2}]"#, "repeats the key"),
        ("01", "invalid number"),
        ("[1,]", "expected value"),
        ("1 2", "trailing characters"),
        ("NaN", "expected"),
        ("1e999999", "exponent is too large"),
        (&"[".repeat(200), "EOF"),
        (
            &format!("{}{}", "[".repeat(200), "]".repeat(200)),
            "nested too deeply",
        ),
    ] {
        let shown = eval(&format!("r = parseJson({}).", text(json)), false);
        assert!(shown.contains(message), "{json}: {shown}");
    }
    assert!(eval("r = toJson(1/3).", false).contains("no finite decimal form"));
    assert!(eval("r = toJson(x => x).", false).contains("function has no JSON form"));
    std::fs::remove_dir_all(dir).unwrap();
}

/// Answer one request with the sample offers and return the request line.
fn shop() -> (String, std::thread::JoinHandle<String>) {
    use std::io::{BufRead, BufReader, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}/offers", listener.local_addr().unwrap());
    let reply = std::fs::read_to_string("../../integration/openapi/offers.json").unwrap();
    let served = std::thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        let mut lines = BufReader::new(stream.try_clone().unwrap()).lines();
        let first = lines.next().unwrap().unwrap();
        while !lines.next().unwrap().unwrap().is_empty() {}
        write!(
            stream,
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
            reply.len()
        )
        .unwrap();
        first
    });
    (address, served)
}

#[test]
fn openapi_operation_reads_the_same_offers_as_rdf() {
    // The package sources are supplied by the same offline registry as the CLI.
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path();
    let registry = std::env::var_os("EBO_REGISTRY")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("../../../ebo-registry/registry")
        })
        .canonicalize()
        .expect("set EBO_REGISTRY to the standalone Ebo registry");
    for (entry, suite) in [
        ("packages/openapi/lib.ebo", "packages/openapi/tests.ebo"),
        ("integration/openapi/tests.ebo", "integration/openapi/tests.ebo"),
    ] {
        run(
            &[
                "package",
                "fetch",
                "--locked",
                "--offline",
                "--registry",
                registry.to_str().unwrap(),
                entry,
            ],
            true,
        );
        let tests = run(&["test", suite], true);
        assert!(tests.contains("ok test_"), "{tests}");
    }
    let log = dir.join("log.jsonl");
    let log = log.to_str().unwrap();
    let program = "integration/openapi/main.ebo";
    let contract = "integration/openapi/shop.json";
    let planned = "https://parts.example/v1/shops/tbilisi/offers?limit=50";
    let (address, served) = shop();
    let io = |shop: &str, rest: &[&str], ok: bool| {
        run(&[&["app", "io", program, shop], rest].concat(), ok)
    };
    let read = ["--grant", "Read", "contract", contract];
    let live = io(
        "\"tbilisi\"",
        &[
            &read[..],
            &["--grant", "Get", planned, &address, "--record", log],
        ]
        .concat(),
        true,
    );
    assert_eq!(served.join().unwrap(), "GET /offers HTTP/1.1");
    let last = live.lines().last().unwrap();
    let mut done: serde_json::Value = serde_json::from_str(last).unwrap();
    let obs = done["result"]
        .as_object_mut()
        .unwrap()
        .remove("observation")
        .unwrap();
    assert!(
        obs["ontology"]
            .as_str()
            .unwrap()
            .starts_with("urn:ebo:openapi:")
    );
    assert_eq!(obs["provenance"]["url"], planned);
    assert_eq!(obs["provenance"]["status"], 200);
    assert_eq!(obs["coverage"], "SingleResponse");
    assert_eq!(obs["mapping"], "urn:shop:offer-mapping:v1");
    assert_eq!(obs["unmapped"], serde_json::json!(["weight"]));
    assert_eq!(
        done["result"],
        serde_json::json!({
            "tag": "Done",
            "source": planned,
            "inStock": [{"offer": "kit", "amount": 20.5, "currency": "EUR"}],
            "sameAsRdf": true
        })
    );
    // The server has gone, so the replay can only use the recorded reply.
    assert_eq!(io("\"tbilisi\"", &["--replay", log], true), live);
    // A planned address without a grant stops before any connection.
    assert!(io("\"batumi\"", &read, false).contains("grant mismatch"));
    let refused = io("\"../admin\"", &read, true);
    assert!(refused.contains("shop: unsupported characters"));
    let changed = dir.join("shop.json");
    let text = std::fs::read_to_string(format!("../../{contract}")).unwrap();
    std::fs::write(&changed, text.replace("EUR", "GBP")).unwrap();
    let edited = ["--grant", "Read", "contract", changed.to_str().unwrap()];
    assert!(io("\"tbilisi\"", &edited, true).contains("the contract changed"));
}

#[test]
fn host_results_keep_numbers_exact_or_refuse() {
    let dir = std::env::temp_dir().join(format!("ebo-host-json-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("host.ebo");
    let path = file.to_str().unwrap();
    std::fs::write(
        &file,
        "...std::prelude. ...std::rdf::prelude. :: = <urn:p:>. \
         pub read(text) = std::json::parseJson(text). \
         pub echo(x) = x. \
         data = snapshot(graph { a { price 0.10; size 9223372036854775808 }. }, complete: true). \
         pub sum() = std::rdf::unique(data[::a]::price) + 0.2 == 0.3. \
         pub next() = std::rdf::unique(data[::a]::size) + 1.",
    )
    .unwrap();
    let read = |json: &str, ok: bool| {
        let args = serde_json::to_string(&[json]).unwrap();
        run(&["apply", path, "read", &args], ok)
    };
    assert_eq!(
        read("[1.10,-0.05,null,18446744073709551615]", true),
        "[1.1,-0.05,null,18446744073709551615]"
    );
    assert!(read("12345678901234567.89", false).contains("needs more digits"));
    assert_eq!(run(&["apply", path, "echo", "[null]"], true), "null");
    assert!(run(&["apply", path, "echo", "[0.1]"], false).contains("parseJson"));
    assert_eq!(run(&["apply", path, "sum", "[]"], true), "true");
    assert_eq!(
        run(&["apply", path, "next", "[]"], true),
        "9223372036854775809"
    );
    std::fs::remove_dir_all(dir).unwrap();
}
