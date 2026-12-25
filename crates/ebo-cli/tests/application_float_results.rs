use serde_json::{Value, json};
use std::process::Command;

mod common;
use common::{failure, put, success};

fn apply(path: &std::path::Path, function: &str, arguments: &str) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_ebo"))
        .args(["apply", path.to_str().unwrap(), function, arguments])
        .output()
        .unwrap()
}

#[test]
fn nested_finite_results_are_json_numbers() {
    let dir = tempfile::tempdir().unwrap();
    let path = put(
        dir.path(),
        "finite.ebo",
        r#"
...std::prelude.
...std::nn::prelude.
{ fromHex } = std::binary.

pub result(input) = (
    old: input,
    wide: toList(tensor("Float64", [5], fromHex("00000000000000800100000000000000ffffffffffffef7f000000000000f03f9a9999999999b93f"))),
    narrow: toList(tensor("Float32", [4], fromHex("0000008001000000ffff7f7fcdcccc3d")))
).
"#,
    );
    let raw = success(apply(&path, "result", r#"[{"n":7,"s":"kept","b":true}]"#));
    let wire: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(wire["old"], json!({"n":7,"s":"kept","b":true}));
    let wide = [-0.0, f64::from_bits(1), f64::MAX, 1.0, 0.1];
    let narrow = [
        -0.0,
        f64::from(f32::from_bits(1)),
        f64::from(f32::MAX),
        f64::from(0.1_f32),
    ];
    for (field, expected) in [("wide", wide.as_slice()), ("narrow", narrow.as_slice())] {
        let actual = wire[field].as_array().unwrap();
        assert_eq!(actual.len(), expected.len());
        for (number, expected) in actual.iter().zip(expected) {
            assert!(number.is_number());
            let decoded: f64 = number.to_string().parse().unwrap();
            assert_eq!(decoded.to_bits(), expected.to_bits());
        }
    }
}

#[test]
fn nonfinite_scalars_still_refuse_without_a_result() {
    let dir = tempfile::tempdir().unwrap();
    let path = put(
        dir.path(),
        "nonfinite.ebo",
        r#"
...std::prelude.
...std::nn::prelude.
{ fromHex } = std::binary.

pub nan() = toList(tensor("Float64", [1], fromHex("000000000000f87f"))).
pub positive() = toList(tensor("Float64", [1], fromHex("000000000000f07f"))).
pub negative() = toList(tensor("Float64", [1], fromHex("000000000000f0ff"))).
"#,
    );
    for function in ["nan", "positive", "negative"] {
        failure(
            apply(&path, function, "[]"),
            "nonfinite scalar, use tensorBytes for bit-preserving access",
        );
    }
}
