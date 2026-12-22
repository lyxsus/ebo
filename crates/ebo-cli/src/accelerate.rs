//! The external XLA process receives numeric buffers only, never RDF terms.
use crate::app::{Result, link};
use ebo_runtime::{
    program::{Value, offline_call},
    tensor::{Algebra, Permission, Relation},
};
use serde_json::json;
use std::{
    io::Write,
    process::{Command, Stdio},
    time::Instant,
};

fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn dense(r: &Relation) -> Vec<u32> {
    let (m, n) = r.dimensions();
    let mut out = vec![0; m * n];
    for (&(i, j), &v) in r.entries() {
        out[i * n + j] = v as u32
    }
    out
}
#[derive(serde::Deserialize)]
struct Output {
    values: Vec<u32>,
    device: String,
    stablehlo: String,
}

fn xla(target: &str, shape: [usize; 3], a: &[u32], b: &[u32]) -> Result<Output> {
    let mut child =
        Command::new(std::env::var_os("EBO_PYTHON").unwrap_or_else(|| "python3".into()))
            .args(["-I", "-c", include_str!("xla.py"), target])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(err)?;
    let send = serde_json::to_writer(child.stdin.take().unwrap(), &json!([shape, a, b]));
    let result = child.wait_with_output().map_err(err)?;
    if !result.status.success() {
        return Err(format!(
            "XLA {target} execution failed, check JAX and device availability"
        ));
    }
    send.map_err(err)?;
    serde_json::from_slice(&result.stdout).map_err(err)
}

pub fn run(args: Vec<String>) -> Result<bool> {
    let [file, entry, flag, target, opts @ ..] = args.as_slice() else {
        return Err(
            "expected accelerate FILE FUNCTION --device DEVICE [--stablehlo OUTPUT]".into(),
        );
    };
    if flag != "--device" {
        return Err("expected --device".into());
    }
    let export = match opts {
        [] => None,
        [s, path]
            if s == "--stablehlo" && matches!(target.as_str(), "xla-cpu" | "cuda" | "tpu") =>
        {
            Some(path)
        }
        _ => return Err("StableHLO export requires an XLA device".into()),
    };
    let p = link(file)?;
    let mut session = ebo_runtime::tensor::DeviceSession::default();
    if entry.contains(',') && export.is_some() {
        return Err("use one entry for StableHLO".into());
    }
    for entry in entry.split(',') {
        let before = session.writes();
        let Value::Tuple(pair) = offline_call(&p, entry, vec![]).map_err(err)? else {
            return Err("expected two relations".into());
        };
        let [Value::Tensor(left), Value::Tensor(right)] = pair.as_slice() else {
            return Err("expected two keyed matrices".into());
        };
        let (m, k) = left.dimensions();
        let n = right.dimensions().1;
        if right.columns().is_none()
            || [m, k, n].contains(&0)
            || m.saturating_mul(k).saturating_mul(n) > 1 << 24
            || [m * k, k * n, m * n].iter().any(|&len| len > 1 << 20)
            || left
                .entries()
                .values()
                .chain(right.entries().values())
                .any(|&x| x != 1)
        {
            return Err(
                "expected nonempty binary relations within 1M cells and 16M products".into(),
            );
        }
        let start = Instant::now();
        let reference = left
            .contract(right, Algebra::Natural, Permission::Exact)
            .map_err(|e| e.message)?;
        let reference_ns = start.elapsed().as_nanos();
        let expected = dense(&reference);
        let selected = match target.as_str() {
            "auto"
                if cfg!(target_os = "macos")
                    && m * n * k >= 1 << 20
                    && (left.entries().len() + right.entries().len()) * 4 >= m * k + k * n =>
            {
                "metal"
            }
            "auto" => "cpu",
            explicit => explicit,
        };
        let cpu = || {
            let a = dense(left);
            let b = dense(right);
            let mut values = vec![0; m * n];
            for i in 0..m {
                for h in 0..k {
                    if a[i * k + h] != 0 {
                        for j in 0..n {
                            values[i * n + j] += b[h * n + j]
                        }
                    }
                }
            }
            Output {
                values,
                device: "cpu".into(),
                stablehlo: String::new(),
            }
        };
        let start = Instant::now();
        let out = match selected {
            "cpu" => cpu(),
            "metal" => match session.metal_counts(&dense(left), &dense(right), k) {
                Ok(values) => Output {
                    values,
                    device: "metal".into(),
                    stablehlo: String::new(),
                },
                Err(_) if target == "auto" => cpu(),
                Err(e) => return Err(e),
            },
            "xla-cpu" | "cuda" | "tpu" => xla(target, [m, k, n], &dense(left), &dense(right))?,
            _ => return Err("expected auto, cpu, metal, cuda, xla-cpu or tpu".into()),
        };
        let execution_ns = start.elapsed().as_nanos();
        if out.values != expected {
            return Err("accelerator disagrees with exact keyed contraction".into());
        }
        if let Some(path) = export {
            std::fs::File::create_new(path)
                .map_err(err)?
                .write_all(out.stablehlo.as_bytes())
                .map_err(err)?
        }
        let keys = |a: &ebo_runtime::tensor::Axis| {
            a.keys()
                .iter()
                .map(|g| g.text().to_owned())
                .collect::<Vec<_>>()
        };
        println!(
            "{}",
            json!({"entry":entry,"inputWrites":session.writes()-before,"requested":target,"planned":selected,"device":out.device,"rows":keys(left.rows()),"shared":keys(right.rows()),"columns":keys(right.columns().unwrap()),"counts":out.values.chunks(n).collect::<Vec<_>>(),"referenceNs":reference_ns,"dispatchNs":execution_ns,"checkedCells":m*n})
        );
    }
    Ok(true)
}
