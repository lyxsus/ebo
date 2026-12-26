//! The language surface must obey the same ownership rules as the host API.
use ebo_modules::{Program, Source};
use ebo_runtime::{
    program::{Engine, Value, live::Process},
    static_check::analyze,
};
use serde_json::json;

fn linked(text: &str) -> Program {
    Program::link(Source::new("test.ebo", text), |_, _| {
        panic!("unexpected import")
    })
    .unwrap()
}

const SOURCE: &str = r#"
...std::prelude.
...std::rdf::prelude.
live = std::live.
:: = <urn:tasks:>.
data = snapshot(graph {}, incremental: true).
items = pattern(?p, ?v) { ?p tag ?v. }.
sub = live::subscribe(data, items, (initial: false, maxBytes: 4096)).
"#;
const ADD: &str = r#"<urn:a> <urn:tasks:tag> "new" ."#;
const BAD: &str = r#"<urn:a> <urn:tasks:tag> "bad" ."#;

#[test]
fn m45_through_language_preserves_evidence_and_removal() {
    let source = include_str!("../../../integration/platform/m45.ebo").to_owned()
        + r#"
live = std::live.
updates = live::subscribe(start, query, (initial: true, by: ["?person"])).
react(n,e) = (state:n+1, output:(index:n, initial:e::initial, added:count(e::added),
    removed:count(e::removed), evidence:count(e::evidence), lost:e::deletedWitnesses)).
pub job = live::start(react, updates, (state:0, maxEvents:3)).
"#;
    let p = linked(&source);
    let mut deny = |_: &str, _: &str| panic!("unexpected resource");
    let (mut job, first) = Process::open(&p, "job", &mut deny).unwrap();
    assert_eq!(
        first,
        Some(json!({"index":0,"initial":true,"added":2,"removed":0,"evidence":0,"lost":0}))
    );
    let remove = |tag: &str| format!("<urn:tasks:t1> <urn:tasks:tag> <urn:tasks:{tag}> .");
    assert_eq!(
        job.apply(0, "", &remove("urgent")).unwrap(),
        Some(json!({"index":1,"initial":false,"added":0,"removed":0,"evidence":1,"lost":1}))
    );
    assert_eq!(
        job.apply(1, "", &remove("review")).unwrap(),
        Some(json!({"index":2,"initial":false,"added":0,"removed":1,"evidence":0,"lost":1}))
    );
    assert!(job.exhausted());
    assert!(job.apply(2, ADD, "").is_err());
    assert_eq!(job.revision(), 2);
}

#[test]
fn keyed_m45_matches_the_portable_snapshot_and_deltas() {
    let p = linked(include_str!("../../../integration/live/keyed.ebo"));
    let diagnostics = analyze(&p).diagnostics;
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let mut deny = |_: &str, _: &str| panic!("unexpected resource");
    let (mut job, initial) = Process::open(&p, "owners", &mut deny).unwrap();
    let parse = |line: &str| serde_json::from_str::<serde_json::Value>(line).unwrap();
    let mut expected = include_str!("../../../integration/live/keyed-output.jsonl")
        .lines()
        .map(parse);
    assert_eq!(initial.unwrap(), expected.next().unwrap()["output"]);
    let requests = include_str!("../../../integration/live/keyed-input.jsonl")
        .lines()
        .map(parse);
    for request in requests {
        let receipt = expected.next().unwrap();
        match receipt["status"].as_str().unwrap() {
            "running" => assert_eq!(json!(job.stages().collect::<Vec<_>>()), receipt["stages"]),
            "cancelled" => job.cancel(),
            status => {
                let result = job.apply(
                    request["base"].as_u64().unwrap(),
                    request["add"].as_str().unwrap_or(""),
                    request["remove"].as_str().unwrap_or(""),
                );
                match status {
                    "accepted" => assert_eq!(result.unwrap().unwrap(), receipt["output"]),
                    "idle" => assert_eq!(result.unwrap(), None),
                    "error" => assert_eq!(
                        result.unwrap_err(),
                        format!(
                            "{}, current is {}",
                            receipt["error"].as_str().unwrap(),
                            job.revision()
                        )
                    ),
                    _ => panic!("unexpected status {status}"),
                }
            }
        }
        assert_eq!(job.revision(), receipt["revision"].as_u64().unwrap());
    }
    assert!(expected.next().is_none());
}

#[test]
fn stress_entries_agree_on_evidence_and_rejection_in_one_cycle() {
    let p = linked(include_str!("../../../integration/live/stress.ebo"));
    let diagnostics = analyze(&p).diagnostics;
    assert!(diagnostics.is_empty(), "{diagnostics:?}");
    let first = "<urn:t> <urn:tasks:tag> 1 .";
    let second = "<urn:t> <urn:tasks:tag> 2 .";
    for entry in ["job", "pipeline"] {
        let mut deny = |_: &str, _: &str| panic!();
        let (mut job, initial) = Process::open(&p, entry, &mut deny).unwrap();
        assert_eq!(initial, None);
        let rejected = job.apply(0, "<urn:reject> <urn:tasks:tag> 1 .", "");
        assert!(rejected.unwrap_err().contains("rejected by handler"));
        for (base, add, remove, expected) in [
            (0, first, "", Some(json!([1, 0, 1, "urn:t", 1, 0, 0, 1, 0]))),
            (
                1,
                second,
                "",
                Some(json!([2, 1, 2, "urn:t", 0, 0, 1, 1, 0])),
            ),
            (2, "<urn:a> <urn:b> 1 .", "", None),
            (3, "", first, Some(json!([3, 3, 4, "urn:t", 0, 0, 1, 0, 1]))),
            (
                4,
                "",
                second,
                Some(json!([4, 4, 5, "urn:t", 0, 1, 0, 0, 1])),
            ),
        ] {
            assert_eq!(job.apply(base, add, remove).unwrap(), expected);
        }
    }
}

#[test]
fn rejected_proposals_and_malformed_edits_do_not_publish() {
    let p = linked(&format!(
        r#"{SOURCE}
handler(n,event) = require(termInfo(event::added[0][1])::value != "bad",
    (state:n+1,output:[n,event::previous,event::revision,count(event::removed)]),message:"bad receipt").
pub job = live::start(handler, sub, (state:0,maxEvents:2)).
"#
    ));
    let mut deny = |_: &str, _: &str| panic!();
    let (mut job, initial) = Process::open(&p, "job", &mut deny).unwrap();
    assert_eq!(initial, None);
    assert_eq!(job.apply(0, "<urn:s> <urn:noise> 1 .", "").unwrap(), None);
    assert!(job.apply(0, ADD, "").unwrap_err().contains("stale"));
    assert!(job.apply(1, "malformed", "").is_err());
    assert!(job.apply(1, BAD, "").unwrap_err().contains("bad receipt"));
    assert_eq!(job.revision(), 1);
    assert_eq!(job.apply(1, ADD, "").unwrap(), Some(json!([0, 1, 2, 0])));
    assert!(job.apply(2, BAD, ADD).is_err());
    assert_eq!(
        job.apply(2, r#"<urn:a> <urn:tasks:tag> "ok" ."#, ADD)
            .unwrap(),
        Some(json!([1, 2, 3, 1]))
    );
    assert!(job.exhausted());
}

#[test]
fn budgets_and_portability_are_checked_before_delivery() {
    for (proposal, reason) in [
        (r#"(state:"long", output:1)"#, "maxStateBytes"),
        ("(state:10,output:1)", "maxStateBytes"),
        ("(state:0,output:iterate(0,30,twice))", "maxBytes"),
        ("(state:0,output:iterate(0,130,nest))", "nested too deeply"),
        ("(state:0, output:event::added)", "nonportable"),
        ("(state:0, extra:1)", "unknown live option"),
        ("(state:0, output:sub)", "nonportable"),
    ] {
        let p = linked(&format!(
            "{SOURCE} twice(x,i)=[x,x]. nest(x,i)=[x]. handler(n,event) = {proposal}. pub job = live::start(handler,sub,(state:0,maxStateBytes:1))."
        ));
        let mut deny = |_: &str, _: &str| panic!();
        let (mut job, _) = Process::open(&p, "job", &mut deny).unwrap();
        let error = job.apply(0, ADD, "").unwrap_err();
        assert!(error.contains(reason), "{error}");
        assert_eq!(job.revision(), 0);
        job.cancel();
        assert!(job.apply(0, ADD, "").unwrap_err().contains("closed"));
    }
}

#[test]
fn a_process_retains_its_handler_scope_and_can_deliver_an_empty_initial_batch() {
    let p = linked(&format!(
        r#"{SOURCE}
build(offset) = {{
    changes = live::subscribe(data, items, (initial:true)).
    step(n, e) = (state:n+1, output:[offset+n,e::initial,e::previous,count(e::added)]).
    live::start(step, changes, (state:0,maxEvents:2))
}}.
pub job = build(10).
"#
    ));
    let mut deny = |_: &str, _: &str| panic!();
    let (mut job, initial) = Process::open(&p, "job", &mut deny).unwrap();
    assert_eq!(initial, Some(json!([10, true, null, 0])));
    assert_eq!(
        job.apply(0, ADD, "").unwrap(),
        Some(json!([11, false, 0, 1]))
    );
    assert!(job.exhausted());
}

#[test]
fn ordinary_evaluation_never_runs_the_handler() {
    let p = linked(&format!(
        r#"{SOURCE}
handle(s,e) = require(false,s,message:"unexpected activation").
pub job = std::live::start(handle,sub,(state:0,maxEvents:1)).
"#
    ));
    let mut deny = |_: &str, _: &str| panic!();
    let mut engine = Engine::new(&p, &mut deny);
    assert!(matches!(
        engine.select("job").unwrap(),
        Value::LiveProcess(_)
    ));
}

#[test]
fn check_catches_invalid_live_declarations() {
    for (call, code) in [
        ("live::map(unary)", "P001"),
        ("live::map(handler,sub)", "P001"),
        ("live::map(unary,items)", "T001"),
        ("live::map(3,sub)", "T001"),
        ("live::subscribe(data, items)", "P001"),
        (
            "live::subscribe(snapshot(graph {}),items,(initial:true))",
            "J001",
        ),
        ("live::subscribe(data,items,(initial:3))", "T001"),
        ("live::subscribe(data,items,(typo:1))", "T004"),
        ("live::start(handler,sub,(maxEvents:1))", "T004"),
        ("live::start(handler,sub,(state:0,maxEvents:0))", "P001"),
        ("live::start(unary,sub,(state:0,maxEvents:1))", "P001"),
    ] {
        let p = linked(&format!(
            "{SOURCE} handler(s,e)=(state:s,output:1). unary(x)=x. pub job={call}."
        ));
        let report = analyze(&p);
        assert!(
            report.diagnostics.iter().any(|(_, d)| d.code == code),
            "{call} expected {code}, got {:?}",
            report.diagnostics
        );
    }
}

#[test]
fn maps_preserve_closures_aliases_rdf_keys_and_independent_branches() {
    let p = linked(&format!(
        r#"{SOURCE}
stream = std::live.
passthrough(e) = e.
build(k) = {{
    selectFields(e) = [k, e::revision, count(e::added)].
    stream::map(selectFields, stream::map(passthrough, sub))
}}.
multiply(xs) = map(x => x * 2, xs).
write(n, v) = (state:n+1, output:[n,v]).
pub job = live::start(write,live::map(multiply,build(4)),(state:0)).
other(n, e) = (state:n,output:termInfo(e::added[0][1])::value).
pub original = live::start(other,sub,(state:0)).
"#
    ));
    let mut a = |_: &str, _: &str| panic!();
    let mut b = |_: &str, _: &str| panic!();
    let (mut process, _) = Process::open(&p, "job", &mut a).unwrap();
    let (mut original, _) = Process::open(&p, "original", &mut b).unwrap();
    assert_eq!(
        process.stages().collect::<Vec<_>>(),
        ["passthrough", "selectFields", "multiply", "write"]
    );
    let edit = process.begin(0, ADD, "").unwrap();
    assert_eq!(edit.next_stage(), Some((0, "passthrough")));
    let ebo_runtime::program::live::Progress::Pending(edit) = edit.step().unwrap() else {
        panic!()
    };
    assert_eq!(edit.next_stage(), Some((1, "selectFields")));
    // Another owner can make progress while the first holds a staged value.
    assert_eq!(original.apply(0, ADD, "").unwrap(), Some(json!("new")));
    drop(edit);
    assert_eq!(process.revision(), 0);
    assert_eq!(
        process.apply(0, ADD, "").unwrap(),
        Some(json!([0, [8, 2, 2]]))
    );
    let idle = process.begin(1, "<urn:s> <urn:noise> 1 .", "").unwrap();
    assert!(idle.next_stage().is_none());
    assert_eq!(idle.finish().unwrap(), None);
    assert_eq!(
        process.apply(2, BAD, ADD).unwrap(),
        Some(json!([1, [8, 6, 2]]))
    );
}

#[test]
fn failed_middle_stages_never_consume_input_or_event_budget() {
    let p = linked(&format!(
        r#"{SOURCE}
decode(e) = termInfo(e::added[0][1])::value.
twice(x,i)=[x,x].
checkValue(v) = require(v != "bad", if(v=="big",iterate(0,30,twice),v), message:"bad input").
last(v) = require(v == "new",v,message:"unexpected downstream call").
handle(n,v)=(state:n+1,output:[n,v]).
pipeline=live::map(last, live::map(checkValue, live::map(decode,sub))).
pub job=live::start(handle,pipeline,(state:0,maxEvents:1)).
"#
    ));
    let mut deny = |_: &str, _: &str| panic!();
    let (mut process, _) = Process::open(&p, "job", &mut deny).unwrap();
    for (value, msg) in [("bad", "bad input"), ("big", "maxBytes")] {
        let error = process
            .apply(0, &ADD.replace("new", value), "")
            .unwrap_err();
        assert!(
            error.contains("stage 2 (checkValue)") && error.contains(msg),
            "{error}"
        );
        assert_eq!(process.revision(), 0);
        assert!(!process.exhausted());
    }
    assert_eq!(process.apply(0, ADD, "").unwrap(), Some(json!([0, "new"])));
    assert!(process.exhausted());
}

#[test]
fn initial_rows_traverse_the_same_stages_before_ready() {
    let p = linked(&format!(
        r#"{SOURCE}
all = live::subscribe(data,items,(initial:true)).
read(e) = [e::initial,e::previous,count(e::added)].
step(s,v)=(state:s,output:v).
pub job=live::start(step, std::live::map(read,all), (state:0,maxEvents:1)).
"#
    ));
    let mut deny = |_: &str, _: &str| panic!();
    let (process, first) = Process::open(&p, "job", &mut deny).unwrap();
    assert_eq!(first, Some(json!([true, null, 0])));
    assert!(process.exhausted());
}
