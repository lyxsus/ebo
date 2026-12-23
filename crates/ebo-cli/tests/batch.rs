mod common;
use common::{example, failure, invoke, put, report, success};
use serde_json::{Value, json};
use std::{fs, path::Path};

fn run(d: &Path, code: &str, device: &str) -> Value {
    let path = put(d, "batch.ebo", code);
    report(
        d,
        &path,
        &[
            "run",
            "--checked",
            "--json",
            "--select",
            "test",
            "--device",
            device,
        ],
    )
}
fn close(x: &Value, want: f64) {
    assert!((x.as_f64().unwrap() - want).abs() < 1e-12, "{x} vs {want}");
}

#[test]
fn uneven_batch_value_nested_gradients_and_hessian_actions() {
    let tmp = tempfile::tempdir().unwrap();
    let f = example("training/batched.ebo");
    success(invoke(tmp.path(), &f, &["check"]));
    let text = fs::read_to_string(f).unwrap();
    for n in [1, 2, 3, 4, 5, 100] {
        let result = run(
            tmp.path(),
            &text
                .replace("chunkSize:2", &format!("chunkSize:{n}"))
                .replace("chunkSize: 2", &format!("chunkSize: {n}")),
            "cpu",
        );
        let x = &result["values"]["test"];
        close(&x[0][0], 0.8);
        close(&x[0][1]["bias"], 0.8);
        close(&x[0][1]["w"], 1.2);
        close(&x[1]["bias"], 14.);
        close(&x[1]["w"], 48.);
        close(&x[2]["bias"], 0.45);
        close(&x[2]["w"], -0.028125);
        // 1 + (1 + 1) + (1 + 1 + 1) sweeps, irrespective of parameter count.
        assert_eq!(result["device"][0]["chunks"], 6 * 5usize.div_ceil(n));
    }
}

#[test]
fn repeated_parent_and_projection_of_only_one_gradient_leaf() {
    let tmp = tempfile::tempdir().unwrap();
    let src = r#"
    d=Float64[1,2,3,4].
    loss(p,d)=mean(square((p[0]+p[1])*d))/2.
    shared(t)=batchMean(loss,[t,t],d,chunkSize:3).
    pair(t)=batchMean(loss,t,d,chunkSize:3).
    only(t)=gradient(pair,t)[1].
    test=[shared(1),gradient(shared,1),hvp(shared,1,3),gradient(only,[1,2]),hvp(pair,[1,2],[3,5])].
    "#;
    let doc = run(tmp.path(), src, "cpu");
    assert_eq!(
        doc["values"]["test"],
        json!([15., 30., 90., [7.5, 7.5], [60., 60.]])
    );
}

#[test]
fn keyed_rows_align_before_slicing() {
    let tmp = tempfile::tempdir().unwrap();
    let src = r#"
    ...std::prelude.
    ...std::diff::prelude.
    ...std::math::{square}.
    :: = <urn:example:>.
    x:Float64[[::a,::b,::c]]=[2,5,9].
    y:Float64[[::b,::c,::a]]=[10,18,4].
    loss(t,d)=mean(square(t*d::x-d::y)).
    f(t)=batchMean(loss,t,(x:x,y:y),chunkSize:2).
    test=[f(2),gradient(f,2),hvp(f,2,1)].
    "#;
    let result = run(tmp.path(), src, "cpu");
    let x = &result["values"]["test"];
    close(&x[0], 0.);
    close(&x[1], 0.);
    close(&x[2], 220. / 3.);
    let bad = put(
        tmp.path(),
        "bad.ebo",
        &src.replace("::b,::c,::a", "::b,::c,::other"),
    );
    failure(
        invoke(tmp.path(), &bad, &["run", "--select", "test"]),
        "missing axis key",
    );
}

const CONTROL: &str = r#"
...std::prelude.
...std::nn::prelude.
...std::diff::prelude.
...std::math::{square}.
loss(p,d)={y=linear(d,p). mean(square(y))/2}.
p=Float32[[2,-1]].
rows=Float32[[3,1],[5,2],[4,4],[0,3]].
data=concat(rows,rows,rows,rows).
fun(t)=batchMean(loss,t,data,chunkSize:2).
test=[fun(p),toList(gradient(fun,p)),toList(hvp(fun,p,p))].
"#;
#[test]
fn fixed_chunk_bounds_live_cells_even_with_lexical_captures() {
    let tmp = tempfile::tempdir().unwrap();
    let long = run(tmp.path(), CONTROL, "cpu");
    let short = run(
        tmp.path(),
        &CONTROL.replace("concat(rows,rows,rows,rows)", "rows"),
        "cpu",
    );
    assert_eq!(long["values"], short["values"]);
    assert_eq!(
        long["device"][0]["peakTapeCells"],
        short["device"][0]["peakTapeCells"]
    );
    assert_eq!(long["device"][0]["chunks"], 32);
    assert_eq!(short["device"][0]["chunks"], 8);
}

#[test]
#[ignore = "requires live Metal"]
fn metal_executes_derivative_products_too() {
    let tmp = tempfile::tempdir().unwrap();
    let metal = run(tmp.path(), CONTROL, "metal");
    let cpu = run(tmp.path(), CONTROL, "cpu");
    assert_eq!(metal["values"], cpu["values"]);
    let short = run(
        tmp.path(),
        &CONTROL.replace("concat(rows,rows,rows,rows)", "rows"),
        "metal",
    );
    let scratch = &metal["device"][0]["peakMetalScratchBytes"];
    assert!(scratch.as_u64().unwrap() > 0);
    assert_eq!(scratch, &short["device"][0]["peakMetalScratchBytes"]);
    assert_eq!(cpu["device"][0]["peakMetalScratchBytes"], 0);
    assert_eq!(metal["device"][0]["cpuProducts"], 0);
    assert_eq!(
        metal["device"][0]["metalProducts"],
        cpu["device"][0]["cpuProducts"]
    );
    assert!(metal["device"][0]["metalProducts"].as_u64().unwrap() > 32);
}

#[test]
fn checked_boundaries_reject_invalid_plans_without_partial_gradients() {
    let tmp = tempfile::tempdir().unwrap();
    for (term, reason) in [
        ("batchMean(loss,1,d)", "chunkSize"),
        ("batchMean(loss,1,d,chunkSize:0)", "positive"),
        ("batchMean(loss,1,[d,Float64[0]],chunkSize:1)", "same row"),
        ("batchMean(loss,1,[],chunkSize:1)", "no row"),
        ("batchMean(vector,1,d,chunkSize:1)", "scalar mean"),
        ("batchMean(loss,1,d[0],chunkSize:1)", "fixed tensors"),
        ("batchMean(broken,1,d,chunkSize:1)", "rows 1..2"),
        (
            "gradient(x=>batchMean(loss,1,x,chunkSize:1),d)",
            "fixed tensors",
        ),
        ("gradient(gradient(gradient(f)))(1)", "order two"),
        ("batchMean(nested,1,d,chunkSize:1)", "nest chunk"),
    ] {
        let src = format!(
            "d=Float64[1,0]. vector(p,x)=x*p. loss(p,x)=sum(x)*p*p*p. broken(p,x)=sum(log(x))*p. f(t)=batchMean(loss,t,d,chunkSize:1). nested(t,x)=f(t). test={term}."
        );
        let path = put(tmp.path(), "bad.ebo", &src);
        failure(
            invoke(tmp.path(), &path, &["run", "--checked", "--select", "test"]),
            reason,
        );
    }
    let path = put(
        tmp.path(),
        "check.ebo",
        "loss(p,x)=mean(p*x). result=batchMean(loss,1,Float32[3]).",
    );
    let out = invoke(tmp.path(), &path, &["check", "--json"]);
    assert!(!out.status.success());
    assert!(String::from_utf8(out.stdout).unwrap().contains("chunkSize"));
}
#[test]
fn chunk_replay_preserves_constants_and_unrelated_precisions() {
    let dir = tempfile::tempdir().unwrap();
    for (src, expected) in [
        (
            "d=Float64[-1,-2]. loss(p,d)=mean(p[0]*d^p[1]). f(t)=batchMean(loss,[t,2],d,chunkSize:1). test=[gradient(t=>loss([t,2],d),1),gradient(f,1),hvp(f,1,1)].",
            json!([2.5, 2.5, 0.]),
        ),
        (
            "d=Float64[1,2]. loss(p,d)=mean(p[0]*d+relu(p[1])). f(t)=batchMean(loss,[t,0],d,chunkSize:1). test=[gradient(t=>loss([t,0],d),1),gradient(f,1),hvp(f,1,1)].",
            json!([1.5, 1.5, 0.]),
        ),
        (
            "d=Float64[1,2]. g=Float32[1,2]. loss(p,d)=mean(p[0]*d). f(t)=batchMean(loss,t,d,chunkSize:1). test=[gradient(f,[1,g])[0],toList(gradient(f,[1,g])[1]),jvp(f,[1,g],[1,g]),toList(hvp(f,[1,g],[1,g])[1])].",
            json!([1.5, [0., 0.], 1.5, [0., 0.]]),
        ),
    ] {
        assert_eq!(run(dir.path(), src, "cpu")["values"]["test"], expected);
    }
}

#[test]
fn many_partials_share_one_replay_per_chunk() {
    let tmp = tempfile::tempdir().unwrap();
    let src = r#"
    d=Float64[2,4,6].
    p=map(i=>1,arange(512)).
    loss(p,d)=mean(d)*square(p[511]).
    f(t)=batchMean(loss,t,d,chunkSize:2).
    test=hvp(f,p,p)[511].
    "#;
    let doc = run(tmp.path(), src, "cpu");
    assert_eq!(doc["values"]["test"], 8.);
    assert_eq!(doc["device"][0]["chunks"], 4);
    assert!(doc["device"][0]["peakTapeCells"].as_u64().unwrap() < 32 * 512);
}
#[test]
fn an_imported_loss_preserves_lexical_helpers_and_detached_parameters() {
    let root = tempfile::tempdir().unwrap();
    put(
        root.path(),
        "loss.ebo",
        r#"
        ...std::prelude.
        ...std::diff::prelude.
        score(p,x)=mean(x)*p[0]*stopGradient(p[1]).
        pub objective(p,x)={a=score(p,x). a}.
    "#,
    );
    let doc = run(
        root.path(),
        r#"
        ...std::prelude.
        ...std::diff::prelude.
        reduction=std::diff::batchMean.
        imported=src::loss::objective.
        d=Float64[1,2,3].
        f(t)=reduction(imported,t,d,chunkSize:2).
        test=[gradient(f,[3,5]),hvp(f,[3,5],[11,17]),vjp(gradient(f),[3,5],[11,17])].
    "#,
        "cpu",
    );
    assert_eq!(
        doc["values"]["test"],
        json!([[10., 0.], [0., 0.], [0., 0.]])
    );
}

#[test]
fn activation_replay_reduces_peak_and_preserves_gradient() {
    let tmp = tempfile::tempdir().unwrap();
    let code = r#"
...std::prelude.
...std::nn::prelude.
{square}=std::math.
layer(x)=tanh(square(x)+x).
step(x,i)=recompute(layer,x).
loss(x)=sum(iterate(x,12,step)).
x=Float64[0.5,-1,2].
test=toList(gradient(loss,x)).
"#;
    let saved = run(tmp.path(), code, "cpu");
    let direct = run(
        tmp.path(),
        &code.replace("recompute(layer,x)", "layer(x)"),
        "cpu",
    );
    assert_eq!(saved["values"], direct["values"]);
    let peak = |r: &Value| r["device"][0]["peakTapeCells"].as_u64().unwrap();
    assert!(
        peak(&saved) < peak(&direct),
        "{} {}",
        peak(&saved),
        peak(&direct)
    );
}
