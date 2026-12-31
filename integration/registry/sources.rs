//! Local filesystem and archive operations for the offline registry checks.
//! The host never evaluates the contents of a package or follows symlinks.
use std::{
    env,
    fs::{self, File},
    io::{self, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn run(cmd: &mut Command) -> Result<Vec<u8>> {
    let result = cmd.output()?;
    if !result.status.success() {
        return Err(String::from_utf8_lossy(&result.stderr).into_owned().into());
    }
    Ok(result.stdout)
}

fn entries(base: &Path) -> Result<Vec<PathBuf>> {
    fn walk(base: &Path, dir: &Path, files: &mut Vec<PathBuf>) -> Result<()> {
        for entry in fs::read_dir(base.join(dir))? {
            let entry = entry?;
            let path = dir.join(entry.file_name());
            let ty = entry.file_type()?;
            if ty.is_dir() {
                walk(base, &path, files)?;
            } else if ty.is_file() {
                files.push(path);
            } else {
                return Err(format!("Unexpected registry entry {}", path.display()).into());
            }
        }
        Ok(())
    }
    if base.is_symlink() || !base.is_dir() {
        return Err("Expected a registry directory".into());
    }
    let mut paths = vec![];
    walk(base, Path::new(""), &mut paths)?;
    paths.sort();
    Ok(paths)
}

fn sums(base: &Path) -> Result<Vec<u8>> {
    let mut paths = entries(base)?;
    paths.retain(|p| p != Path::new("SHA256SUMS"));
    if paths.is_empty() {
        return Err("Empty registry".into());
    }
    let mut bytes = vec![];
    for chunk in paths.chunks(256) {
        bytes.extend(run(Command::new("shasum")
            .current_dir(base)
            .args(["-a", "256", "--"])
            .args(chunk))?);
    }
    Ok(bytes)
}
fn verify(base: &Path) -> Result<()> {
    if sums(base)? != fs::read(base.join("SHA256SUMS"))? {
        return Err(format!("Registry checksum mismatch at {}", base.display()).into());
    }
    Ok(())
}

fn check_pair(name: &str, version: &str) -> Result<()> {
    if !name.starts_with("ebo-")
        || name.len() == 4
        || !name
            .bytes()
            .all(|x| x == b'-' || x.is_ascii_lowercase() || x.is_ascii_digit())
        || version.split('.').count() != 3
        || !version
            .split('.')
            .all(|s| !s.is_empty() && s.bytes().all(|x| x.is_ascii_digit()))
    {
        return Err(format!("Unexpected package version {name}/{version}").into());
    }
    Ok(())
}

fn versions(root: &Path) -> Result<Vec<PathBuf>> {
    let mut paths = vec![];
    for folder in fs::read_dir(root)? {
        let folder = folder?;
        if !folder.file_type()?.is_dir() {
            continue;
        }
        let name = folder
            .file_name()
            .into_string()
            .map_err(|_| "Invalid package name")?;
        check_pair(&name, "0.0.0")?;
        for version in fs::read_dir(folder.path())? {
            let v = version?
                .file_name()
                .into_string()
                .map_err(|_| "Invalid version")?;
            check_pair(&name, &v)?;
            let path = Path::new(&name).join(v);
            if !root.join(&path).join("package.ebo").is_file() {
                return Err("Missing package manifest".into());
            }
            paths.push(path);
        }
    }
    paths.sort();
    Ok(paths)
}

fn index(root: &Path) -> Result<()> {
    entries(root)?;
    let pairs = versions(root)?
        .iter()
        .map(|p| {
            format!(
                "[\"{}\",\"{}\"]",
                p.parent().unwrap().display(),
                p.file_name().unwrap().to_str().unwrap()
            )
        })
        .collect::<Vec<_>>();
    let cli = env::var_os("EBO_BIN").unwrap_or_else(|| "ebo".into());
    let catalog = Path::new(file!()).with_file_name("catalog.ebo");
    let raw = run(Command::new(cli)
        .arg("apply")
        .arg(catalog)
        .arg("index")
        .arg(format!("[[{}]]", pairs.join(","))))?;
    let mut jq = Command::new("jq")
        .args(["-jer", "."])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    jq.stdin.take().unwrap().write_all(&raw)?;
    let out = jq.wait_with_output()?;
    if !out.status.success() {
        return Err("Index rendering failed".into());
    }
    fs::write(root.join("README.md"), out.stdout)?;
    fs::write(root.join("SHA256SUMS"), sums(root)?)?;
    verify(root)
}

fn copy(source: &Path, dest: &Path) -> Result<()> {
    fs::create_dir_all(dest)?;
    for path in entries(source)? {
        let target = dest.join(&path);
        fs::create_dir_all(target.parent().unwrap())?;
        fs::copy(source.join(path), target)?;
    }
    Ok(())
}

fn subset(source: &Path, dest: &Path, packages: &[String]) -> Result<()> {
    verify(source)?;
    fs::create_dir(dest)?;
    for package in packages {
        let (name, v) = package.split_once('/').ok_or("Expected package/version")?;
        check_pair(name, v)?;
        copy(&source.join(package), &dest.join(package))?;
    }
    if packages.len() != 1 || !packages[0].starts_with("ebo-semiotics/") {
        fs::copy(source.join("LICENSE"), dest.join("LICENSE"))?;
    }
    index(dest)
}

// Construct deterministic regular-file tar records, preserving the published
// release bytes, including zero timestamps, 10 KiB records and gzip OS byte.
fn record(bytes: &mut Vec<u8>, name: &str, kind: u8, data: &[u8]) -> Result<()> {
    let mut h = [0u8; 512];
    if name.len() > 100 {
        return Err("Name exceeds tar header".into());
    }
    h[..name.len()].copy_from_slice(name.as_bytes());
    let octal = format!(
        "{:07o}\0{:07o}\0{:07o}\0{:011o}\0{:011o}\0",
        0o644,
        0,
        0,
        data.len(),
        0
    );
    if octal.len() != 48 {
        return Err("Oversized tar entry".into());
    }
    h[100..148].copy_from_slice(octal.as_bytes());
    h[148..156].fill(b' ');
    h[156] = kind;
    h[257..265].copy_from_slice(b"ustar\000");
    let sum: usize = h.iter().map(|x| *x as usize).sum();
    h[148..156].copy_from_slice(format!("{sum:06o}\0 ").as_bytes());
    bytes.extend(h);
    bytes.extend(data);
    bytes.resize(bytes.len().next_multiple_of(512), 0);
    Ok(())
}

fn archive(registry: &Path, path: &Path) -> Result<()> {
    verify(registry)?;
    let mut tar = vec![];
    for item in entries(registry)? {
        let mut name = format!(
            "ebo-registry/{}",
            item.to_str().ok_or("Invalid UTF-8 path")?
        );
        if name.len() > 100 || !name.is_ascii() {
            let value = format!(" path={name}\n");
            let mut n = value.len();
            while n != value.len() + n.to_string().len() {
                n = value.len() + n.to_string().len();
            }
            record(
                &mut tar,
                "././@PaxHeader",
                b'x',
                format!("{n}{value}").as_bytes(),
            )?;
            name = name
                .chars()
                .map(|c| if c.is_ascii() { c } else { '?' })
                .take(100)
                .collect();
        }
        record(&mut tar, &name, b'0', &fs::read(registry.join(item))?)?;
    }
    tar.resize((tar.len() + 1024).next_multiple_of(10240), 0);
    let mut file = File::create_new(path)?;
    let mut gzip = Command::new("gzip")
        .args(["-9", "-n", "-c"])
        .stdin(Stdio::piped())
        .stdout(file.try_clone()?)
        .spawn()?;
    gzip.stdin.take().unwrap().write_all(&tar)?;
    if !gzip.wait()?.success() {
        return Err("Compression failed".into());
    }
    file.seek(SeekFrom::Start(9))?;
    file.write_all(&[255])?;
    if run(Command::new("gzip").args(["-d", "-c", "--"]).arg(path))? != tar {
        return Err("Archive mismatch".into());
    }
    Ok(())
}

struct Scratch(PathBuf);
impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn merge(source: &Path, dest: &Path) -> Result<()> {
    verify(source)?;
    if !dest.exists() && !dest.is_symlink() {
        return Ok(fs::rename(source, dest)?);
    }
    verify(dest)?;
    let prior = fs::read(dest.join("SHA256SUMS"))?;
    let staging = dest.with_file_name(format!(".ebo-index-{}", std::process::id()));
    fs::create_dir(&staging)?;
    let union = Scratch(staging);
    copy(dest, &union.0)?;
    let mut additions = vec![];
    let mut paths = versions(source)?;
    if source.join("LICENSE").is_file() {
        paths.push("LICENSE".into());
    }
    for entry in paths {
        let from = source.join(&entry);
        let target = union.0.join(&entry);
        if target.exists() {
            let same = if from.is_dir() {
                let paths = entries(&from)?;
                let mut equal = paths == entries(&target)?;
                if equal {
                    for file in paths {
                        if fs::read(from.join(&file))? != fs::read(target.join(file))? {
                            equal = false;
                            break;
                        }
                    }
                }
                equal
            } else {
                fs::read(&from)? == fs::read(&target)?
            };
            if !same {
                return Err(format!(
                    "Refusing to change published content at {}",
                    entry.display()
                )
                .into());
            }
        } else {
            if from.is_dir() {
                copy(&from, &target)?;
            } else {
                fs::copy(&from, &target)?;
            }
            additions.push(entry);
        }
    }
    if additions.is_empty() {
        return Ok(());
    }
    index(&union.0)?;
    verify(dest)?;
    if fs::read(dest.join("SHA256SUMS"))? != prior {
        return Err("Registry changed during preflight".into());
    }
    additions.extend([PathBuf::from("README.md"), PathBuf::from("SHA256SUMS")]);
    for path in additions {
        let target = dest.join(&path);
        fs::create_dir_all(target.parent().unwrap())?;
        fs::rename(union.0.join(path), target)?;
    }
    verify(dest)
}

fn release(registry: &Path, name: &str, dest: Option<&Path>) -> Result<()> {
    if name.is_empty()
        || !name
            .bytes()
            .all(|x| x.is_ascii_alphanumeric() || b"-._".contains(&x))
    {
        return Err("Invalid archive name".into());
    }
    let mut bundle = registry.with_file_name(format!("{name}.tar.gz"));
    archive(registry, &bundle)?;
    if let Some(dest) = dest {
        let releases = dest.with_file_name("releases");
        let checkout = dest.ends_with("registry")
            && releases.is_dir()
            && dest.with_file_name("packages").is_dir();
        let target = if checkout {
            releases.join(bundle.file_name().unwrap())
        } else {
            dest.with_file_name(bundle.file_name().unwrap())
        };
        if target.is_symlink() || (target.exists() && fs::read(&target)? != fs::read(&bundle)?) {
            return Err("Refusing to replace a different archive".into());
        }
        merge(registry, dest)?;
        if !target.exists() {
            fs::rename(bundle, &target)?;
        }
        verify(dest)?;
        bundle = target;
    }
    let digest = String::from_utf8(run(Command::new("shasum")
        .args(["-a", "256", "--"])
        .arg(bundle))?)?;
    println!("{}", &digest[..64]);
    Ok(())
}

fn main() -> Result<()> {
    let args = env::args().skip(1).collect::<Vec<_>>();
    let [cmd, path, rest @ ..] = args.as_slice() else {
        return Err("Expected command and source".into());
    };
    let root = Path::new(path);
    match (cmd.as_str(), rest) {
        ("index", []) => index(root),
        ("verify", []) => verify(root),
        ("subset", [target, items @ ..]) if !items.is_empty() => {
            subset(root, Path::new(target), items)
        }
        ("merge", [dest]) => merge(root, Path::new(dest)),
        ("archive", [out]) => archive(root, Path::new(out)),
        ("release", [name]) => release(root, name, None),
        ("release", [name, dest]) => release(root, name, Some(Path::new(dest))),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Bad registry command or arguments",
        )
        .into()),
    }
}
