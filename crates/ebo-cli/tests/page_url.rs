use ebo_modules::content_id;
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command, time::Duration};

const APP: &str = "pub request(input) = input. pub resume(state, reply) = reply.";

fn request(url: &str) -> Value {
    json!({"kind":"Page", "key":"home", "expectedUrl":url, "selector":"head > title", "state":0})
}

fn run(dir: &Path, request: &Value, args: &[&str], success: bool) -> String {
    fs::write(dir.join("page.ebo"), APP).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .current_dir(dir)
        .args(["app", "io", "page.ebo", &request.to_string()])
        .args(args)
        .output()
        .unwrap();
    assert_eq!(out.status.success(), success, "{out:?}");
    if success {
        String::from_utf8(out.stdout).unwrap()
    } else {
        String::from_utf8(out.stderr).unwrap()
    }
}

#[test]
fn replay_checks_the_page_url_even_with_a_recomputed_digest() {
    let dir = tempfile::tempdir().unwrap();
    let check = |expected: &str, value: Value, ok| {
        let req = request(expected);
        let line = json!({
            "program":[content_id(APP.as_bytes())], "request":req, "ordinal":0, "eof":false,
            "digest":content_id(value.to_string().as_bytes()), "value":value
        });
        fs::write(dir.path().join("log"), format!("{line}\n")).unwrap();
        run(dir.path(), &req, &["--replay", "log"], ok)
    };
    let url = "https://one.test/";
    let page = |u: &str| json!({"effectiveUrl":u, "texts":["Acme"]});
    let output = check(url, page(url), true);
    let row: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(row["result"]["effectiveUrl"], url);
    assert_eq!(row["result"]["value"], json!(["Acme"]));
    assert!(check(url, page("https://other.test/"), false).contains("Page URL mismatch"));
    check(url, page("https://one.test/other"), false);
    check(url, json!(["Acme"]), false);
    check(url, json!({"effectiveUrl":url,"texts":[false]}), false);
    for malformed in [
        "not a URL",
        "file:///tmp/x",
        "https://u@one.test/",
        "https://one.test/#hidden",
        "https://one.test/?",
        "https://one.test/../",
    ] {
        check(malformed, page(malformed), false);
    }
}

#[test]
#[ignore = "opens a loopback HTTP listener"]
fn page_binds_the_transport_url_and_refuses_redirects() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let url = format!("http://{}/home?lang=en", server.server_addr());
    let req = request(&url);
    let grant = ["--grant", "Page", "home", &url];
    let wrong = request("https://other.test/");
    assert!(run(d, &wrong, &grant, false).contains("Page URL mismatch"));
    assert!(server.try_recv().unwrap().is_none());

    let worker = std::thread::spawn(move || {
        for status in [200, 302] {
            let r = server
                .recv_timeout(Duration::from_secs(30))
                .unwrap()
                .unwrap();
            assert_eq!(r.url(), "/home?lang=en");
            let body = r#"<head><base href="https://other.test/"><title>Acme</title></head>"#;
            let response = tiny_http::Response::from_string(body)
                .with_status_code(status)
                .with_header(
                    tiny_http::Header::from_bytes("Content-Location", "https://other.test/")
                        .unwrap(),
                )
                .with_header(tiny_http::Header::from_bytes("Location", "/redirected").unwrap());
            r.respond(response).unwrap();
        }
        assert!(
            server
                .recv_timeout(Duration::from_millis(250))
                .unwrap()
                .is_none()
        );
    });
    let args = ["--grant", "Page", "home", &url, "--record", "log"];
    let output = run(d, &req, &args, true);
    let row: Value = serde_json::from_str(&output).unwrap();
    let log: Value = serde_json::from_str(&fs::read_to_string(d.join("log")).unwrap()).unwrap();
    assert_eq!(log["value"], json!({"effectiveUrl":url,"texts":["Acme"]}));
    assert_eq!(
        row["result"],
        json!({"effectiveUrl":url, "value":["Acme"], "ordinal":0, "digest":content_id(log["value"].to_string().as_bytes())})
    );
    assert!(run(d, &req, &grant, false).contains("expected HTTP 200"));
    worker.join().unwrap();
    assert_eq!(run(d, &req, &["--replay", "log"], true), output);
}
