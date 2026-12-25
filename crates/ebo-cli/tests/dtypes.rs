//! Narrow tensor elements work wherever Float32 does.
use std::process::Command;

fn run(name: &str, source: &str) -> String {
    let file = std::env::temp_dir().join(format!("ebo-{name}-{}.ebo", std::process::id()));
    std::fs::write(&file, source).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_ebo"))
        .args(["run", "--select", "result"])
        .arg(&file)
        .output()
        .unwrap();
    std::fs::remove_file(file).unwrap();
    String::from_utf8([out.stdout, out.stderr].concat()).unwrap()
}

#[test]
fn sixteen_bit_floats_compute_as_float32() {
    let source = |dtype: &str| {
        format!(
            "...std::prelude.\n...std::tensor.\n...std::nn.\n{{ exp }} = std::math.\n\
             x = tensor(\"{dtype}\", [[1, 2], [3, 4]]).\n\
             result = [sum(x), mean(x), sum(x @ x), sum(exp(x)), sum(relu(x) * x), \
             argmax(reshape(x, [4])), sum(transpose(x))].\n"
        )
    };
    let wide = run("fp32", &source("Float32"));
    assert!(wide.starts_with("result = [10.0, 2.5, 54.0,"), "{wide}");
    for dtype in ["Float16", "BFloat16"] {
        assert_eq!(run(dtype, &source(dtype)), wide, "{dtype}");
    }
}

#[test]
fn integer_tensors_add_multiply_and_sum_exactly() {
    let source = |body: &str| {
        format!(
            "...std::prelude.\n...std::tensor.\n{{ argmax }} = std::nn.\n\
             x = tensor(\"Int8\", [[100, -2], [3, 4]]).\nresult = {body}.\n"
        )
    };
    let said = run(
        "int",
        &source(
            "[sum(x), sum(x - 1), sum(-x), sum(x - x + x), sum(transpose(x)), argmax(reshape(x, [4]))]",
        ),
    );
    assert_eq!(said, "result = [105, 101, -105, 105, 105, 0]\n");
    let said = run("overflow", &source("x * x"));
    assert!(said.contains("10000 does not fit Int8"), "{said}");
}
