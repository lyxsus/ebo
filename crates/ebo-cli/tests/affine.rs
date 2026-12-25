mod common;

use common::{example, failure, invoke, put, report, success};
use ebo_binary::{Archive, Scalar, Tensor};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path};

fn case(d: &Path, source: &str, device: &str) -> Value {
    let path = put(d, "matrix.ebo", source);
    report(
        d,
        &path,
        &[
            "run",
            "--checked",
            "--json",
            "--device",
            device,
            "--select",
            "test",
        ],
    )
}

const BASE: &str = r#"
words=UInt32[[1985229328,4275878552,1985229328,4275878552,1985229328,4275878552,1985229328,4275878552]].
s=BFloat16[[-0.5]].
b=BFloat16[[2]].
q=quantizedWeight(words,s,groupSize:64,offsets:b).
x:Float32[64]=map(i=>1,arange(0,64,1)).
f(t)=linear(t,q).
loss(t)=sum(square(f(t)))/2.
"#;

#[test]
fn nibble_order_storage_typing_and_derivatives() {
    let d = tempfile::tempdir().unwrap();
    let path = example("training/affine.ebo");
    success(invoke(d.path(), &path, &["check"]));
    let result = report(
        d.path(),
        &path,
        &["run", "--checked", "--json", "--select", "test"],
    );
    assert_eq!(result["values"]["test"], json!([-112., 4., -11., 0., true]));
    let src = format!(
        r#"{BASE}
    restored=quantizedWeight(q::codes,q::scales,biases:q::offsets,axes:q::axes,groupSize:q::groupSize).
    alt=quantizedWeight(words,s,offsets:BFloat16[[1]],groupSize:64).
    test=[q::pin==restored::pin,q::pin==alt::pin,q::dtype,q::storageDtype,
          toHex(tensorBytes(q::scales)),toHex(tensorBytes(q::offsets)),
          toList(f(x)),toList(jvp(f,x,x)),toList(vjp(f,x,Float32[2])),
          toList(hvp(loss,x,x)),toList(dequantize(q))]."#
    );
    let doc = case(d.path(), &src, "cpu");
    let dx: Vec<_> = (0..64).map(|k| 4.0 - (k % 16) as f64).collect();
    let hx: Vec<_> = dx.iter().map(|&v| -56. * v).collect();
    let w: Vec<_> = dx.iter().map(|&v| v / 2.).collect();
    assert_eq!(
        doc["values"]["test"],
        json!([
            true,
            false,
            "UInt4",
            "UInt32",
            "00bf",
            "0040",
            [-112.],
            [-112.],
            dx,
            hx,
            [w]
        ])
    );
    assert_eq!(doc["device"][0]["metalProducts"], 0);
    assert!(doc["device"][0]["packedProducts"].as_u64().unwrap() >= 7);
}

#[test]
fn encode_groups_independently_and_keep_qat_policy() {
    let tmp = tempfile::tempdir().unwrap();
    let result = case(
        tmp.path(),
        r#"
    w:Float32[2,128]=[map(i=>if(i<64,2,-3),arange(0,128,1)),map(i=>if(i<64,0,5),arange(0,128,1))].
    q=quantize(w,Int4,groupSize:64).
    same=quantize(w,UInt4,groupSize:64).
    ste(t)=fakeQuantize(t,Int4,groupSize:64,backward:"straightThrough").
    test=[shapeOf(q::codes),shapeOf(q::scales),toList(q::offsets),q::pin==same::pin,
         norm(dequantize(q)-w),norm(gradient(t=>sum(square(ste(t))),w)-2*w)].
    "#,
        "cpu",
    );
    assert_eq!(
        result["values"]["test"],
        json!([[2, 16], [2, 2], [[2., -3.], [0., 5.]], true, 0., 0.])
    );
}

#[test]
fn packed_keyed_input_and_pullback_follow_the_same_permutation() {
    let tmp = tempfile::tempdir().unwrap();
    let keys: Vec<_> = (0..64).map(|i| format!("k{i}")).collect();
    let order = keys.join(",");
    let reverse = keys.into_iter().rev().collect::<Vec<_>>().join(",");
    let source = format!(
        r#"
    :: = <urn:keys:>.
    {BASE}
    w=quantizedWeight(words,s,groupSize:64,offsets:b,axes:[[out],[{order}]]).
    z:Float32[[{reverse}]]=map(i=>if(i==0,1,0),arange(0,64,1)).
    g=gradient(t=>sum(linear(t,w)),z).
    test=[linear(z,w)[out],g[k0],g[k63],toList(g)[0]].
    "#
    );
    assert_eq!(
        case(tmp.path(), &source, "cpu")["values"]["test"],
        json!([-5.5, 2., -5.5, -5.5])
    );
}

#[test]
fn larger_than_dense_limit_stays_packed() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let rows = 2049;
    let words = Tensor::new(
        "UInt32".parse().unwrap(),
        vec![rows, 64],
        vec![0x11; rows * 256].into(),
    )
    .unwrap();
    let tensor = |v| {
        Tensor::from_values(
            "BFloat16".parse().unwrap(),
            vec![rows, 8],
            &vec![Scalar::Float(v); rows * 8],
        )
        .unwrap()
    };
    let archive = Archive::encode(
        &BTreeMap::from([
            ("layer.weight".into(), words),
            ("scales".into(), tensor(-0.25)),
            ("biases".into(), tensor(1.)),
        ]),
        BTreeMap::new(),
    )
    .unwrap();
    fs::write(d.join("m.safetensors"), archive.as_slice()).unwrap();
    let src = r#"
    ...std::prelude.
    ...std::nn::prelude.
    ...std::diff.
    m=src::"./m.safetensors".
    q=quantizedWeight(m::"layer.weight",m::scales,groupSize:64,offsets:m::biases).
    x:Float32[512]=map(i=>1,arange(0,512,1)).
    f(t)=sum(linear(t,q)).
    test=[f(x),gradient(f,x)[0],gather(q,[2048,0,2048])[2,511]].
    "#;
    let doc = case(d, src, "cpu");
    assert_eq!(doc["values"]["test"], json!([786816., 1536.75, 0.75]));
    assert!(doc["device"][0]["peakTapeCells"].as_u64().unwrap() < 20_000);
    let file = put(d, "too-large.ebo", &format!("{src}\nall=dequantize(q)."));
    failure(
        invoke(
            d,
            &file,
            &["--tensor-cells", "1048576", "run", "--select", "all"],
        ),
        "dense dequantization exceeds",
    );
}

#[test]
fn malformed_or_incompatible_groups_cannot_change_a_model_silently() {
    let tmp = tempfile::tempdir().unwrap();
    for (expr, why) in [
        ("quantizedWeight(words,s,offsets:b)", "groupSize"),
        (
            "quantizedWeight(words,s,offsets:b,biases:b,groupSize:64)",
            "one offsets",
        ),
        ("quantizedWeight(words,s,groupSize:64)", "offsets"),
        ("quantizedWeight(words,s,offsets:b,groupSize:32)", "64"),
        (
            "quantizedWeight(words,s,offsets:Float32[[1]],groupSize:64)",
            "dtype",
        ),
        (
            "quantizedWeight(words,s,offsets:BFloat16[1],groupSize:64)",
            "shape",
        ),
        (
            "quantizedWeight(Int32[[1]],s,offsets:b,groupSize:64)",
            "UInt32",
        ),
        (
            "quantizedWeight(UInt32[[1]],s,offsets:b,groupSize:64)",
            "eight words",
        ),
        (
            "quantizedWeight(words,s,offsets:b,groupSize:64,axes:[1,8])",
            "logical",
        ),
        (
            "quantizedWeight(words,Float32[[1e38]],offsets:Float32[[1]],groupSize:64)",
            "nonfinite",
        ),
        ("quantize(Float32[[1]],Int4,groupSize:64)", "divisible"),
        (
            "quantize(Float32[[1]],Int4,rounding:\"nearestEven\")",
            "groupSize",
        ),
        (
            "quantize(Float32[[1]],Int4,groupSize:64,rounding:\"floor\")",
            "rounding",
        ),
        ("gather(q,[1])", "out of bounds"),
        ("linear(Float32[1],q)", "last axis"),
        ("linear(Float64[1],q)", "Float32"),
        (
            "restoreTraining(adamw(x,model:q),trainingCheckpoint(adamw(x,model:quantizedWeight(words,s,offsets:BFloat16[[0]],groupSize:64))))",
            "does not match",
        ),
    ] {
        let path = put(tmp.path(), "bad.ebo", &format!("{BASE}\ntest={expr}."));
        failure(invoke(tmp.path(), &path, &["run", "--select", "test"]), why);
    }
}

#[test]
#[ignore = "requires live Metal"]
fn packed_device_keeps_raw_codes_for_primal_and_adjoint() {
    let tmp = tempfile::tempdir().unwrap();
    let src =
        format!("{BASE}\ntest=[toList(f(x)),toList(gradient(loss,x)),toList(hvp(loss,x,x))].");
    let gpu = case(tmp.path(), &src, "metal");
    assert_eq!(case(tmp.path(), &src, "cpu")["values"], gpu["values"]);
    assert_eq!(gpu["device"][0]["cpuProducts"], 0);
    assert!(gpu["device"][0]["metalProducts"].as_u64().unwrap() > 3);
    assert!(gpu["device"][0]["peakMetalScratchBytes"].as_u64().unwrap() >= 4 * (64 + 1 + 4));
    let small = src
        .replace("groupSize:64", "groupSize:32")
        .replace("[[-0.5]]", "[[1,2]]")
        .replace("[[2]]", "[[0,1]]");
    let gpu = case(tmp.path(), &small, "metal");
    assert_eq!(case(tmp.path(), &small, "cpu")["values"], gpu["values"]);
    assert!(gpu["device"][0]["metalProducts"].as_u64().unwrap() > 3);
}
#[test]
fn halfway_policy_controls_code_ties_and_signed_group_edges() {
    let tmp = tempfile::tempdir().unwrap();
    let row = ["-7,8,-6.5,2.5,3.5,-3.5,0,0.5"; 8].join(",");
    let alt = ["-6.5,8.5"; 32].join(",");
    let src = format!(
        r#"
    x=Float32[[{row}],[{alt}]].
    a=quantize(x,UInt4,groupSize:64).
    b=quantize(x,Int4,groupSize:64,rounding:"nearestAway").
    test=[toHex(tensorBytes(a::codes)),toHex(tensorBytes(b::codes)),
        a::scales[1,0],b::scales[1,0],a::pin==b::pin].
    "#
    );
    let result = case(tmp.path(), &src, "cpu");
    let v = &result["values"]["test"];
    assert!(v[0].as_str().unwrap().starts_with(&"0f6ec488".repeat(8)));
    assert!(v[1].as_str().unwrap().starts_with(&"0f6fc588".repeat(8)));
    assert_eq!(v[2], -8.5 / 8.);
    assert_eq!(v[3], f64::from(-8.5f32 / 9.));
    assert_eq!(v[4], false);
}

#[test]
fn typecheck_affine_contracts_before_evaluation() {
    let tmp = tempfile::tempdir().unwrap();
    for (src, reason) in [
        (
            "...std::nn::prelude. x=quantize(1,Int4,groupSize:64).",
            "unbound type Int4",
        ),
        ("x=quantize(1,Int4,groupSize:16).", "64"),
        ("x=quantizedWeight(1,2,groupSize:64).", "offsets"),
        (
            "x=fakeQuantize(1,Int4,rounding:\"nearestEven\").",
            "groupSize",
        ),
    ] {
        let entry = put(tmp.path(), "check.ebo", src);
        let out = invoke(tmp.path(), &entry, &["check", "--json"]);
        assert!(!out.status.success(), "{src}");
        let text = String::from_utf8(out.stdout).unwrap();
        assert!(text.contains(reason), "{src}: {text}");
    }
}

#[test]
fn two_groups_have_independent_offsets_and_reverse_products() {
    let d = tempfile::tempdir().unwrap();
    let src = BASE
        .replace("groupSize:64", "groupSize:32")
        .replace("[[-0.5]]", "[[1,2]]")
        .replace("[[2]]", "[[0,1]]");
    let src = format!(
        "{src}\ndx=vjp(f,x,Float32[1]). test=[q::groupSize,f(x)[0],dx[0],dx[31],dx[32],dx[63],gather(q,[0])[0,32]]."
    );
    assert_eq!(
        case(d.path(), &src, "cpu")["values"]["test"],
        json!([32, 752., 0., 15., 1., 31., 1.])
    );
}

#[test]
fn indexed_source_validates_shard_membership() {
    let d = tempfile::tempdir().unwrap();
    for (key, n) in [("a.weight", 2.), ("b.weight", 3.)] {
        let t =
            Tensor::from_values("Float32".parse().unwrap(), vec![1], &[Scalar::Float(n)]).unwrap();
        let bytes =
            Archive::encode(&BTreeMap::from([(key.to_string(), t)]), BTreeMap::new()).unwrap();
        fs::write(
            d.path().join(format!("{key}.safetensors")),
            bytes.as_slice(),
        )
        .unwrap();
    }
    let index = d.path().join("model.safetensors.index.json");
    let mapping =
        r#"{"weight_map":{"a.weight":"a.weight.safetensors","b.weight":"b.weight.safetensors"}}"#;
    fs::write(&index, mapping).unwrap();
    let source =
        r#"m=src::"./model.safetensors.index.json". test=m::"a.weight"[0]+m::"b.weight"[0]."#;
    assert_eq!(case(d.path(), source, "cpu")["values"]["test"], json!(5.));
    fs::write(
        index,
        mapping.replace("b.weight.safetensors", "a.weight.safetensors"),
    )
    .unwrap();
    let path = put(d.path(), "matrix.ebo", source);
    failure(invoke(d.path(), &path, &["run"]), "incomplete");
}

#[test]
fn omitted_device_is_auto_and_explicit_cpu_and_metal_remain_distinct() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    let src = format!("{BASE}\ntest=toList(f(x)).");
    let p = put(d, "policy.ebo", &src);
    let auto = report(d, &p, &["run", "--json", "--select", "test"]);
    let explicit_auto = case(d, &src, "auto");
    let cpu = case(d, &src, "cpu");
    let r = &auto["device"][0];
    assert_eq!(r["requested"], "auto");
    assert_eq!(auto["values"], explicit_auto["values"]);
    assert_eq!(auto["values"], cpu["values"]);
    assert_eq!(cpu["device"][0]["requested"], "cpu");
    assert_eq!(cpu["device"][0]["selected"], "cpu");
    assert_eq!(cpu["device"][0]["metalProducts"], 0);
    let explicit = invoke(
        d,
        &p,
        &["run", "--json", "--device", "metal", "--select", "test"],
    );
    if r["selected"] == "metal" {
        assert_eq!(r["metalProducts"], 1);
        assert!(r["fallback"].is_null());
        let metal: Value = serde_json::from_str(&success(explicit)).unwrap();
        assert_eq!(metal["values"], auto["values"]);
        assert_eq!(metal["device"][0]["selected"], "metal");
    } else {
        assert_eq!(r["selected"], "cpu");
        assert_eq!(r["cpuProducts"], 1);
        let why = r["fallback"]
            .as_str()
            .expect("auto fallback must explain why");
        failure(explicit, why);
    }
    let reference = report(d, &p, &["run", "--json", "--reference", "--select", "test"]);
    assert_eq!(reference["device"][0]["selected"], "cpu");
    assert_eq!(reference["device"][0]["requested"], "cpu");
}
