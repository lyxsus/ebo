mod common;
use common::*;
use serde_json::{Value, json};
use tempfile::tempdir;

fn run(name: &str) -> Value {
    let cwd = tempdir().unwrap();
    report(cwd.path(), &example(name), &["run", "--checked", "--json"])["values"].take()
}

#[test]
fn compiler_finds_private_key_and_keeps_rdf_explanations() {
    let v = run("math/contraction.rdfx");
    assert_eq!(v["sameCounts"], true);
    assert_eq!(v["counts"], json!([3, 2, 2, 2]));
    assert_eq!(v["distinct"]["entries"], json!([2, 1, 2, 2]));
    assert_eq!(
        v["reachable"]["entries"],
        json!([[true, true], [true, true], [true, true], [true, true]])
    );
    let result = &v["explained"];
    assert_eq!(result["entries"], v["paths"]["entries"]);
    assert_eq!(result["axes"], v["paths"]["axes"]);
    assert_eq!(result["paths"].as_array().unwrap().len(), 8);
    let mut paths = 0;
    for entry in result["paths"].as_array().unwrap() {
        let i = entry["row"].as_u64().unwrap() as usize;
        let j = entry["column"].as_u64().unwrap() as usize;
        for path in entry["witnesses"].as_array().unwrap() {
            for (dir, axis, k, predicate) in [("left", 0, i, "author"), ("right", 1, j, "topic")] {
                let triple = &path[dir]["steps"][0]["triple"];
                assert_eq!(triple[0], path["via"]);
                assert_eq!(triple[1], format!("https://example.org/review/{predicate}"));
                assert_eq!(triple[2], result["axes"][axis]["keys"][k]);
            }
            paths += 1;
        }
    }
    assert_eq!(paths, 9);
}

#[test]
fn align_placement_exactness_and_fallback_are_observable() {
    let v = run("neural/axes.rdfx");
    assert_eq!(v["unchecked"], 4);
    assert_eq!(v["aligned"], 5);
    let v = run("compiler/placement.rdfx");
    for (k, d, c, cache) in [
        ("single", 42, 64, false),
        ("pair", 84, 72, true),
        ("baseline", 84, 72, false),
    ] {
        assert_eq!(v[k]["directWork"], d);
        assert_eq!(v[k]["cachedWork"], c);
        assert_eq!(v[k]["cached"], cache);
    }
    assert_eq!(v["pair"]["outputs"], v["baseline"]["outputs"]);
    assert_eq!(v["pair"]["outputs"][0]["entries"], json!([5, 3, 3, 3]));
    let v = run("compiler/plans.rdfx");
    assert_eq!(v["strict"]["candidate"], 0.0);
    assert_eq!(v["strict"]["reference"], 1);
    assert_eq!(v["strict"]["accepted"], Value::Null);
    assert_eq!(v["loose"]["accepted"], 0.0);
    assert_eq!(v["wide"]["accepted"], 1.0);
    for (name, legal, repeats) in [("measured", 5, 3), ("proofs", 3, 1), ("fallback", 1, 0)] {
        let plans = v[name]["plans"].as_array().unwrap();
        assert_eq!(plans.len(), 5);
        assert_eq!(plans.iter().filter(|p| p["legal"] == true).count(), legal);
        assert_eq!(plans.iter().filter(|p| p["selected"] == true).count(), 1);
        for p in plans {
            assert_eq!(p["transferBytes"], 0);
            assert_eq!(
                p["measuredNs"].as_array().unwrap().len(),
                if p["legal"] == true { repeats } else { 0 }
            );
            assert_eq!(p["refusal"].is_null(), p["legal"] == true);
        }
    }
    assert_eq!(v["fallback"]["plans"][0]["selected"], true);
    assert_eq!(v["measured"]["entries"], v["fallback"]["entries"]);
}

#[test]
fn adjoint_is_a_pullback_and_an_inverse_needs_a_certificate() {
    let v = run("math/adjoint.rdfx");
    assert_eq!(v["lhs"], 2);
    assert_eq!(v["rhs"], 2);
    assert_eq!(v["plain"], 12);
    assert_eq!(v["back"], json!([4, "-i"]));
    assert_eq!(v["inverted"], v["x"]);
    assert_eq!(v["identity"]["entries"], json!([[1, 0], [0, 1]]));
    assert_eq!(v["recover"]["answers"][0]["?input"], v["x"]);
    assert_eq!(v["recover"]["certificate"]["rank"], 4);
    let d = tempdir().unwrap();
    let file = put(
        d.path(),
        "real.rdfx",
        r#"
        A=matrix([[2,3],[4,5]]).
        I=inverse(A) @ A.
        J=A @ inverse(A).
        v=inner(vec([1+i]),vec([1-i])).
        z=(1+i)/(1-i).
        B=matrix([[1,2,3],[4,5,6]]).
        g=pullback(B,vec([2,1])).
    "#,
    );
    let v = &report(d.path(), &file, &["run", "--checked", "--json"])["values"];
    assert_eq!(v["I"], v["J"]);
    assert_eq!(v["I"]["entries"], json!([[1, 0], [0, 1]]));
    assert_eq!(v["g"], json!([6, 9, 12]));
    assert_eq!(v["v"], "-2i");
    assert_eq!(v["z"], "i");
}

#[test]
fn axes_and_failed_obligations_do_not_silently_fall_back_to_positions() {
    let d = tempdir().unwrap();
    for (s, why) in [
        (
            "x=dot(keyed([1,2],[1,2]),keyed([2,1],[2,1])).",
            "key order differs",
        ),
        (
            "x=align(keyed([1,2],[1,2]),axis(\"rdf\",[2,3])).",
            "missing axis key",
        ),
        (
            "x=align(keyed([1,2],[1,2]),axis(\"other\",[2,1])).",
            "space mismatch",
        ),
        (
            "x=align(keyed([1,2],[1,2]),axis(\"rdf\",[2,1],snapshot:\"v\")).",
            "snapshot mismatch",
        ),
        ("x=weighted([1],[2],[[1]],Boolean).", "Boolean cells"),
        (
            "x=weighted([1],[2],[[true]],Boolean) @ weighted([2],[3],[[1]],Natural).",
            "equal element algebras",
        ),
        (
            "x=contract(weighted([1],[2],[[true]],Boolean),weighted([2],[3],[[true]],Boolean), Provenance).",
            "missing RDF provenance",
        ),
        ("x=inverse(matrix([[i,i],[1,1]])).", "singular"),
        ("x=inverse(matrix([[i,1]])).", "square"),
        ("x=pullback(matrix([[i],[1]]),vec([1])).", "dimensions"),
        ("x=inner(vec([1,2]),vec([i])).", "length mismatch"),
    ] {
        let path = put(d.path(), "fail.rdfx", s);
        failure(invoke(d.path(), &path, &["run"]), why);
    }
}

#[test]
fn independent_views_and_different_hidden_keys_are_not_interchangeable() {
    let d = tempdir().unwrap();
    put(
        d.path(),
        "g.ttl",
        "<urn:x> <urn:r> <urn:m>. <urn:m> <urn:s> <urn:y>.",
    );
    let base = r#"
        :: = <urn:>.
        a=snapshot(load("g.ttl")).
        b=snapshot(load("g.ttl")).
        L=incidence(a,r,[x],[m]).
        R=incidence(b,s,[m],[y]).
    "#;
    for (s, why) in [
        ("c=L @ R.", "snapshot mismatch"),
        (
            "p=pattern(?x,?y) { ?x { r ?i }. ?j { s ?y }. }. c=lower(a,p,[x],[y],Natural).",
            "one shared hidden key",
        ),
    ] {
        let path = put(d.path(), "fail.rdfx", &format!("{base}{s}"));
        failure(invoke(d.path(), &path, &["run"]), why);
    }
}

#[test]
fn precision_is_passed_through_a_namespace_and_complex_targets_lift_real_maps() {
    let v = run("names/overview.rdfx");
    assert_eq!(v["score"], 5.0);
    assert_eq!(v["sum"], 5.0);
    let dir = tempdir().unwrap();
    let file = put(
        dir.path(),
        "alg.rdfx",
        r#"
        f=linearAlgebra(Float32).
        g=linearAlgebra(Float64).
        combine(m,x)=m::add(16777216,x).
        narrow=combine(f,1).
        wide=combine(g,1).
        n=Float32(0.25).
        A=matrix([[2,0],[0,3]]).
        mixed=solve((A @ ?x)==vec([2*i,3])).
        price=keyed([1],[0.1]).
        checked=checkDot(price,price,Float32,relative:0.00001).
        family=solve((matrix([[1,i]]) @ ?z)==vec([1])).
        empty=solve((matrix([[i],[i]]) @ ?z)==vec([1,2])).
    "#,
    );
    let v = &report(dir.path(), &file, &["run", "--checked", "--json"])["values"];
    assert_eq!(v["narrow"], 16777216.0);
    assert_eq!(v["wide"], 16777217.0);
    assert_eq!(v["n"], 0.25);
    assert_eq!(v["mixed"]["answers"][0]["?x"], json!(["i", 1]));
    assert_eq!(v["checked"]["withinTolerance"], true);
    assert_eq!(v["family"]["certificate"]["rank"], 2);
    assert_eq!(v["empty"]["status"], "empty");
}
