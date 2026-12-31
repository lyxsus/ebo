use ebo_modules::{Program, Source};
use ebo_runtime::program::{Engine, Value, scope_json};
use serde_json::{Value as Json, json};

fn native(source: &str) -> Result<Value, String> {
    let text = format!("...std::prelude. {{ invokeScoped }} = std::logic.\n{source}");
    let mut deny =
        |_: &str, path: &str| -> Result<Source, String> { panic!("unexpected outer read {path}") };
    let p = Program::link(Source::new("host.ebo", text), &mut deny).map_err(|e| e.message)?;
    let report = Engine::new(&p, &mut deny)
        .run_checked(Some("result"))
        .map_err(|e| e.message)?;
    Ok(report.values[0].1.clone())
}
fn eval(req: Json) -> Result<Json, String> {
    scope_json(&req.to_string())
}
fn query(s: &str) -> Result<Json, String> {
    eval(json!({"cells":[{"source":s}]}))
}

#[test]
fn host_program_can_bind_native_graph_arguments_and_results() {
    let v=native(r#"
{ isomorphic } = std::rdf.
{ parseProgram, reflect } = std::logic.
prior = graph { <urn:a> <urn:p> <urn:b>. }.
appCode = reflect(parseProgram("pub echo(x) = x.")).
cell = reflect(parseProgram("pub run(ctx) = app::echo(ctx::session::current).")).
answer = invokeScoped((app: appCode, context: (session: (current: prior)), cells: [(source: cell)])).
result = isomorphic(prior,answer::value) & answer::calls::echo == 1.
"#).unwrap();
    assert!(matches!(v, Value::Bool(true)));
}
#[test]
fn scoped_native_result_is_not_a_json_preview() {
    let v = native(
        r#"
r = invokeScoped((cells:[(source:"ctx::input", input: 1 / 3)])).
result = r::value * 3 == 1.
"#,
    )
    .unwrap();
    assert!(matches!(v, Value::Bool(true)));
}
#[test]
fn code_graph_and_frozen_modules_agree_with_replay() {
    let mut req = json!({
        "app":"unit = src::\"rate.ebo\". pub compute(x) = unit::apply(x).",
        "modules":{"rate.ebo":"...std::prelude. pub apply(x) = x * 3."},
        "context":{"session":{"current":7},"app":"spoof","step":42},
        "cells":[]
    });
    let meta = eval(req.clone()).unwrap();
    assert_eq!(meta["app"]["exports"][0]["name"], "compute");
    assert!(meta["app"]["triples"].as_u64().unwrap() > 0);
    req["cells"] = json!([{"source":"ctx::app::code"}]);
    let view = eval(req.clone()).unwrap();
    assert_eq!(view["value"]["$ebo"], "Graph");
    assert_eq!(view["value"]["count"], meta["app"]["triples"]);
    req["cells"] = json!([
        {"source":"...std::prelude. pub plus(x) = x + 2. pub run(ctx) = work::keep(ctx::session::current, true)."},
        {"source":"prev::plus(app::compute(ctx::scratch)) + ctx::input + ctx::step","input":4}
    ]);
    let r = eval(req.clone()).unwrap();
    assert_eq!(r["value"], 28);
    assert_eq!(r["calls"]["compute"], 1);
    assert!(r["replayFuel"].as_u64().unwrap() > 0);
    assert_eq!(r, eval(req.clone()).unwrap());
    req["cells"] = json!([]);
    req["modules"]["rate.ebo"] = json!("pub apply(x) = x.");
    assert_ne!(
        eval(req).unwrap()["app"]["revision"],
        meta["app"]["revision"]
    );
}
#[test]
fn imports_effects_and_recursive_execution_are_refused() {
    for code in [
        "hidden = src::\"outside.ebo\". pub run(ctx) = hidden::read(1).",
        "observe(\"x\")",
        "{ load } = std::rdf. pub run(ctx) = load(\"x\").",
        "{ invokeScoped } = std::logic. pub run(ctx) = invokeScoped((cells: [])).",
        "ctx::app::code",
    ] {
        assert!(query(code).is_err(), "{code}");
    }
    assert!(eval(json!({"cells":[],"modules":{"a.ebo":"pub x = 1."}})).is_err());
    assert!(eval(json!({"app":"pub x = 1.","cells":[],"modules":{"a.ebo":"pub x = 1."}})).is_err());
    assert!(
        eval(
            json!({"app":"a=src::\"b.ebo\". pub value=a::x.", "modules":{"b.ebo":"pub x = 1."},
        "cells":[{"source":"b=src::\"b.ebo\". pub run(ctx)=b::x."}]})
        )
        .is_err()
    );
    assert!(
        eval(
            json!({"app":"pub fetch(x) = observe(x).","cells":[{"source":"app::fetch(\"net\")"}]})
        )
        .is_err()
    );
    assert!(eval(json!({"work":"pub read(x)=x.","cells":[]})).is_err());
}
#[test]
fn budgets_and_no_carryover() {
    for fuel in [0, 100001] {
        assert!(eval(json!({"fuel":fuel,"cells":[]})).is_err());
    }
    assert!(eval(json!({"fuel":1,"cells":[{"source":"sum([1,2,3])+4"}]})).is_err());
    assert!(eval(json!({"cells":vec![json!({"source":"1"});17]})).is_err());
    assert!(query(&"x".repeat(16385)).is_err());
    assert!(eval(json!({"cells":[{"source":"ctx::input","input":"a".repeat(65_537)}]})).is_err());
    assert!(query("work::keep(123, true)").is_ok());
    assert_eq!(query("ctx::scratch").unwrap()["value"], Json::Null);
    assert_eq!(query("21 * 2").unwrap()["value"], 42);
}

#[test]
fn simultaneous_hosts_do_not_share_scratch_or_call_counters() {
    let handles: Vec<_> = (1..=3)
        .map(|n| {
            std::thread::spawn(move || {
                let r = eval(json!({
                    "app":"pub identity(x) = x.",
                    "context":{"session":{"current":n}},
                    "cells":[
                        {"source":"work::keep(app::identity(ctx::session::current), true)"},
                        {"source":format!("[{}]",vec!["app::identity(ctx::scratch)";n].join(","))}
                    ]
                }))
                .unwrap();
                assert_eq!(r["calls"]["identity"], n);
                assert_eq!(r["value"], json!(vec![n; n]));
            })
        })
        .collect();
    for handle in handles {
        handle.join().unwrap();
    }
}
