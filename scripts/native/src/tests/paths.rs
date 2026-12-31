use crate::{archive, host, paths, run};
use anyhow::Result;
use sha2::{Digest, Sha256};
use std::{fs, os::unix::fs::symlink, path::Path, process::Command};

#[test]
fn boundaries_and_separator() {
    let roots = vec![("/build/fixture".into(), "")];
    for suffix in ["/src/foo.rs", "\0more", ""] {
        assert!(
            paths::reject(
                format!("prefix/build/fixture{suffix}").as_bytes(),
                &roots,
                "test"
            )
            .is_err()
        );
    }
    paths::reject(b"/build/fixture-neighbor/src/foo.rs", &roots, "test").unwrap();
    assert!(paths::flags(&vec![("/source\x1fextra".into(), "")]).is_err());
}

#[test]
fn alias_and_relative_target() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let source = tmp.path().canonicalize()?;
    let real = source.join("real output");
    let link = source.join("output alias");
    fs::create_dir(&real)?;
    symlink(&real, &link)?;
    let roots = paths::roots(&source, None, Path::new("/"), |key| {
        (key == "CARGO_TARGET_DIR").then(|| "output alias".into())
    })?;
    for path in [real, link] {
        assert!(roots.contains(&(path.clone(), "/ebo-target")));
        assert!(
            paths::reject(
                path.join("x").as_os_str().as_encoded_bytes(),
                &roots,
                "test"
            )
            .is_err()
        );
    }
    assert!(!roots.iter().any(|(p, _)| p == Path::new("/")));
    Ok(())
}

fn sysroot() -> Result<String> {
    run(Command::new("rustc").args(["--print", "sysroot"]))
}

#[test]
fn literal_environment_path_survives_remapping() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let source = tmp.path().canonicalize()?;
    let src = source.join("literal.rs");
    let bin = source.join("literal");
    fs::write(&src, r#"fn main(){println!("{}",env!("FIXTURE_PREFIX"));}"#)?;
    let roots = paths::roots(&source, None, Path::new(&sysroot()?), |_| None)?;
    run(Command::new("rustc")
        .args(paths::flags(&roots)?)
        .arg(src)
        .arg("-o")
        .arg(&bin)
        .env("FIXTURE_PREFIX", source.join("embedded")))?;
    assert!(paths::reject(&fs::read(bin)?, &roots, "literal").is_err());
    Ok(())
}

const SOURCE: &str = r#"
include!(concat!(env!("OUT_DIR"), "/generated.rs"));
include!(concat!(env!("CARGO_HOME"), "/registry/dependency.rs"));
#[unsafe(no_mangle)]
pub extern "C" fn probe() -> i32 {
    println!("{} {} {}", file!(), generated(), dependency());
    42
}
#[cfg(not(library))]
fn main() {
    if std::env::args().len() > 1 { fail(); }
    println!("{}", probe());
}
"#;

fn fixture(base: &Path, remap: bool) -> Result<Vec<[u8; 32]>> {
    let source = base.join("source tree");
    let cache = base.join("cargo home");
    let build = base.join("real output");
    let link = base.join("output alias");
    fs::create_dir_all(&source)?;
    fs::create_dir_all(cache.join("registry"))?;
    fs::create_dir_all(build.join("generated"))?;
    symlink(&build, &link)?;
    let src = source.join("probe.rs");
    fs::write(&src, SOURCE)?;
    fs::write(
        build.join("generated/generated.rs"),
        "fn generated() -> &'static str { file!() }\npub fn fail() { panic!(\"fixture panic\"); }\n",
    )?;
    fs::write(
        cache.join("registry/dependency.rs"),
        "fn dependency() -> &'static str { file!() }",
    )?;
    let sysroot = sysroot()?;
    let lookup = |key: &str| match key {
        "CARGO_HOME" => Some(cache.clone()),
        "CARGO_TARGET_DIR" => Some(link.clone()),
        "PWD" => Some(source.clone()),
        _ => None,
    };
    let roots = paths::roots(&source, None, Path::new(&sysroot), lookup)?;
    let flags = if remap {
        paths::flags(&roots)?
    } else {
        vec!["-Cstrip=debuginfo".to_owned()]
    };
    let lib = archive::payload(&host()?)?[4].strip_prefix("lib/").unwrap();
    for name in ["ebo", lib] {
        let mut rustc = Command::new("rustc");
        rustc
            .current_dir(&source)
            .env("OUT_DIR", build.join("generated"))
            .env("CARGO_HOME", &cache)
            .args(["--edition=2024", "-Copt-level=1"])
            .args(&flags);
        if name == lib {
            rustc.args(["--crate-type=cdylib", "--cfg", "library"]);
            if remap && cfg!(target_os = "macos") {
                rustc.arg(format!("-Clink-arg=-Wl,-install_name,@rpath/{lib}"));
            }
        }
        run(rustc.arg(&src).arg("-o").arg(build.join(name)))?;
    }
    let prefix = base.join("installed");
    let installer = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../install.sh")
        .canonicalize()?;
    run(Command::new("sh")
        .current_dir(installer.parent().unwrap().parent().unwrap())
        .arg(&installer)
        .arg(&prefix)
        .arg(&build))?;
    let cli = prefix.join("bin/ebo");
    let library = prefix.join("lib").join(lib);
    let roots = paths::roots(&source, Some(&build), Path::new(&sysroot), lookup)?;
    let mut hashes = Vec::new();
    for path in [&cli, &library] {
        let data = fs::read(path)?;
        assert_eq!(paths::reject(&data, &roots, "fixture").is_ok(), remap);
        hashes.push(Sha256::digest(data).into());
    }
    if !remap {
        return Ok(hashes);
    }
    let isolated = |p: &Path| {
        let mut cmd = Command::new(p);
        cmd.current_dir(base)
            .env_clear()
            .env("HOME", base)
            .env("PATH", "/usr/bin:/bin");
        cmd
    };
    let expected =
        "/ebo-source/probe.rs /ebo-target/generated/generated.rs /ebo-cargo/registry/dependency.rs";
    assert_eq!(run(&mut isolated(&cli))?, format!("{expected}\n42"));
    let panic = isolated(&cli).arg("panic").output()?;
    assert!(!panic.status.success());
    paths::reject(&panic.stderr, &roots, "panic")?;
    let err = String::from_utf8(panic.stderr)?;
    assert!(err.contains("/ebo-target/generated/generated.rs:2:") && err.contains("fixture panic"));
    let origin = if cfg!(target_os = "macos") {
        assert_eq!(
            run(Command::new("otool").arg("-D").arg(&library))?
                .lines()
                .last(),
            Some("@rpath/libebo_ffi.dylib")
        );
        assert!(
            run(Command::new("nm").arg("-gUj").arg(&library))?
                .lines()
                .any(|l| l == "_probe")
        );
        run(Command::new("codesign")
            .args(["--verify", "--strict"])
            .arg(&library))?;
        if cfg!(target_arch = "aarch64") {
            assert_eq!(fs::read(build.join(lib))?, fs::read(&library)?);
        }
        "@loader_path"
    } else {
        "$ORIGIN"
    };
    let host = base.join("host.c");
    fs::write(
        &host,
        "extern int probe(void); int main(void){return probe()==42?0:1;}",
    )?;
    run(Command::new("cc")
        .arg(host)
        .arg("-L")
        .arg(prefix.join("lib"))
        .arg("-lebo_ffi")
        .arg(format!("-Wl,-rpath,{origin}/../lib"))
        .arg("-o")
        .arg(prefix.join("bin/host")))?;
    let moved = base.join("relocated prefix");
    fs::rename(prefix, &moved)?;
    assert_eq!(run(&mut isolated(&moved.join("bin/host")))?, expected);
    Ok(hashes)
}

#[test]
fn rust_paths_and_relocation() -> Result<()> {
    let tmp = tempfile::Builder::new()
        .prefix("ebo path check ")
        .tempdir()?;
    let base = tmp.path().canonicalize()?;
    fixture(&base.join("strip only"), false)?;
    assert_eq!(
        fixture(&base.join("first"), true)?,
        fixture(&base.join("second with spaces"), true)?
    );
    Ok(())
}
