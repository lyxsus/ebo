mod common;
use common::{example, failure, invoke, put, report, success};
use serde_json::{Value, json};
use std::path::Path;
fn value(d: &Path, src: &str) -> Value {
    let f = put(d, "diff.ebo", src);
    report(d, &f, &["run", "--json", "--checked", "--select", "test"])["values"]["test"].clone()
}
fn near(x: &Value, y: f64) {
    assert!((x.as_f64().unwrap() - y).abs() < 1e-11, "{x} vs {y}")
}

#[test]
fn one_linear_map_two_directions_and_a_product_space() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let path = example("training/gradients.ebo");
    success(invoke(d, &path, &["typecheck"]));
    let r = report(d, &path, &["run", "--checked", "--json"]);
    let x = &r["values"]["test"];
    near(&x[0], 25.25);
    near(&x[1][0][0], 7.5);
    near(&x[1][0][1], 97. / 6.);
    near(&x[1][1][0], 31. / 3.);
    near(&x[1][1][1], 67. / 3.);
    near(&x[2][0], 17. / 6.);
    near(&x[2][1], 37. / 6.);
    near(&x[3], 119.);
    near(&x[4], 119.);
}

#[test]
fn aliases_constants_gathers_and_disconnected_inputs() {
    let tmp = tempfile::tempdir().unwrap();
    let x = value(
        tmp.path(),
        r#"
        weights = Float32[[2,3],[4,5],[6,7]].
        f(x: Float32[3,2]) = sum(square(gather(x,[1,0,1]))).
        g(x) = sum(x * stopGradient(x)).
        h(x) = sum(slice(transpose(x),1,0,2)).
        disconnected(p) = p[0] * p[0] + p[1].
        reused(x) = [x,x,x*x].
        test = [toList(gradient(f)(weights)),toList(gradient(g,weights)),
                toList(gradient(h,weights)),gradient(disconnected,[3,3,9]),
                vjp(reused,3,[1,2,3]),jvp(reused,3,2),
                toList(scatterAdd(Float32[[1,2],[3,4]],[1,1],size:3)),
                gradient(x=>x)(Float32(1)), gradient(x=>stopGradient(x))(1)]."#,
    );
    assert_eq!(
        x,
        json!([
            [[4., 6.], [16., 20.], [0., 0.]],
            [[2., 3.], [4., 5.], [6., 7.]],
            [[1., 1.], [1., 1.], [0., 0.]],
            [6., 1., 0.],
            21.,
            [2., 2., 12.],
            [[0., 0.], [4., 6.], [0., 0.]],
            1.,
            0.
        ])
    );
}

#[test]
fn keys_are_routed_back_to_original_axes_and_seeds_are_aligned() {
    let tmp = tempfile::tempdir().unwrap();
    let x = value(
        tmp.path(),
        r#"
        :: = <urn:test:>.
        X: Float64[[cy,bo],[a,b]] = [[1,2],[3,4]].
        W: Float64[[b,a],[out]] = [[30],[2]].
        cotangent: Float64[[bo,cy],[out]] = [[1],[5]].
        calc(x) = x @ W.
        dx = vjp(calc,X,cotangent).
        dw = gradient(w => sum(X @ w))(W).
        loss(x) = x[bo,b] + sum(reorder(x,1,[b,a])).
        test = [toList(dx),toList(dw),toList(gradient(loss)(X)),
                dx[bo,a],dw[b,out]]."#,
    );
    assert_eq!(
        x,
        json!([
            [[10., 150.], [2., 30.]],
            [[6.], [4.]],
            [[1., 1.], [1., 2.]],
            2.,
            6.
        ])
    );
}

#[test]
fn derivative_contracts_fail_at_the_actual_boundary() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    for (src, why) in [
        ("gradient(x=>x*x)(Float64[2,3])", "scalar output"),
        ("jvp(x=>x,Float32[1,2],Float64[1,2])", "dtype"),
        ("vjp(x=>x,Float64[1,2],Float64[[1,2]])", "shape"),
        ("jvp(x=>x,[1,2],[1])", "structure"),
        ("jvp(x=>x,Float32(1),Float64(1))", "dtype"),
        ("gradient(x=>x*Float64(2),Float32(1))", "dtype"),
        ("gradient(x=>sum(relu(x)))(Float32[0])", "zero"),
        ("gradient(x=>sum(svd(x)[1]))(Float64[[1]])", "no derivative"),
        ("gradient(x=>sum(x))(Int8[2,3])", "Float32 or Float64"),
        ("gradient(x=>sum(x / 0))(Float64[1])", "nonfinite"),
        ("gradient(x=>sum(gather(x,[2])))(Float64[1])", "bounds"),
        ("gradient(x=>if(x>0,x,0))(1)", "comparison"),
    ] {
        let path = put(d, "unsupported.ebo", &format!("test = {src}."));
        failure(invoke(d, &path, &["run", "--select", "test"]), why);
    }
}
