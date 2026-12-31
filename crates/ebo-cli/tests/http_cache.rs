//! Exercise the actual grant queue and Redis across separate CLI processes.
//! Uses an ephemeral Unix socket. No shared Redis keys or provider secrets.
#![cfg(unix)]

use serde_json::{Value, json};
use std::{
    fs,
    process::{Child, Command, Stdio},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

struct Redis(Child);

impl Drop for Redis {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
#[ignore = "requires redis-server and a loopback listener"]
fn granted_redis_response_cache() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let socket = root.join("test.sock");
    let url = format!("redis+unix://{}", socket.display());
    let redis = Redis(
        Command::new("redis-server")
            .current_dir(root)
            .args([
                "--port",
                "0",
                "--unixsocket",
                "test.sock",
                "--unixsocketperm",
                "700",
                "--save",
                "",
                "--appendonly",
                "no",
            ])
            .stdout(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let client = redis::Client::open(url.as_str()).unwrap();
    let until = Instant::now() + Duration::from_secs(5);
    let mut connection = loop {
        if let Ok(c) = client.get_connection() {
            break c;
        }
        assert!(Instant::now() < until, "test redis-server did not start");
        std::thread::sleep(Duration::from_millis(10));
    };

    let server = Arc::new(tiny_http::Server::http("127.0.0.1:0").unwrap());
    let endpoint = format!("http://{}/test", server.server_addr().to_ip().unwrap());
    let calls = Arc::new(AtomicUsize::new(0));
    let worker = {
        let server = server.clone();
        let calls = calls.clone();
        std::thread::spawn(move || {
            while let Ok(request) = server.recv() {
                calls.fetch_add(1, Ordering::SeqCst);
                let reply = tiny_http::Response::from_string("private reply").with_header(
                    tiny_http::Header::from_bytes("Content-Type", "application/json").unwrap(),
                );
                request.respond(reply).unwrap();
            }
        })
    };
    let id = "a".repeat(64);
    let grant = json!({
        "method": "POST", "url": endpoint, "requestId": id, "headers": [],
        "bodySha256": ebo_binary::digest(b"payload"),
        "credentials":[{"kind":"bearer","name":"authorization","env":"EBO_AUTH_TEST"}],
        "responseCache":{"kind":"redis-v1","scope":"b".repeat(64),"maxBytes":1024}
    });
    let marker = |g: &Value| match g.get("responseCache") {
        Some(p) => format!(
            "{id}/{}/{}/{}",
            p["kind"].as_str().unwrap(),
            p["scope"].as_str().unwrap(),
            p["maxBytes"]
        ),
        None => id.clone(),
    };
    let dispatch = |g: &Value, secret: &str, enabled: &str, check: &str, mark: &str| {
        fs::write(root.join("grant.json"), json!([g]).to_string()).unwrap();
        let source = format!(
            r#"...std::prelude.
{{ httpRequest, cacheResponse }} = std::http.
r = httpRequest("POST", "{endpoint}", [["ebo-request-id","{mark}"]], "payload").
status = [h[1] for h in r::headers if h[0] == "ebo-cache-status"].
result = if(count(status) == 0, "ordinary",
    if(status[0] == "pending",
        cacheResponse("{id}", std::encoding::sha256(r::body), {check}), status[0])).
"#
        );
        fs::write(root.join("main.ebo"), source).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_ebo"))
            .current_dir(root)
            .args([
                "run",
                "--http-grants",
                "grant.json",
                "--json",
                "--select",
                "result",
                "main.ebo",
            ])
            .env("EBO_AUTH_TEST", secret)
            .env("EBO_LLM_REDIS_URL", &url)
            .env("EBO_LLM_CACHE", enabled)
            .env("EBO_LLM_CACHE_TTL_SECONDS", "600")
            .env("NO_PROXY", "127.0.0.1")
            .env("no_proxy", "127.0.0.1")
            .output()
            .unwrap();
        if !output.status.success() {
            return String::from_utf8([output.stderr, output.stdout].concat()).unwrap();
        }
        let v: Value = serde_json::from_slice(&output.stdout).unwrap();
        v["values"]["result"].as_str().unwrap().to_owned()
    };
    let run = |g: &Value, secret: &str, enabled: &str, check: &str| {
        dispatch(g, secret, enabled, check, &marker(g))
    };
    let start = |g: &Value| run(g, "credential", "on", "true");
    assert_eq!(run(&grant, "credential", "on", "false"), "rejected");
    assert_eq!(start(&grant), "miss");
    assert_eq!(start(&grant), "hit");
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    let keys: Vec<String> = redis::cmd("KEYS")
        .arg("ebo:llm:v1:*")
        .query(&mut connection)
        .unwrap();
    assert_eq!(keys.len(), 1);
    let key = &keys[0];
    let ttl: i64 = redis::cmd("TTL").arg(key).query(&mut connection).unwrap();
    assert!((1..=600).contains(&ttl));
    let bytes: Vec<u8> = redis::cmd("GET").arg(key).query(&mut connection).unwrap();
    for token in ["private reply", "credential", "payload"] {
        assert!(!key.contains(token) && !String::from_utf8_lossy(&bytes).contains(token));
    }
    assert!(run(&grant, "", "on", "true").contains("host credential"));
    let mut wrong = grant.clone();
    wrong["bodySha256"] = json!("c".repeat(64));
    assert!(start(&wrong).contains("does not match"));
    assert_eq!(calls.load(Ordering::SeqCst), 2);
    assert_eq!(run(&grant, "credential", "off", "true"), "bypass");
    assert_eq!(run(&grant, "different", "on", "true"), "miss");
    let mut other = grant.clone();
    other["responseCache"]["scope"] = json!("d".repeat(64));
    // Old grants, different independent reads and per-call opt-outs cannot
    // silently replay the warm entry, even for byte-identical HTTP requests.
    assert!(dispatch(&grant, "credential", "on", "true", &id).contains("does not match"));
    assert!(
        dispatch(&grant, "credential", "on", "true", &marker(&other)).contains("does not match")
    );
    assert_eq!(start(&other), "miss");
    assert_eq!(start(&other), "hit");
    redis::cmd("SET")
        .arg(key)
        .arg("forged")
        .query::<()>(&mut connection)
        .unwrap();
    assert_eq!(start(&grant), "miss");
    assert_eq!(start(&grant), "hit");
    let mut ordinary = grant.clone();
    ordinary.as_object_mut().unwrap().remove("responseCache");
    assert!(
        dispatch(&ordinary, "credential", "on", "true", &marker(&grant)).contains("does not match")
    );
    assert_eq!(start(&ordinary), "ordinary");
    drop(redis);
    assert_eq!(start(&grant), "unavailable");
    assert_eq!(calls.load(Ordering::SeqCst), 8);
    server.unblock();
    worker.join().unwrap();
}
