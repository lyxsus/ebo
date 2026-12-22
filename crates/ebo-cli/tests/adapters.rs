mod common;
use common::{example, failure, invoke, put, report, success};
use serde_json::{Value, json};
use std::{fs, path::Path};

fn run(d: &Path, src: &str) -> Value {
    let f = put(d, "adapter.ebo", src);
    report(d, &f, &["run", "--checked", "--select", "test", "--json"])["values"]["test"].clone()
}

#[test]
fn adapter_and_quantization_aware_updates_improve_held_out_points() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let f = example("training/adapters.ebo");
    success(invoke(d, &f, &["typecheck"]));
    let x = report(d, &f, &["run", "--checked", "--json"]);
    let v = &x["values"]["test"];
    assert!(v[0].as_f64().unwrap() > 2.);
    assert!(v[1].as_f64().unwrap() < 0.001);
    assert!(v[2].as_f64().unwrap() < 0.1);
    assert_eq!(v[3], true);
    assert_eq!(v[4], "379e");
    assert_eq!(x["values"]["base"]["packedBytes"], 2);
    let src = fs::read_to_string(f).unwrap().replace("test =", "stats =");
    let x = run(
        d,
        &format!(
            "{src}\nnewBase=quantize(W,Int4). test = [base::pin,newBase::pin,
        norm(linear(X, merged) - predict(X, final::params))]."
        ),
    );
    assert_eq!(x[0], x[1]);
    assert!(x[2].as_f64().unwrap() < 1e-10);
}

#[test]
fn odd_width_signed_codes_zero_rows_and_roundtrip() {
    let d = tempfile::tempdir().unwrap();
    let x = run(
        d.path(),
        r#"
     W=Float32[[0,0,0],[-7,0,7],[1,3,7]].
     q=quantize(W,Int4).
     restored=quantizedWeight(q::codes,q::scales,axes:q::axes).
     z=quantize(W,Int8).
     test=[toList(q::codes),toList(q::scales),byteLength(tensorBytes(q::codes)),
           q::pin==restored::pin, toList(dequantize(restored)),z::dtype,
           byteLength(tensorBytes(z::codes)), toList(z::codes)]."#,
    );
    assert_eq!(
        x,
        json!([
            [[0, 0, 0], [-7, 0, 7], [1, 3, 7]],
            [1., 1., 1.],
            5,
            true,
            [[0., 0., 0.], [-7., 0., 7.], [1., 3., 7.]],
            "Int8",
            9,
            [[0, 0, 0], [-127, 0, 127], [18, 54, 127]]
        ])
    );
}

#[test]
fn zero_adapter_still_has_input_and_mixed_derivatives() {
    let d = tempfile::tempdir().unwrap();
    let x = run(
        d.path(),
        r#"
    q=freeze(quantize(Float64[[2]],Int4)).
    X=Float64[[3]].
    p=[Float64[[1]],Float64[[0]]].
    loss(z)=sum(square(lora(X,q,z[0],z[1],1))) / 2.
    input(x)=sum(square(lora(x,q,p[0],p[1],1))) / 2.
    g=gradient(loss,p).
    h=hessian(loss,p).
    test=[loss(p),toList(g[0]),toList(g[1]),toList(gradient(input,X)),
          toList(h[0][1]),toList(h[1][1])]."#,
    );
    assert_eq!(
        x,
        json!([18., [[0.]], [[18.]], [[12.]], [[[[18.]]]], [[[[9.]]]]])
    );
}

#[test]
fn same_quantized_forward_two_declared_backward_maps() {
    let d = tempfile::tempdir().unwrap();
    let x = run(
        d.path(),
        r#"
    W=Float64[[-7,0.4,1.75]].
    ste(w)=fakeQuantize(w,Int4,backward:"straightThrough").
    z(w)=fakeQuantize(w,Int4,backward:"zero").
    loss(w)=sum(square(ste(w))).
    test=[toList(ste(W)),toList(z(W)),toList(gradient(loss,W)),
          toList(gradient(w=>sum(square(z(w))),W)),
          toList(gradient(w=>sum(ste(w)-freeze(w)),W)),
          toList(hvp(loss,W,onesLike(W)))]."#,
    );
    assert_eq!(
        x,
        json!([
            [[-7., 0., 2.]],
            [[-7., 0., 2.]],
            [[-14., 0., 4.]],
            [[0., 0., 0.]],
            [[1., 1., 1.]],
            [[2., 2., 2.]]
        ])
    );
}

#[test]
fn adapter_initialization_tracks_semantic_features() {
    let d = tempfile::tempdir().unwrap();
    let x = run(
        d.path(),
        r#"
    :: = <urn:keys:>.
    W: Float32[[t,s],[a,b,c]]=[[2,3,4],[5,6,7]].
    X: Float32[[c,a,b]]=[3,1,2].
    base=quantize(W,Int4).
    p=loraInit(base,rank:1,rng:random(42)).
    other=loraInit(reorder(W,1,[c,b,a]),rank:1,rng:random(42)).
    predict(x)=lora(x,base,p[0],p[1],1).
    test=[p[0][a,0],other[0][a,0],norm(predict(X)-linear(X,base)),
          toList(gradient(x=>sum(predict(x)),X))]."#,
    );
    assert_eq!(x[0], x[1]);
    assert_eq!(x[2], 0.);
    assert_eq!(x[3][0], 11.);
}

#[test]
fn reject_ambiguous_backward_or_incompatible_storage_and_models() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    for (e, why) in [
        ("fakeQuantize(W,Int4)", "backward"),
        ("fakeQuantize(W,Int8,backward:\"implicit\")", "backward"),
        ("quantize(W,UInt4)", "Int4 or Int8"),
        (
            "gradient(w=>sum(dequantize(quantize(w,Int4))),W)",
            "discrete",
        ),
        ("quantizedWeight(Int4[[-8,0]],Float32[1])", "symmetric"),
        ("quantizedWeight(Int4[[1]],Float32[0])", "scale"),
        ("quantizedWeight(Int4[[1]],Float32[1,1])", "scale"),
        ("loraInit(q,rank:3,rng:random(2))", "rank"),
        ("loraInit(q,rank:1)", "stream"),
        ("lora(Float32[2,3],q,W,W,Float32[1])", "LoRA"),
        ("adamw(q)", "Float32 or Float64"),
        (
            "restoreTraining(adamw(W,model:q), trainingCheckpoint(adamw(W,model:quantize(W,Int8))))",
            "does not match",
        ),
    ] {
        let f = put(
            d,
            "reject.ebo",
            &format!("W=Float32[[1,2],[3,4]]. q=quantize(W,Int4). test={e}."),
        );
        failure(invoke(d, &f, &["run", "--select", "test"]), why);
    }
}

#[test]
fn causal_query_and_readout_training_masks_primal_and_derivatives() {
    let tmp = tempfile::tempdir().unwrap();
    let path = example("training/causal.ebo");
    let r = report(
        tmp.path(),
        &path,
        &["run", "--checked", "--json", "--select", "test"],
    );
    let v = &r["values"]["test"];
    assert!(v[0].as_f64().unwrap() > 1.9 && v[1].as_f64().unwrap() < 0.1);
    assert!(v[2].as_f64().unwrap() > 1.9 && v[3].as_f64().unwrap() < 0.13);
    let x = run(
        tmp.path(),
        r#"
 X=Float64[[0,10000],[0,0]].
 D=Float64[[0,1],[0,0]].
 f(x)=softmax(causalMask(x)).
 loss(x)=sum(f(x)*D).
 test=[toList(f(X)),toList(jvp(f,X,D)),toList(vjp(f,X,D)),
       toList(hvp(loss,X,D)),toList(causalSoftmax(X))]."#,
    );
    let primal = json!([[1., 0.], [0.5, 0.5]]);
    let zero = json!([[0., 0.], [0., 0.]]);
    assert_eq!(x, json!([primal, zero, zero, zero, primal]));
}
