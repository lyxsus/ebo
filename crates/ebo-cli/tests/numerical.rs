mod common;
use common::{example, failure, invoke, put, report, success};
use serde_json::{Value, json};
use std::path::Path;

fn eval(d: &Path, src: &str) -> Value {
    let path = put(d, "num.ebo", src);
    report(
        d,
        &path,
        &["run", "--checked", "--json", "--select", "test"],
    )["values"]["test"]
        .clone()
}
fn small(v: &Value, limit: f64) {
    for x in v.as_array().unwrap() {
        assert!(x.as_f64().unwrap().abs() < limit, "{v}");
    }
}
#[test]
fn factorization_invariants_and_minimum_norm() {
    let root = tempfile::tempdir().unwrap();
    let d = root.path();
    let p = example("training/solve.ebo");
    success(invoke(d, &p, &["check"]));
    success(invoke(d, &p, &["run", "--checked"]));
    let result = report(d, &p, &["run", "--json", "--checked"]);
    let v = &result["values"]["test"];
    assert!((v[0][0].as_f64().unwrap() - 1. / 11.).abs() < 1e-12);
    assert!((v[0][1].as_f64().unwrap() - 7. / 11.).abs() < 1e-12);
    assert_eq!(v[1], 1);
    assert!((v[2][0].as_f64().unwrap() - 0.6).abs() < 1e-12);
    assert!((v[2][1].as_f64().unwrap() - 1.2).abs() < 1e-12);
    small(&v[3], 1e-12);
    let report = &result["values"]["diagnostics"];
    assert_eq!(report["unique"], true);
    assert!(report["relativeResidual"].as_f64().unwrap() < 1e-12);
    for (dtype, tol) in [("Float64", 1e-11), ("Float32", 1e-5)] {
        for m in [
            "[[1,2,3],[4,5,6]]",
            "[[0,0],[0,0]]",
            "[[1],[1]]",
            "[[0.67814755,1.0812491,0.67814755],[0.70803714,-1.7675115,0.70803714],[0.67814755,1.0812491,0.67814755]]",
            "[[4,0],[0,4]]",
        ] {
            let s = format!(
                r#"A = {dtype}{m}. q = qr(A). Q = q[0]. R = q[1]. s = svd(A).
            P = pinv(A).
            test = [norm(A - Q @ R),norm(A - s[0] @ diag(s[1]) @ s[2]),
                    norm(A @ P @ A - A),norm(P @ A @ P - P),
                    norm(transpose(A @ P) - A @ P),norm(transpose(P @ A) - P @ A)]."#
            );
            small(&eval(d, &s), tol);
        }
    }
}
#[test]
fn rank_policy_precision_broadcast_and_keyed_solve() {
    let root = tempfile::tempdir().unwrap();
    let d = root.path();
    let a = eval(
        d,
        r#"A = Float32[[1,0],[0,0.00000001]]. b = Float32[1,1].
        test = [rank(A),rank(A,rcond: 0.000000001),toList(leastSquares(A,b)),
                toList(solve(A,b,rcond: 0.000000001)),dtype(pinv(A))]."#,
    );
    assert_eq!(a, json!([1, 2, [1., 0.], [1., 100000000.], "Float32"]));
    let b = eval(
        d,
        r#"u = Float64[16777217,1]. v = Float64[1,-1].
        test = [u @ v, toList(u + 1), toList(Float64[[[2,3]],[[4,5]]] @ v),
                shapeOf(Float64[[1],[2]] + v),mean(square(v)),norm(v - v)]."#,
    );
    assert_eq!(
        b,
        json!([16777216., [16777218., 2.], [[-1.], [-1.]], [2, 2], 1., 0.])
    );
    let c = eval(
        d,
        r#":: = <urn:t:>. A: Float64[[one,two],[x,y]] = [[2,0],[0,3]].
        b: Float64[[two,one]] = [12,10]. result = solve(A,b).
        test = [result[x],result[y],norm(A @ result - b)]."#,
    );
    assert!((c[0].as_f64().unwrap() - 5.).abs() < 1e-12);
    assert!((c[1].as_f64().unwrap() - 4.).abs() < 1e-12);
    assert!(c[2].as_f64().unwrap() < 1e-12);
}
#[test]
fn explicit_numerical_failure_modes() {
    let root = tempfile::tempdir().unwrap();
    let d = root.path();
    for (expr, why) in [
        ("solve(Float64[[1,2],[2,4]], Float64[1,2])", "singular"),
        (
            "solve(Float32[[1,0],[0,0.00000001]], Float32[1,1])",
            "singular",
        ),
        ("eigen(Float64[[1,2],[0,1]])", "symmetric"),
        ("cholesky(Float64[[1,2],[2,1]])", "positive definite"),
        ("svd(Float32[1])", "rank-two"),
        ("solve(Float32[[1,2]],Float32[1])", "square"),
        ("solve(Float32[[1]],Float64[2])", "dtype mismatch"),
        ("rank(Float64[[1]],rcond: -1)", "rcond"),
        ("pinv(Int8[[1]])", "Float32 or Float64"),
        (r#"mean(tensor("Float32",[0],[]))"#, "empty"),
        (r#"norm(tensor("Float32",[1],hex"0000807f"))"#, "finite"),
    ] {
        let path = put(d, "bad.ebo", &format!("test = {expr}."));
        failure(invoke(d, &path, &["run", "--select", "test"]), why);
    }
}

#[test]
fn fast_math_agrees_with_the_exact_kernels() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("fast.ebo");
    std::fs::write(
        &path,
        "
        x = normal(substream(random(1), \"x\"), [64, 300]).
        w = normal(substream(random(2), \"w\"), [300, 70]).
        y = Float64[[1, 2], [3, 4]].
        answer = [sum(square(x @ w)), sum(y @ y)].
    ",
    )
    .unwrap();
    let run = |flags: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_ebo"))
            .args(flags)
            .args(["run", "--json", "--select", "answer"])
            .arg(&path)
            .output()
            .unwrap()
    };
    let exact = run(&[]);
    let fast = run(&["--fast-math"]);
    let said = String::from_utf8_lossy(&fast.stderr);
    if !fast.status.success() && (said.contains("oneDNN") || said.contains("Accelerate")) {
        return eprintln!("skipped: {said}");
    }
    let numbers = |out: std::process::Output| {
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        v["values"]["answer"]
            .as_array()
            .unwrap()
            .iter()
            .map(|n| n.as_f64().unwrap())
            .collect::<Vec<_>>()
    };
    for (a, b) in numbers(exact).into_iter().zip(numbers(fast)) {
        assert!((a - b).abs() <= 1e-4 * a.abs(), "{a} {b}");
    }
}
