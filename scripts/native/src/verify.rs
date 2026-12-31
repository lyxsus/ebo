//! The fresh-runner check deliberately needs only the archive and public install guide.
use crate::{
    archive::{self, Verified},
    capture, run,
};
use anyhow::{Context, Result, ensure};
use std::{
    ffi::{CStr, c_char},
    fs,
    path::Path,
    process::Command,
};

fn library(path: &Path) -> Result<()> {
    type Call = unsafe extern "C" fn(*const c_char, *const c_char, *const c_char) -> *mut c_char;
    type Free = unsafe extern "C" fn(*mut c_char);
    // SAFETY: this smoke check runs only for a trusted host archive. Signatures
    // match include/ebo.h. The response is read and freed before unloading.
    let response = unsafe {
        let lib = libloading::Library::new(path)?;
        let call = lib.get::<Call>(b"ebo_call_v1")?;
        let free = lib.get::<Free>(b"ebo_free_v1")?;
        let raw = call(
            c"pub double(n) = n * 2.".as_ptr(),
            c"double".as_ptr(),
            c"[21]".as_ptr(),
        );
        ensure!(!raw.is_null(), "Missing response from installed library");
        let data = CStr::from_ptr(raw).to_bytes().to_owned();
        free(raw);
        data
    };
    ensure!(
        serde_json::from_slice::<serde_json::Value>(&response)? == serde_json::json!({"ok":42}),
        "Unexpected response from installed library"
    );
    Ok(())
}

pub(super) fn version(cli: &Path, version: &str, work: &Path) -> Result<()> {
    for flag in ["--version", "-V"] {
        let (out, err) = capture(isolated(cli, work, cli.parent().unwrap()).arg(flag), 15)?;
        ensure!(
            out == format!("ebo {version}\n") && err.is_empty(),
            "Unexpected ebo {flag} result {out:?} {err:?}"
        );
    }
    Ok(())
}

fn isolated(program: &Path, work: &Path, path: &Path) -> Command {
    let mut cmd = Command::new(program);
    cmd.current_dir(work)
        .env_clear()
        .env("HOME", work.join("home"))
        .env("PATH", path)
        .env("EBO_CACHE", "off");
    cmd
}

pub fn install(verified: Verified) -> Result<()> {
    let guide = fs::read_to_string("website/guides/install.md")?;
    let section = guide
        .split_once("## Install a native archive\n")
        .context("No install section")?
        .1;
    let mut blocks = section.split("\n```sh\n").skip(1);
    let script = blocks
        .next()
        .and_then(|s| s.split_once("\n```"))
        .context("Missing install commands")?
        .0;
    ensure!(blocks.next().is_none(), "Ambiguous install commands");
    let tmp = tempfile::Builder::new()
        .prefix("ebo fresh install ")
        .tempdir()?;
    let work = tmp.path();
    let home = work.join("home");
    fs::create_dir(&home)?;
    let sums = verified.bundle.with_extension("gz.sha256");
    print!("{}", fs::read_to_string(&sums)?);
    for file in [&verified.bundle, &sums] {
        fs::copy(file, work.join(file.file_name().unwrap()))?;
    }
    let (output, _) = capture(
        isolated(Path::new("sh"), work, Path::new("/usr/bin:/bin")).args(["-eu", "-c", script]),
        120,
    )?;
    print!("{output}");
    let info = &verified.info;
    for line in [
        &format!("ebo {}", info.version),
        "2/2 passed",
        "answer = 49",
    ] {
        ensure!(
            output.lines().any(|l| l == line),
            "Missing guide output {line}"
        );
    }
    let prefix = home.join("Ebo tools");
    fs::rename(work.join("unpacked").join(info.name()?), &prefix)?;
    verified.check_files(&prefix)?;
    version(&prefix.join("bin/ebo"), &info.version, work)?;
    let data = run(isolated(Path::new("ebo"), work, &prefix.join("bin")).args([
        "run",
        "--checked",
        "--json",
        "--select",
        "answer",
        "demo/main.ebo",
    ]))?;
    ensure!(
        serde_json::from_str::<serde_json::Value>(&data)?["values"]["answer"] == 49,
        "Relocated CLI failed starter"
    );
    library(&prefix.join(archive::payload(&info.target)?[4]))?;
    println!(
        "{} relocated CLI returned 49 and shared library returned 42",
        info.target
    );
    Ok(())
}
