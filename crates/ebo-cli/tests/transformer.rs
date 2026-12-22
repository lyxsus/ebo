mod common;
use common::{example, failure, invoke, put, report, success};
use ebo_binary::{Archive, Scalar, Tensor};
use serde_json::{Value, json};
use std::{collections::BTreeMap, fs, path::Path, process::Command};

fn evaluate(s: &str) -> Value {
    let tmp = tempfile::tempdir().unwrap();
    let src = put(tmp.path(), "example.ebo", s);
    report(
        tmp.path(),
        &src,
        &["run", "--checked", "--json", "--select", "test"],
    )["values"]["test"]
        .clone()
}

#[test]
fn projection_broadcast_and_fold() {
    let value = evaluate(
        r#"
 x=Float32[[1,2],[3,4]].
 w=BFloat16[[2,0],[0,1],[2,1]].
 projected=x @ transpose(w,0,1).
 wt=transpose(w,0,1).
 step(x,i)=x+i.
 test=[toList(projected),projected==matmul(x,wt),toList(iterate(x,2,step)),toList((x-Float32[1,1])*2),argmax(Float32[5,5,2])].
 "#,
    );
    assert_eq!(
        value,
        json!([
            [[2., 2., 4.], [6., 4., 10.]],
            true,
            [[2., 3.], [4., 5.]],
            [[0., 2.], [4., 6.]],
            0
        ])
    );
    let t = tempfile::tempdir().unwrap();
    for name in [
        "greedy",
        "gpt2",
        "qwen3",
        "gpt2-cached",
        "qwen3-cached",
        "gpt2-int8",
        "qwen3-int8",
        "qwen3-affine",
        "adapter-feedback",
    ] {
        let path = example(&format!("transformers/{name}.ebo"));
        success(invoke(t.path(), &path, &["typecheck"]));
        if name == "greedy" {
            let r = report(
                t.path(),
                &path,
                &["run", "--checked", "--json", "--select", "generated"],
            );
            assert_eq!(r["values"]["generated"], json!([0, 1, 2, 3, 0, 1, 2, 3]));
        }
    }
}

#[test]
fn causal_prefix_is_invariant_and_rotary_matches_split_half() {
    let r = evaluate(
        r#"
 a = Float32[[[0,0],[0,0]],[[0,0],[0,0]]].
 v = Float32[[[1,2],[3,4]],[[5,6],[7,8]]].
 changed=Float32[[[1,2],[300,400]],[[5,6],[700,800]]].
 full=causalAttention(a,a,v).
 alt=causalAttention(a,a,changed).
 test=[toList(full),slice(full,1,0,1)==slice(alt,1,0,1),toList(rope(Float32[[1,0],[1,0]],10000,0)),toList(softmax(Float32[10000,10000]))].
 "#,
    );
    assert_eq!(r[0], json!([[[1., 2.], [2., 3.]], [[5., 6.], [6., 7.]]]));
    assert_eq!(r[1], true);
    assert!((r[2][1][0].as_f64().unwrap() - 1f64.cos()).abs() < 1e-6);
    assert!((r[2][1][1].as_f64().unwrap() - 1f64.sin()).abs() < 1e-6);
    assert_eq!(r[3], json!([0.5, 0.5]));
}

#[test]
fn future_tokens_never_receive_mass_even_at_f32_min() {
    let v = evaluate(
        r#"x: Float32[2,2] = hex"ffff7fff000000000000000000000000". test=toList(softmax(causalMask(x)))."#,
    );
    assert_eq!(v, json!([[1., 0.], [0.5, 0.5]]));
}

#[test]
fn norms_and_activations() {
    let r = evaluate(
        r#"
 x=Float32[-1,0,1].
 g=Float32[1,1,1].
 test=[toList(layerNorm(x,g,g,0.00001)),toList(rmsNorm(x,g,0.00001)),toList(gelu(x)),toList(silu(x)),toList(geluNew(x))].
 "#,
    );
    for (i, y) in [2.2247357, 1.2247357, 0.8413447, 0.7310586, 0.841192]
        .iter()
        .enumerate()
    {
        assert!((r[i][2].as_f64().unwrap() - y).abs() < 1e-5, "{r}");
    }
}

#[test]
fn bad_shapes_and_invalid_values_refuse() {
    let d = tempfile::tempdir().unwrap();
    for (expr, msg) in [
        ("Float32[[1]] @ Float32[[2],[3]]", "dimensions"),
        ("Float32[1,2] + Float32[1,2,3]", "broadcast"),
        ("rope(Float32[[1]],100,0)", "even"),
        ("layerNorm(Float32[1],Float32[1],Float32[1],0)", "epsilon"),
        (r#"softmax(tensor("Float32",[]))"#, "nonempty"),
        ("iterate(0,4097,bad)", "4096"),
        ("chunk(Float32[1,2],3)", "divisible"),
    ] {
        let p = put(
            d.path(),
            "invalid.ebo",
            &format!("bad(x,i)=x. test={expr}."),
        );
        failure(invoke(d.path(), &p, &["run", "--checked"]), msg);
    }
}

fn generate(dir: &Path, ids: &str) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_ebo"))
        .current_dir(dir)
        .args(["generate", "model.ebo", ".", ids, "--steps", "3"])
        .output()
        .unwrap()
}
#[test]
fn local_checkpoint_generation_stops_on_eos_and_checks_index() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    put(
        d,
        "model.ebo",
        r#"step(x,i)=x+0.
        hidden=iterate(gather(weights::("h.0.matrix"),tokens),2,step).
        logits=hidden."#,
    );
    put(
        d,
        "config.json",
        r#"{"vocab_size":3,"eos_token_id":2,"n_positions":8}"#,
    );
    let a = Tensor::from_values(
        "Float32".parse().unwrap(),
        vec![3, 3],
        &[0., 1., 0., 0., 0., 1., 1., 0., 0.].map(Scalar::Float),
    )
    .unwrap();
    let raw =
        Archive::encode(&BTreeMap::from([("h.0.matrix".into(), a)]), BTreeMap::new()).unwrap();
    fs::write(d.join("weights.safetensors"), raw.as_slice()).unwrap();
    put(
        d,
        "model.safetensors.index.json",
        r#"{"weight_map":{"h.0.matrix":"weights.safetensors"}}"#,
    );
    let got: Value = serde_json::from_str(&success(generate(d, "[0]"))).unwrap();
    assert_eq!(got["generated"], json!([1, 2]));
    let sampled = |p: &str| {
        Command::new(env!("CARGO_BIN_EXE_ebo"))
            .current_dir(d)
            .args([
                "generate",
                "model.ebo",
                ".",
                "[0]",
                "--steps",
                "3",
                "--top-k",
                "1",
                "--seed",
                "42",
                "--top-p",
                p,
                "--temperature",
                "0.8",
            ])
            .output()
            .unwrap()
    };
    let report: Value = serde_json::from_str(&success(sampled("0.9"))).unwrap();
    assert_eq!(report["generated"], got["generated"]);
    assert_eq!(report["sampling"]["seed"], 42);
    failure(sampled("0"), "sampling");
    let trace = || {
        Command::new(env!("CARGO_BIN_EXE_ebo"))
            .current_dir(d)
            .args([
                "generate",
                "model.ebo",
                ".",
                "[0]",
                "--steps",
                "3",
                "--trace",
                "trace.safetensors",
            ])
            .output()
            .unwrap()
    };
    success(trace());
    let archive = Archive::decode(fs::read(d.join("trace.safetensors")).unwrap().into()).unwrap();
    let tensors = archive.tensors();
    assert_eq!(tensors.len(), 4);
    assert_eq!(tensors["logits"].shape(), &[1, 3]);
    for key in ["state.0", "state.1", "state.2"] {
        assert_eq!(tensors[key], tensors["logits"]);
    }
    assert!(!trace().status.success());
    failure(generate(d, "[3]"), "vocabulary");
    put(
        d,
        "model.safetensors.index.json",
        r#"{"weight_map":{"h.0.matrix":"../weights.safetensors"}}"#,
    );
    failure(generate(d, "[0]"), "shard filename");
}

#[test]
fn fused_paths_preserve_results_and_name_resolution() {
    let got = evaluate(
        "x=Float32[[1,2],[3,4]]. b=Float32[1,-1]. masked=causalMask(x). test=[addmm(b,x,x)==((x @ x)+b),softmax(causalMask(x))==softmax(masked)].",
    );
    assert_eq!(got, json!([true, true]));
    assert_eq!(
        evaluate(
            "causalMask(x)=x. x=Float32[[1,2],[3,4]]. test=softmax(causalMask(x))==softmax(x)."
        ),
        json!(true)
    );
}
#[test]
fn prompt_chunks_preserve_absolute_positions_full_logits_and_sampling_state() {
    let tmp = tempfile::tempdir().unwrap();
    let d = tmp.path();
    put(
        d,
        "config.json",
        r#"{"vocab_size":3,"max_position_embeddings":100}"#,
    );
    let w = Tensor::from_values(
        "Float32".parse().unwrap(),
        vec![3, 3],
        &[1., 0., 0., 0., 1., 0., 0., 0., 1.].map(Scalar::Float),
    )
    .unwrap();
    let raw = Archive::encode(&BTreeMap::from([("w".into(), w)]), BTreeMap::new()).unwrap();
    fs::write(d.join("model.safetensors"), raw.as_slice()).unwrap();
    put(
        d,
        "test.ebo",
        r#"
    n=count(tokens).
    x=reshape(gather(weights::w,tokens),[1,n,3]).
    h=reshape(cachedAttention(x,x,x,0),[n,3]).
    logits=h+reshape(toFloat32(arange(position,position+n,1)),[n,1]).
    "#,
    );
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_ebo"))
            .current_dir(d)
            .args([
                "generate",
                "test.ebo",
                ".",
                "[2,2,1,0,1,2,1]",
                "--steps",
                "4",
                "--temperature",
                "0.8",
                "--seed",
                "23",
                "--plan",
            ])
            .args(args)
            .output()
            .unwrap()
    };
    let reference: Value =
        serde_json::from_str(&success(run(&["--kv-cache", "--logits", "ref"]))).unwrap();
    for size in [1, 2, 3, 4, 7, 10] {
        let file = format!("out{size}");
        let result: Value = serde_json::from_str(&success(run(&[
            "--kv-cache",
            "--prefill-chunk",
            &size.to_string(),
            "--logits",
            &file,
        ])))
        .unwrap();
        assert_eq!(result["tokens"], reference["tokens"]);
        assert_eq!(
            fs::read(d.join(file)).unwrap(),
            fs::read(d.join("ref")).unwrap()
        );
        assert_eq!(result["plan"]["prefill"]["passes"], 7usize.div_ceil(size));
    }
    failure(run(&["--prefill-chunk", "1"]), "--kv-cache");
    failure(run(&["--prefill-chunk", "0", "--kv-cache"]), "between");
    failure(
        run(&["--prefill-chunk", "2", "--kv-cache", "--trace", "bad"]),
        "single prefill",
    );
    assert!(!d.join("bad").exists());
}
