//! Generate native executables: a scalar program from independently verified
//! registers, or one numeric function that takes its inputs when it runs. The
//! same functions also run as machine code in this process.
use crate::app::Result;
use ebo_modules::KindOfBinding;
use ebo_runtime::program::{
    native::{
        self, Function, Input, Type, gpu,
        jit::{Compiled, Outcome},
        webgpu,
    },
    vm::Prepared,
};
use std::{
    fs,
    io::Write,
    path::Path,
    process::{Command, Stdio},
};

pub fn run(args: Vec<String>) -> Result<bool> {
    match args.as_slice() {
        [file, dest] => scalar(file, dest),
        [file, dest, name] => function(file, dest, name, None),
        [file, dest, name, flag, backend] if flag == "--backend" => {
            function(file, dest, name, Some(backend))
        }
        _ => Err(crate::USAGE.into()),
    }
}

fn compile(source: &str, path: &Path) -> Result<()> {
    let mut child = Command::new("rustc")
        .args([
            "--edition=2021",
            "--crate-name",
            "ebo_scalar",
            "-C",
            "overflow-checks=yes",
            "-O",
            "-",
            "-o",
        ])
        .arg(path)
        .stdin(Stdio::piped())
        .spawn()
        .map_err(|e| format!("cannot run rustc: {e}"))?;
    let sent = child.stdin.take().unwrap().write_all(source.as_bytes());
    let status = child.wait().map_err(|e| e.to_string())?;
    sent.map_err(|e| e.to_string())?;
    if !status.success() {
        return Err("native compile failed".into());
    }
    Ok(())
}

/// Move a checked program into place. An existing file is never replaced.
fn publish(path: &Path, dest: &str) -> Result<()> {
    let dest = Path::new(dest);
    let mut temp = tempfile::NamedTempFile::new_in(dest.parent().unwrap_or(Path::new(".")))
        .map_err(|e| e.to_string())?;
    std::io::copy(
        &mut fs::File::open(path).map_err(|e| e.to_string())?,
        &mut temp,
    )
    .map_err(|e| e.to_string())?;
    temp.as_file()
        .set_permissions(fs::metadata(path).map_err(|e| e.to_string())?.permissions())
        .map_err(|e| e.to_string())?;
    temp.persist_noclobber(dest).map_err(|e| e.to_string())?;
    Ok(())
}

fn scalar(file: &str, dest: &str) -> Result<bool> {
    let source = ebo_code::command::read_source(file)?;
    let wire = ebo_runtime::compiler::compile(&source)?;
    let verified = ebo_code::verify(&source, wire.as_bytes())?;
    let reference = verified.execute()?;
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let path = dir.path().join("scalar");
    compile(&verified.native_source(), &path)?;
    let out = Command::new(&path).output().map_err(|e| e.to_string())?;
    let expected = reference
        .as_str()
        .map(str::to_string)
        .unwrap_or_else(|| reference.to_string());
    if !out.status.success() || out.stdout != format!("{expected}\n").as_bytes() {
        return Err("native overflow or mismatch".into());
    }
    publish(&path, dest)?;
    println!(
        "{}",
        serde_json::json!({"receipt":verified.receipt(),"value":reference})
    );
    Ok(true)
}

/// Rows compared with the virtual machine before a function is published.
const ROWS: usize = 512;

/// Without a named backend, `rustc` builds the smaller and faster program
/// where it is installed, and Cranelift builds one where it is not.
fn function(file: &str, dest: &str, name: &str, backend: Option<&str>) -> Result<bool> {
    let backend = match backend {
        Some(known @ ("rustc" | "cranelift")) => known,
        Some(other) => return Err(format!("expected rustc or cranelift, got {other}")),
        None if Command::new("rustc").arg("--version").output().is_ok() => "rustc",
        None => "cranelift",
    };
    let program = crate::app::link(file)?;
    let f = native::lower(&program, name).map_err(|e| e.to_string())?;
    let dir = tempfile::tempdir().map_err(|e| e.to_string())?;
    let path = dir.path().join(
        Path::new(dest)
            .file_name()
            .ok_or("the output needs a file name")?,
    );
    let carried = if backend == "cranelift" {
        // Fail here, before publishing, if the machine code cannot be built.
        Compiled::new(&f)?;
        Some(crate::executable::function(file, name, &path)?)
    } else {
        compile(&f.rust(), &path)?;
        None
    };

    let rows = samples(&f);
    let answers = answers(&path, &rows)?;
    let compared = compare(carried.as_ref().unwrap_or(&program), name, &rows, &answers)?;
    publish(&path, dest)?;
    println!(
        "{}",
        serde_json::json!({
            "function": f.name,
            "backend": backend,
            "parameters": f.parameters.iter().map(|(n, t)| serde_json::json!({"name":n,"type":t.name()})).collect::<Vec<_>>(),
            "result": f.result.name(),
            "compared": compared,
        })
    );
    Ok(true)
}

/// Run an executable that Cranelift built, the way the ones from `rustc` run:
/// one row from the arguments, or with `-` one row per line.
pub fn serve(program: &ebo_modules::Program, name: &str, args: Vec<String>) -> Result<bool> {
    let f = native::lower(program, name).map_err(|e| e.to_string())?;
    let mut code = Compiled::new(&f)?;
    let mut vm = Prepared::new(program);
    let mut answer = |words: &[&str]| {
        let row = values(&f, words)?;
        match code.call(&row)? {
            Outcome::Value(x) => Ok(x.to_string()),
            Outcome::Error(e) => Err(e),
            // Whole numbers beyond 64 bits stay exact in the virtual machine.
            Outcome::Outgrown => native::reference(&mut vm, name, &row),
        }
    };
    let args = args.iter().map(String::as_str).collect::<Vec<_>>();
    if args != ["-"] {
        return crate::write_stdout(&format!("{}\n", answer(&args)?));
    }
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    let mut good = true;
    for line in std::io::stdin().lines() {
        let line = line.map_err(|e| e.to_string())?;
        match answer(&line.split_whitespace().collect::<Vec<_>>()) {
            Ok(x) => writeln!(out, "{x}"),
            Err(e) => {
                good = false;
                writeln!(out, "error {e}")
            }
        }
        .map_err(|e| e.to_string())?;
    }
    out.flush().map_err(|e| e.to_string())?;
    Ok(good)
}

/// Every answer must match the virtual machine's, bit for bit, and so must
/// every failure. Only a whole number too large for the backend is set apart.
fn compare(
    program: &ebo_modules::Program,
    name: &str,
    rows: &[Vec<Input>],
    answers: &[std::result::Result<String, String>],
) -> Result<serde_json::Value> {
    let mut vm = Prepared::new(program);
    let (mut values, mut errors, mut outside) = (0, 0, 0);
    for (row, actual) in rows.iter().zip(answers) {
        let expected = native::reference(&mut vm, name, row);
        match (&expected, actual) {
            (_, Err(e)) if e.ends_with(native::RANGE) => outside += 1,
            (Ok(a), Ok(b)) if a == b => values += 1,
            (Err(a), Err(b)) if a == b => errors += 1,
            _ => {
                return Err(format!(
                    "native result differs from the virtual machine for {name}({})\n  virtual machine: {}\n  native: {}",
                    row.iter()
                        .map(Input::to_string)
                        .collect::<Vec<_>>()
                        .join(", "),
                    expected.unwrap_or_else(|e| e),
                    actual.clone().unwrap_or_else(|e| e),
                ));
            }
        }
    }
    Ok(
        serde_json::json!({"rows":rows.len(),"sameValue":values,"sameError":errors,"outsideNativeIntegers":outside}),
    )
}

/// How many functions of the programs in some files and directories compile to
/// machine code, and what refuses the others.
pub fn coverage(args: Vec<String>) -> Result<bool> {
    if args.is_empty() {
        return Err(crate::USAGE.into());
    }
    let mut files = vec![];
    for arg in &args {
        sources(Path::new(arg), &mut files)?;
    }
    files.sort();
    let (mut functions, mut as_written, mut typed, mut unlinked) = (0, 0, 0, 0);
    let mut refused = std::collections::BTreeMap::<String, usize>::new();
    for file in &files {
        let Some(Ok(program)) = file.to_str().map(crate::app::link) else {
            unlinked += 1;
            continue;
        };
        for (name, &id) in &program.module(0).locals {
            if program.binding(id).kind != KindOfBinding::Function {
                continue;
            }
            functions += 1;
            match native::lower(&program, name) {
                Ok(_) => as_written += 1,
                Err(problem) => {
                    let message = problem.message;
                    let reason = if message.contains("annotation") {
                        "a parameter has no scalar annotation".into()
                    } else {
                        message
                    };
                    *refused.entry(reason).or_default() += 1;
                }
            }
            typed += usize::from(native::lowers_for_some_types(&program, name));
        }
    }
    let mut refused = refused.into_iter().collect::<Vec<_>>();
    refused.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    refused.truncate(10);
    println!(
        "{}",
        serde_json::json!({"files":files.len(),"filesNotLinked":unlinked,"functions":functions,"compileAsWritten":as_written,"compileForSomeScalarTypes":typed,"commonestRefusals":refused})
    );
    Ok(true)
}

fn sources(path: &Path, files: &mut Vec<std::path::PathBuf>) -> Result<()> {
    if path.is_dir() {
        for entry in std::fs::read_dir(path).map_err(|e| e.to_string())? {
            sources(&entry.map_err(|e| e.to_string())?.path(), files)?;
        }
    } else if path.extension().is_some_and(|x| x == "ebo") {
        files.push(path.into());
    }
    Ok(())
}

/// Answer rows of inputs from standard input with machine code. Rows that it
/// cannot answer, or a function that cannot be compiled, use the virtual
/// machine, and the report on standard error says so.
pub fn jit(args: Vec<String>) -> Result<bool> {
    let (file, name, check) = match args.as_slice() {
        [file, name] => (file, name, false),
        [file, name, flag] if flag == "--check" => (file, name, true),
        _ => return Err(crate::USAGE.into()),
    };
    let program = crate::app::link(file)?;
    let f = native::lower(&program, name).map_err(|e| e.to_string())?;
    let mut code = Compiled::new(&f);
    if check {
        let mut code = code?;
        let rows = samples(&f);
        let answers = rows
            .iter()
            .map(|row| {
                Ok(match code.call(row)? {
                    Outcome::Value(x) => Ok(x.to_string()),
                    Outcome::Error(e) => Err(e),
                    Outcome::Outgrown => Err(native::RANGE.into()),
                })
            })
            .collect::<Result<Vec<_>>>()?;
        let compared = compare(&program, name, &rows, &answers)?;
        println!(
            "{}",
            serde_json::json!({"function":f.name,"result":f.result.name(),"compared":compared})
        );
        return Ok(true);
    }
    let mut vm = Prepared::new(&program);
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    let (mut fast, mut slow, mut good) = (0_u64, 0_u64, true);
    for line in std::io::stdin().lines() {
        let line = line.map_err(|e| e.to_string())?;
        let answer = read(&f, &line).and_then(|row| {
            if let Ok(code) = &mut code {
                match code.call(&row)? {
                    Outcome::Outgrown => (),
                    outcome => {
                        fast += 1;
                        return match outcome {
                            Outcome::Value(x) => Ok(x.to_string()),
                            Outcome::Error(e) => Err(e),
                            Outcome::Outgrown => unreachable!(),
                        };
                    }
                }
            }
            slow += 1;
            native::reference(&mut vm, name, &row)
        });
        match answer {
            Ok(x) => writeln!(out, "{x}"),
            Err(e) => {
                good = false;
                writeln!(out, "error {e}")
            }
        }
        .map_err(|e| e.to_string())?;
    }
    out.flush().map_err(|e| e.to_string())?;
    eprintln!(
        "{}",
        serde_json::json!({"function":f.name,"nativeRows":fast,"vmRows":slow,"refused":code.err()})
    );
    Ok(good)
}

/// Metal or WebGPU.
enum Gpu {
    Metal(gpu::Kernel),
    WebGpu(webgpu::Kernel),
}
impl Gpu {
    fn new(f: &Function, portable: bool) -> Result<Self> {
        Ok(if portable || !cfg!(target_os = "macos") {
            Self::WebGpu(webgpu::Kernel::new(f)?)
        } else {
            Self::Metal(gpu::Kernel::new(f)?)
        })
    }
    fn run(&self, rows: &[Vec<Input>]) -> Result<gpu::Answers> {
        Ok(match self {
            Self::Metal(k) => k.run(rows)?,
            Self::WebGpu(k) => k.run(rows)?,
        })
    }
    fn launches(&self, rows: usize) -> usize {
        match self {
            Self::Metal(_) => usize::from(rows > 0),
            Self::WebGpu(k) => k.launches(rows),
        }
    }
}

/// Answer all rows of standard input on a GPU: with Metal on macOS and WebGPU
/// elsewhere, or WebGPU anywhere with `--webgpu`. Rows that the kernel flags,
/// such as failures, are computed by the virtual machine.
pub fn gpu(mut args: Vec<String>) -> Result<bool> {
    let portable = args.iter().any(|a| a == "--webgpu");
    args.retain(|a| a != "--webgpu");
    let (file, name, check) = match args.as_slice() {
        [file, name] => (file, name, false),
        [file, name, flag] if flag == "--check" => (file, name, true),
        _ => return Err(crate::USAGE.into()),
    };
    let program = crate::app::link(file)?;
    let f = native::lower(&program, name).map_err(|e| e.to_string())?;
    let kernel = Gpu::new(&f, portable)?;
    let mut vm = Prepared::new(&program);
    if check {
        let rows = (0..64)
            .flat_map(|i| samples_from(&f, i))
            .collect::<Vec<_>>();
        let found = kernel.run(&rows)?;
        let mut flagged = 0;
        let answers = rows
            .iter()
            .zip(&found.values)
            .map(|(row, value)| match value {
                Some(x) => Ok(x.to_string()),
                None => {
                    flagged += 1;
                    native::reference(&mut vm, name, row)
                }
            })
            .collect::<Vec<_>>();
        let compared = compare(&program, name, &rows, &answers)?;
        println!(
            "{}",
            serde_json::json!({"function":f.name,"device":found.device,"launches":kernel.launches(rows.len()),"flaggedForVm":flagged,"compared":compared})
        );
        return Ok(true);
    }
    let lines = std::io::stdin()
        .lines()
        .collect::<std::io::Result<Vec<_>>>()
        .map_err(|e| e.to_string())?;
    let parsed = lines.iter().map(|l| read(&f, l)).collect::<Vec<_>>();
    let rows = parsed
        .iter()
        .filter_map(|r| r.as_ref().ok().cloned())
        .collect::<Vec<_>>();
    let found = kernel.run(&rows)?;
    let mut values = found.values.into_iter();
    let mut out = std::io::BufWriter::new(std::io::stdout().lock());
    let (mut fast, mut slow, mut good) = (0_u64, 0_u64, true);
    for row in parsed {
        let answer = row.and_then(|row| match values.next().flatten() {
            Some(x) => {
                fast += 1;
                Ok(x.to_string())
            }
            None => {
                slow += 1;
                native::reference(&mut vm, name, &row)
            }
        });
        match answer {
            Ok(x) => writeln!(out, "{x}"),
            Err(e) => {
                good = false;
                writeln!(out, "error {e}")
            }
        }
        .map_err(|e| e.to_string())?;
    }
    out.flush().map_err(|e| e.to_string())?;
    eprintln!(
        "{}",
        serde_json::json!({"function":f.name,"device":found.device,"launches":kernel.launches(rows.len()),"gpuRows":fast,"vmRows":slow})
    );
    Ok(good)
}

fn read(f: &Function, line: &str) -> Result<Vec<Input>> {
    values(f, &line.split_whitespace().collect::<Vec<_>>())
}

fn values(f: &Function, words: &[&str]) -> Result<Vec<Input>> {
    if words.len() != f.parameters.len() {
        return Err(format!("{} takes {} inputs", f.name, f.parameters.len()));
    }
    f.parameters
        .iter()
        .zip(words)
        .map(|((name, ty), word)| {
            Input::parse(*ty, word)
                .ok_or_else(|| format!("{name} must be {}, got {word}", ty.name()))
        })
        .collect()
}

/// Run every row in one process.
fn answers(path: &Path, rows: &[Vec<Input>]) -> Result<Vec<std::result::Result<String, String>>> {
    let mut input = tempfile::tempfile().map_err(|e| e.to_string())?;
    for row in rows {
        let line = row.iter().map(Input::to_string).collect::<Vec<_>>();
        writeln!(input, "{}", line.join(" ")).map_err(|e| e.to_string())?;
    }
    std::io::Seek::rewind(&mut input).map_err(|e| e.to_string())?;
    let out = Command::new(path)
        .arg("-")
        .stdin(input)
        .output()
        .map_err(|e| e.to_string())?;
    let text = String::from_utf8(out.stdout).map_err(|e| e.to_string())?;
    let answers = text
        .lines()
        .map(|line| match line.strip_prefix("error ") {
            Some(e) => Err(e.to_owned()),
            None => Ok(line.to_owned()),
        })
        .collect::<Vec<_>>();
    if answers.len() != rows.len() {
        return Err("the native program stopped early".into());
    }
    Ok(answers)
}

/// The same rows on every run: edge values, the numbers written in the function
/// with their neighbours, and pseudorandom values.
fn samples(f: &Function) -> Vec<Vec<Input>> {
    samples_from(f, 0)
}

fn samples_from(f: &Function, seed: u64) -> Vec<Vec<Input>> {
    if f.parameters.is_empty() {
        return vec![vec![]];
    }
    let mut floats = vec![
        0.0,
        -0.0,
        1.0,
        -1.0,
        0.5,
        0.1,
        5e-324,
        1e-300,
        1e300,
        f64::MAX,
        f64::MIN,
    ];
    let mut ints = vec![0, 1, -1, 2, 10, i64::MAX, i64::MIN];
    for &x in &f.constants {
        floats.extend(
            [x.next_down(), x, x.next_up()]
                .into_iter()
                .filter(|x| x.is_finite()),
        );
        if x.fract() == 0.0 && x.abs() < 1e15 {
            ints.extend([x as i64 - 1, x as i64, x as i64 + 1]);
        }
    }
    // SplitMix64.
    let mut state = seed << 32;
    let mut random = || {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    };
    let mut singles = vec![
        0.0_f32,
        -0.0,
        1.0,
        -1.0,
        0.5,
        0.1,
        1e-45,
        1e-38,
        1e38,
        f32::MAX,
        f32::MIN,
    ];
    for &x in &f.constants {
        let x = x as f32;
        singles.extend(
            [x.next_down(), x, x.next_up()]
                .into_iter()
                .filter(|x| x.is_finite()),
        );
    }
    let mut pick = |ty: Type, ordinary: bool| {
        let (kind, bits) = (random() % 4, random());
        let unit = (bits >> 11) as f64 / (1_u64 << 53) as f64;
        match ty {
            Type::Bool => Input::Bool(bits & 1 == 1),
            Type::Int if ordinary || kind == 0 => Input::Int((bits % 201) as i64 - 100),
            Type::Int if kind == 1 => Input::Int(bits as i64),
            Type::Int => Input::Int(ints[(bits % ints.len() as u64) as usize]),
            Type::Float32 if ordinary || kind == 0 => Input::Float32(unit as f32),
            Type::Float32 if kind == 1 => Input::Float32((unit as f32 - 0.5) * 200.0),
            Type::Float32 if kind == 2 && f32::from_bits(bits as u32).is_finite() => {
                Input::Float32(f32::from_bits(bits as u32))
            }
            Type::Float32 => Input::Float32(singles[(bits % singles.len() as u64) as usize]),
            Type::Float64 if ordinary || kind == 0 => Input::Float64(unit),
            Type::Float64 if kind == 1 => Input::Float64((unit - 0.5) * 200.0),
            Type::Float64 if kind == 2 && f64::from_bits(bits).is_finite() => {
                Input::Float64(f64::from_bits(bits))
            }
            Type::Float64 => Input::Float64(floats[(bits % floats.len() as u64) as usize]),
        }
    };
    // Extreme values soon overflow, so half of the rows stay ordinary.
    (0..ROWS)
        .map(|i| {
            f.parameters
                .iter()
                .map(|(_, ty)| pick(*ty, i % 2 == 0))
                .collect()
        })
        .collect()
}
