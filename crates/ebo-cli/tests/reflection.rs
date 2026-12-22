use serde_json::{Value, json};
use std::fs;
use std::path::Path;
use std::process::{Command, Output};
const SQUARE: &str = include_str!("../../../integration/reflection/square.ebo");
const TOOL: &str = env!("CARGO_BIN_EXE_ebo-reflect");
fn call(src: &Path, args: &[&str]) -> Output {
    Command::new(TOOL)
        .arg(src)
        .arg("c")
        .args(args)
        .output()
        .unwrap()
}
fn good(o: Output) -> String {
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    String::from_utf8(o.stdout).unwrap()
}
fn read(o: Output) -> Value {
    serde_json::from_str(&good(o)).unwrap()
}
fn reject(o: Output, reason: &str) {
    assert_eq!(o.status.code(), Some(1));
    let e = String::from_utf8(o.stderr).unwrap();
    assert!(e.contains(reason), "{e}");
}
fn replay(src: &Path, cert: &Value) -> Output {
    let path = src.with_extension("json");
    fs::write(&path, cert.to_string()).unwrap();
    call(src, &["--replay", path.to_str().unwrap()])
}
fn reference(src: &Path) -> Value {
    read(
        Command::new(env!("CARGO_BIN_EXE_ebo"))
            .args(["run", "--checked", "--offline", "--json", "--select", "c"])
            .arg(src)
            .output()
            .unwrap(),
    )["values"]["c"]
        .clone()
}

#[test]
fn square_is_reconstructed_from_rdf_and_replayed_without_the_producer() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("square.ebo");
    fs::write(&src, SQUARE).unwrap();
    let g = good(call(&src, &["--graph"]));
    let data = ebo_data::Dataset::parse(&g).unwrap();
    assert!(data.is_isomorphic_to(&ebo_data::Dataset::parse(&data.to_ebo()).unwrap()));
    let cert = read(call(&src, &[]));
    let report = read(replay(&src, &cert));
    assert_eq!(report["value"], reference(&src));
    assert_eq!(report["value"], 16);
    assert_eq!(report["before"]["instructions"], 14);
    assert_eq!(report["after"]["instructions"], 1);
    assert_eq!(cert["proof"]["steps"][8]["law"], "addZero");
    let nodes = &report["nodes"];
    assert_ne!(nodes[2]["start"], nodes[3]["start"]);
    assert_eq!(nodes[2]["binder"], nodes[3]["binder"]);
    assert_eq!(nodes[2]["left"], nodes[3]["left"]);
    assert_eq!(nodes[4]["op"], "mul");
    assert_ne!(nodes[4]["left"], nodes[4]["right"]);
}

#[test]
fn reject_forged_proof_wrong_source_and_equal_valued_rewiring() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("square.ebo");
    fs::write(&src, SQUARE).unwrap();
    let cert = read(call(&src, &[]));
    for (key, change, reason) in [
        ("/selected", json!("b"), "target"),
        ("/proof/steps/2/value", json!(5), "invalid reduction"),
        ("/proof/steps/4/law", json!("mulOne"), "invalid reduction"),
        ("/proof/steps/8/value", json!(17), "invalid reduction"),
        ("/proof/steps", json!([]), "coverage"),
        ("/proof/optimized", json!("4 * 4."), "exact reduced literal"),
        (
            "/proof/original",
            json!(
                cert["proof"]["original"]
                    .as_str()
                    .unwrap()
                    .replace("v2 * v3", "v2 * v2")
            ),
            "invalid reduction",
        ),
        (
            "/proof/after",
            cert["proof"]["before"].clone(),
            "different source",
        ),
    ] {
        let mut fake = cert.clone();
        *fake.pointer_mut(key).unwrap() = change;
        reject(replay(&src, &fake), reason);
    }
    // Valid scalar proof and equal runtime output, but wrong source port.
    let mut rewired = cert.clone();
    let text = cert["proof"]["original"]
        .as_str()
        .unwrap()
        .replace("v2 * v3", "v2 * v2");
    rewired["proof"]["before"] = json!(ebo_runtime::compiler::compile(&text).unwrap());
    rewired["proof"]["original"] = json!(text);
    reject(replay(&src, &rewired), "invalid reduction");
    fs::write(&src, SQUARE.replace("4.", "5.")).unwrap();
    reject(replay(&src, &cert), "source");
    let fresh = read(call(&src, &[]));
    assert_eq!(read(replay(&src, &fresh))["value"], 25);
}
#[test]
fn lexical_scope_forward_calls_grouping_and_unused_bindings_match_reference() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("main.ebo");
    for (program, expected) in [
        ("x = 100. f(x) = x + 1. c = f(2) * 1.", 3),
        ("c = sq(2) + sq(3). sq(z) = z*z.", 13),
        ("x = 4. f(z) = x * z. g(x) = f(x). c = g(3).", 12),
        ("unused = 8*8. c = (2 + 3) * (1 + 2).", 15),
        ("c = 0.", 0),
        ("c = 4 + 1.", 5),
    ] {
        fs::write(&src, program).unwrap();
        let cert = read(call(&src, &[]));
        assert_eq!(reference(&src), expected);
        assert_eq!(read(replay(&src, &cert))["value"], expected);
        if program.contains("unused") {
            assert!(!cert["proof"]["original"].as_str().unwrap().contains('8'))
        }
        if program.contains("f(2)") {
            assert!(
                cert["proof"]["steps"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|s| s["law"] == "mulOne")
            )
        }
    }
}
#[test]
fn refuse_cycles_effects_dynamic_calls_and_non_integers() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("unsafe.ebo");
    for program in [
        "c = x. x = c.",
        "f(x) = f(x). c = f(1).",
        "c = random() * 0.",
        "c = observe(\"x\", 0).",
        "c = 0 / 0.",
        "c = true + 0.",
        "f(x) = x(1). c = f(1).",
        "c = if(true, 1, 2).",
        "c = 9223372036854775807 + 1.",
        "c = 1. c = 2.",
        "c = 2 + .",
    ] {
        fs::write(&src, program).unwrap();
        let out = call(&src, &[]);
        assert_eq!(out.status.code(), Some(1), "{program} {out:?}");
    }
}

#[test]
fn plain_ebo_reloads_exported_graph_and_reconstructs_the_same_proof() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path();
    let src = path.join("square.ebo");
    fs::write(&src, SQUARE).unwrap();
    let original = read(call(&src, &[]));
    let exported = good(call(&src, &["--graph"]));
    let reversed = exported.lines().rev().collect::<Vec<_>>().join("\n");
    fs::write(path.join("graph.ebo"), reversed).unwrap();
    let open = good(
        Command::new(TOOL)
            .arg(&src)
            .args(["square", "--open-graph"])
            .output()
            .unwrap(),
    );
    fs::write(path.join("open.ebo"), open).unwrap();
    for name in ["optimizer", "types", "compiler"] {
        let file = format!("{name}.ebo");
        fs::copy(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../examples/logic")
                .join(&file),
            path.join(file),
        )
        .unwrap();
    }
    fs::write(
        path.join("run.ebo"),
        r#"
...std::prelude.
...std::rdf::prelude.
...std::collections.
o = src::optimizer.
g = load("./graph.ebo").
shared = match(snapshot(g), o::sharedProducts).
root = rowRecords(match(snapshot(g),pattern(?key) { ?doc <urn:ebo:resolved:result> ?key. }))[0]::fields::key.
reads = known(o::dependencies(snapshot(g, complete: true)[root])).
proof = o::optimize(g).
f = o::functionFromGraph(load("./open.ebo"), 1).
samples = [f([3]), f([4]), f([5])].
"#,
    )
    .unwrap();
    let run = |binding: &str| {
        read(
            Command::new(env!("CARGO_BIN_EXE_ebo"))
                .args([
                    "run",
                    "--offline",
                    "--checked",
                    "--json",
                    "--select",
                    binding,
                    "run.ebo",
                ])
                .current_dir(path)
                .output()
                .unwrap(),
        )["values"][binding]
            .clone()
    };
    assert_eq!(run("shared")["witness_count"], 1);
    assert_eq!(run("reads").as_array().unwrap().len(), 8);
    let reloaded: Value = serde_json::from_str(run("proof").as_str().unwrap()).unwrap();
    assert_eq!(original["proof"], reloaded);
    assert_eq!(run("samples"), json!([9, 16, 25]));
}

#[test]
fn opaque_quotation_preserves_scopes_imports_and_effects_without_running_them() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("source.ebo");
    for expr in [
        r#"import("./missing.ebo")"#,
        r#"observe("no-grant", unknown)"#,
        "x => x + y",
        "1 / 0",
        "graph { bo: Person. }",
        "pattern(?x) { ?x: Person. }",
        " <<foo(42)>> ",
        " { n = 2. n + 1 } ",
        " (x: 1, y: 2) ",
        " <https://example.org/>",
        " <<(a b c)>> ",
        " x # keep\n + 1 ",
    ] {
        let src = format!("...std::logic::prelude. q = <<{expr}>>. result = syntaxText(q).");
        fs::write(&path, &src).unwrap();
        let run = || {
            read(
                Command::new(env!("CARGO_BIN_EXE_ebo"))
                    .args([
                        "run",
                        "--checked",
                        "--offline",
                        "--json",
                        "--select",
                        "result",
                    ])
                    .arg(&path)
                    .output()
                    .unwrap(),
            )
        };
        let out = run();
        assert_eq!(out["values"]["result"], expr);
        assert_eq!(out["observations"], json!([]));
        let formatted = good(
            Command::new(env!("CARGO_BIN_EXE_ebo"))
                .arg("fmt")
                .arg(&path)
                .output()
                .unwrap(),
        );
        fs::write(&path, formatted).unwrap();
        assert_eq!(run()["values"]["result"], expr);
        assert!(ebo_data::Dataset::parse(&src).is_err());
    }
    for bad in ["<<>>", "<<x + >>", "<<x", "<<x. y>>"] {
        assert!(
            !ebo_syntax::parse(bad, ebo_syntax::Entry::Expression)
                .diagnostics
                .is_empty(),
            "{bad}"
        );
    }
}

fn graph_command(flag: &str, file: &Path) -> Output {
    Command::new(TOOL).arg(flag).arg(file).output().unwrap()
}
#[test]
fn quote_wire_roundtrip_checks_structure_and_refuses_execution_of_effects() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("expr");
    let wire = dir.path().join("quote.ebo");
    fs::write(&src, "(2 + 3) * 4").unwrap();
    let text = good(graph_command("--quote", &src));
    fs::write(&wire, text.lines().rev().collect::<Vec<_>>().join("\n")).unwrap();
    assert_eq!(read(graph_command("--run-quote", &wire))["value"], 20);
    for malformed in [
        text.replacen("syntax:Binary", "syntax:Call", 1),
        text.replacen("syntax:child", "syntax:detached", 1),
        text.replacen("\"4\".", "\"5\".", 1),
    ] {
        assert_ne!(malformed, text);
        fs::write(&wire, malformed).unwrap();
        reject(graph_command("--run-quote", &wire), "Invalid or stale");
    }
    fs::write(&src, r#"observe("no", 1)"#).unwrap();
    fs::write(&wire, good(graph_command("--quote", &src))).unwrap();
    reject(graph_command("--run-quote", &wire), "scalar");
}

#[test]
fn graph_input_is_data_only_and_ports_must_be_well_formed() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("square.ebo");
    fs::write(&src, SQUARE).unwrap();
    let path = dir.path().join("data.ebo");
    fs::write(&path, good(call(&src, &["--graph"]))).unwrap();
    assert_eq!(read(graph_command("--run-graph", &path))["value"], 16);
    let graph = r#":: = <urn:ebo:resolved:>. main result y.
        x { index 0; op "literal"; number 5 }.
        y { index 1; op "mul"; left x; right x }."#;
    fs::write(&path, graph).unwrap();
    assert_eq!(read(graph_command("--run-graph", &path))["value"], 25);
    for bad in [
        graph.replace("mul", "observe"),
        graph.replace("right x", "right y"),
        graph.replace("right x", "right missing"),
        graph.replace("index 1", "index 0"),
        graph.replace("; right x", ""),
        graph.replace("left x", "left x, y"),
        graph.replace("number 5", "number 5; left y"),
        format!("{graph} x = 2."),
        graph.replace("main result y.", "main result x, y."),
    ] {
        fs::write(&path, bad).unwrap();
        let out = graph_command("--run-graph", &path);
        assert_eq!(out.status.code(), Some(1), "{out:?}");
    }
}
#[test]
fn universal_proof_rejects_incomplete_grid_and_agreement_only_at_zero_and_one() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("functions.ebo");
    fs::write(
        &src,
        include_str!("../../../integration/reflection/open.ebo"),
    )
    .unwrap();
    let proof = dir.path().join("proof.json");
    let prove = |l: &str, r: &str, replay: bool| {
        let mut c = Command::new(TOOL);
        c.arg(&src).args([l, "--prove", r]);
        if replay {
            c.arg("--replay").arg(&proof);
        }
        c.output().unwrap()
    };
    for (l, r, count) in [("factored", "distributed", 8), ("shifted", "expanded", 3)] {
        let cert = read(prove(l, r, false));
        fs::write(&proof, cert.to_string()).unwrap();
        let result = read(prove(l, r, true));
        assert_eq!(result["verified"], true);
        assert_eq!(result["points"], count);
        for (field, value, reason) in [
            ("/proof/degrees/0", json!(0), "degree"),
            ("/proof/evaluations/0/point/0", json!(1), "duplicate"),
            ("/proof/evaluations/0/lhs", json!(37), "incorrect"),
            ("/proof/evaluations", json!([]), "incomplete"),
            ("/source", json!("elsewhere"), "context"),
        ] {
            let mut fake = cert.clone();
            *fake.pointer_mut(field).unwrap() = value;
            fs::write(&proof, fake.to_string()).unwrap();
            reject(prove(l, r, true), reason);
        }
    }
    reject(
        prove("shifted", "coincidence", false),
        "counterexample [2]: 9 != 7",
    );
    reject(prove("shifted", "factored", false), "arity");
    fs::write(&src, "sq(x) = x*x. big(x) = sq(sq(sq(sq(sq(sq(x)))))).").unwrap();
    reject(prove("big", "big", false), "Degree budget exceeded");
}
