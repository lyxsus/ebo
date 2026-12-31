mod common;
use common::*;
use serde_json::json;
use tempfile::tempdir;

#[test]
fn published_reduction_and_rewrite_examples_are_demand_driven() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    let file = example("math/reduction.ebo");
    let r = report(
        dir,
        &file,
        &["run", "--json", "--checked", "--select", "answer"],
    );
    assert_eq!(r["values"], json!({"answer":22}));
    let traces = r["reductions"].as_array().unwrap();
    assert_eq!(traces.len(), 2);
    assert_eq!(traces[0]["bindings"], json!({"?x":3}));
    assert_eq!(traces[0]["result"]["expression"], "18 + ?y");
    assert_eq!(traces[0]["result"]["free"], json!(["?y"]));
    let steps: Vec<_> = traces
        .iter()
        .flat_map(|t| t["steps"].as_array().unwrap())
        .filter(|s| s["operation"] == "*")
        .collect();
    assert_eq!(steps.len(), 1);
    assert_eq!(steps[0]["reused"], 1);
    assert_eq!(traces[1]["bindings"], json!({"?y":4}));
    assert_eq!(traces[1]["result"], 22);
    let r = report(dir, &file, &["run", "--json"]);
    assert_eq!(r["values"]["safe"]["status"], "proven");
    assert_eq!(r["values"]["unsafe"]["counterexample"], json!({"x":0}));
    let rules = report(
        dir,
        &example("compiler/laws.ebo"),
        &["run", "--json", "--checked"],
    );
    assert_eq!(rules["values"]["sameZero"], true);
    assert_eq!(rules["values"]["sameSign"], false);
    assert_eq!(
        rules["observations"][0]["obligations"],
        json!(["?n in Int"])
    );
}

#[test]
fn matrix_certificate_names_the_correct_rdf_axes_and_contradiction() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    let file = example("math/matrix.ebo");
    let r = report(dir, &file, &["run", "--json", "--checked"]);
    let v = &r["values"];
    assert_eq!(v["forward"], json!([5, 3, 3, 3]));
    assert_eq!(v["unique"]["answers"], json!([{"?w":[1,2]}]));
    assert_eq!(v["unique"]["certificate"]["rank"], 2);
    let family = &v["family"];
    assert_eq!(family["status"], "family");
    assert_eq!(family["family"]["origin"], json!([3, 0]));
    assert_eq!(family["family"]["basis"], json!([[-1, 1]]));
    assert_eq!(
        family["certificate"]["rowKeys"][0],
        "https://example.org/review/cy"
    );
    assert_eq!(
        family["certificate"]["columnKeys"][1],
        "https://example.org/review/logic"
    );
    assert_eq!(v["impossible"]["status"], "empty");
    assert_eq!(v["impossible"]["certificate"]["contradictionRow"], 3);
    let text = success(invoke(dir, &file, &["run"]));
    assert!(text.contains("?w = [3 - t, t] over Rational"));
    assert!(text.contains("row 4 proves 0 = 1"));
}

#[test]
fn infinite_threshold_domains_and_least_fixed_points_work_from_another_directory() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    let run = |name: &str| report(dir, &example(name), &["run", "--checked", "--json"]);
    let r = run("math/open.ebo");
    assert_eq!(r["values"]["separate"]["answers"], json!([{"?n":2}]));
    let family = &r["values"]["excludeAll"]["family"];
    assert_eq!(family["domain"], "Int");
    assert_eq!(family["lower"], json!({"value":3,"inclusive":true}));
    assert!(family["upper"].is_null());
    let r = run("math/domains.ebo");
    assert_eq!(r["values"]["rationals"]["answers"], json!([{"?x":"1/2"}]));
    assert_eq!(
        r["values"]["complexes"]["answers"],
        json!([{"?z":"-i"},{"?z":"i"}])
    );
    let r = run("queries/recursion.ebo");
    let reach = &r["values"]["reachable"];
    assert_eq!(reach["values"].as_array().unwrap().len(), 3);
    let path = &reach["rounds"][2]["supports"][0]["path"][0];
    assert_eq!(path["from"], "https://example.org/routes/b");
    assert_eq!(path["to"], "https://example.org/routes/c");
    assert_eq!(path["evidence"][0]["steps"][0]["rule"], "asserted");
    assert_eq!(
        r["observations"][0]["answers"][1]["?nodes"][3],
        "https://example.org/routes/d"
    );
}

#[test]
fn checked_output_is_atomic_and_failed_queries_keep_an_executable_residual() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    for (goal, status, code) in [
        ("solve((?x in Rational)&(?x^3==8))", "unsupported", "K003"),
        ("solve((?x in 0..1)&(1/?x==1))", "undefined", "K002"),
        ("solve(?x in 1..100,budget:2)", "exhausted", "K004"),
    ] {
        let file = put(dir, "search.ebo", &format!("prefix=1. r={goal}. why(r)."));
        let r = report(dir, &file, &["run", "--json"]);
        let s = &r["values"]["r"];
        assert_eq!(s["status"], status);
        assert_eq!(s["complete"], false);
        assert_eq!(s["residual"]["free"], json!(["?x"]));
        assert_eq!(s["residual"]["expression"], s["goal"]);
        assert_eq!(r["observations"][0]["subject"], *s);
        failure(invoke(dir, &file, &["run", "--checked", "--json"]), code);
        let prefix = report(
            dir,
            &file,
            &["run", "--checked", "--json", "--select", "prefix"],
        );
        assert_eq!(prefix["values"], json!({"prefix":1}));
    }
    let file = put(
        dir,
        "retry.ebo",
        "s=solve((?x in 1..4)&(?x^3==8),budget:1). retry=solve(s,budget:4).",
    );
    let r = report(dir, &file, &["run", "--json"]);
    assert_eq!(r["values"]["retry"]["answers"], json!([{"?x":2}]));
}

#[test]
fn lexical_module_functions_and_large_values_survive_why() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    put(
        dir,
        "lib/math.ebo",
        "base=2. scale(k:Int)(x:Int):Int=k*x+base.",
    );
    let file = put(
        dir,
        "entry.ebo",
        r#"
        math=import("./lib/math.ebo").
        base=9.
        twice=math::scale(2).
        t=twice(?x).
        answer=reduce(t,x:20).
        big=2^90.
        why(answer).
    "#,
    );
    let r = report(dir, &file, &["run", "--checked", "--json"]);
    assert_eq!(r["values"]["answer"], 42);
    assert_eq!(r["values"]["big"], "1237940039285380274899124224");
    let why = &r["observations"][0];
    assert_eq!(why["subject"], 42);
    assert!(
        why["reductions"][0]["steps"]
            .as_array()
            .unwrap()
            .iter()
            .any(|s| s["operation"] == "*" && s["site"].as_str().unwrap().contains("lib/math.ebo"))
    );
}

#[test]
fn rejected_obligations_report_the_call_site_and_never_print_partial_results() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    for (expr, code) in [
        ("prove(forall(Int,x=>(x>3 & x<4) implies (x==0)))", "K005"),
        ("simplify(?n+0,forall(Int,x=>x+0==x))", "K005"),
        ("reduce(?x / ?x,x:0)", "K002"),
        ("reduce(?x,y:2)", "K001"),
        ("solve(?x in Int,budget:1048577)", "K001"),
        ("matrix([[1,2],[3]])", "K001"),
        ("solve((matrix([[1]]) @ ?x) == vec([1,2]))", "K001"),
    ] {
        let file = put(dir, "bad.ebo", &format!("ok=1.\nproblem={expr}."));
        let err = failure(invoke(dir, &file, &["run", "--json"]), code);
        let diagnostic: serde_json::Value = serde_json::from_str(&err).unwrap();
        assert_eq!(diagnostic["code"], code);
        assert_eq!(diagnostic["line"], 2);
        assert!(std::path::Path::new(diagnostic["file"].as_str().unwrap()).ends_with("bad.ebo"));
    }
}

#[test]
fn bool_function_equality_covers_all_sixteen_binary_observers() {
    let temp = tempdir().unwrap();
    let dir = temp.path();
    let r = report(
        dir,
        &example("math/logic.ebo"),
        &["run", "--checked", "--json"],
    );
    assert_eq!(r["values"]["truth"], json!([true, true, false, true]));
    let tables = r["reductions"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|r| r["steps"][2]["operation"] == "== over all 16 Boolean observers")
        .count();
    assert_eq!(tables, 4);
    let file = put(dir, "general.ebo", "a(x:Int)=x. b(x:Int)=x+0. r=a==b.");
    failure(invoke(dir, &file, &["run"]), "K003");
}
