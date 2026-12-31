//! Native host for process isolation, disk budgets and loopback HTTP.
//! The consumer and qualification rules live in Ebo.
use base64::Engine;
use rustix::process::{Pid, Signal, kill_process_group};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    env, fs,
    io::{self, Read, Write},
    os::unix::{fs::DirBuilderExt, process::CommandExt},
    path::{Path, PathBuf},
    process::{Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};
mod loopback;
mod replay;
type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const FLOOR: u64 = 44 << 30;
const FOOTPRINT: u64 = 450 << 20;
const HERE: &str = env!("CARGO_MANIFEST_DIR");
const USAGE:&str="http-qualification package --binary FILE --out DIR [--skip-oversized] [--legacy-header-duplication]
http-qualification replay --runtime FILE --ureq FILE --out DIR [--baseline-rev REV] [--binary EBO]";
type Flags = HashMap<String, String>;

fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}
fn payload(copies: usize) -> Vec<u8> {
    (0u8..=255).cycle().take(256 * copies).collect()
}
fn repo() -> Result<PathBuf> {
    Ok(Path::new(HERE).join("../../..").canonicalize()?)
}
fn free(dir: &Path) -> Result<u64> {
    let space = rustix::fs::statvfs(dir)?;
    Ok(space.f_bavail * space.f_frsize)
}
fn private(dir: &Path) -> Result<()> {
    fs::DirBuilder::new().mode(0o700).create(dir)?;
    Ok(())
}

fn collect(mut pipe: impl Read) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    pipe.read_to_end(&mut bytes)?;
    Ok(bytes)
}
// Every subprocess has its own group. On a deadline or exhausted disk
// budget stop both the compiler and any linker it started.
fn run(
    cmd: &mut Command,
    seconds: u64,
    budget: Option<&Path>,
    input: Option<&Value>,
) -> Result<Output> {
    let mut child = cmd
        .process_group(0)
        .env("NO_PROXY", "127.0.0.1,localhost")
        .env("no_proxy", "127.0.0.1,localhost")
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .stdin(if input.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .spawn()?;
    let stdout = child.stdout.take().unwrap();
    let stderr = child.stderr.take().unwrap();
    thread::scope(|scope| {
        let out = scope.spawn(move || collect(stdout));
        let err = scope.spawn(move || collect(stderr));
        let deadline = Instant::now() + Duration::from_secs(seconds);
        let mut wait = || -> Result<_> {
            if let Some(data) = input {
                child
                    .stdin
                    .take()
                    .unwrap()
                    .write_all(&serde_json::to_vec(data)?)?;
            }
            loop {
                if let Some(status) = child.try_wait()? {
                    return Ok(status);
                }
                if Instant::now() >= deadline {
                    return Err(format!("{cmd:?} timed out").into());
                }
                if let Some(dir) = budget {
                    replay::check_space(dir)?;
                }
                thread::sleep(Duration::from_millis(if budget.is_some() {
                    100
                } else {
                    2
                }));
            }
        };
        let status = match wait() {
            Ok(status) => status,
            Err(error) => {
                if let Some(group) = Pid::from_raw(child.id() as i32) {
                    let _ = kill_process_group(group, Signal::KILL);
                }
                let _ = child.wait();
                return Err(error);
            }
        };
        Ok(Output {
            status,
            stdout: out.join().unwrap()?,
            stderr: err.join().unwrap()?,
        })
    })
}
fn checked(output: Output) -> Result<Vec<u8>> {
    if !output.status.success() {
        return Err(format!(
            "{}: {}{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        )
        .into());
    }
    Ok(output.stdout)
}
fn policy(ebo: &Path, function: &str, arg: Option<&Value>) -> Result<Value> {
    let mut cmd = Command::new(ebo);
    cmd.arg("apply")
        .arg(Path::new(HERE).join("policy.ebo"))
        .arg(function)
        .arg(if arg.is_some() { "@/dev/stdin" } else { "[]" });
    Ok(serde_json::from_slice(&checked(run(
        &mut cmd, 60, None, arg,
    )?)?)?)
}
fn path(flags: &Flags, key: &str) -> Result<PathBuf> {
    Ok(Path::new(flags.get(key).ok_or(USAGE)?).canonicalize()?)
}

fn package(ebo: &Path, dir: &Path, flags: &Flags, plan: &Value) -> Result<Value> {
    let consumer = dir.join("consumer");
    private(&consumer)?;
    let registry = env::var_os("EBO_REGISTRY")
        .map(PathBuf::from)
        .unwrap_or(repo()?.join("../ebo-registry/registry"))
        .canonicalize()?;
    let command = |args: &[&str]| {
        run(
            Command::new(ebo)
                .current_dir(&consumer)
                .env("EBO_REGISTRY", &registry)
                .args(args),
            60,
            None,
            None,
        )
    };
    checked(command(&[
        "add",
        "http",
        "--source",
        "pkg:ebo-http",
        "--version",
        "^0.1",
    ])?)?;
    let server = loopback::Server::start()?;
    let upload = base64::engine::general_purpose::STANDARD.encode(payload(1024));
    let main = include_str!("../consumer.ebo.in")
        .replace("@BASE@", &server.url())
        .replace("@UPLOAD@", &upload);
    fs::write(consumer.join("main.ebo"), main)?;
    checked(command(&["package", "fetch", "--offline", "main.ebo"])?)?;
    checked(command(&["check", "--locked", "--offline", "main.ebo"])?)?;
    let lock = || -> Result<String> { Ok(sha(&fs::read(consumer.join("package.lock.ebo"))?)) };
    let before = lock()?;
    let select = |target: &str, allow: bool| {
        let mut args = vec!["run", "--json", "--locked", "--offline", "--select", target];
        if allow {
            args.push("--allow-net")
        }
        args.push("main.ebo");
        command(&args)
    };
    let denied = |output: &Output, reason: &str| {
        !output.status.success()
            && (String::from_utf8_lossy(&output.stdout).contains(reason)
                || String::from_utf8_lossy(&output.stderr).contains(reason))
    };
    let no_grant = denied(&select("result", false)?, "--allow-net");
    if !no_grant || !server.record()?.requests.is_empty() {
        return Err("expected refusal without --allow-net".into());
    }
    let mut invalid = Vec::new();
    for name in plan["invalid"].as_array().ok_or("invalid plan")? {
        let target = name.as_str().ok_or("expected target")?;
        if select(target, true)?.status.success() || !server.record()?.requests.is_empty() {
            return Err(format!("expected local rejection: {target}").into());
        }
        invalid.push(target);
    }
    let value = |name: &str| -> Result<Value> {
        let obj: Value = serde_json::from_slice(&checked(select(name, true)?)?)?;
        Ok(obj["values"][name].clone())
    };
    let report = value("result")?;
    let initial = server.record()?;
    let start = Instant::now();
    let repeated = value("repeated")?;
    let ns = u64::try_from(start.elapsed().as_nanos())?;
    let after = server.record()?;
    let requests = &after.requests[initial.requests.len()..];
    let connections = after.connections - initial.connections;
    let skip = flags.contains_key("--skip-oversized");
    let oversized = if skip {
        None
    } else {
        Some(denied(&select("oversized", true)?, "larger than 64 MiB"))
    };
    policy(
        ebo,
        "qualify",
        Some(&json!({
            "binarySHA":sha(&fs::read(ebo)?),"lockBefore":before,"lockAfter":lock()?,
            "legacy":flags.contains_key("--legacy-header-duplication"),"noGrant":no_grant,
            "refused":invalid,"report":report,"actual":initial.requests,"requests":requests,
            "connections":connections,"repeated":repeated,"elapsedNs":ns,"skip":skip,
            "oversized":oversized,"free":free(dir)?
        })),
    )
}

fn main() -> Result<()> {
    let mut args = env::args().skip(1);
    let task = args.next().ok_or(USAGE)?;
    let valid = match task.as_str() {
        "--help" => {
            println!("{USAGE}");
            return Ok(());
        }
        "package" => &["--skip-oversized", "--legacy-header-duplication"][..],
        "replay" => &["--runtime", "--ureq", "--baseline-rev"][..],
        _ => return Err(USAGE.into()),
    };
    let mut flags = Flags::new();
    while let Some(key) = args.next() {
        if !(valid.contains(&key.as_str()) || matches!(key.as_str(), "--binary" | "--out")) {
            return Err(USAGE.into());
        }
        let value = if matches!(
            key.as_str(),
            "--skip-oversized" | "--legacy-header-duplication"
        ) {
            String::new()
        } else {
            args.next().ok_or(USAGE)?
        };
        if flags.insert(key, value).is_some() {
            return Err(USAGE.into());
        }
    }
    let ebo = if task == "package" || flags.contains_key("--binary") {
        path(&flags, "--binary")?
    } else {
        PathBuf::from(env::var_os("EBO_BIN").unwrap_or_else(|| "ebo".into()))
    };
    let dir = env::current_dir()?.join(flags.get("--out").ok_or(USAGE)?);
    if free(dir.parent().ok_or(USAGE)?)? < FLOOR + if task == "replay" { FOOTPRINT } else { 0 } {
        return Err("insufficient disk space".into());
    }
    let plan = policy(&ebo, "plan", None)?;
    private(&dir)?;
    let result = match task.as_str() {
        "package" => package(&ebo, &dir, &flags, &plan)?,
        _ => replay::qualify(&ebo, &dir, &flags, &plan)?,
    };
    let data = serde_json::to_string_pretty(&result)?;
    fs::write(dir.join("aggregate.json"), format!("{data}\n"))?;
    println!("{data}");
    Ok(())
}
