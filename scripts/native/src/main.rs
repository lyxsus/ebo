//! Native distribution host tooling. Run via sh scripts/native.sh from the checkout root.
mod archive;
mod package;
mod paths;
#[cfg(test)]
mod tests;
mod verify;

use anyhow::{Context, Result, bail, ensure};
use std::{
    env, fs,
    io::{Read, Seek},
    path::Path,
    process::{Command, Stdio},
    time::Duration,
};
use wait_timeout::ChildExt;

// File-backed capture also handles noisy subprocesses without filling a pipe.
fn capture(cmd: &mut Command, seconds: u64) -> Result<(String, String)> {
    let mut stdout = tempfile::tempfile()?;
    let mut stderr = tempfile::tempfile()?;
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(stdout.try_clone()?)
        .stderr(stderr.try_clone()?)
        .spawn()
        .with_context(|| format!("Could not run {cmd:?}"))?;
    let Some(status) = child.wait_timeout(Duration::from_secs(seconds))? else {
        let _ = child.kill();
        child.wait()?;
        bail!("{cmd:?} timed out");
    };
    stdout.rewind()?;
    stderr.rewind()?;
    let mut out = String::new();
    let mut err = String::new();
    stdout.read_to_string(&mut out)?;
    stderr.read_to_string(&mut err)?;
    ensure!(status.success(), "{cmd:?} exited with {status}\n{out}{err}");
    Ok((out, err))
}

fn run(cmd: &mut Command) -> Result<String> {
    Ok(capture(cmd, 60)?.0.trim().to_owned())
}

fn host() -> Result<String> {
    let arch = env::consts::ARCH;
    let os = match env::consts::OS {
        "macos" => "apple-darwin",
        "linux" => "unknown-linux-gnu",
        _ => bail!("Unsupported host"),
    };
    let target = format!("{arch}-{os}");
    archive::payload(&target)?;
    Ok(target)
}

fn main() -> Result<()> {
    let mut args = env::args().skip(1);
    match args.next().as_deref() {
        Some("flags") if args.len() == 0 => {
            println!("{}", paths::flags(&paths::current(None)?)?.join("\x1f"))
        }
        Some("package") => {
            let mut out = None;
            let mut build = String::from("target/release");
            let mut strict = false;
            while let Some(arg) = args.next() {
                match arg.as_str() {
                    "--out" => out = Some(args.next().context("Missing --out directory")?),
                    "--build" => build = args.next().context("Missing --build directory")?,
                    "--check-paths" => strict = true,
                    _ => bail!("Unknown package argument {arg}"),
                }
            }
            let dest = std::path::absolute(out.context("Expected --out directory")?)?;
            ensure!(
                !dest.try_exists()? && !dest.is_symlink(),
                "Choose a new output directory"
            );
            fs::create_dir_all(dest.parent().context("Missing parent")?)?;
            package::package(&std::path::absolute(build)?, &dest, strict)?;
        }
        Some("check") => {
            let folder = args.next().context("Expected archive directory")?;
            let mut target = None;
            let mut revision = None;
            let mut sha = None;
            while let Some(arg) = args.next() {
                let value = Some(args.next().context("Expected option value")?);
                match arg.as_str() {
                    "--inspect-target" => target = value,
                    "--revision" => revision = value,
                    "--sha256" => sha = value,
                    _ => bail!("Unknown check argument {arg}"),
                }
            }
            let target_name = match &target {
                Some(t) => t.clone(),
                None => host()?,
            };
            let verified = archive::inspect(
                Path::new(&folder),
                &target_name,
                revision.as_deref(),
                sha.as_deref(),
            )?;
            if target.is_some() {
                println!("{}", serde_json::to_string(&verified.info)?);
            } else {
                verify::install(verified)?;
            }
        }
        _ => bail!(
            "Expected flags, package --out DIR [--build DIR] [--check-paths], or check DIR [--inspect-target TARGET] [--revision REV] [--sha256 SHA]"
        ),
    }
    Ok(())
}
