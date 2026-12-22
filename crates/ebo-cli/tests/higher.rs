mod common;
use common::{example, failure, invoke, put, report};
use serde_json::{Value, json};
use std::path::Path;
fn run(d: &Path, src: &str) -> Value {
    let path = put(d, "higher.ebo", src);
    report(
        d,
        &path,
        &["run", "--checked", "--json", "--select", "test"],
    )["values"]["test"]
        .clone()
}
fn near(x: &Value, y: f64) {
    assert!((x.as_f64().unwrap() - y).abs() < 1e-9, "{x} vs {y}");
}

#[test]
fn adapter_at_zero_and_matrix_free_action() {
    let tmp = tempfile::tempdir().unwrap();
    let r = report(
        tmp.path(),
        &example("training/higher.ebo"),
        &["run", "--checked", "--json"],
    );
    assert_eq!(
        r["values"]["test"],
        json!([18., [0., 18.], [[0., 18.], [18., 9.]], [54., 63.], -324.])
    );
    assert_eq!(r["values"]["H"]["order"], json!(2));
}

#[test]
fn lexical_capture_formal_aliases_repeated_seeds_and_stop() {
    let tmp = tempfile::tempdir().unwrap();
    let v = run(
        tmp.path(),
        r#"
 cube(x) = x*x*x.
 f(x) = gradient(y => x*y)(1).
 g(x) = gradient(y => x*y)(x).
 s(x) = gradient(y => y*stopGradient(x))(1).
 u(x) = vjp(y => x*y,3,x).
 h(x) = gradient(y => y ^ x)(2).
 v(x) = jvp(y => y*x,1,x).
 test = [gradient(gradient(x=>x))(1), gradient(f)(1), gradient(g)(2),
         gradient(s)(2), gradient(u)(3), gradient(v)(3), gradient(h)(0),
         gradient(cube)(2), gradient(gradient(cube))(2), gradient(gradient(gradient(cube)))(2),
         gradient(gradient(gradient(gradient(cube))))(2),
         gradient(x => gradient(y=>y*x, 2))(3)]."#,
    );
    assert_eq!(
        v,
        json!([0., 1., 1., 0., 6., 6., 0.5, 12., 12., 6., 0., 1.])
    );
}

#[test]
fn product_spaces_third_derivative_and_keyed_axes() {
    let tmp = tempfile::tempdir().unwrap();
    let v = run(
        tmp.path(),
        r#"
 :: = <urn:test:>.
 pair(x) = [x[0] * x[1], x[0] + x[0], x[1]^3].
 L(p) = p[0]*p[1]+3*p[0]^2.
 t: Float64[[b,a]] = [2,3].
 fn1(x)= reorder(x*x,0,[a,b]).
 J = jacobian(fn1)(t).
 G(x) = sum(hessian(y=>sum(y^3))(x)).
 test = [jacobian(pair,[2,3]),hessian(L,[1,1]),hvp(L,[1,1],[2,3]),
         J[a,a],J[b,a],J[b,b],toList(J),toList(gradient(G)(t))]."#,
    );
    assert_eq!(
        v,
        json!([
            [[3., 2.], [2., 0.], [0., 27.]],
            [[6., 1.], [1., 0.]],
            [15., 2.],
            6.,
            0.,
            4.,
            [[0., 6.], [4., 0.]],
            [6., 6.]
        ])
    );
}

#[test]
fn differentiable_solve_newton_and_unrolled_descent() {
    let tmp = tempfile::tempdir().unwrap();
    let v = run(
        tmp.path(),
        r#"
 b = Float64[4,9].
 A = Float64[[2,0],[0,3]].
 cost(x) = sum(solve(x,b)).
 rhs(x) = sum(square(solve(A,x))).
 loss(x) = 0.5 * sum(x * (A @ x)) - sum(b * x).
 w = Float64[3,5].
 newton = w - solve(hessian(loss,w),gradient(loss,w)).
 step(rate)(x,i) = x - rate * gradient(z => z*z/2,x).
 last(rate) = iterate(2,3,step(rate)).
 test = [toList(gradient(cost)(A)), toList(hessian(rhs,b)), toList(newton),
          last(0.25), gradient(last)(0.25),gradient(gradient(last))(0.25)]."#,
    );
    near(&v[0][0][0], -1.);
    near(&v[0][0][1], -1.5);
    near(&v[0][1][0], -2. / 3.);
    near(&v[0][1][1], -1.);
    near(&v[1][0][0], 0.5);
    near(&v[1][1][1], 2. / 9.);
    near(&v[2][0], 2.);
    near(&v[2][1], 3.);
    near(&v[3], 0.84375);
    near(&v[4], -3.375);
    near(&v[5], 9.);
}

#[test]
fn singular_and_oversized_requests_are_diagnostics() {
    let tmp = tempfile::tempdir().unwrap();
    for (expr, reason) in [
        ("hessian(x=>x*x,Float32[1,2])", "scalar output"),
        (
            "gradient(x=>sum(solve(x,Float64[1,1],rcond:0.001)),Float64[[1,0],[0,0.00001]])",
            "singular",
        ),
        (
            "jacobian(x=>repeatAxis(x,1025,0),Float64[1])",
            "materialization",
        ),
        ("hvp(x=>x*x,2,[1])", "structure"),
        ("hessian(1,2)", "function"),
    ] {
        let path = put(tmp.path(), "refuse.ebo", &format!("test = {expr}."));
        failure(
            invoke(tmp.path(), &path, &["run", "--select", "test"]),
            reason,
        );
    }
}
