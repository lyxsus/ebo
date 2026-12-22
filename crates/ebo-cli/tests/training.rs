mod common;
use common::{example, failure, invoke, put, report, success};
use serde_json::{Value, json};
use std::{
    path::Path,
    process::{Command, Output},
};
fn test(d: &Path, src: &str) -> Value {
    let path = put(d, "train.ebo", src);
    report(
        d,
        &path,
        &["run", "--checked", "--json", "--select", "test"],
    )["values"]["test"]
        .clone()
}

#[test]
fn adamw_improves_separate_validation_points_without_mutating_params() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let f = example("training/fit.ebo");
    success(invoke(d, &f, &["check"]));
    let r = report(d, &f, &["run", "--checked", "--json"]);
    let x = &r["values"]["test"];
    assert!((x[0].as_f64().unwrap() - std::f64::consts::LN_2).abs() < 1e-12);
    assert!(x[1].as_f64().unwrap() < 0.11);
    assert_eq!(x[2], 8);
    assert_eq!(x[3], true);
    assert_eq!(r["values"]["initial"]["step"], 0);
    assert_eq!(r["values"]["mid"]["step"], 4);
}

#[test]
fn stable_categorical_loss_keyed_classes_and_hessian() {
    let tmp = tempfile::tempdir().unwrap();
    let x = test(
        tmp.path(),
        r#"
    :: = <urn:classes:>.
    logits: Float64[2,[b,a]] = [[1000,1000],[-2000,2000]].
    loss(x) = crossEntropy(x, [a,b]).
    h(x) = crossEntropy(x,1).
    v = Float64[0,0].
    test=[loss(logits), toList(gradient(loss,logits)), toList(hessian(h,v)),
          crossEntropy(Float64[[[0,0],[0,0]]], Int8[[1,0]])]."#,
    );
    assert!((x[0].as_f64().unwrap() - (4000. + std::f64::consts::LN_2) / 2.).abs() < 1e-10);
    assert_eq!(x[1], json!([[0.25, -0.25], [-0.5, 0.5]]));
    assert_eq!(x[2], json!([[0.25, -0.25], [-0.25, 0.25]]));
    assert!((x[3].as_f64().unwrap() - std::f64::consts::LN_2).abs() < 1e-10);
}

#[test]
fn immutable_sgd_permuted_axes_momentum_and_dataset_fold() {
    let t = tempfile::tempdir().unwrap();
    let x = test(
        t.path(),
        r#"
    :: = <urn:fit:>.
    p:Float32[[::b,::a]]=[2,3].
    g:Float32[[::a,::b]]=[4,2].
    s=sgd(p,rate:0.5,momentum:0.5).
    advance(state,batch)=sgd(state,batch).
    b=iterate([g,g],s,advance).
    c=restoreTraining(s,trainingCheckpoint(b)).
    test=[toList(s::params),toList(b::params),toList(c::first),b::params[a],c::step,c::algorithm]."#,
    );
    assert_eq!(x, json!([[2., 3.], [-0.5, -2.], [3., 6.], -2., 2, "sgd"]));
}

fn session(d: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ebo"))
        .current_dir(d)
        .args(["app", "session"])
        .args(args)
        .output()
        .unwrap()
}
#[test]
fn fresh_process_restores_moments_and_stream_and_rejects_stale_source() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let program = r#"
 initial=adamw(Float32[1,2,3], rate:0.02, rng:random(7)).
 update(s,i) = adamw(s, normal(s::rng,[3])).
 prefix=toBase64(trainingCheckpoint(iterate(initial,3,update))).
 expected=toBase64(trainingCheckpoint(iterate(initial,8,update))).
 restart=restoreTraining(initial,observe("restart",Bytes)).
 result=toBase64(trainingCheckpoint(iterate(restart,5,update)))."#;
    let path = put(d, "main.ebo", program);
    let run = |which: &str| {
        report(d, &path, &["run", "--json", "--checked", "--select", which])["values"][which]
            .clone()
    };
    let prefix = run("prefix");
    let expected = run("expected");
    for (i, src) in [
        program.to_string(),
        program.replace("random(7)", "random(8)"),
    ]
    .iter()
    .enumerate()
    {
        put(d, "main.ebo", src);
        let start = format!("start{i}");
        let req: Value = serde_json::from_str(&success(session(
            d,
            &["start", "main.ebo", "result", "job", &start],
        )))
        .unwrap();
        put(
            d,
            "reply",
            &json!({"id":req["pending"]["id"],"value":prefix}).to_string(),
        );
        let reply = session(
            d,
            &[
                "resume",
                "main.ebo",
                &start,
                "reply",
                &format!("out{i}"),
                "--permit",
                "restart",
            ],
        );
        if i == 0 {
            let restored: Value = serde_json::from_str(&success(reply)).unwrap();
            assert_eq!(restored["result"], expected);
        } else {
            failure(reply, "does not match");
        }
    }
}

#[test]
fn invalid_shapes_parameters_labels_and_restarts_fail_closed() {
    let t = tempfile::tempdir().unwrap();
    for (e, msg) in [
        ("adamw(p,rate:0)", "invalid optimizer"),
        ("adamw(p,beta2:1)", "invalid optimizer"),
        ("sgd(p,momentum:1)", "invalid optimizer"),
        ("sgd(Int8[1,2])", "Float32 or Float64"),
        ("adamw(s,p)", "kind mismatch"),
        ("sgd(s,Float32[1])", "shape or dtype"),
        ("sgd(s,Float64[1,2])", "shape or dtype"),
        ("sgd(s,[p])", "tree mismatch"),
        (
            "sgd(sgd(withAxes(Float32[1],[[1]])),Float32[0])",
            "keyed and positional",
        ),
        (
            "vjp(x=>x,withAxes(Float32[1],[[1]]),Float32[0])",
            "keyed and positional",
        ),
        (
            "restoreTraining(sgd(p,model:Float32(1)),trainingCheckpoint(sgd(p,model:Float64(1))))",
            "does not match",
        ),
        ("crossEntropy(p,2)", "bounds"),
        ("crossEntropy(p,Int32[1])", "labels"),
        ("crossEntropy(Float64[[1,1]],[0,1])", "batch shape"),
        (
            "restoreTraining(sgd(p,data:2),trainingCheckpoint(sgd(p,data:1)))",
            "does not match",
        ),
        (
            "restoreTraining(sgd(p,model:p),trainingCheckpoint(sgd(p,model:p+1)))",
            "does not match",
        ),
        (
            "restoreTraining(sgd(p,rng:random(9)),trainingCheckpoint(s))",
            "does not match",
        ),
        (
            "restoreTraining(sgd(p,decay:0.1),trainingCheckpoint(s))",
            "does not match",
        ),
        (
            "restoreTraining(s, slice(trainingCheckpoint(s),1,150))",
            "checksum",
        ),
        (
            "restoreTraining(sgd(s,p),trainingCheckpoint(s))",
            "initial optimizer",
        ),
    ] {
        let d = t.path();
        let file = put(
            d,
            "train.ebo",
            &format!("p=Float32[1,2]. s=sgd(p). test={e}."),
        );
        failure(invoke(d, &file, &["run", "--select", "test"]), msg);
    }
}

#[test]
fn cached_gradient_constants_outlive_their_first_call_without_capturing_a_trace() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let v = test(
        d,
        r#"
    g=gradient(t=>t*t,2).
    f(x)=g*x.
    test=[gradient(f,1),gradient(f,2),g]."#,
    );
    assert_eq!(v, json!([4., 4., 4.]));
    put(
        d,
        "guard.ebo",
        r#"
    factor=observe("factor",Float64).
    f(x)=factor*x.
    test=gradient(f,2)."#,
    );
    failure(
        session(d, &["start", "guard.ebo", "test", "job", "out"]),
        "outside differentiation",
    );
    assert!(!d.join("out").exists());
}
