use anyhow::{Result, ensure};
use memchr::memmem;
use std::{
    env,
    path::{Path, PathBuf},
};

pub type Roots = Vec<(PathBuf, &'static str)>;

// Cargo may not have created the output tree yet. Follow existing aliases even then.
fn resolved(path: &Path) -> PathBuf {
    for ancestor in path.ancestors() {
        if let Ok(real) = ancestor.canonicalize() {
            let suffix = path.strip_prefix(ancestor).unwrap();
            return if suffix.as_os_str().is_empty() {
                real
            } else {
                real.join(suffix)
            };
        }
    }
    path.to_owned()
}

pub fn roots(
    source: &Path,
    build: Option<&Path>,
    sysroot: &Path,
    lookup: impl Fn(&str) -> Option<PathBuf>,
) -> Result<Roots> {
    let var = |key| lookup(key).filter(|p| !p.as_os_str().is_empty());
    let home = var("HOME")
        .or_else(env::home_dir)
        .ok_or_else(|| anyhow::anyhow!("Missing home directory"))?;
    let mut roots: Roots = Vec::new();
    let mut add = |path: PathBuf, name| {
        let path = source.join(path);
        for spelling in [resolved(&path), path] {
            if spelling.parent().is_none() {
                continue;
            }
            if let Some((_, alias)) = roots.iter_mut().find(|(p, _)| p == &spelling) {
                *alias = name;
            } else {
                roots.push((spelling, name));
            }
        }
    };
    add(home.clone(), "/ebo-home");
    if let Some(temp) = var("RUNNER_TEMP") {
        add(temp, "/ebo-temp");
    }
    add(
        var("CARGO_HOME").unwrap_or_else(|| home.join(".cargo")),
        "/ebo-cargo",
    );
    add(
        var("RUSTUP_HOME").unwrap_or_else(|| home.join(".rustup")),
        "/ebo-rust",
    );
    add(sysroot.into(), "/ebo-sysroot");
    if let Some(workspace) = var("GITHUB_WORKSPACE") {
        add(workspace, "/ebo-source");
    }
    add(source.into(), "/ebo-source");
    add(
        var("CARGO_TARGET_DIR").unwrap_or_else(|| source.join("target")),
        "/ebo-target",
    );
    if let Some(pwd) = var("PWD").filter(|p| resolved(p) == resolved(source)) {
        add(pwd, "/ebo-source");
    }
    if let Some(dir) = build {
        add(dir.into(), "/ebo-build");
    }
    // The last matching rustc prefix wins.
    roots.sort_by_key(|(path, _)| path.components().count());
    Ok(roots)
}

pub fn current(build: Option<&Path>) -> Result<Roots> {
    let sysroot = crate::run(std::process::Command::new("rustc").args(["--print", "sysroot"]))?;
    roots(&env::current_dir()?, build, Path::new(&sysroot), |key| {
        env::var_os(key).map(PathBuf::from)
    })
}

pub fn flags(roots: &Roots) -> Result<Vec<String>> {
    let mut flags = vec!["--remap-path-scope=macro,debuginfo,object".into()];
    if cfg!(target_os = "macos") {
        flags.push("-Clink-arg=-Wl,-S".into());
    }
    for (path, name) in roots {
        let path = path
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("Expected UTF-8 build paths"))?;
        ensure!(
            !path.contains('\x1f'),
            "Build path contains Cargo's flag separator"
        );
        flags.push(format!("--remap-path-prefix={path}={name}"));
    }
    Ok(flags)
}

pub fn reject(data: &[u8], roots: &Roots, label: &str) -> Result<()> {
    for (path, _) in roots {
        let bytes = path.as_os_str().as_encoded_bytes();
        for start in memmem::find_iter(data, bytes) {
            ensure!(
                !matches!(data.get(start + bytes.len()), None | Some(b'/' | 0)),
                "Local build path in {label}. Rebuild with scripts/build_native.sh"
            );
        }
    }
    Ok(())
}
