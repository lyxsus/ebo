mod common;
use common::*;
use serde_json::{Value, json};
use std::{fs, path::Path, process::Command};
use tempfile::tempdir;

fn run(file: &Path) -> Value {
    report(
        file.parent().unwrap(),
        file,
        &["run", "--checked", "--json"],
    )["values"]
        .take()
}

#[test]
fn compiled_counts_and_ordinary_graph_observations_agree() {
    let output = run(&example("compiler/observations.rdfx"));
    assert_eq!(output["rechecked"], json!([true, false]));
    assert_eq!(output["separated"]["answers"], json!([true, false]));
    assert_eq!(output["limited"]["status"], "residual");
    assert_eq!(output["fallback"], true);
    assert_eq!(output["expected"], "1/3");
    let tmp = tempdir().unwrap();
    put(
        tmp.path(),
        "counts.rdfx",
        "limit(items)=((count((items)))<=(0)).",
    );
    let file = put(
        tmp.path(),
        "entry.rdfx",
        r#"
        :: = <urn:test:>.
        lib=import("./counts.rdfx").
        plan=discover(lib::limit,[a,b,c],edits:"insert").
        tested=runPlan(plan,[],[["add",b],["add",b]]).
        same=distinguish(plan,[a],[b]).
        different=distinguish(plan,[a],[]).
        three(h)(i)=(h((h(h((i)))))).
        repeated=discoverChoice(three,2).
    "#,
    );
    let out = run(&file);
    assert_eq!(out["plan"]["states"], 2);
    assert_eq!(out["tested"], false);
    assert_eq!(out["same"]["equivalent"], true);
    assert_eq!(out["different"]["edits"], json!([]));
    assert_eq!(out["repeated"]["calls"], 3);
    assert_eq!(out["repeated"]["dimensions"], 2);
}

#[test]
fn discovery_does_not_authorize_unknown_shapes_shadowing_or_edits() {
    let tmp = tempdir().unwrap();
    for (case, source) in [
        ("duplicate", r#"v=discover(ok,[a,a],edits:"insert")."#),
        (
            "unbounded",
            r#"v=discover(ok,[a,b,c,d,e,f,g],edits:"insert")."#,
        ),
        ("implicit", r#"v=discover(ok,[a])."#),
        ("unknown", r#"v=discover(ok,[a],edits:"removeAll")."#),
        (
            "alias",
            r#"v=discover(ok,[a],edits:"mutable",view:"alias",sameAs:[[a,b]])."#,
        ),
        (
            "illegal",
            r#"plan=discover(ok,[a,b],edits:"insert"). v=runPlan(plan,[a],[["remove",a]])."#,
        ),
        (
            "fallback",
            r#"plan=discover(ok,[a,b],edits:"insert",budget:0). v=runPlan(plan,[a],[["remove",a]])."#,
        ),
        (
            "shadow",
            r#"count(v)=0. v=discover(ok,[a],edits:"snapshot")."#,
        ),
        (
            "noncount",
            r#"other(s)=count([s])<=1. v=discover(other,[a],edits:"snapshot")."#,
        ),
        (
            "report",
            r#"other(s)=validate(s,s). v=discover(other,[a],edits:"snapshot")."#,
        ),
        ("choice", r#"fresh(f)(x)=f(0). v=discoverChoice(fresh,2)."#),
        (
            "top",
            r#"m(x)=mean(values(topByScore(x,1))). s=shard([0,1],[0,1]). v=discoverTop(m,s,s,s)."#,
        ),
        (
            "weight",
            r#"m(x,y)=dot(map(exp,x),y)/sum(map(exp,y)). v=discoverPool(m)."#,
        ),
        (
            "negative",
            r#"s=snapshot(graph {a p b.},complete:[p]). r=pattern(?x){?x p b.}. v=discoverQuery(s,r-r,[a])."#,
        ),
        (
            "external",
            r#"p=discover(ok,[a],edits:"mutable"). v=runPlan(p,[b],[])."#,
        ),
    ] {
        let path = put(
            tmp.path(),
            &format!("{case}.rdfx"),
            &format!(":: = <urn:test:>. ok(xs)=count(xs)<=1. {source}"),
        );
        failure(
            invoke(tmp.path(), &path, &["run", "--checked", "--select", "v"]),
            "C001",
        );
    }
}

#[test]
fn constrained_query_protocols_keep_evidence_and_authority_distinct() {
    let tmp = tempdir().unwrap();
    let file = put(
        tmp.path(),
        "query.rdfx",
        r#"
        :: = <urn:test:>.
        rdfs:: = <http://www.w3.org/2000/01/rdf-schema#>.
        g=graph { a: B, C. B rdfs::subClassOf D. C rdfs::subClassOf D. }.
        s=snapshot(g,infer:subclass).
        q=pattern(?v){?v:D.}.
        ok=discoverQuery(s,q,[a],rounds:[1]).
        no=discoverQuery(s,q,[a],rounds:[2],readable:0).
        small=discoverQuery(s,q,[a],rounds:[2],budget:0,questions:0).
    "#,
    );
    let out = run(&file);
    assert_eq!(out["ok"]["bits"].as_array().unwrap().len(), 4);
    assert_eq!(out["ok"]["accepted"].as_array().unwrap().len(), 7);
    assert_eq!(out["ok"]["policies"][0]["expectedReads"], "4");
    let impossible = &out["no"]["policies"][0];
    assert_eq!(impossible["status"], "impossible");
    assert_ne!(impossible["answers"][0], impossible["answers"][1]);
    assert_eq!(out["small"]["policies"][0]["status"], "residual");
    assert_eq!(
        out["small"]["learning"]["unresolved"]
            .as_array()
            .unwrap()
            .len(),
        16
    );
}

#[test]
fn candidate_accuracy_does_not_establish_coverage() {
    let view = run(&example("compiler/contract.rdfx"));
    let partial = &view["partial"]["learning"];
    assert_eq!(partial["candidateCorrect"], 256);
    assert_eq!(partial["status"], "residual");
    assert_eq!(partial["unresolved"].as_array().unwrap().len(), 39);
    let full = &view["observed"];
    assert_eq!(full["learning"]["positive"], json!([219, 237]));
    assert_eq!(
        full["learning"]["negative"],
        json!([127, 191, 207, 221, 235, 247, 249, 254])
    );
    assert_eq!(full["learning"]["questions"].as_array().unwrap().len(), 20);
    assert_eq!(full["learning"]["status"], "verified");
    for (i, cost) in ["8", "7/2", "261/128"].iter().enumerate() {
        assert_eq!(full["policies"][i]["expectedReads"], *cost);
    }
    assert_eq!(full["independentHalves"]["exact"], "7/256");
    assert_eq!(full["independentHalves"]["clippedRelu"], "0");
    assert_eq!(full["reuse"]["one"], 2);
    assert_eq!(full["reuse"]["two"], 4);
}

#[test]
fn neural_search_freezes_the_grammar_and_declines_insufficient_search() {
    let pool = run(&example("neural/attention.rdfx"));
    assert_eq!(pool["summary"]["status"], "verified");
    assert_eq!(pool["summary"]["plan"]["extraScalars"], 1);
    assert_eq!(
        pool["summary"]["search"]["completeLevels"],
        json!([5, 32, 230, 2157])
    );
    let result = run(&example("neural/top-two.rdfx"));
    let top = &result["comparison"];
    assert_eq!(top["shortcut"]["status"], "refuted");
    assert_eq!(top["shortcut"]["merged"], json!(["1/2", "0"]));
    assert_eq!(top["audit"]["partitions"], 1093);
    assert_eq!(
        top["oneRound"]["fields"],
        json!(["ordinal", "score", "value"])
    );
    assert_eq!(top["twoRounds"]["fetchValues"], true);
    let tmp = tempdir().unwrap();
    let file = put(
        tmp.path(),
        "short.rdfx",
        r#"
        mix(s,v)=((dot((map(exp,(s))),v))/(sum(map(exp,s)))).
        small=discoverPool(mix,depth:2).
        none=discoverPool(mix,budget:0).
        s=shard([1,2],[1,0]).
        t(items)=mean(values(topByScore(items,2))).
        limited=discoverTop(t,s,s,s,budget:2).
    "#,
    );
    let out = run(&file);
    for name in ["small", "none", "limited"] {
        assert_eq!(out[name]["status"], "residual");
        assert!(out[name]["plan"].is_null());
    }
    assert_eq!(out["limited"]["shortcut"]["status"], "inconclusive");
}

#[test]
fn compare_is_pinned_read_only_and_reports_a_specific_mismatch() {
    let tmp = tempdir().unwrap();
    let program = example("compiler/footprint.rdfx");
    let pin = example("compiler/footprint.json");
    let contract: Value = serde_json::from_slice(&fs::read(&pin).unwrap()).unwrap();
    let packet = json!({"contract":contract,"cases":[{"inputs":[624,250],"output":"1248/5"},{"inputs":[625,250],"output":"250"}]});
    let compare = |p: &Value, source: &Path| {
        let path = put(tmp.path(), "cases.json", &p.to_string());
        Command::new(env!("CARGO_BIN_EXE_rdfx"))
            .current_dir(tmp.path())
            .args(["exchange", "compare"])
            .arg(&pin)
            .arg(path)
            .arg(source)
            .output()
            .unwrap()
    };
    let good: Value = serde_json::from_str(&success(compare(&packet, &program))).unwrap();
    assert_eq!(good["matches"], true);
    let mut wrong = packet.clone();
    wrong["cases"][0]["output"] = json!("250");
    let bad = compare(&wrong, &program);
    assert_eq!(bad.status.code(), Some(1));
    let report: Value = serde_json::from_slice(&bad.stdout).unwrap();
    assert_eq!(report["matches"], false);
    assert_eq!(report["cases"][0]["matches"], false);
    assert_eq!(report["cases"][1]["matches"], true);
    for field in [
        "unit",
        "gradient",
        "sourceRevision",
        "rdfxBaseline",
        "operation",
        "expressionSha256",
    ] {
        let mut altered = packet.clone();
        altered["contract"][field] = json!("wrong");
        failure(compare(&altered, &program), "pinned");
    }
    let changed = put(tmp.path(), "other.rdfx", "different=42.");
    failure(compare(&packet, &changed), "host pin");
    for bad in [
        json!({"inputs":[0,12],"output":"0"}),
        json!({"inputs":[2],"output":"1"}),
        json!({"inputs":[1,1],"output":"1/0"}),
        json!({"inputs":[1,1],"output":"0","grant":true}),
    ] {
        let mut forged = packet.clone();
        forged["cases"][0] = bad;
        assert_eq!(compare(&forged, &program).status.code(), Some(2));
    }
}

#[test]
fn plain_output_surfaces_the_witness_and_the_reference_path() {
    let text = |name| {
        let path = example(name);
        success(invoke(path.parent().unwrap(), &path, &["run", "--checked"]))
    };
    let employer = text("compiler/observations.rdfx");
    assert!(employer.contains("2 states · 1 bit · 1 linear coordinate"));
    assert!(employer.contains("16 states · 4 bits · 15 linear coordinates"));
    assert!(employer.contains("separated · remove west → [true,false]"));
    assert!(employer.contains("fallback · keep assertions"));
    assert!(employer.contains("expected = 1/3"));
    assert!(!employer.contains("\"transitions\""));
    let reviewer = text("compiler/contract.rdfx");
    assert!(reviewer.contains("256/256 · 39 unresolved"));
    assert!(reviewer.contains("fallback · evaluate the original pattern"));
    assert!(reviewer.contains("expected reads 261/128"));
    assert!(reviewer.contains("witnesses 2 → 4"));
    assert!(reviewer.contains("final counts [1,2]"));
}

#[test]
fn typecheck_catches_malformed_observers_before_any_read() {
    let tmp = tempdir().unwrap();
    for (source, code) in [
        (r#"discover(1, [a], edits:"mutable")"#, "T001"),
        (r#"discover(ok, [a], edits:false)"#, "T001"),
        (r#"discover(ok, [a])"#, "C001"),
        (r#"discoverPool(ok, depth:"3")"#, "T001"),
        (r#"discoverChoice(ok, [a])"#, "T001"),
        (r#"discoverTop(ok, [a], [b], [c])"#, "T001"),
        (r#"discoverQuery(ctx, keys, [a], rounds:3)"#, "T001"),
        (r#"expectPlan(false, [], [])"#, "T001"),
    ] {
        let path = put(
            tmp.path(),
            "entry.rdfx",
            &format!(
                r#"
            :: = <urn:test:>.
            ctx=snapshot(load("./absent.ttl")).
            keys=pattern(?s){{?s p a.}}.
            ok(s)=count(s)<=1.
            x={source}.
        "#
            ),
        );
        let out = invoke(tmp.path(), &path, &["typecheck", "--json"]);
        assert_eq!(out.status.code(), Some(1), "{source}");
        let details: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(details["diagnostics"][0]["code"], code, "{source}");
        assert!(!failure(invoke(tmp.path(), &path, &["run"]), code).contains("absent.ttl"));
    }
}

#[test]
fn portable_conditionals_refuse_shadowed_operations_and_keep_the_declaration_scope() {
    let tmp = tempdir().unwrap();
    let shadow = "if(x,y,z)=z.";
    for source in [
        format!("{shadow} f(i)=if(i==0,1,2). result=encode(f)."),
        format!("{shadow} result=exists(Int, i => if(i==0,true,false))."),
        "f(if)=if(true,1,0). result=encode(f).".to_owned(),
    ] {
        let path = put(tmp.path(), "bad.rdfx", &source);
        failure(
            invoke(
                tmp.path(),
                &path,
                &["run", "--checked", "--select", "result"],
            ),
            "X001",
        );
    }
    put(tmp.path(), "pure.rdfx", "f(i)=if(i==0,1,2).");
    let local = put(
        tmp.path(),
        "good.rdfx",
        &format!(r#"{shadow} pure=import("./pure.rdfx"). result=encode(pure::f)."#),
    );
    assert_eq!(run(&local)["result"]["kind"], "graph");
}
