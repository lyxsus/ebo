use serde_json::{Value, json};
use std::{
    io::Write,
    process::{Command, Stdio},
};

const COUNTER: &str = include_str!("../../../integration/live/count.ebo");

fn run(entry: &str, input: &str) -> Vec<Value> {
    let limited = "pub once = live::start(react, changes, (state: 0, maxEvents: 1)).";
    execute(&format!("{COUNTER}\n{limited}"), entry, input)
}

fn execute(source: &str, entry: &str, input: &str) -> Vec<Value> {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("count.ebo");
    std::fs::write(&file, source).unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .arg("live")
        .arg(file)
        .arg(entry)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn malformed_frames_do_not_consume_the_next_edit_or_advance_the_cursor() {
    let mut input = "x".repeat(1 << 20);
    input.push_str("\n[]\n{\"base\":0,\"unknown\":1}\n{\"base\":0,\"cancel\":true}\n");
    let triple = "<urn:a> <urn:tasks:tag> 1 .";
    input.push_str(&json!({"base":0,"add":triple}).to_string());
    input.push('\n');
    // EOF after a complete last object without a newline is also clean.
    input.push_str(&json!({"base":1,"remove":triple}).to_string());
    let replies = run("counter", &input);
    assert_eq!(replies.len(), 7);
    assert_eq!(replies[0], json!({"status":"ready","revision":0}));
    assert!(replies[1]["error"].as_str().unwrap().contains("1 MiB"));
    for reply in &replies[1..5] {
        assert_eq!(reply["status"], "error");
        assert_eq!(reply["revision"], 0);
    }
    assert_eq!(
        replies[5],
        json!({"status":"accepted","revision":1,"output":1})
    );
    assert_eq!(
        replies[6],
        json!({"status":"accepted","revision":2,"output":0})
    );
}

#[test]
fn event_limit_stops_after_the_first_delivery_even_with_more_input_buffered() {
    let replies = run(
        "once",
        concat!(
            "{\"base\":0}\n",
            "{\"base\":1,\"add\":\"<urn:a> <urn:tasks:tag> 1 .\"}\n",
            "{\"cancel\":true}\n",
        ),
    );
    assert_eq!(
        replies,
        vec![
            json!({"status":"ready","revision":0}),
            json!({"status":"idle","revision":1}),
            json!({"status":"accepted","revision":2,"output":1,"exhausted":true}),
        ]
    );
}

#[test]
fn keyed_subscription_matches_the_portable_m45_transcript() {
    use ebo_modules::{Program, Source};
    use ebo_runtime::{
        program::live::Process,
        reactive::{Error, Receipt},
    };

    // The same declaration must work with either host admission policy.
    // Neither the Ebo source nor the CLI transcript carries a delivery ID.
    const PROGRAM: &str = include_str!("../../../integration/live/keyed.ebo");
    const INPUT: &str = include_str!("../../../integration/live/keyed-input.jsonl");
    let expected: Vec<Value> = include_str!("../../../integration/live/keyed-output.jsonl")
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let actual = execute(PROGRAM, "owners", INPUT);
    assert_eq!(actual, expected);

    let program = Program::link(Source::new("keyed.ebo", PROGRAM), |_, _| panic!()).unwrap();
    let analysis = ebo_runtime::static_check::analyze(&program);
    assert!(analysis.diagnostics.is_empty());
    let kind = |name: &str| {
        analysis
            .kinds()
            .find_map(|(id, ty)| (program.binding(id).key() == name).then_some(ty))
    };
    assert_eq!(kind("changes"), Some("LiveSubscription"));
    assert_eq!(kind("owners"), Some("LiveProcess"));

    let mut deny = |_: &str, _: &str| panic!("unexpected read");
    let mut owner = Process::open_acknowledged(&program, "owners", &mut deny).unwrap();
    let (initial, snapshot) = owner.pending_delivery().unwrap();
    assert_eq!(snapshot, &actual[0]["output"]);
    assert_eq!(owner.acknowledge(&initial).unwrap(), Receipt::Accepted(0));
    assert_eq!(actual.len(), INPUT.lines().count() + 1);
    for (line, reply) in INPUT.lines().zip(&actual[1..]) {
        let edit: Value = serde_json::from_str(line).unwrap();
        let revision = reply["revision"].as_u64().unwrap();
        match reply["status"].as_str().unwrap() {
            "running" => assert_eq!(json!(owner.stages().collect::<Vec<_>>()), reply["stages"]),
            "cancelled" => owner.cancel(),
            status => {
                let result = owner.apply(
                    edit["base"].as_u64().unwrap(),
                    edit["add"].as_str().unwrap_or(""),
                    edit["remove"].as_str().unwrap_or(""),
                );
                match status {
                    "accepted" => {
                        assert_eq!(result.unwrap().as_ref(), reply.get("output"));
                        let (id, output) = owner.pending_delivery().unwrap();
                        assert_eq!(output, &reply["output"]);
                        assert_eq!(id.revision(), revision);
                        assert!(matches!(
                            owner.acknowledge(&initial),
                            Err(Error::StaleAttempt)
                        ));
                        assert_eq!(owner.acknowledge(&id).unwrap(), Receipt::Accepted(revision));
                    }
                    "idle" => assert_eq!(result.unwrap(), None),
                    "error" => {
                        assert_eq!(reply["resnapshot"], true);
                        assert!(result.unwrap_err().contains("stale feed revision"));
                    }
                    _ => panic!("unexpected status {status}"),
                }
            }
        }
        assert_eq!(owner.revision(), revision);
        assert!(owner.pending_delivery().is_none());
    }
}
