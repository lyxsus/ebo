use crate::{
    archive::{self, Info},
    capture, paths, run,
};
use anyhow::{Context, Result, ensure};
use std::{env, fs, path::Path, process::Command};

fn variable(key: &str) -> String {
    env::var(key).unwrap_or_default()
}

pub(super) fn match_tag(info: &Info, reference: &str, sha: &str, tags: &str) -> Result<()> {
    let tag = format!("v{}", info.version);
    ensure!(
        reference == tag && !info.dirty && sha == info.revision && tags.lines().any(|t| t == tag),
        "Expected a clean checkout tagged {tag}"
    );
    Ok(())
}

fn metadata() -> Result<Info> {
    let manifest = fs::read_to_string("Cargo.toml")?.parse::<toml::Value>()?;
    let version = manifest["workspace"]["package"]["version"]
        .as_str()
        .context("Missing workspace version")?
        .to_owned();
    let target = run(Command::new("rustc").arg("-vV"))?
        .lines()
        .find_map(|l| l.strip_prefix("host: "))
        .context("Missing host triple")?
        .to_owned();
    let mut info = Info {
        target,
        version,
        revision: run(Command::new("git").args(["rev-parse", "HEAD"]))?,
        dirty: !run(Command::new("git").args([
            "--no-optional-locks",
            "status",
            "--porcelain",
            "-unormal",
        ]))?
        .is_empty(),
        channel: "development".into(),
    };
    if variable("GITHUB_REF_TYPE") == "tag" {
        match_tag(
            &info,
            &variable("GITHUB_REF_NAME"),
            &variable("GITHUB_SHA"),
            &run(Command::new("git").args(["tag", "--points-at", "HEAD"]))?,
        )?;
        info.channel = "tagged".into();
    }
    Ok(info)
}

pub(super) fn exports(output: &str, prefix: &str) -> Result<()> {
    for name in ["ebo_call_v1", "ebo_free_v1"] {
        let symbol = format!("{prefix}{name}");
        ensure!(
            output
                .lines()
                .any(|l| l.split_whitespace().next() == Some(&symbol)),
            "Missing public Ebo C interface {symbol}"
        );
    }
    Ok(())
}

fn macos_library(lib: &Path) -> Result<()> {
    ensure!(
        run(Command::new("otool").arg("-D").arg(lib))?
            .lines()
            .last()
            == Some("@rpath/libebo_ffi.dylib"),
        "Expected @rpath/libebo_ffi.dylib. Rebuild with scripts/build_native.sh"
    );
    exports(&run(Command::new("nm").arg("-gUj").arg(lib))?, "_")
}

pub(super) fn elf(dynamic: &str, warnings: &str) -> Result<()> {
    ensure!(
        warnings.is_empty() && dynamic.contains("(NEEDED)"),
        "Cannot confirm ELF dependencies"
    );
    for line in dynamic.lines() {
        ensure!(
            !line.contains("(RPATH)") && !line.contains("(RUNPATH)"),
            "Unexpected ELF search path"
        );
        if line.contains("(NEEDED)") || line.contains("(SONAME)") {
            let (_, name) = line.split_once('[').context("Missing ELF name")?;
            ensure!(
                !name
                    .split_once(']')
                    .context("Incomplete ELF name")?
                    .0
                    .contains('/'),
                "Embedded ELF dependency path"
            );
        }
    }
    Ok(())
}

fn linux_linkage(prefix: &Path) -> Result<()> {
    let lib = prefix.join("lib/libebo_ffi.so");
    for binary in [&prefix.join("bin/ebo"), &lib] {
        let (dynamic, err) = capture(
            Command::new("readelf")
                .env("LC_ALL", "C")
                .arg("-dW")
                .arg(binary),
            60,
        )?;
        elf(&dynamic, &err)
            .with_context(|| format!("ELF check failed for {}", binary.display()))?;
    }
    let symbols = run(Command::new("nm")
        .args(["-D", "--defined-only", "--format=posix"])
        .arg(lib))?;
    exports(&symbols, "")?;
    println!("Linux library exports\n{symbols}");
    Ok(())
}

fn smoke(prefix: &Path, work: &Path, version: &str) -> Result<()> {
    let cli = prefix.join("bin/ebo");
    let invoke = |args: &[&str], cwd: &str| {
        run(Command::new(&cli)
            .args(args)
            .env("EBO_CACHE", "off")
            .current_dir(cwd))
    };
    let scratch = work.to_str().context("Invalid scratch path")?;
    invoke(&["new", "demo"], scratch)?;
    invoke(&["test", "demo/main.ebo"], scratch)?;
    let results = [
        version.to_owned(),
        invoke(&["--version"], ".")?,
        invoke(
            &[
                "run",
                "--checked",
                "--json",
                "--select",
                "answer",
                "demo/main.ebo",
            ],
            scratch,
        )?,
        invoke(
            &[
                "run",
                "--json",
                "--checked",
                "--select",
                "result",
                "examples/quickstart/hello.ebo",
            ],
            ".",
        )?,
        invoke(&["run", "--json", "examples/review.ebo"], ".")?,
        invoke(
            &[
                "run",
                "--json",
                "--select",
                "answer",
                "examples/logic/rebuild.ebo",
            ],
            ".",
        )?,
        invoke(
            &[
                "run",
                "--json",
                "--checked",
                "--device",
                "cpu",
                "--select",
                "test",
                "examples/training/fit.ebo",
            ],
            ".",
        )?,
    ];
    ensure!(
        invoke(
            &[
                "apply",
                "scripts/check_installed.ebo",
                "verify",
                &serde_json::to_string(&results)?
            ],
            "."
        )? == "true",
        "Installed CLI results {results:?}"
    );
    println!("Installed CLI passed starter, greeting, review, rebuild and CPU training");
    let origin = if cfg!(target_os = "macos") {
        let lib = prefix.join("lib/libebo_ffi.dylib");
        macos_library(&lib)?;
        run(Command::new("codesign")
            .args(["--verify", "--strict"])
            .arg(lib))?;
        "@loader_path"
    } else {
        "$ORIGIN"
    };
    let host = prefix.join("bin/embed");
    run(Command::new("cc")
        .arg("-I")
        .arg(prefix.join("include"))
        .arg("integration/general/embed.c")
        .arg("-L")
        .arg(prefix.join("lib"))
        .arg("-lebo_ffi")
        .arg(format!("-Wl,-rpath,{origin}/../lib"))
        .arg("-o")
        .arg(&host))?;
    let result = run(Command::new(host)
        .current_dir(work)
        .env_clear()
        .env("HOME", work)
        .env("PATH", "/usr/bin:/bin")
        .env("EBO_CACHE", "off"))?;
    println!("C host returned {result}");
    println!(
        "{}",
        invoke(&["test", "integration/general/cart.ebo"], ".")?
    );
    Ok(())
}

pub fn package(build: &Path, dest: &Path, strict: bool) -> Result<()> {
    let info = metadata()?;
    let name = info.name()?;
    let strict = strict || info.channel == "tagged";
    if strict && info.target.ends_with("darwin") {
        macos_library(&build.join("libebo_ffi.dylib"))?;
    }
    let scratch = tempfile::tempdir_in(dest.parent().unwrap())?;
    let prefix = scratch.path().join("installed");
    capture(
        Command::new("sh")
            .arg("scripts/install.sh")
            .arg(&prefix)
            .arg(build),
        120,
    )?;
    if strict && info.target.ends_with("-linux-gnu") {
        linux_linkage(&prefix)?;
    }
    fs::copy("LICENSE", prefix.join("LICENSE"))?;
    fs::write(
        prefix.join("version.json"),
        serde_json::to_string_pretty(&info)? + "\n",
    )?;
    let ready = scratch.path().join("ready");
    fs::create_dir(&ready)?;
    let roots = if strict {
        paths::current(Some(build))?
    } else {
        vec![]
    };
    archive::create(&prefix, &ready, &info, &roots)?;
    let verified = archive::inspect(&ready, &info.target, None, None)?;
    let tmp = tempfile::Builder::new().prefix("ebo unpack ").tempdir()?;
    let work = tmp.path();
    run(Command::new("tar")
        .arg("-xzf")
        .arg(&verified.bundle)
        .arg("-C")
        .arg(work))?;
    let unpacked = work.join(name);
    verified.check_files(&unpacked)?;
    smoke(&unpacked, work, &info.version)?;
    let checksum = fs::read_to_string(verified.bundle.with_extension("gz.sha256"))?;
    fs::rename(ready, dest)?;
    print!("{checksum}");
    Ok(())
}
