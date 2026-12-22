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
    if target == "webgpu" && entry.contains(',') {
        return Err("single entry required".into());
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
        if target == "webgpu" {
            let keys = |axis: &ebo_runtime::tensor::Axis| {
                axis.keys()
                    .iter()
                    .map(|g| g.text().to_owned())
                    .collect::<Vec<_>>()
            };
            let payload = json!({"rows":keys(left.rows()),"columns":keys(right.columns().unwrap()),"shared":keys(right.rows()),"a":dense(left),"b":dense(right),"expected":expected});
            println!(
                "{}",
                include_str!("webgpu.html")
                    .replace("__PLAN__", &payload.to_string().replace('<', r"\u003c"))
            );
            continue;
        }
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

pub fn compare(args: Vec<String>) -> Result<bool> {
    let [file, name, devices, count] = args.as_slice() else {
        return Err("compare FILE ENTRY DEVICES COUNT".into());
    };
    let n = count
        .parse::<usize>()
        .ok()
        .filter(|i| (1..=100).contains(i))
        .ok_or("expected 1..100 samples")?;
    if name.contains(',') {
        return Err("one entry required".into());
    }
    let mut baseline = None;
    for target in devices.split(',') {
        if !matches!(target, "cpu" | "metal" | "cuda" | "tpu" | "xla-cpu") {
            return Err("unknown comparison device".into());
        }
        let out = Command::new(std::env::current_exe().map_err(err)?)
            .args([
                "accelerate",
                file,
                &vec![name.as_str(); n].join(","),
                "--device",
                target,
            ])
            .stderr(Stdio::inherit())
            .output()
            .map_err(err)?;
        if !out.status.success() {
            return Err(format!("{target} failed"));
        }
        let mut samples = vec![];
        for line in String::from_utf8(out.stdout).map_err(err)?.lines() {
            let row: serde_json::Value = serde_json::from_str(line).map_err(err)?;
            let data = json!([row["rows"], row["shared"], row["columns"], row["counts"]]);
            if baseline.get_or_insert_with(|| data.clone()) != &data {
                return Err("key or count mismatch".into());
            }
            samples.push(row["dispatchNs"].as_u64().ok_or("missing time")?);
        }
        if samples.len() != n {
            return Err("missing samples".into());
        }
        let cold = samples[0];
        samples.sort_unstable();
        println!(
            "{}",
            json!({"device":target,"firstNs":cold,"medianNs":samples[n/2],"samples":n})
        );
    }
    Ok(true)
}

// Backend-neutral binary contractions used by the finite discovery checkers.
pub fn checked_counts(target: &str, a: &[u32], b: &[u32], k: usize) -> Result<Vec<u32>> {
    if k == 0
        || a.is_empty()
        || b.is_empty()
        || !a.len().is_multiple_of(k)
        || !b.len().is_multiple_of(k)
        || a.iter().chain(b).any(|&x| x > 1)
    {
        return Err("invalid discovery axes".into());
    }
    let (m, n) = (a.len() / k, b.len() / k);
    if m.saturating_mul(k).saturating_mul(n) > 1 << 24 {
        return Err("discovery contraction budget".into());
    }
    let mut reference = vec![0; m * n];
    for i in 0..m {
        for j in 0..n {
            reference[i * n + j] = (0..k).map(|h| a[i * k + h] * b[h * n + j]).sum()
        }
    }
    let values = match target {
        "cpu" => return Ok(reference),
        "metal" => ebo_runtime::tensor::metal_counts(a, b, k)?,
        "xla-cpu" | "cuda" | "tpu" => xla(target, [m, k, n], a, b)?.values,
        _ => return Err("expected cpu, metal, xla-cpu, cuda or tpu".into()),
    };
    if values != reference {
        return Err("discovery accelerator mismatch".into());
    }
    Ok(values)
}

struct Worker {
    child: std::process::Child,
    output: std::io::BufReader<std::process::ChildStdout>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl Worker {
    fn start(target: &str) -> Result<Self> {
        let mut child =
            Command::new(std::env::var_os("EBO_PYTHON").unwrap_or_else(|| "python3".into()))
                .args(["-I", "-c", include_str!("xla.py"), target, "session"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .map_err(err)?;
        let output = std::io::BufReader::new(child.stdout.take().unwrap());
        Ok(Self { child, output })
    }
    fn product(&mut self, shape: [usize; 3], a: &[u32], b: &[u32]) -> Result<Vec<u32>> {
        use std::io::BufRead;
        let input = self.child.stdin.as_mut().unwrap();
        serde_json::to_writer(&mut *input, &(shape, a, b)).map_err(err)?;
        input.write_all(b"\n").map_err(err)?;
        input.flush().map_err(err)?;
        let mut line = String::new();
        if self.output.read_line(&mut line).map_err(err)? == 0 {
            return Err("XLA worker exited without a result".into());
        }
        Ok(serde_json::from_str::<Output>(&line).map_err(err)?.values)
    }
}
pub fn compute(args: Vec<String>) -> Result<bool> {
    use std::{cell::Cell, rc::Rc};
    let [file, f, input, device] = args.as_slice() else {
        return Err("compute FILE FUNCTION JSON_ARGS DEVICE".into());
    };
    let p = link(file)?;
    let mut vm = ebo_runtime::program::vm::Prepared::new(&p);
    let target = device.clone();
    let count = Rc::new(Cell::new(0usize));
    let runs = count.clone();
    let mut session = ebo_runtime::tensor::DeviceSession::default();
    let mut worker = None;
    let tiles = Rc::new(Cell::new(0usize));
    let launches = tiles.clone();
    vm.install_contract(Box::new(move |a, b, expected| {
        let (m, k) = a.dimensions();
        let n = b.dimensions().1;
        if a.columns() != Some(b.rows())
            || b.columns().is_none()
            || [m, k, n].contains(&0)
            || m.saturating_mul(k).saturating_mul(n) > 1 << 27
            || [m * k, k * n, m * n].iter().any(|&v| v > 1 << 22)
            || a.entries()
                .values()
                .chain(b.entries().values())
                .any(|&x| x != 1)
        {
            return Err("expected aligned binary matrices within device budget".into());
        }
        let left = dense(a);
        let right = dense(b);
        let mut data = vec![0; m * n];
        for i in (0..m).step_by(256) {
            let rows = (m - i).min(256);
            for j in (0..n).step_by(256) {
                let cols = (n - j).min(256);
                for h in (0..k).step_by(256) {
                    let depth = (k - h).min(256);
                    let block = |v: &[u32],
                                 stride: usize,
                                 x: usize,
                                 y: usize,
                                 height: usize,
                                 width: usize|
                     -> Vec<u32> {
                        (x..x + height)
                            .flat_map(|r| v[r * stride + y..r * stride + y + width].iter().copied())
                            .collect()
                    };
                    let l = block(&left, k, i, h, rows, depth);
                    let r = block(&right, n, h, j, depth, cols);
                    let partial = match target.as_str() {
                        "metal" => session.metal_counts(&l, &r, depth)?,
                        "cuda" | "tpu" | "xla-cpu" => {
                            if worker.is_none() {
                                worker = Some(Worker::start(&target)?)
                            }
                            worker
                                .as_mut()
                                .unwrap()
                                .product([rows, depth, cols], &l, &r)?
                        }
                        _ => checked_counts(&target, &l, &r, depth)?,
                    };
                    if partial.len() != rows * cols {
                        return Err("invalid tile".into());
                    }
                    launches.set(launches.get() + 1);
                    for (index, v) in partial.into_iter().enumerate() {
                        if v > depth as u32 {
                            return Err("invalid partial count".into());
                        }
                        data[(i + index / cols) * n + j + index % cols] += v;
                    }
                }
            }
        }
        if data.len() != m * n {
            return Err("invalid device result shape".into());
        }
        runs.set(runs.get() + 1);
        let alg = expected.algebra();
        let cells = data
            .into_iter()
            .enumerate()
            .filter(|(_, v)| *v != 0)
            .map(|(i, v)| {
                (
                    (i / n, i % n),
                    if alg == Algebra::Boolean {
                        1
                    } else {
                        u64::from(v)
                    },
                )
            });
        Relation::new(
            expected.rows().clone(),
            expected.columns().cloned(),
            alg,
            cells,
        )
        .map_err(|e| e.message)
    }));
    let mut evaluate = |input: &str| -> Result<()> {
        count.set(0);
        tiles.set(0);
        let args: Vec<serde_json::Value> = serde_json::from_str(input).map_err(err)?;
        let args = args
            .into_iter()
            .map(crate::app::decode)
            .collect::<Result<Vec<_>>>()?;
        let (value, blocks) = vm.call(f, args).map_err(err)?;
        if count.get() == 0 {
            return Err("no eligible contractions ran".into());
        }
        println!(
            "{}",
            json!({"value":crate::app::encode(value)?,"device":device,"tiles":tiles.get(),"contractions":count.get(),"blocks":blocks})
        );
        std::io::stdout().flush().map_err(err)
    };
    if input == "-" {
        use std::io::{BufRead, Read};
        let mut reader = std::io::stdin().lock();
        loop {
            let mut line = Vec::new();
            if reader
                .by_ref()
                .take(1_048_577)
                .read_until(b'\n', &mut line)
                .map_err(err)?
                == 0
            {
                break;
            }
            if line.len() > 1_048_576 {
                return Err("compute request over 1 MiB".into());
            }
            evaluate(std::str::from_utf8(&line).map_err(err)?)?;
        }
    } else {
        evaluate(input)?
    }
    Ok(true)
}
