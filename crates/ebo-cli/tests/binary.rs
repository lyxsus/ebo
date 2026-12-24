mod common;
use common::{example, failure, invoke, put, report, success};
use ebo_binary::{Archive, Tensor, digest};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs,
    path::Path,
    process::{Command, Output},
};

const SKILL: &str = include_str!("fixtures/e183/skill.ebo");

fn cli(dir: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_ebo"))
        .current_dir(dir)
        .args(args)
        .output()
        .unwrap()
}
fn value(dir: &Path, source: &str) -> Value {
    let p = put(dir, "source.ebo", source);
    report(dir, &p, &["run", "--checked", "--json", "--select", "test"])["values"]["test"].clone()
}

#[test]
fn literals_contracts_and_indexing() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let sample = example("binary/tensors.ebo");
    let r = report(d, &sample, &["run", "--checked", "--json"]);
    assert_eq!(
        r["values"]["test"],
        json!([
            [2, 3],
            [[0], [2]],
            [[2, 3], [0, 1], [2, 3]],
            1,
            "e4",
            [-4, 3]
        ])
    );
    assert_eq!(r["values"]["weights"]["bytes"], 16);
    assert_eq!(r["values"]["small"], r["values"]["same"]);
    assert_eq!(
        value(
            d,
            r#"
        read(n,x: UInt3[n,2]) = x[0,1].
        x = UInt3[[1,2],[3,4]].
        y: Tensor = reshape(x,[4]).
        test = [read(2,x), at(y,3), toList(gather(x, [1,1,0],1)), toList(y[UInt2[3,0,2]]), toList(hex"ff00"[[1,0]]), toBase64(bits)].
        bits: Buffer = concat(hex"00",hex"ff").
    "#
        ),
        json!([2, 4, [[2, 2, 1], [4, 4, 3]], [4, 1, 3], [0, 255], "AP8="])
    );
    assert_eq!(
        value(
            d,
            r#"x: Float32[2] = [-0.0,1.0]. test = toHex(tensorBytes(x))."#
        ),
        "000000800000803f"
    );
    assert_eq!(
        value(
            d,
            r#"x: UInt64[1] = [18446744073709551615]. test = toHex(tensorBytes(x))."#
        ),
        "ffffffffffffffff"
    );
    assert_eq!(value(d, r#"UInt3 = [9,8]. test = UInt3[1]."#), 8);
    assert_eq!(
        value(d, r#"x = tensor("Int8", [], hex"ff"). test = toList(x)."#),
        -1
    );
    assert_eq!(
        value(d, r#"x: Bit[2,0,5] = [[],[]]. test = shapeOf(x)."#),
        json!([2, 0, 5])
    );
    assert_eq!(
        value(d, r#"x: Bit[0,1048577] = hex"". test = toList(x)."#),
        json!([])
    );
    assert_eq!(
        value(
            d,
            r#"x: Float16[1] = hex"017e". test = toHex(tensorBytes(x))."#
        ),
        "017e"
    );
}

#[test]
fn malformed_literals_fail_early_and_dynamic_checks_keep_source_locations() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    for (source, needle) in [
        ("x: UInt2[2,2] = [[1,2],[0]].", "ragged"),
        ("x: UInt2[1] = [4].", "outside UInt2"),
        ("x: Int3[1] = [-5].", "outside Int3"),
        ("x: UInt8[2] = [1].", "inferred"),
        ("x: UInt3[1] = hex\"80\".", "padding"),
        ("x: Float32[2] = base64\"AA==\".", "needs 8 bytes"),
        ("x: UInt3[1] = base64\"?!\".", "invalid base64"),
    ] {
        let path = put(d, "bad.ebo", source);
        let checked = invoke(d, &path, &["check"]);
        assert!(!checked.status.success());
        assert!(
            String::from_utf8_lossy(&checked.stderr).contains(needle),
            "{checked:?}"
        );
        failure(invoke(d, &path, &["run", "--checked"]), needle);
    }
    for (source, needle) in [
        (
            r#"x: Bit[524289,1,0] = hex"". test = toList(x)."#,
            "materialization budget",
        ),
        ("x = UInt3[1,2][2].", "bounds"),
        ("x = [1,2][-1].", "nonnegative"),
        ("x = UInt2[[1],[0,1]].", "ragged"),
        ("x = gather(UInt3[1,2],[1,2]).", "bounds"),
        ("x = tensor(\"UInt65\",[1]).", "width"),
        ("x = reshape(UInt2[1],[3]).", "reshape"),
        ("x = UInt2[1]. y: Int2[1] = x.", "mismatch"),
        ("x: Float16[1] = hex\"017e\". y=x[0].", "nonfinite"),
        ("x: UInt8[1] = [1]. y = x[0,0].", "cannot index"),
    ] {
        let path = put(d, "bad.ebo", source);
        assert!(failure(invoke(d, &path, &["run", "--checked"]), needle).contains("bad.ebo:"));
    }
}

#[test]
fn literal_inline_and_external_e183_agree_with_every_original_transition() {
    assert_eq!(
        digest(SKILL.as_bytes()),
        "7daadeeab42a769c6705d2297886b95c6063b9a154f78704b6eddfaf45940c3e"
    );
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let source = fs::read_to_string(example("binary/controller.ebo")).unwrap();
    put(d, "controller.ebo", &source);
    let calls = (0..64)
        .map(|i| format!("kernel([{},{}],{})", i / 16, i / 4 % 4, i % 4))
        .collect::<Vec<_>>()
        .join(",");
    let evaluate = |code: &str| {
        value(
            d,
            &format!(
                "{}\ntest = [{calls}].",
                code.split("test =").next().unwrap()
            ),
        )
    };
    let expected = evaluate(SKILL);
    assert_eq!(expected[0], json!([[0, 1], [2, 3, 0, 3]]));
    assert_eq!(expected.as_array().unwrap().len(), 64);
    assert_eq!(evaluate(&source), expected);
    let args = [
        "model",
        "tensor",
        "export",
        "controller.ebo",
        "model.safetensors",
        "orders",
        "states",
        "identifiers",
    ];
    success(cli(d, &args));
    failure(cli(d, &args), "cannot create");
    let raw = fs::read(d.join("model.safetensors")).unwrap();
    let info: Value = serde_json::from_str(&success(cli(
        d,
        &["model", "tensor", "inspect", "model.safetensors"],
    )))
    .unwrap();
    assert_eq!(info["mapped"], true);
    for (name, bytes) in [("states", 8), ("orders", 24), ("identifiers", 16)] {
        assert_eq!(info["tensors"][name]["bytes"], bytes);
    }
    let tail = &source[source.find("probeSeed =").unwrap()..];
    let imports = "{ UInt2, UInt3, UInt16 } = std::types. { toList } = std::tensor. { concat } = std::prelude. ";
    let external = format!(
        r#"{imports}m=src::"./model.safetensors". states: UInt2[2,4,4]=m::states. orders: UInt3[2,4,4,2]=m::orders. identifiers=m::identifiers. {tail}"#
    );
    assert_eq!(evaluate(&external), expected);
    let inline = ["states", "orders", "identifiers"]
        .map(|n| {
            success(cli(
                d,
                &["model", "tensor", "inline", "model.safetensors", n],
            ))
        })
        .join("");
    assert_eq!(evaluate(&format!("{imports}{inline}{tail}")), expected);
    success(cli(
        d,
        &[
            "model",
            "tensor",
            "roundtrip",
            "model.safetensors",
            "copy.safetensors",
        ],
    ));
    assert_eq!(raw, fs::read(d.join("copy.safetensors")).unwrap());
    success(cli(
        d,
        &[
            "model",
            "tensor",
            "export",
            "controller.ebo",
            "again.safetensors",
            "identifiers",
            "orders",
            "states",
        ],
    ));
    assert_eq!(raw, fs::read(d.join("again.safetensors")).unwrap());
}

#[test]
fn dynamic_tensor_names_are_data_and_cannot_inject_source() {
    let dir = tempfile::tempdir().unwrap();
    let d = dir.path();
    let t = Tensor::new("UInt8".parse().unwrap(), vec![1], vec![42].into()).unwrap();
    let tensors = [
        "layer.0.weight",
        "x = 2. injected",
        "graph",
        "normal",
        "https://example.org/key",
        "layer::mix",
    ]
    .into_iter()
    .map(|k| (k.to_string(), t.clone()))
    .collect();
    fs::write(
        d.join("m.safetensors"),
        Archive::encode(&tensors, BTreeMap::new())
            .unwrap()
            .as_slice(),
    )
    .unwrap();
    assert_eq!(
        value(
            d,
            r#"m = import("m.safetensors"). test = [m::("layer.0.weight")[0],m::("graph")[0],m::normal[0]]."#
        ),
        json!([42, 42, 42])
    );
    let explicit = put(
        d,
        "typed.ebo",
        r#"
        m = src::"./m.safetensors".
        key = "layer.0.weight".
        test = [m::"layer.0.weight"[0], m::(key)[0], src::m::"layer.0.weight"[0],
                m::<https://example.org/key>[0], m::normal[0], m::"x = 2. injected"[0], m::"layer::mix"[0]].
    "#,
    );
    success(invoke(d, &explicit, &["package", "fetch", "--offline"]));
    assert_eq!(
        report(
            d,
            &explicit,
            &[
                "run",
                "--checked",
                "--locked",
                "--offline",
                "--json",
                "--select",
                "test"
            ]
        )["values"]["test"],
        json!([42, 42, 42, 42, 42, 42, 42])
    );
    let p = put(
        d,
        "bad.ebo",
        r#"m=import("m.safetensors"). test = m::injected."#,
    );
    failure(invoke(d, &p, &["package", "link"]), "missing export");
}

#[test]
fn query_answers_become_tensors_and_triples() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("rows.ebo");
    std::fs::write(
        &file,
        r#"
        ...std::prelude.
        { rowTensors, tensorGraph } = std::collections.
        { toList } = std::tensor.
        :: = <urn:t:>.
        g = graph { x { w 1; v y }. y { w 2.5; v "z" }. u w "many". }.
        mixed = rowTensors(match(snapshot(g), pattern(?s, ?o) { ?s v ?o. })).
        numbers = rowTensors(match(snapshot(g), pattern(?n) { x w ?n. })).
        none = rowTensors(match(snapshot(g), pattern(?n) { u v ?n. })).
        back = tensorGraph(mixed::terms, mixed::columns::s, ::seen, mixed::columns::o).
        answer = [
            mixed::terms,
            toList(mixed::columns::s),
            toList(mixed::columns::o),
            toList(numbers::columns::n),
            toList(none::columns::n),
            count(match(snapshot(back), pattern(?s, ?o) { ?s seen ?o. }))
        ].
        "#,
    )
    .unwrap();
    let out = std::process::Command::new(env!("CARGO_BIN_EXE_ebo"))
        .args(["run", "--json", "--select", "answer"])
        .arg(&file)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let answer = &v["values"]["answer"];
    assert_eq!(answer[0].as_array().unwrap().len(), 3, "{answer}");
    assert_eq!(answer[1], serde_json::json!([0, 1]));
    assert_eq!(answer[2], serde_json::json!([1, 2]));
    assert_eq!(answer[3], serde_json::json!([1]));
    assert_eq!(answer[4], serde_json::json!([]));
    assert_eq!(answer[5], 2);
}
