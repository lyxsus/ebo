mod common;
use common::{example, failure, invoke, put, report, success};
use serde_json::{Value, json};
use std::path::Path;

fn value(d: &Path, text: &str) -> Value {
    let path = put(d, "order.ebo", &format!(":: = <urn:t:>. {text}"));
    report(
        d,
        &path,
        &["run", "--json", "--checked", "--select", "test"],
    )["values"]["test"]
        .clone()
}
fn fail(d: &Path, text: &str, error: &str) {
    let path = put(d, "error.ebo", &format!(":: = <urn:t:>. {text}"));
    failure(invoke(d, &path, &["run", "--select", "test"]), error);
}

#[test]
fn relation_axes_contractions_storage_and_random_addresses() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let path = example("training/keys.ebo");
    success(invoke(d, &path, &["check"]));
    let out = report(d, &path, &["run", "--json", "--checked"]);
    assert_eq!(
        out["values"]["test"],
        json!(["urn:demo:bo", 3., 32., 54., 0, 3., true])
    );
    assert_eq!(
        out["values"]["larger"]["preview"],
        json!([8., 9., 2., 3., 4., 5.])
    );
    assert_eq!(out["values"]["Y"]["shape"], json!([2, 1]));
    let program = r#"x: Float64[[bo,ada],[a,b]] = [[2,3],[4,5]].
        y: Float64[[b,a],[c]] = [[10],[1]].
        z = reorder(x,1,[b,a]).
        w: Float64[[ada,bo],[a,b]] = z.
        test = [toList(w),toList(z @ y),toList(x + z),storageSlot(w,0,bo),shapeOf(z)]."#;
    assert_eq!(
        value(d, program),
        json!([
            [[4., 5.], [2., 3.]],
            [[32.], [54.]],
            [[4., 6.], [8., 10.]],
            0,
            [2, 2]
        ])
    );
    for (program, reason) in [
        ("x: Float32[[a,a],1] = [[1],[2]]. test = x.", "distinct"),
        (
            "x: Float32[[a],1] = [[1]]. test = x[b,0].",
            "missing axis key",
        ),
        (
            "x: Float32[[a],1] = [[1]]. test = appendRows(x,[a],Float32[[1]]).",
            "distinct",
        ),
        (
            "x: Float32[[a],[b]] = [[1]]. y: Float32[[c],[d]] = [[2]]. test = x @ y.",
            "missing axis key",
        ),
        (
            "x: Float32[[a],[b]] = [[1]]. y: Float32[1,[d]] = [[2]]. test = x @ y.",
            "positional",
        ),
        (
            r#"x: Float32[1,axis("x",[a])] = [[1]]. y: Float32[axis("y",[a]),1] = [[1]]. test = x @ y."#,
            "space mismatch",
        ),
    ] {
        fail(d, program, reason)
    }
}

#[test]
fn membership_order_and_closed_minima_are_distinct() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let src = r#"
        left = graph { bo p v. ada p v. bo p v. }.
        right = graph { ada p v. bo p v. }.
        all = snapshot(left, complete: [p]).
        pat = pattern(?x) { ?x p v. }.
        rows = match(all,pat).
        a = match(snapshot(graph { ada p v. }),pat).
        b = match(snapshot(graph { bo p v. }),pat).
        test = [left==right, first(left)==first(right),count(left),first(rows),rows[1],
                enumerate(a|b)==ordered(b|a),take(rows,1),contains(rows,bo),position(rows,bo),
                minimum(all,pat,[b,a]),minimum(all,pat,[a,b]),first([bo,ada]),count(a|a)]."#;
    assert_eq!(
        value(d, src),
        json!([
            true,
            true,
            2,
            "urn:t:ada",
            "urn:t:bo",
            true,
            ["urn:t:ada"],
            true,
            1,
            "urn:t:ada",
            "urn:t:ada",
            "urn:t:bo",
            1
        ])
    );
    assert_eq!(
        value(d, src),
        value(d, &src.replace("complete: [p]", "complete: true"))
    );
    let pre = src.split("test =").next().unwrap();
    for (tail, reason) in [
        ("minimum(snapshot(left),pat).", "incomplete predicates"),
        ("minimum(all,pat,[b]).", "coverage"),
        ("minimum(all,pat,[a,b,a]).", "disjointness"),
        ("first([]).", "out of bounds"),
        ("first(graph { _:a p v. _:b p v. }).", "blank nodes"),
        (
            "ordered(match(snapshot(graph { _:a p v. _:b p v. }),pat)).",
            "blank nodes",
        ),
    ] {
        fail(d, &format!("{pre} test = {tail}"), reason)
    }
}

#[test]
fn streams_are_replayable_and_reduction_order_is_explicit() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let src = r#"r = random(42).
        x = uniform(r,[4]).
        y = shuffle(substream(r,[0,"examples"]),[1,2,3,4,5]).
        t = Float32[16777216,1,-16777216].
        test = [toHex(tensorBytes(x)),x==uniform(r,[4]),normal(r,[4])==normal(substream(r,1),[4]),
                toList(bernoulli(r,1,[2])), y, reduceSum(t,"left"),reduceSum(t,"wide"),reduceSum(t,"pairwise")]."#;
    let result = value(d, src);
    assert_eq!(result, value(d, src));
    assert_eq!(result[0], "c20fd03e2db02c3f430f013fc4e6463f");
    assert_eq!(result[4], json!([1, 4, 5, 3, 2]));
    assert_eq!(result[1], true);
    assert_eq!(result[2], false);
    assert_eq!(result[3], json!([1., 1.]));
    assert_eq!(result[5], 0.);
    assert_eq!(result[6], 1.);
    assert_eq!(result[7], 1.);
    fail(d, "test = bernoulli(random(5),2,[1]).", "probability");
    fail(d, r#"test = reduceSum(Float32[1],"fast")."#, "policy");
}

#[test]
fn all_joint_permutations_canonicalize_the_floating_reduction_tree() {
    let tmp = tempfile::tempdir().unwrap();
    let mut source = String::from(
        "x: Float32[[row],[a,b,c]] = [[16777216,1,-16777216]]. y: Float32[[a,b,c],[col]] = [[1],[1],[1]]. test = [",
    );
    for a in ["a,b,c", "a,c,b", "b,a,c", "b,c,a", "c,a,b", "c,b,a"] {
        for b in ["a,b,c", "a,c,b", "b,a,c", "b,c,a", "c,a,b", "c,b,a"] {
            source += &format!("matmul(reorder(x,1,[{a}]),reorder(y,0,[{b}]))[row,col],");
        }
    }
    source.pop();
    source += "].";
    assert_eq!(value(tmp.path(), &source), json!(vec![0.; 36]));
}

#[test]
fn stable_across_serialization_and_independent_of_source_order() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let path = put(d, "g.ebo", ":: = <urn:t:>. bo p 1. ada p 1. bo p 1.");
    let fresh = success(invoke(d, &path, &["data", "roundtrip"]));
    put(d, "copy.ebo", &fresh);
    let result = value(
        d,
        r#"a = load("g.ebo"). b = load("copy.ebo"). c = graph { ada p 1. bo p 1. }.
        test = [a==b, a==c, ordered(a)==ordered(c), c[0]==first(b),
        orderCapabilities(b), orderCapabilities(graph { _:x p 1. _:y p 1. })]."#,
    );
    assert_eq!(
        result,
        json!([
            true,
            true,
            true,
            true,
            [
                "Finite",
                "NonEmpty",
                "Enumerable",
                "Ordered",
                "Indexed",
                "ebo-order/1"
            ],
            ["Finite", "NonEmpty"]
        ])
    );
}
