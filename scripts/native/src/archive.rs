use anyhow::{Context, Result, bail, ensure};
use flate2::{Compression, read::GzDecoder, write::GzEncoder};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read},
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Info {
    pub version: String,
    pub target: String,
    pub revision: String,
    pub dirty: bool,
    pub channel: String,
}
impl Info {
    pub fn name(&self) -> Result<String> {
        let Self {
            version,
            target,
            revision,
            dirty,
            channel,
        } = self;
        payload(target)?;
        ensure!(
            version.starts_with(|c: char| c.is_ascii_digit())
                && version
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b".+-".contains(&c)),
            "Invalid version"
        );
        ensure!(
            revision.len() == 40
                && revision
                    .bytes()
                    .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()),
            "Invalid revision"
        );
        let suffix = match channel.as_str() {
            "development" => format!(
                "-dev.{}{}",
                &revision[..12],
                if *dirty { ".dirty" } else { "" }
            ),
            "tagged" if !dirty => String::new(),
            _ => bail!("Invalid release channel or dirty tag"),
        };
        Ok(format!("ebo-{version}{suffix}-{target}"))
    }
}

pub fn payload(target: &str) -> Result<[&'static str; 5]> {
    let lib = match target {
        "aarch64-apple-darwin" | "x86_64-apple-darwin" => "lib/libebo_ffi.dylib",
        "aarch64-unknown-linux-gnu" | "x86_64-unknown-linux-gnu" => "lib/libebo_ffi.so",
        _ => bail!("Unsupported native target {target}"),
    };
    Ok(["LICENSE", "version.json", "include/ebo.h", "bin/ebo", lib])
}

fn mode(path: &str) -> u32 {
    if path.starts_with("bin/") || path.starts_with("lib/") {
        0o755
    } else {
        0o644
    }
}

fn check_header(target: &str, path: &str, data: &[u8]) -> Result<()> {
    if mode(path) != 0o755 {
        return Ok(());
    }
    let arm = target.starts_with("aarch64-");
    let cli = path == "bin/ebo";
    let valid = data.len() >= 32
        && if target.ends_with("darwin") {
            data[..4] == [0xcf, 0xfa, 0xed, 0xfe]
                && data[4..8] == (if arm { 0x100000cu32 } else { 0x1000007 }).to_le_bytes()
                && data[12..16] == (if cli { 2u32 } else { 6 }).to_le_bytes()
        } else {
            &data[..7] == b"\x7fELF\x02\x01\x01"
                && (data[16..18] == [3, 0] || (cli && data[16..18] == [2, 0]))
                && data[18..20] == [if arm { 183 } else { 62 }, 0]
        };
    ensure!(valid, "Binary header for {path} does not match {target}");
    Ok(())
}

fn checksum(bundle: &Path) -> Result<String> {
    let mut hash = Sha256::new();
    io::copy(&mut File::open(bundle)?, &mut hash)?;
    Ok(format!(
        "{:x}  {}\n",
        hash.finalize(),
        bundle.file_name().unwrap().to_string_lossy()
    ))
}

pub fn create(
    prefix: &Path,
    dest: &Path,
    info: &Info,
    roots: &crate::paths::Roots,
) -> Result<PathBuf> {
    let name = info.name()?;
    let bundle = dest.join(format!("{name}.tar.gz"));
    let mut tar = tar::Builder::new(GzEncoder::new(
        File::create_new(&bundle)?,
        Compression::fast(),
    ));
    for path in payload(&info.target)? {
        let src = prefix.join(path);
        let meta = src
            .symlink_metadata()
            .with_context(|| format!("Missing installed file {path}"))?;
        ensure!(
            meta.is_file() && meta.len() > 0,
            "Invalid installed file {path}"
        );
        let data = fs::read(src)?;
        check_header(&info.target, path, &data)?;
        if mode(path) == 0o755 {
            crate::paths::reject(&data, roots, path)?;
        }
        // No source dates, uid, gid or names from the build host.
        let mut h = tar::Header::new_ustar();
        h.set_size(data.len() as u64);
        h.set_mode(mode(path));
        h.set_mtime(0);
        h.set_uid(0);
        h.set_gid(0);
        tar.append_data(&mut h, format!("{name}/{path}"), &data[..])?;
    }
    tar.into_inner()?.finish()?;
    fs::write(bundle.with_extension("gz.sha256"), checksum(&bundle)?)?;
    Ok(bundle)
}

pub struct Verified {
    pub bundle: PathBuf,
    pub info: Info,
    hashes: BTreeMap<String, [u8; 32]>,
}
impl Verified {
    pub fn check_files(&self, prefix: &Path) -> Result<()> {
        for (path, hash) in &self.hashes {
            let file = prefix.join(path);
            let meta = file.symlink_metadata()?;
            ensure!(
                !prefix.is_symlink() && !file.parent().unwrap().is_symlink() && meta.is_file(),
                "Expected regular installed file {path}"
            );
            let actual = meta.permissions().mode() & 0o7777;
            let needed = if path == "bin/ebo" { 0o500 } else { 0o400 };
            ensure!(
                actual & !mode(path) == 0 && actual & needed == needed,
                "Unexpected installed permissions for {path}"
            );
            let mut digest = Sha256::new();
            io::copy(&mut File::open(file)?, &mut digest)?;
            ensure!(
                &<[u8; 32]>::from(digest.finalize()) == hash,
                "Installed SHA-256 mismatch for {path}"
            );
        }
        Ok(())
    }
}

pub fn inspect(
    folder: &Path,
    target: &str,
    revision: Option<&str>,
    sha: Option<&str>,
) -> Result<Verified> {
    let mut bundles = Vec::new();
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        let file = entry.file_name();
        let file = file.to_string_lossy();
        if file.starts_with("ebo-") && file.ends_with(".tar.gz") {
            bundles.push(entry.path());
        }
    }
    ensure!(bundles.len() == 1, "Expected one native archive");
    let bundle = bundles.pop().unwrap();
    let actual = checksum(&bundle)?;
    ensure!(
        actual == fs::read_to_string(bundle.with_extension("gz.sha256"))?,
        "Archive checksum mismatch"
    );
    if let Some(sha) = sha {
        ensure!(
            actual[..64].eq_ignore_ascii_case(sha),
            "Archive differs from independent SHA-256"
        );
    }
    let name = bundle
        .file_name()
        .unwrap()
        .to_str()
        .context("Invalid filename")?
        .strip_suffix(".tar.gz")
        .unwrap();
    let mut expected = payload(target)?.to_vec();
    let mut hashes = BTreeMap::new();
    let mut info = None;
    let mut tar = tar::Archive::new(GzDecoder::new(File::open(&bundle)?));
    for member in tar.entries()? {
        let mut member = member?;
        let raw = member.path_bytes();
        let path = std::str::from_utf8(&raw)?
            .strip_prefix(name)
            .and_then(|s| s.strip_prefix('/'))
            .context("Unexpected archive prefix")?;
        let index = expected
            .iter()
            .position(|p| *p == path)
            .context("Unexpected archive member")?;
        let path = expected.remove(index);
        ensure!(
            member.header().entry_type().is_file() && member.size() > 0,
            "Invalid archive member {path}"
        );
        ensure!(
            member.header().mode()? == mode(path),
            "Unexpected permissions for {path}"
        );
        let mut data = Vec::new();
        member.read_to_end(&mut data)?;
        check_header(target, path, &data)?;
        if path == "version.json" {
            info = Some(serde_json::from_slice::<Info>(&data)?);
        }
        hashes.insert(path.to_owned(), Sha256::digest(data).into());
    }
    ensure!(expected.is_empty(), "Missing archive members {expected:?}");
    let info = info.context("Missing version")?;
    ensure!(
        info.target == target && info.name()? == name,
        "Archive does not match manifest"
    );
    if let Some(rev) = revision {
        ensure!(
            !info.dirty && info.revision == rev,
            "Expected clean workflow revision"
        );
    }
    Ok(Verified {
        bundle,
        info,
        hashes,
    })
}
