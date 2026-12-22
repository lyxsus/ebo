#![allow(dead_code)]
mod common;
use common::{example, put, success};
use ebo_binary::{Archive, Scalar, Tensor};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    io::{BufRead, BufReader, Write},
    path::Path,
    process::{Child, ChildStdout, Command, Stdio},
};

/// Use real pipes. Buffered output or a missing acknowledgement would
/// make an interactive host unable to decide what to supply next.
struct Host {
    child: Child,
    replies: BufReader<ChildStdout>,
}
impl Host {
    fn open(root: &Path, flags: &[&str]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ebo"))
            .current_dir(root)
            .args(["app", "session", "serve", "--offline", "main.ebo", "answer"])
            .args(flags)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let replies = BufReader::new(child.stdout.take().unwrap());
        Self { child, replies }
    }
    fn send(&mut self, cmd: Value) -> Value {
        self.raw(&cmd.to_string())
    }
    fn raw(&mut self, line: &str) -> Value {
        let input = self.child.stdin.as_mut().unwrap();
        writeln!(input, "{line}").unwrap();
        input.flush().unwrap();
        let mut line = String::new();
        assert!(self.replies.read_line(&mut line).unwrap() > 0);
        serde_json::from_str(&line).unwrap()
    }
    fn ok(&mut self, cmd: Value) -> Value {
        let v = self.send(cmd);
        assert_eq!(v["ok"], true, "{v}");
        v
    }
    fn rejected(&mut self, cmd: Value, why: &str) {
        rejected(&self.send(cmd), why);
    }
    fn state(&mut self, op: &str, session: &str) -> Value {
        self.ok(json!({"op":op,"session":session}))
    }
    fn checkpoint(&mut self, name: &str) -> Value {
        self.state("checkpoint", name)["checkpoint"].take()
    }
    fn end(mut self) {
        drop(self.child.stdin.take());
        assert!(self.child.wait().unwrap().success());
    }
}
fn rejected(v: &Value, why: &str) {
    assert_eq!(v["ok"], false, "{v}");
    assert!(
        v["error"].as_str().unwrap().contains(why),
        "expected {why} in {v}"
    );
}
fn respond(v: &Value, value: Value) -> Value {
    json!({"op":"reply","session":v["session"],"id":v["pending"]["id"],"channel":v["pending"]["channel"],"value":value})
}
fn restore(cp: &Value) -> Value {
    json!({"op":"restore","session":cp["session"],"checkpoint":cp})
}
fn cold(root: &Path, args: &[&str]) -> Value {
    let out = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .current_dir(root)
        .args(["app", "session"])
        .args(args)
        .output()
        .unwrap();
    serde_json::from_str(&success(out)).unwrap()
}

#[test]
fn live_cold_and_restored_transcripts_match_at_every_request() {
    let root = tempfile::tempdir().unwrap();
    let d = root.path();
    put(
        d,
        "main.ebo",
        &fs::read_to_string(example("training/session.ebo")).unwrap(),
    );
    let mut h = Host::open(
        d,
        &["--permit", "camera", "--permit", "human", "--capacity", "1"],
    );
    let start = h.state("start", "x");
    let initial = h.checkpoint("x");
    assert_eq!(
        initial,
        cold(d, &["start", "main.ebo", "answer", "x", "first"])
    );
    let image = respond(&start, json!([1.5, 2.]));
    h.rejected(respond(&start, json!([0, 1, 2])), "shape");
    let mut wrong = image.clone();
    wrong["channel"] = json!("human");
    h.rejected(wrong, "denied");
    assert_eq!(h.state("inspect", "x"), start);
    let second = h.ok(image.clone());
    assert_eq!(second["pending"]["payload"], 3.5);
    assert_eq!(h.ok(image), second);
    h.rejected(respond(&start, json!([0, 1])), "conflicting");
    let cp = h.checkpoint("x");
    put(
        d,
        "image",
        &json!({"id":start["pending"]["id"],"value":[1.5,2.]}).to_string(),
    );
    assert_eq!(
        cp,
        cold(
            d,
            &[
                "resume", "main.ebo", "first", "image", "mid", "--permit", "camera"
            ]
        )
    );
    h.state("close", "x");
    let mut tampered = cp.clone();
    tampered["receipts"][0]["value"] = json!([3.5, 0]);
    h.rejected(restore(&tampered), "integrity");
    let mut mismatch = restore(&cp);
    mismatch["session"] = json!("another");
    h.rejected(mismatch, "session");
    assert_eq!(h.ok(restore(&cp)), second);
    let reply = respond(&second, json!(4));
    let done = h.ok(reply.clone());
    assert_eq!(done["result"], json!([3.5, 4, 4]));
    assert_eq!(h.ok(reply), done);
    h.rejected(respond(&second, json!(3)), "conflicting");
    let final_state = h.checkpoint("x");
    put(
        d,
        "human",
        &json!({"id":second["pending"]["id"],"value":4}).to_string(),
    );
    assert_eq!(
        final_state,
        cold(
            d,
            &[
                "resume", "main.ebo", "mid", "human", "end", "--permit", "human"
            ]
        )
    );
    h.end();
    // Stored history restores without granting a new observation.
    let mut next = Host::open(d, &[]);
    assert_eq!(next.ok(restore(&final_state)), done);
    next.state("close", "x");
    let second = next.ok(restore(&cp));
    next.rejected(respond(&second, json!(4)), "denied");
    assert_eq!(next.checkpoint("x"), cp);
    next.end();
}

#[test]
fn typed_batch_interleaves_without_crossing_histories_or_authority() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    put(
        d,
        "main.ebo",
        r#"
    next(s,i)=s+observe("move", Int, [i,s]).
    answer=iterate(0,3,next).
    "#,
    );
    let mut h = Host::open(d, &["--capacity", "2", "--permit", "move"]);
    rejected(&h.raw("{"), "EOF");
    rejected(&h.send(json!([])), "256");
    rejected(
        &h.send(json!(vec![json!({"op":"start","session":"a"}); 257])),
        "256",
    );
    let open=h.send(json!([
        {"op":"start","session":"a"}, {"op":"start","session":"b"},
        {"op":"start","session":"a"}, {"op":"start","session":"c"}, {"op":"start","session":"x","permit":"more"}
    ]));
    rejected(&open[2], "already open");
    rejected(&open[3], "capacity");
    rejected(&open[4], "unknown field");
    let mut a = open[0].clone();
    let mut b = open[1].clone();
    assert_ne!(a["worker"], b["worker"]);
    let mut cross = respond(&b, json!(10));
    cross["session"] = json!("a");
    h.rejected(cross, "stale");
    for i in 0..3 {
        assert_eq!(a["pending"]["payload"], json!([i, i]), "{a}");
        assert_eq!(b["pending"]["payload"], json!([i, -2 * i]), "{b}");
        let next = h.send(json!([
            respond(&b, json!(-2)),
            respond(&a, json!(true)),
            respond(&a, json!(1))
        ]));
        rejected(&next[1], "expected Int");
        b = next[0].clone();
        a = next[2].clone();
    }
    assert_eq!(a["result"], 3);
    assert_eq!(b["result"], -6);
    h.state("close", "a");
    let c = h.state("start", "c");
    assert_eq!(c["worker"], a["worker"]);
    assert_eq!(c["pending"]["payload"], json!([0, 0]));
    h.rejected(json!({"op":"inspect","session":"a"}), "unknown");
    // EOF must wake both a blocked observation and a completed worker.
    h.end();
}

#[test]
fn live_bindings_are_stable_but_restore_checks_datasets_and_source() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    put(d, "main.ebo", r#"m=import("./dep.ebo"). answer=m::ask()."#);
    let original = r#":: = <urn:t:>. g=snapshot(load("g.ttl")). n=count(match(g,pattern(?x){?x p v.})). ask()=observe("read",Int,n)+n."#;
    put(d, "dep.ebo", original);
    put(d, "g.ttl", "<urn:t:a> <urn:t:p> <urn:t:v> .");
    let mut host = Host::open(d, &["--permit", "read"]);
    let first = host.state("start", "a");
    assert_eq!(first["pending"]["payload"], 1);
    let pin = host.checkpoint("a");
    put(d, "g.ttl", "<urn:t:b> <urn:t:p> <urn:t:v> .");
    put(d, "dep.ebo", "ask()=0.");
    assert_eq!(host.ok(respond(&first, json!(8)))["result"], 9);
    host.state("close", "a");
    host.rejected(restore(&pin), "stale");
    // Even a newly spawned lane takes its linked sources from the startup snapshot.
    host.state("start", "b");
    assert_eq!(host.state("start", "c")["pending"]["channel"], "read");
    host.end();
    let mut other = Host::open(d, &[]);
    other.rejected(restore(&pin), "program");
    other.end();
}
fn archive(d: &Path, offset: f64) {
    let tensor = |v| {
        Tensor::from_values("BFloat16".parse().unwrap(), vec![1, 1], &[Scalar::Float(v)]).unwrap()
    };
    let codes = Tensor::new("UInt32".parse().unwrap(), vec![1, 8], vec![0x21; 32].into()).unwrap();
    let file = Archive::encode(
        &BTreeMap::from([
            ("w".into(), codes),
            ("s".into(), tensor(-0.5)),
            ("b".into(), tensor(offset)),
        ]),
        BTreeMap::new(),
    )
    .unwrap();
    fs::write(d.join("data.safetensors"), file.as_slice()).unwrap();
}
fn packed_trajectory(device: &str) {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    archive(d, 1.);
    put(
        d,
        "main.ebo",
        r#"
        file=import("./data.safetensors").
        w=quantizedWeight(file::w,file::s,offsets:file::b,groupSize:64).
        input:Float32[64]=map(i=>1,arange(64)).
        step(s,i)=s+observe("delta",Float32,linear(input,w)[0]+s).
        answer=iterate(0,3,step).
    "#,
    );
    let mut h = Host::open(
        d,
        &["--permit", "delta", "--device", device, "--capacity", "1"],
    );
    let mut v = h.state("start", "a");
    let mut cp = Value::Null;
    for i in 0..3 {
        assert_eq!(v["pending"]["payload"], json!(16. + (i as f64)), "{v}");
        assert_eq!(v["work"]["packedProducts"], i + 1);
        let key = if device == "metal" {
            "metalProducts"
        } else {
            "cpuProducts"
        };
        assert_eq!(v["work"][key], i + 1);
        assert_eq!(v["work"]["packedUploads"], usize::from(device == "metal"));
        assert_eq!(v["work"]["handles"]["created"], 1);
        assert_eq!(v["work"]["handles"]["reused"], 0);
        assert_eq!(h.state("inspect", "a"), v);
        if i == 1 {
            cp = h.checkpoint("a");
        }
        v = h.ok(respond(&v, json!(1.)));
    }
    assert_eq!(v["result"], 3.);
    assert_eq!(v["work"]["packedProducts"], 3);
    h.state("close", "a");
    let mut restored = h.ok(restore(&cp));
    assert_eq!(restored["work"]["packedProducts"], 2);
    for _ in 0..2 {
        restored = h.ok(respond(&restored, json!(1.)));
    }
    assert_eq!(restored["result"], v["result"]);
    h.state("close", "a");
    archive(d, 5.);
    let b = h.state("start", "other");
    assert_eq!(b["pending"]["payload"], 16.);
    assert_eq!(b["work"]["packedProducts"], 1);
    assert_eq!(b["work"]["packedUploads"], 0);
    assert_eq!(b["work"]["handles"]["resident"], 1);
    assert_eq!(b["work"]["handles"]["reservedBytes"], 48);
    assert_eq!(b["work"]["handles"]["created"], 1);
    assert_eq!(b["work"]["handles"]["reused"], 2);
    h.end();
    archive(d, 1.);
    if device == "metal" {
        let mut cpu = Host::open(d, &[]);
        cpu.rejected(restore(&cp), "profile");
        cpu.end();
    }
    archive(d, 3.);
    let mut next = Host::open(d, &["--device", device]);
    next.rejected(restore(&cp), "program");
    assert_eq!(next.state("start", "c")["pending"]["payload"], 144.);
    next.end();
}
#[test]
fn archive_handles_live_across_fresh_sessions_but_calls_are_not_replayed() {
    packed_trajectory("cpu");
}
#[test]
#[ignore = "requires live Metal"]
fn metal_observations_keep_the_device_profile_and_the_same_handle() {
    packed_trajectory("metal");
}

#[test]
fn a_trajectory_cannot_publish_observed_weights_to_a_later_one() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    archive(d, 1.);
    put(
        d,
        "main.ebo",
        r#"
        file=import("./data.safetensors").
        bias:BFloat16[1,1]=observe("bias").
        w=quantizedWeight(file::w,file::s,offsets:bias,groupSize:64).
        x:Float32[64]=map(i=>1,arange(64)).
        answer=linear(x,w)[0].
    "#,
    );
    let mut h = Host::open(d, &["--permit", "bias"]);
    for (name, bias, y) in [("one", 1., 16.), ("two", -1., -112.)] {
        let req = h.state("start", name);
        let result = h.ok(respond(&req, json!([[bias]])));
        assert_eq!(result["result"], y);
        assert_eq!(result["work"]["handles"]["resident"], 0);
        h.state("close", name);
    }
    h.end();
}
#[test]
fn training_state_survives_observations_and_restore_without_replaying_on_reply() {
    let root = tempfile::tempdir().unwrap();
    let d = root.path();
    put(
        d,
        "main.ebo",
        &fs::read_to_string(example("training/resident.ebo")).unwrap(),
    );
    let mut h = Host::open(d, &["--permit", "labels", "--capacity", "1"]);
    let first = h.state("start", "online");
    assert_eq!(first["work"]["chunks"], 0);
    let labels = json!([0, 0, 0, 0, 0]);
    let second = h.ok(respond(&first, labels.clone()));
    assert_eq!(second["work"]["chunks"], 3);
    let midway = h.checkpoint("online");
    let third = h.ok(respond(&second, json!([1, 0, 1, 0, 1])));
    assert_eq!(third["work"]["chunks"], 6);
    let done = h.ok(respond(&third, labels.clone()));
    assert_eq!(done["work"]["chunks"], 9);
    assert_eq!(done["result"][0], 3);
    assert_ne!(done["result"][1], first["pending"]["payload"]);
    let cp = h.checkpoint("online");
    h.state("close", "online");
    assert_eq!(h.ok(restore(&midway)), second);
    assert_eq!(h.ok(respond(&second, json!([1, 0, 1, 0, 1]))), third);
    assert_eq!(h.ok(respond(&third, labels)), done);
    assert_eq!(h.checkpoint("online"), cp);
    h.end();
}
#[test]
fn batch_replay_cannot_issue_an_observation_even_with_a_live_grant() {
    let root = tempfile::tempdir().unwrap();
    put(
        root.path(),
        "main.ebo",
        r#"
        loss(p,x)=mean(p*x)+observe("bad",Float64).
        answer=batchMean(loss,1,Float64[2,3],chunkSize:1).
    "#,
    );
    let mut h = Host::open(root.path(), &["--permit", "bad", "--capacity", "1"]);
    for name in ["first", "next"] {
        h.rejected(
            json!({"op":"start","session":name}),
            "outside differentiation",
        );
        h.rejected(json!({"op":"inspect","session":name}), "unknown session");
    }
    h.end();
}
#[test]
fn memory_policy_changes_reuse_without_changing_receipts() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    archive(d, 1.);
    put(
        d,
        "main.ebo",
        r#"
        file=import("./data.safetensors").
        w=quantizedWeight(file::w,file::s,offsets:file::b,groupSize:64).
        input:Float32[64]=map(i=>1,arange(64)).
        answer=linear(input,w)[0].
    "#,
    );
    let mut checkpoint = None;
    for limit in ["0", "4"] {
        let mut h = Host::open(d, &["--capacity", "1", "--model-cache-mib", limit]);
        let first = h.state("start", "a");
        let cp = h.checkpoint("a");
        if let Some(prev) = &checkpoint {
            assert_eq!(&cp, prev);
        }
        checkpoint = Some(cp);
        h.state("close", "a");
        let second = h.state("start", "b");
        assert_eq!(first["result"], second["result"]);
        let handles = &second["work"]["handles"];
        assert_eq!(handles["limitBytes"], limit.parse::<usize>().unwrap() << 20);
        assert_eq!(handles["created"], if limit == "0" { 2 } else { 1 });
        assert_eq!(handles["reused"], usize::from(limit != "0"));
        h.end();
    }
}
