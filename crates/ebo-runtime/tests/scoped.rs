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

#[test]
fn a_context_is_a_first_class_immutable_value_with_recoverable_errors() {
    let got=native(r#"
{ executionContext, branch, evaluate, inspectContext } = std::logic.
{ ExecutionContext } = std::types.
next(c: ExecutionContext, source) = evaluate(c, source).
base = executionContext((bindings: (factor: 2))).
firstCell = evaluate(base, "...std::prelude. { emitValue } = std::logic. pub plus(x) = x + 1. pub run(ctx) = emitValue(42, state: ctx::input).", input: 1 / 3).
left = firstCell::context.
right = branch(left, (factor: 5)).
failed = next(right, "not a valid cell").
after = next(failed::context, "prev::plus(ctx::factor) * ctx::state").
other = next(left, "prev::plus(ctx::factor) * ctx::state").
result = !failed::ok & after::ok & after::value == 2 & other::value == 1
    & inspectContext(base)::step == 0 & inspectContext(left)::step == 1
    & inspectContext(after::context)::step == 2.
"#).unwrap();
    assert!(matches!(got, Value::Bool(true)));
}

#[test]
fn captures_only_linked_dependencies_and_counts_calls_by_module() {
    let host = Source::new(
        "host.ebo",
        r#"
...std::prelude.
{ executionContext, evaluate } = std::logic.
pricing = src::"pricing.ebo".
secret = src::"secret.ebo".
current = 6.
c = executionContext((app: pricing, bindings: (quantity: current))).
bad = evaluate(c, "m=src::\"secret.ebo\". pub run(ctx)=m::x.").
result = if(!bad::ok, evaluate(bad::context, "app::total(ctx::quantity)"), false).
"#,
    );
    let program = Program::link(host, |_, path| {
        Ok(Source::new(
            path,
            match path {
                "pricing.ebo" => r#"rate = src::"./rate.ebo". pub total(q) = rate::total(q)."#,
                "./rate.ebo" => "...std::prelude. pub total(q) = q * 7.",
                "secret.ebo" => "pub x = 99.",
                _ => panic!("unexpected path {path}"),
            },
        ))
    })
    .unwrap();
    let mut deny = |_: &str, _: &str| -> Result<Source, String> { panic!("outer loader invoked") };
    let r = Engine::new(&program, &mut deny)
        .run_checked(Some("result"))
        .unwrap();
    let Value::Record(v) = &r.values[0].1 else {
        panic!()
    };
    assert!(matches!(v.get("ok"), Some(Value::Bool(true))));
    let Value::Record(counts) = &v["qualifiedCalls"] else {
        panic!()
    };
    for name in ["app.ebo::total", "dep1.ebo::total"] {
        assert!(
            matches!(counts.get(name), Some(Value::Integer(1))),
            "{name}"
        );
    }
    assert_eq!(
        ebo_runtime::program::encode(v["value"].clone()).unwrap(),
        42
    );
}

#[test]
fn records_are_data_and_context_handles_cannot_cross_the_boundary() {
    for control in ["manual", "patch", "ask", "keep", "finish"] {
        let result = query(&format!("(control: \"{control}\", value: 42)")).unwrap();
        assert_eq!(result["control"], "finish");
        assert_eq!(result["value"], json!({"control":control,"value":42}));
    }
    assert!(
        query("{ executionContext } = std::logic. pub run(ctx) = executionContext((fuel: 50)).")
            .is_err()
    );
    assert!(
        native(
            r#"
{ executionContext } = std::logic.
c = executionContext((fuel: 100)).
result = invokeScoped((context:(leak:c), cells:[(source:"42")])).
"#
        )
        .is_err()
    );
}

#[test]
fn resident_snapshots_share_prefixes_without_replay() {
    let mut session = ebo_runtime::program::ScopeSession::default();
    let mut call = |v: Json| session.request(&v.to_string());
    assert!(call(json!({"op":"step","from":0,"cell":{"source":"1"}})).is_err());
    assert!(call(json!({"op":"open"})).is_ok());
    assert!(call(json!({"op":"open"})).is_err());
    let first =
        call(json!({"op":"step","from":0,"cell":{"source":"work::keep(21,true)"}})).unwrap();
    assert_eq!(first["snapshot"], 1);
    assert!(call(json!({"op":"step","from":1,"cell":{"source":"observe(\"no\")"}})).is_err());
    for n in [2, 3] {
        let child =
            call(json!({"op":"step","from":1,"cell":{"source":format!("ctx::state * {n}")}}))
                .unwrap();
        assert_eq!(child["value"], 21 * n);
        assert_eq!(child["snapshot"], n);
        assert_eq!(child["step"], 2);
        assert_eq!(child["replayFuel"], 0);
    }
}

#[test]
fn inherited_private_exports_stay_private_and_reserved_bindings_are_accessible() {
    let host = Source::new(
        "host.ebo",
        r#"
...std::prelude.
{ executionContext, inspectContext, evaluate } = std::logic.
service = src::"service.ebo".
c = executionContext((app: service, bindings: (state: 41))).
call = evaluate(c, "app::privateValue").
read = evaluate(c, "ctx::bindings::state + 1").
result = count(inspectContext(c)::app::exports) == 0 & !call::ok & read::value == 42.
"#,
    );
    let program =
        Program::link(host, |_, path| Ok(Source::new(path, "privateValue = 17."))).unwrap();
    let mut deny = |_: &str, _: &str| -> Result<Source, String> { panic!("outer loader invoked") };
    let r = Engine::new(&program, &mut deny)
        .run_checked(Some("result"))
        .unwrap();
    assert!(matches!(r.values[0].1, Value::Bool(true)));
}

#[test]
fn named_graph_source_and_native_state_survive_branches() {
    let got=native(r#"
{ executionContext, evaluate, parseProgram, reflect } = std::logic.
{ isomorphic } = std::rdf.
data = graph { <urn:one> <urn:has> <urn:two>. }.
c = executionContext((fuel: 1000)).
code = reflect(parseProgram("{ emitValue } = std::logic. pub run(ctx) = emitValue(true,state:ctx::input).")).
saved = evaluate(c, code, input: data).
left = evaluate(saved::context, "ctx::state").
right = evaluate(saved::context, "ctx::state").
result = isomorphic(data, left::value) & isomorphic(data, right::value).
"#).unwrap();
    assert!(matches!(got, Value::Bool(true)));
}
