//! Independent fixture driver. The candidate is always a separate process.
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::{
    env,
    fmt::Write,
    fs,
    path::{Path, PathBuf},
    process::Command,
};
mod atlas;
mod binary;
mod numerical;
mod transformers;
const BASE: &str = env!("CARGO_MANIFEST_DIR");
fn root() -> PathBuf {
    Path::new(BASE)
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_owned()
}
fn fixture(name: &str) -> Result<Value> {
    Ok(serde_json::from_slice(&fs::read(
        Path::new(BASE)
            .join("fixtures")
            .join(format!("{name}.json")),
    )?)?)
}
fn run(cmd: &mut Command) -> Result<Vec<u8>> {
    let result = cmd.output()?;
    ensure!(
        result.status.success(),
        "{cmd:?}: {}",
        String::from_utf8_lossy(&result.stderr)
    );
    Ok(result.stdout)
}
#[derive(Clone, Copy)]
struct Tolerance {
    rtol: f64,
    atol: f64,
}
impl Tolerance {
    fn check(self, actual: &Value, expected: &Value) -> Result<()> {
        match (actual, expected) {
            (Value::Array(xs), Value::Array(ys)) => {
                ensure!(
                    xs.len() == ys.len(),
                    "wrong extent {} vs {}",
                    xs.len(),
                    ys.len()
                );
                for (i, (x, y)) in xs.iter().zip(ys).enumerate() {
                    self.check(x, y).with_context(|| format!("element {i}"))?;
                }
            }
            (Value::Number(x), Value::Number(y)) => {
                let a = x.as_f64().context("invalid actual")?;
                let b = y.as_f64().context("invalid reference")?;
                ensure!(
                    (a - b).abs() <= self.atol + self.rtol * b.abs(),
                    "{a} != {b}"
                );
            }
            _ => ensure!(actual == expected, "{actual} != {expected}"),
        }
        Ok(())
    }
}
fn workload(name: &str) -> Result<String> {
    Ok(fs::read_to_string(
        Path::new(BASE)
            .join("workloads")
            .join(format!("{name}.ebo")),
    )?)
}
fn program(suite: &str, row: &Value) -> Result<(String, Tolerance)> {
    let dtype = row["dtype"].as_str().context("missing precision")?;
    let mut src = String::new();
    for (k, x) in row["inputs"].as_object().context("missing inputs")? {
        writeln!(src, "{k}={dtype}{x}.")?;
    }
    if let Some(expr) = row["expression"].as_str() {
        writeln!(src, "f(x)={expr}.")?;
    }
    let first = dtype == "Float32";
    ensure!(first || dtype == "Float64", "unknown precision");
    let mut body = suite;
    let eps = match suite {
        "autodiff" => {
            if first {
                4e-5
            } else {
                3e-10
            }
        }
        "higher" => {
            writeln!(src, "eta={dtype}(0.01).")?;
            if first { 2e-4 } else { 2e-9 }
        }
        "numerical" => {
            if first {
                5e-5
            } else {
                2e-11
            }
        }
        "training" => {
            let kind = row["kind"].as_str().context("missing optimizer")?;
            ensure!(matches!(kind, "sgd" | "adamw"), "unknown optimizer");
            src.push_str(&workload(kind)?);
            if first { 1e-5 } else { 2e-12 }
        }
        "adapters" => {
            let bits = row["bits"].as_u64().context("missing bits")?;
            if row["boundary"] == true {
                writeln!(src, "q=quantize(w,Int{bits}).")?;
                body = "boundary";
            } else if bits == 0 {
                src.push_str("base=freeze(W). extra=[].\n");
            } else {
                writeln!(
                    src,
                    "base=freeze(quantize(W,Int{bits})). q(w)=fakeQuantize(w,Int{bits},backward:\"straightThrough\")."
                )?;
                src.push_str(&workload("quantized")?);
            }
            if first { 3e-5 } else { 3e-11 }
        }
        "causal_training" => {
            src = fs::read_to_string(root().join("examples/training/causal.ebo"))?;
            src.push_str(&workload(suite)?);
            for i in 0..32 {
                writeln!(src, "s{}=update(s{i},{i}).", i + 1)?;
            }
            writeln!(
                src,
                "history=[{}].",
                (0..33)
                    .map(|i| format!("report(s{i})"))
                    .collect::<Vec<_>>()
                    .join(",")
            )?;
            return Ok((
                src,
                Tolerance {
                    rtol: 1e-8,
                    atol: 1e-10,
                },
            ));
        }
        _ => bail!("unknown suite {suite}"),
    };
    src.push_str(&workload(body)?);
    Ok((
        src,
        Tolerance {
            rtol: eps,
            atol: eps,
        },
    ))
}
fn check(cli: &Path, suite: &str, row: &Value) -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (src, tol) = program(suite, row)?;
    let path = dir.path().join("test.ebo");
    fs::write(&path, src)?;
    let doc: Value = serde_json::from_slice(&run(Command::new(cli)
        .current_dir(dir.path())
        .args([
            "run",
            "--device",
            "cpu",
            "--checked",
            "--offline",
            "--json",
            "--select",
            if suite == "causal_training" {
                "history"
            } else {
                "test"
            },
        ])
        .arg(&path))?)?;
    let got = &doc["values"][if suite == "causal_training" {
        "history"
    } else {
        "test"
    }];
    let expected = &row["expected"];
    if suite == "numerical" {
        return numerical::check(tol, row, got);
    }
    if row["boundary"] == true {
        ensure!(got[0] == expected[0], "signed codes changed");
    }
    if suite == "autodiff" && row["dtype"] == "Float64" {
        Tolerance {
            rtol: 2e-7,
            atol: 2e-8,
        }
        .check(&got[5], &row["finite"])?;
    }
    tol.check(got, expected)
}
fn main() -> Result<()> {
    let mut args = env::args().skip(1);
    let cli = PathBuf::from(
        args.next()
            .context("usage: ebo-reference CLI [SUITE ...]")?,
    )
    .canonicalize()?;
    let chosen = args.collect::<Vec<_>>();
    let suites = [
        ("atlas", 7),
        ("transformers", 2),
        ("binary", 16),
        ("adapters", 10),
        ("autodiff", 22),
        ("higher", 8),
        ("numerical", 24),
        ("training", 4),
        ("causal_training", 1),
    ];
    for selected in &chosen {
        ensure!(
            suites.iter().any(|(s, _)| s == selected),
            "unknown suite {selected}"
        );
    }
    for (suite, count) in suites {
        if !chosen.is_empty() && !chosen.iter().any(|s| s == suite) {
            continue;
        }
        if suite == "transformers" {
            transformers::check(&cli)?;
            println!("transformers: 2 passed");
            continue;
        }
        if suite == "atlas" {
            atlas::check(&cli)?;
            println!("atlas: 7 revisions and 5 replies passed");
            continue;
        }
        let data = fixture(suite)?;
        let rows = data.as_array().context("expected case list")?;
        ensure!(rows.len() == count, "incorrect case count in {suite}");
        if suite == "binary" {
            binary::check(&cli, rows)?;
        } else {
            for (i, row) in rows.iter().enumerate() {
                check(&cli, suite, row).with_context(|| format!("{suite} case {i}"))?;
            }
        }
        println!("{suite}: {count} passed");
    }
    Ok(())
}
#[test]
fn rejects_drift_and_shape_loss() {
    let tol = Tolerance {
        rtol: 1e-4,
        atol: 1e-8,
    };
    for x in [json!([1.01]), json!([]), json!([[1.0]]), json!([null])] {
        assert!(tol.check(&x, &json!([1.0])).is_err());
    }
}
