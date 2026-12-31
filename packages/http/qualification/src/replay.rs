//! Compile the two real transports with the same existing dependency artifacts.
//! The timer in transport.rs.in includes only native requests and response checks.
use super::*;

const BASELINE: &str = "2252ab741d83a6a52cc69d92ddcb52b7143ac894";
const TRANSPORT: &str = "crates/ebo-cli/src/net.rs";

pub(super) fn check_space(dir: &Path) -> Result<()> {
    let mut size = 0;
    let mut dirs = vec![dir.to_owned()];
    while let Some(path) = dirs.pop() {
        for item in fs::read_dir(path)? {
            let item = item?;
            if item.file_type()?.is_dir() {
                dirs.push(item.path())
            } else if item.file_type()?.is_file() {
                size += item.metadata()?.len();
            }
        }
    }
    if size > FOOTPRINT || free(dir)? < FLOOR {
        return Err("disk floor or isolated footprint exceeded".into());
    }
    Ok(())
}

// The transport now imports its host-grant module. Keep its normal module
// layout and compile all its dependencies without cutting any source lines.
fn source(dir: &Path, arm: &str, baseline: &str) -> Result<PathBuf> {
    let current = repo()?.join(TRANSPORT);
    let local = dir.join(format!("{arm}_net"));
    private(&local)?;
    let target = local.join("mod.rs");
    match arm {
        "baseline" => {
            let object = format!("{baseline}:{TRANSPORT}");
            let content = checked(run(
                Command::new("git").arg("-C").arg(repo()?).args([
                    "show",
                    "--end-of-options",
                    &object,
                ]),
                30,
                None,
                None,
            )?)?;
            fs::write(&target, content)?;
        }
        "current" => {
            fs::copy(&current, &target)?;
            let modules = current.with_extension("");
            fs::copy(modules.join("grants.rs"), local.join("grants.rs"))?;
            private(&local.join("grants"))?;
            fs::copy(
                modules.join("grants/pages.rs"),
                local.join("grants/pages.rs"),
            )?;
        }
        _ => return Err("unknown arm".into()),
    }
    Ok(target)
}

fn library(deps: &Path, name: &str) -> Result<PathBuf> {
    let mut matches = Vec::new();
    for entry in fs::read_dir(deps)? {
        let entry = entry?;
        let file = entry.file_name();
        let file = file.to_string_lossy();
        if file.starts_with(&format!("lib{name}-")) && file.ends_with(".rlib") {
            matches.push(entry.path())
        }
    }
    if matches.len() != 1 {
        return Err(format!("need exactly one {name} rlib in the selected deps directory").into());
    }
    Ok(matches.remove(0))
}
fn compile(
    dir: &Path,
    arm: &str,
    src: &Path,
    runtime: &Path,
    ureq: &Path,
    plan: &Value,
) -> Result<PathBuf> {
    let deps = runtime.parent().ok_or(USAGE)?;
    let expected = if arm == "baseline" {
        &plan["duplicated"]
    } else {
        &plan["headers"]
    };
    let body = include_str!("../transport.rs.in")
        .replace("@TRANSPORT@", &serde_json::to_string(src)?)
        .replace("@EXPECTED_HEADERS@", &expected.to_string())
        .replace("@REQUESTS@", &plan["requests"].to_string());
    let harness = dir.join(format!("{arm}.rs"));
    let binary = dir.join(arm);
    fs::write(&harness, body)?;
    let mut cmd = Command::new("rustc");
    cmd.args(["--edition=2024", "-C", "opt-level=2", "-L"])
        .arg(format!("dependency={}", deps.display()))
        .arg("--extern")
        .arg(format!("ebo_runtime={}", runtime.display()))
        .arg("--extern")
        .arg(format!("ureq={}", ureq.display()))
        .arg("-o")
        .arg(&binary)
        .arg(harness);
    if arm == "current" {
        for name in ["ebo_binary", "serde", "serde_json", "url"] {
            cmd.arg("--extern")
                .arg(format!("{name}={}", library(deps, name)?.display()));
        }
    }
    let mut directories = Vec::new();
    for entry in fs::read_dir(deps.parent().ok_or(USAGE)?.join("build"))? {
        let out = entry?.path().join("out");
        if out.is_dir()
            && fs::read_dir(&out)?
                .flatten()
                .any(|f| f.path().extension().is_some_and(|s| s == "a"))
        {
            directories.push(out)
        }
    }
    directories.sort();
    for path in directories {
        cmd.arg("-L").arg(format!("native={}", path.display()));
    }
    checked(run(&mut cmd, 180, Some(dir), None)?)?;
    check_space(dir)?;
    Ok(binary)
}

fn measure(binary: &Path, arm: &str) -> Result<Value> {
    let server = loopback::Server::start()?;
    let output = checked(run(Command::new(binary).arg(server.url()), 20, None, None)?)?;
    let line = std::str::from_utf8(&output)?.trim();
    let ms = line
        .strip_prefix("elapsed_ms=")
        .ok_or("missing elapsed time")?;
    let (whole, fraction) = ms.split_once('.').ok_or("invalid elapsed time")?;
    if fraction.len() != 3 {
        return Err("expected microsecond resolution".into());
    }
    let micros = whole.parse::<u64>()? * 1000 + fraction.parse::<u64>()?;
    let record = server.record()?;
    Ok(
        json!({"arm":arm,"connections":record.connections,"requests":record.requests,"micros":micros}),
    )
}
pub(super) fn qualify(ebo: &Path, dir: &Path, flags: &Flags, plan: &Value) -> Result<Value> {
    let runtime = path(flags, "--runtime")?;
    let ureq = path(flags, "--ureq")?;
    if runtime.parent() != ureq.parent()
        || [&runtime, &ureq]
            .iter()
            .any(|p| !p.is_file() || p.extension().is_none_or(|s| s != "rlib"))
    {
        return Err("expected compatible runtime and ureq rlibs in the same deps directory".into());
    }
    let rev = flags
        .get("--baseline-rev")
        .map(String::as_str)
        .unwrap_or(BASELINE);
    let baseline = source(dir, "baseline", rev)?;
    let current = source(dir, "current", rev)?;
    let old = compile(dir, "baseline", &baseline, &runtime, &ureq, plan)?;
    let new = compile(dir, "current", &current, &runtime, &ureq, plan)?;
    let mut legs = Vec::new();
    for arm in plan["order"].as_array().ok_or("missing ABBA schedule")? {
        let name = arm.as_str().ok_or("missing arm")?;
        legs.push(measure(if name == "baseline" { &old } else { &new }, name)?);
    }
    let rustc = String::from_utf8(checked(run(
        Command::new("rustc").arg("--version"),
        10,
        None,
        None,
    )?)?)?;
    policy(
        ebo,
        "replay",
        Some(&json!({"rustc":rustc.trim(),
            "runtimeRlib":runtime.file_name().unwrap().to_string_lossy(),
            "ureqRlib":ureq.file_name().unwrap().to_string_lossy(),
            "baselineNetSHA256":sha(&fs::read(baseline)?),
            "currentNetSHA256":sha(&fs::read(current)?),"legs":legs
        })),
    )
}
