use ebo_binary::{Archive, Scalar, Tensor};
use ebo_runtime::program::parallel::{Plan, dense::Activation};
use std::collections::BTreeMap;
const TINY: &str = r#"# Fixed synthetic inputs and weights. No imported model or external data.
...std::nn.
...std::tensor.
pub hidden() = relu(linear(
    tensor("Float64", [[1.5, -2.0], [-0.25, 0.75]]),
    tensor("Float64", [[0.5, -1.0], [-0.75, 0.25], [1.0, 1.0]])
)).
pub readoutTiny(h) = linear(h, tensor("Float64", [[0.5, -0.25, 0.75], [-1.0, 1.5, 0.5]])).
pub infer() = readoutTiny(hidden()).
"#;

#[test]
fn ordinary_cut_derives_roles_and_shapes_without_running_the_functions() {
    let cut = Plan::dense_cut("tiny.ebo", TINY, "infer").unwrap();
    assert_eq!(
        cut.source_sha256,
        "4c34cf2b91759190e04a088ef620c54b835f3caaba6430e075c49036223b6ca6"
    );
    assert_eq!(
        (cut.producer.as_str(), cut.consumer.as_str()),
        ("hidden", "readoutTiny")
    );
    assert_eq!(cut.activation.shape(), [2, 3]);
    assert_eq!(cut.output.shape(), [2, 2]);
    let other = TINY
        .replace("hidden", "features")
        .replace("readoutTiny", "heads")
        .replace(", [-0.25, 0.75]", "");
    let alt = Plan::dense_cut("alt.ebo", &other, "infer").unwrap();
    assert_eq!(
        (alt.producer.as_str(), alt.consumer.as_str()),
        ("features", "heads")
    );
    assert_eq!(alt.activation.shape(), [1, 3]);
    assert_eq!(alt.output.shape(), [1, 2]);
    assert_ne!(alt.source_sha256, cut.source_sha256);
    assert!(Plan::compile("tiny.ebo", TINY, "infer").is_err());
    let integer = Plan::compile("ints.ebo", "x = 4. y = x * 2.", "y").unwrap();
    assert_eq!(integer.tasks()[1].reads, ["x"]);
}

#[test]
fn ambiguous_dynamic_or_oversized_cuts_are_ineligible() {
    for (old, new) in [
        ("relu(", "sigmoid("),
        ("linear(h", "matmul(h"),
        ("linear(h", "linear(relu(h)"),
        ("Float64", "Float32"),
        ("1.5, -2.0", "1.5"),
        ("1.5, -2.0", "1.5+1.0, -2.0"),
        ("1.5, -2.0", "true, -2.0"),
        ("0.5, -0.25, 0.75", "0.5, -0.25"),
        ("[0.5, -0.25, 0.75], [-1.0, 1.5, 0.5]", "[0.5], [-1.0]"),
        ("pub hidden", "hidden"),
        ("readoutTiny(hidden())", "readoutTiny(infer())"),
        ("readoutTiny(h)", "readoutTiny(linear)"),
        ("hidden() =", "hidden(x) ="),
        ("...std::nn.", "...std::nn. pub relu(x) = x."),
        ("...std::tensor.", "...std::tensor. pub extra() = 1."),
        ("[[1.5, -2.0], [-0.25, 0.75]]", "[]"),
    ] {
        assert!(TINY.contains(old));
        assert!(
            Plan::dense_cut("bad.ebo", &TINY.replacen(old, new, 1), "infer").is_err(),
            "{old} -> {new}"
        );
    }
    // 120 cells fit the payload budget, but the header pushes it over.
    let text = TINY.replace("[1.5, -2.0], [-0.25, 0.75]", &["[1.5, -2.0]"; 40].join(","));
    assert!(
        Plan::dense_cut("big.ebo", &text, "infer")
            .unwrap_err()
            .contains("budget")
    );
}

fn tensor(dtype: &str, shape: [usize; 2]) -> Tensor {
    Tensor::from_values(
        dtype.parse().unwrap(),
        shape.to_vec(),
        &[2.75, 0., 0., 0., 0.375, 0.5].map(Scalar::Float),
    )
    .unwrap()
}

#[test]
fn canonical_activation_is_bit_exact_and_bounded() {
    let cut = Plan::dense_cut("tiny.ebo", TINY, "infer").unwrap();
    let spec = cut.activation;
    let t = tensor("Float64", [2, 3]);
    let raw = spec.encode(&t).unwrap();
    assert_eq!(raw.len(), 128);
    assert_eq!(
        raw.sha256(),
        "af3c0b8d8a7cf158549c5514b2dcbf28aeea362c4104d857838519d6ea500505"
    );
    assert_eq!(spec.decode(raw.as_slice()).unwrap(), t);
    assert!(cut.output.decode(raw.as_slice()).is_err());
    for bad in [
        &[][..],
        &raw.as_slice()[..127],
        &[0; Activation::MAX_BYTES + 1],
    ] {
        assert!(spec.decode(bad).is_err());
    }
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, -0.0] {
        let mut bytes = raw.as_slice().to_vec();
        bytes[80..88].copy_from_slice(&value.to_le_bytes());
        if value.is_finite() {
            assert_eq!(
                spec.encode(&spec.decode(&bytes).unwrap())
                    .unwrap()
                    .as_slice(),
                bytes
            );
        } else {
            assert!(spec.decode(&bytes).is_err());
        }
    }
    let mut padded = raw.as_slice().to_vec();
    assert_eq!(padded[79], b' ');
    padded[79] = b'\t';
    assert!(spec.decode(&padded).is_err());
    for (name, cell, metadata) in [
        ("other", t.clone(), BTreeMap::new()),
        ("activation", tensor("Float32", [2, 3]), BTreeMap::new()),
        ("activation", tensor("Float64", [3, 2]), BTreeMap::new()),
        (
            "activation",
            t.clone(),
            BTreeMap::from([("extra".into(), "x".into())]),
        ),
    ] {
        let wrong = Archive::encode(&BTreeMap::from([(name.into(), cell)]), metadata).unwrap();
        assert!(spec.decode(wrong.as_slice()).is_err());
    }
}

#[test]
fn readout_descriptor_matches_recorded_bytes_and_refuses_extra_tensors() {
    let cut = Plan::dense_cut("tiny.ebo", TINY, "infer").unwrap();
    let result = Tensor::from_values(
        "Float64".parse().unwrap(),
        vec![2, 2],
        &[1.375, -2.75, 0.28125, 0.8125].map(Scalar::Float),
    )
    .unwrap();
    let bytes = cut.output.encode(&result).unwrap();
    assert_eq!(bytes.len(), 112);
    assert_eq!(
        bytes.sha256(),
        "144c02c3c44829c0b26671a40e2393ef083e9ea01e67ff730883b46cbbeb180b"
    );
    assert_eq!(cut.output.decode(bytes.as_slice()).unwrap(), result);
    assert!(cut.activation.encode(&result).is_err());
    let extra = Archive::encode(
        &BTreeMap::from([
            ("activation".into(), result.clone()),
            ("second".into(), result),
        ]),
        BTreeMap::new(),
    )
    .unwrap();
    assert!(cut.output.decode(extra.as_slice()).is_err());
}
