//! `httpRequest` reaches the network only with `--allow-net`.
use std::process::Command;

#[test]
fn requests_need_the_flag_and_carry_everything() {
    let server = tiny_http::Server::http("127.0.0.1:0").unwrap();
    let url = format!("http://{}/a", server.server_addr().to_ip().unwrap());
    let serving = std::thread::spawn(move || {
        let mut request = server.recv().unwrap();
        let mut body = String::new();
        request.as_reader().read_to_string(&mut body).unwrap();
        let sent = request.headers().iter().find(|h| h.field.equiv("x-mark"));
        let said = format!(
            "{} {} {body} {}",
            request.method(),
            request.url(),
            sent.unwrap().value
        );
        let answer = tiny_http::Response::from_string(said).with_status_code(404);
        request.respond(answer).unwrap();
    });
    let dir = tempfile::tempdir().unwrap();
    let program = dir.path().join("main.ebo");
    std::fs::write(
        &program,
        format!(
            "...std::prelude.\n{{ httpRequest }} = std::http.\n{{ fromUtf8 }} = std::encoding.\n\
             r = httpRequest(\"POST\", \"{url}\", [[\"x-mark\", \"m\"]], \"hi\").\n\
             result = [r::status, fromUtf8(r::body)].\n"
        ),
    )
    .unwrap();
    let run = |flags: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_ebo"))
            .args(["run", "--select", "result"])
            .args(flags)
            .arg(&program)
            .env("NO_PROXY", "127.0.0.1")
            .env("no_proxy", "127.0.0.1")
            .output()
            .unwrap();
        String::from_utf8([out.stdout, out.stderr].concat()).unwrap()
    };
    let refused = run(&[]);
    assert!(refused.contains("--allow-net"), "{refused}");
    assert_eq!(run(&["--allow-net"]), "result = [404, \"POST /a hi m\"]\n");
    serving.join().unwrap();
}
