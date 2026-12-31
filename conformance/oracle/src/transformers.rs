//! Small, randomly initialized local checkpoints with independently
//! recorded eager forward passes. No pretrained weights or model download.
use super::binary::Archive;
use super::*;
fn read(trace: &Archive, key: &str) -> Result<Vec<Vec<f32>>> {
    let (dtype, shape, data) = trace.tensor(key)?;
    let [rows, cols]: [usize; 2] = serde_json::from_value(shape.clone())?;
    ensure!(
        *dtype == "F32"
            && rows > 0
            && cols > 0
            && rows.checked_mul(cols).and_then(|size| size.checked_mul(4)) == Some(data.len()),
        "invalid {key} tensor"
    );
    Ok(data
        .chunks_exact(4 * cols)
        .map(|line| {
            line.chunks_exact(4)
                .map(|x| f32::from_le_bytes(x.try_into().unwrap()))
                .collect()
        })
        .collect())
}
fn top(row: &[f32]) -> usize {
    (1..row.len()).fold(0, |best, i| if row[i] > row[best] { i } else { best })
}
fn forward(
    cli: &Path,
    dir: &Path,
    file: &Path,
    model: &Path,
    ids: &Value,
    name: &str,
) -> Result<(Archive, Value)> {
    let trace = dir.join(format!("{name}.safetensors"));
    let doc: Value = serde_json::from_slice(&run(Command::new(cli)
        .current_dir(dir)
        .args(["model", "generate"])
        .arg(file)
        .arg(model)
        .arg(ids.to_string())
        .args(["--steps", "1", "--device", "cpu", "--trace"])
        .arg(&trace))?)?;
    Ok((Archive::open(&trace)?, doc))
}
fn model_check(cli: &Path, name: &str) -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let model = Path::new(BASE).join("fixtures").join(name);
    let source = root()
        .join("examples/transformers")
        .join(format!("{name}.ebo"));
    let cases: [Value; 2] = serde_json::from_slice(&fs::read(model.join("answers.json"))?)?;
    let mut outputs = vec![];
    let tol = Tolerance {
        rtol: 1.3e-6,
        atol: 1e-5,
    };
    for (index, case) in cases.iter().enumerate() {
        let (trace, report) = forward(cli, dir, &source, &model, &case["ids"], &index.to_string())?;
        let logits = read(&trace, "logits")?;
        tol.check(&json!(logits), &case["logits"])
            .with_context(|| format!("{name} logits"))?;
        let reference: Vec<Vec<f32>> = serde_json::from_value(case["logits"].clone())?;
        ensure!(
            logits.iter().zip(&reference).all(|(a, b)| top(a) == top(b)),
            "top ID changed"
        );
        ensure!(
            report["generated"] == json!([top(reference.last().context("empty prompt")?)]),
            "generated ID changed"
        );
        let states = case["states"].as_array().context("missing hidden states")?;
        ensure!(
            states.len() == 3,
            "expected two layers and normalized state"
        );
        for (i, expected) in states.iter().enumerate() {
            tol.check(&json!(read(&trace, &format!("state.{i}"))?), expected)
                .with_context(|| format!("{name} state {i}"))?;
        }
        outputs.push(logits);
    }
    ensure!(
        outputs[0][..4] == outputs[1][..4] && outputs[0][4] != outputs[1][4],
        "future token isolation failed"
    );
    let text = fs::read_to_string(&source)?;
    let edited = text.replace("finish(x + mix(", "finish(x + 0 * mix(");
    ensure!(text != edited, "attention ablation no longer applies");
    let file = dir.join("ablated.ebo");
    fs::write(&file, edited)?;
    let (trace, _) = forward(cli, dir, &file, &model, &cases[0]["ids"], "ablated")?;
    let ablated = read(&trace, "logits")?;
    ensure!(
        ablated.len() == 5
            && ablated.iter().all(|r| r.len() == 32)
            && ablated
                .iter()
                .flatten()
                .zip(outputs[0].iter().flatten())
                .any(|(x, y)| (x - y).abs() > 1e-8 + 1e-5 * y.abs()),
        "attention edit did not change logits"
    );
    if name == "gpt2" {
        fs::write(
            &file,
            r#"logits=reshape(weights::("wte.weight"),[3/2,16])."#,
        )?;
        let bad = Command::new(cli)
            .args(["model", "generate"])
            .arg(&file)
            .arg(&model)
            .args(["[1]", "--steps", "1"])
            .output()?;
        ensure!(
            !bad.status.success()
                && String::from_utf8_lossy(&bad.stderr).contains("expected a nonnegative integer"),
            "fractional head size not rejected"
        );
    }
    Ok(())
}
pub(super) fn check(cli: &Path) -> Result<()> {
    for name in ["gpt2", "qwen3"] {
        model_check(cli, name).with_context(|| name)?;
    }
    Ok(())
}
