//! Exercise the shipping executable with raw loopback clients.
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

const BIN: &str = env!("CARGO_BIN_EXE_ebo-http");
const WAIT: Duration = Duration::from_secs(10);
const HELLO: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: 16\r\nConnection: close\r\n\r\nHello from Ebo!\n";
const HEALTH: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: 3\r\nConnection: close\r\n\r\nok\n";
const GET: &[u8] = b"GET / HTTP/1.1\r\nHost: localhost\r\n\r\n";

struct Server {
    child: Child,
    address: SocketAddr,
}

impl Server {
    fn start(connections: usize) -> Self {
        Self::mode(connections, false)
    }
    fn mode(connections: usize, asynchronous: bool) -> Self {
        Self::flags(connections, if asynchronous { &["--async"] } else { &[] })
    }

    fn flags(connections: usize, flags: &[&str]) -> Self {
        let mut child = Command::new(BIN)
            .args(flags)
            .arg("0")
            .arg(connections.to_string())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut first = String::new();
        BufReader::new(child.stdout.take().unwrap())
            .read_line(&mut first)
            .unwrap();
        let address: SocketAddr = first.trim().parse().expect("server startup");
        assert_eq!(address.ip().to_string(), "127.0.0.1");
        Self { child, address }
    }

    fn connect(&self) -> TcpStream {
        let stream = TcpStream::connect_timeout(&self.address, WAIT).unwrap();
        stream.set_read_timeout(Some(WAIT)).unwrap();
        stream.set_write_timeout(Some(WAIT)).unwrap();
        stream
    }

    fn response(&self, bytes: &[u8]) -> Vec<u8> {
        let mut stream = self.connect();
        stream.write_all(bytes).unwrap();
        read_to_close(stream)
    }

    fn finished(mut self) {
        assert!(self.child.wait().unwrap().success());
        assert!(TcpStream::connect_timeout(&self.address, WAIT).is_err());
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        if matches!(self.child.try_wait(), Ok(None)) {
            let _ = self.child.kill();
            let _ = self.child.wait();
        }
    }
}

fn read_to_close(mut stream: TcpStream) -> Vec<u8> {
    let mut data = vec![];
    stream.read_to_end(&mut data).unwrap();
    data
}

#[test]
fn fragmented_request_and_exact_response_bytes() {
    let server = Server::start(6);
    let mut stream = server.connect();
    stream.set_nodelay(true).unwrap();
    for part in [
        "GE",
        "T / HTTP/1.1\r",
        "\nHo",
        "st: localhost:8080\r\n",
        "cOnTent-LENGTH:\t0\r\n\r",
    ] {
        stream.write_all(part.as_bytes()).unwrap();
        std::thread::sleep(Duration::from_millis(20));
    }
    stream
        .set_read_timeout(Some(Duration::from_millis(100)))
        .unwrap();
    let error = stream.read(&mut [0]).unwrap_err();
    assert!(matches!(
        error.kind(),
        std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
    ));
    stream.set_read_timeout(Some(WAIT)).unwrap();
    stream.write_all(b"\n").unwrap();
    assert_eq!(read_to_close(stream), HELLO);
    assert_eq!(
        server.response(b"GET /health HTTP/1.1\r\nhOsT: 127.0.0.1\r\n\r\n"),
        HEALTH
    );
    assert_eq!(
        server.response(b"HEAD /health HTTP/1.1\r\nHost: test\r\n\r\n"),
        &HEALTH[..HEALTH.len() - 3]
    );
    assert_eq!(server.response(b"GET /missing HTTP/1.1\r\nHost: test\r\n\r\n"),
        b"HTTP/1.1 404 Not Found\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: 14\r\nConnection: close\r\n\r\n404 Not Found\n");
    assert_eq!(server.response(b"POST / HTTP/1.1\r\nHost: test\r\n\r\n"),
        b"HTTP/1.1 405 Method Not Allowed\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: 23\r\nAllow: GET, HEAD\r\nConnection: close\r\n\r\n405 Method Not Allowed\n");
    assert_eq!(server.response(b"HEAD / HTTP/1.1\r\n\r\n"),
        b"HTTP/1.1 400 Bad Request\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: 16\r\nConnection: close\r\n\r\n");
    server.finished();
}

#[test]
fn rejects_malformed_requests_and_unsupported_framing() {
    let invalid: &[&[u8]] = &[
        b"GET / HTTP/1.0\r\nHost: test\r\n\r\n",
        b"GET  / HTTP/1.1\r\nHost: test\r\n\r\n",
        b"GET / HTTP/1.1\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost:\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost: test\r\nhost: test\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost: test:99999\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost: te st\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost: test\r\nNoColon\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost: test\r\n folded\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost: test\r\nBad : field\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost: test\r\nContent-Length: 12\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost: test\r\nContent-Length: 0\r\ncontent-length: 0\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost: test\r\nContent-Length: +0\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost: test\r\nTransfer-Encoding: chunked\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost: test\r\nTransfer-Encoding: chunked\r\nContent-length: 0\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost: test\r\nExpect: 100-continue\r\n\r\n",
        b"GET / HTTP/1.1\nHost: test\n\n",
        b"GET / HTTP/1.1\rXHost: test\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost: te\0st\r\n\r\n",
        b"GET / HTTP/1.1\r\nHost: \xff\r\n\r\n",
    ];
    let server = Server::start(invalid.len());
    for request in invalid {
        let reply = server.response(request);
        assert!(
            reply.starts_with(b"HTTP/1.1 400 Bad Request\r\n"),
            "{request:?} gave {reply:?}"
        );
    }
    server.finished();
}

#[test]
fn boundary_sizes_and_field_count() {
    let server = Server::start(6);
    let mut max = b"GET / HTTP/1.1\r\nHost: test\r\nX: ".to_vec();
    max.resize(4092, b'a');
    max.extend_from_slice(b"\r\n\r\n");
    assert_eq!(server.response(&max), HELLO);
    let limit = b"HTTP/1.1 431 Request Header Fields Too Large\r\n";
    for size in [4096, 4097, 16384] {
        assert!(server.response(&vec![b'a'; size]).starts_with(limit));
    }
    for (n, expected) in [(31, HELLO), (32, limit)] {
        let request = format!(
            "GET / HTTP/1.1\r\nHost: test\r\n{}\r\n",
            "X: a\r\n".repeat(n)
        );
        assert!(server.response(request.as_bytes()).starts_with(expected));
    }
    server.finished();
}

#[test]
fn eof_timeout_and_isolated_connection_state() {
    let server = Server::start(5);
    drop(server.connect());
    let mut disconnect = server.connect();
    disconnect.write_all(b"GET /unfinished").unwrap();
    drop(disconnect);
    let mut partial = server.connect();
    partial.write_all(b"GET / HTTP/1.1\r\n").unwrap();
    partial.shutdown(Shutdown::Write).unwrap();
    assert!(read_to_close(partial).starts_with(b"HTTP/1.1 400 Bad Request\r\n"));
    assert!(
        server
            .response(b"G")
            .starts_with(b"HTTP/1.1 408 Request Timeout\r\n")
    );
    assert_eq!(server.response(GET), HELLO);
    server.finished();
}

#[test]
fn reject_nonlocal_or_unbounded_invocations() {
    for args in [
        ["0.0.0.0:8080", "1"],
        ["65536", "1"],
        ["0", "0"],
        ["0", "65"],
    ] {
        let out = Command::new(BIN).args(args).output().unwrap();
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("usage: ebo-http"));
    }
}

#[test]
fn stalled_peer_cannot_block_later_requests() {
    let server = Server::mode(5, true);
    let mut first = server.connect();
    first.write_all(&GET[..10]).unwrap();
    let mut second = server.connect();
    second
        .set_read_timeout(Some(Duration::from_secs(2)))
        .unwrap();
    second.write_all(GET).unwrap();
    assert_eq!(read_to_close(second), HELLO);
    first.write_all(&GET[10..]).unwrap();
    assert_eq!(read_to_close(first), HELLO);
    let mut stalled = server.connect();
    stalled.write_all(b"G").unwrap();
    drop(server.connect());
    assert_eq!(server.response(GET), HELLO);
    assert!(read_to_close(stalled).starts_with(b"HTTP/1.1 408 "));
    server.finished();
}

#[test]
fn recycle_bounded_slots_with_delayed_readers() {
    let server = Server::mode(18, true);
    let mut readers = Vec::new();
    for _ in 0..16 {
        let mut s = server.connect();
        s.write_all(GET).unwrap();
        readers.push(s);
    }
    assert!(
        server
            .response(b"GET /bad HTTP/1.1\r\nHost: x\r\n\r\n")
            .starts_with(b"HTTP/1.1 404 ")
    );
    assert_eq!(server.response(GET), HELLO);
    for reader in readers {
        assert_eq!(read_to_close(reader), HELLO)
    }
    server.finished();
}

#[test]
fn compute_routes_require_explicit_async_grant() {
    let out = Command::new(BIN)
        .args(["--metal", "0", "1"])
        .output()
        .unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("usage: ebo-http"));
    for asynchronous in [false, true] {
        let server = Server::mode(1, asynchronous);
        assert!(
            server
                .response(b"GET /depot/a HTTP/1.1\r\nHost: localhost\r\n\r\n")
                .starts_with(b"HTTP/1.1 404 ")
        );
        server.finished();
    }
    let server = Server::flags(2, &["--async", "--metal"]);
    let rejected = server.response(b"GET /depot/bad HTTP/1.1\r\nHost: localhost\r\n\r\n");
    assert!(rejected.starts_with(b"HTTP/1.1 400 "));
    assert!(rejected.ends_with(br#"{"error":"unknown depot"}"#));
    assert_eq!(
        server.response(b"GET /health HTTP/1.1\r\nHost: localhost\r\n\r\n"),
        HEALTH
    );
    server.finished();
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "requires real Metal hardware and loopback TCP"]
fn metal_http_binary_matches_direct_rdf() {
    let server = Server::flags(3, &["--async", "--metal"]);
    let mut a_length = 0;
    for depot in ["a", "b"] {
        let mut stream = server.connect();
        stream
            .set_read_timeout(Some(Duration::from_secs(20)))
            .unwrap();
        stream
            .write_all(format!("GET /depot/{depot} HTTP/1.1\r\nHost: localhost\r\n\r\n").as_bytes())
            .unwrap();
        let wire = String::from_utf8(read_to_close(stream)).unwrap();
        let (header, body) = wire.split_once("\r\n\r\n").unwrap();
        assert!(
            header.starts_with("HTTP/1.1 200 OK\r\nContent-Type: application/json"),
            "{wire}"
        );
        if depot == "a" {
            a_length = body.len();
        }
        let input = serde_json::json!([depot]).to_string();
        let result = Command::new(env!("CARGO_BIN_EXE_ebo"))
            .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../.."))
            .args(["apply", "integration/http/depot.ebo", "reference", &input])
            .output()
            .unwrap();
        assert!(result.status.success(), "{:?}", result.stderr);
        let reference: serde_json::Value = serde_json::from_slice(&result.stdout).unwrap();
        eprintln!("{body}");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(body).unwrap(),
            serde_json::json!({"checked":true,"contractions":2,"device":"metal","result":reference,"tiles":2})
        );
    }
    let head = server.response(b"HEAD /depot/a HTTP/1.1\r\nHost: localhost\r\n\r\n");
    let header = std::str::from_utf8(&head).unwrap();
    assert!(header.starts_with("HTTP/1.1 200 "));
    assert!(header.contains(&format!("Content-Length: {a_length}\r\n")));
    assert!(header.ends_with("\r\n\r\n"));
    server.finished();
}
