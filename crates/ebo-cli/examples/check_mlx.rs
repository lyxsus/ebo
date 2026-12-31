//! Compare native and lowered logits, including a source-level intervention.
use ebo_binary::{Archive, Bytes, Scalar, Tensor};
use serde_json::{Value, json};
use std::{collections::BTreeMap, env, fs, path::Path, process::Command};

fn compare(root: &Path, body: &str, ids: &[usize], cached: bool) -> Value {
    compare_projection(root, body, ids, cached, false)
}
fn compare_projection(
    root: &Path,
    body: &str,
    ids: &[usize],
    cached: bool,
    bf16_output: bool,
) -> Value {
    let tmp = tempfile::tempdir().unwrap();
    let program = tmp.path().join("decoder.ebo");
    fs::write(&program, body).unwrap();
    let run = |device: &str| {
        let file = tmp.path().join(format!("{device}.safetensors"));
        let mut cmd = Command::new(
            env::current_exe()
                .unwrap()
                .parent()
                .unwrap()
                .parent()
                .unwrap()
                .join("ebo"),
        );
        cmd.args(["model", "generate"])
            .arg(&program)
            .arg(root)
            .args([&json!(ids).to_string(), "--steps", "3", "--device", device]);
        if cached {
            cmd.arg("--kv-cache");
            if device == "mlx" {
                cmd.args(["--prefill-chunk", "2"]);
            }
        }
        let out = cmd.arg("--logits").arg(&file).output().unwrap();
        assert!(
            out.status.success(),
            "{device}: {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let data: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(data["device"], device);
        let raw = Archive::decode(Bytes::snapshot(&file).unwrap()).unwrap();
        (data["generated"].clone(), raw.tensors()["logits"].clone())
    };
    let (expected, cpu) = run("cpu");
    let (actual, mlx) = run("mlx");
    assert_eq!(actual, expected);
    assert_eq!(cpu.shape(), mlx.shape());
    assert_eq!(cpu.shape()[0], ids.len());
    let mut max = 0f64;
    for i in 0..cpu.len() {
        let (Scalar::Float(a), Scalar::Float(b)) = (cpu.get(i).unwrap(), mlx.get(i).unwrap())
        else {
            panic!("expected float")
        };
        let delta = (a - b).abs();
        if bf16_output {
            // This fixture's operands and sums are exact binary fractions.
            // The final BF16 product rounds once before widening to FP32.
            let rounded =
                Tensor::from_values("BFloat16".parse().unwrap(), vec![1], &[Scalar::Float(a)])
                    .unwrap();
            assert_eq!(rounded.get(0).unwrap(), Scalar::Float(b), "logit {i}");
        } else {
            assert!(delta < 0.002 + 0.0001 * a.abs(), "logit {i}: {a} != {b}");
        }
        max = max.max(delta);
    }
    println!(
        "{} logits, max absolute error {max}, generated {actual}",
        cpu.len()
    );
    actual
}

fn check_grouped_attention() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    let cfg = json!({"vocab_size":17,"max_position_embeddings":32,
        "num_hidden_layers":2,"head_dim":32,"num_attention_heads":2,
        "num_key_value_heads":1,"rms_norm_eps":1e-6,"rope_theta":1000000});
    fs::write(root.join("config.json"), cfg.to_string()).unwrap();
    let mut weights = BTreeMap::new();
    let mut seed = 13u32;
    let mut add = |key: String, shape: Vec<usize>| {
        let values = (0..shape.iter().product::<usize>())
            .map(|_| {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                Scalar::Float(if shape.len() == 1 {
                    1.0
                } else {
                    (seed as f64 / u32::MAX as f64 - 0.5) * 0.2
                })
            })
            .collect::<Vec<_>>();
        weights.insert(
            format!("{key}.weight"),
            Tensor::from_values("Float32".parse().unwrap(), shape, &values).unwrap(),
        );
    };
    add("model.embed_tokens".into(), vec![17, 64]);
    add("model.norm".into(), vec![64]);
    add("lm_head".into(), vec![17, 64]);
    for i in 0..2 {
        for (name, shape) in [
            ("self_attn.q_proj", vec![64, 64]),
            ("self_attn.k_proj", vec![32, 64]),
            ("self_attn.v_proj", vec![32, 64]),
            ("self_attn.o_proj", vec![64, 64]),
            ("self_attn.q_norm", vec![32]),
            ("self_attn.k_norm", vec![32]),
            ("input_layernorm", vec![64]),
            ("post_attention_layernorm", vec![64]),
            ("mlp.gate_proj", vec![128, 64]),
            ("mlp.up_proj", vec![128, 64]),
            ("mlp.down_proj", vec![64, 128]),
        ] {
            add(format!("model.layers.{i}.{name}"), shape);
        }
    }
    let bytes = Archive::encode(&weights, BTreeMap::new()).unwrap();
    fs::write(root.join("model.safetensors"), bytes.as_slice()).unwrap();
    let prompt = [3, 2, 1, 8, 6];
    let cached = compare(
        root,
        include_str!("../../../examples/transformers/qwen3-cached.ebo"),
        &prompt,
        true,
    );
    assert_eq!(
        cached,
        compare(
            root,
            include_str!("../../../examples/transformers/qwen3.ebo"),
            &prompt,
            false
        )
    );
}

// Binary fractions make the dense BF16 and affine forms exactly equivalent.
// Exercise both embedding lookup and the tied output, including missing head aliases.
fn check_storage() {
    let mut results = vec![];
    for packed in [false, true] {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let mut cfg = json!({"vocab_size":8,"n_positions":16,"tie_word_embeddings":true});
        let mut weights = BTreeMap::new();
        let mut codes = vec![];
        let mut dense = vec![];
        for row in 0..8u32 {
            for word in 0..8 {
                let mut bits = 0u32;
                for j in 0..8 {
                    let code = if j == row { 15 } else { (row + word + j) % 5 };
                    bits |= code << (4 * j);
                    dense.push(Scalar::Float((code as f64 - 4.0) / 16.0));
                }
                codes.extend(bits.to_le_bytes());
            }
        }
        let table = if packed {
            cfg["quantization"] = json!({"group_size":64,"bits":4});
            for (suffix, v) in [("scales", 0.0625), ("biases", -0.25)] {
                weights.insert(
                    format!("model.embed_tokens.{suffix}"),
                    Tensor::from_values(
                        "BFloat16".parse().unwrap(),
                        vec![8, 1],
                        &[Scalar::Float(v); 8],
                    )
                    .unwrap(),
                );
            }
            Tensor::new("UInt32".parse().unwrap(), vec![8, 8], codes.into()).unwrap()
        } else {
            Tensor::from_values("BFloat16".parse().unwrap(), vec![8, 64], &dense).unwrap()
        };
        weights.insert("model.embed_tokens.weight".into(), table);
        fs::write(root.join("config.json"), cfg.to_string()).unwrap();
        let bytes = Archive::encode(&weights, BTreeMap::new()).unwrap();
        fs::write(root.join("model.safetensors"), bytes.as_slice()).unwrap();
        let body = if packed {
            r#"p(k)=quantizedWeight(weights::(format(k,".weight")),weights::(format(k,".scales")),offsets: weights::(format(k,".biases")),groupSize: 64).
            x=gather(p("model.embed_tokens"),tokens).
            logits=linear(x,p("lm_head"))."#
        } else {
            r#"x=gather(weights::("model.embed_tokens.weight"),tokens).
            logits=x @ transpose(weights::("lm_head.weight"),0,1)."#
        };
        results.push(compare_projection(
            root,
            body,
            &[0, 1, 3, 6],
            false,
            !packed,
        ));
    }
    assert_eq!(results[0], results[1]);
}

fn main() {
    check_storage();
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    fs::write(
        root.join("config.json"),
        r#"{"vocab_size":3,"n_positions":16,"layers":2}"#,
    )
    .unwrap();
    let w = Tensor::from_values(
        "Float32".parse().unwrap(),
        vec![3, 3],
        &[0., 2., -1., -1., 0., 2., 2., -1., 0.].map(Scalar::Float),
    )
    .unwrap();
    let bytes = Archive::encode(&BTreeMap::from([("lookup".into(), w)]), BTreeMap::new()).unwrap();
    fs::write(root.join("model.safetensors"), bytes.as_slice()).unwrap();
    let body = r#"step(x,i)=x+x. y=iterate(gather(weights::lookup,tokens),config::layers,step). logits=y."#;
    let base = compare(root, body, &[0, 1, 2], false);
    let edited = compare(
        root,
        &body.replace("logits=y.", "logits=-y."),
        &[0, 1, 2],
        false,
    );
    assert_ne!(base, edited);
    check_grouped_attention();
    if let Some(path) = env::args().nth(1) {
        let root = Path::new(&path);
        let prompt = [464, 3139, 286, 4881, 318];
        let source = include_str!("../../../examples/transformers/gpt2-cached.ebo");
        let original = compare(root, source, &prompt, true);
        let edited = compare(
            root,
            &source.replace("logits = hidden @", "logits = -hidden @"),
            &prompt,
            true,
        );
        assert_ne!(original, edited);
        assert_eq!(
            original,
            compare(
                root,
                include_str!("../../../examples/transformers/gpt2.ebo"),
                &prompt,
                false
            )
        );
    }
}
