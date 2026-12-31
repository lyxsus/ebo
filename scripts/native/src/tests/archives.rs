use crate::{
    archive::{self, Info},
    package, run, verify,
};
use anyhow::Result;
use std::{
    fs,
    io::Write,
    os::unix::fs::{PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::Command,
};
const MAC: &str = "aarch64-apple-darwin";
const LINUX: &str = "x86_64-unknown-linux-gnu";

fn fixture(root: &Path, target: &str, dirty: bool) -> Result<(Info, PathBuf)> {
    let info = Info {
        target: target.into(),
        version: "1.2.3-alpha.1".into(),
        revision: "a".repeat(40),
        channel: "development".into(),
        dirty,
    };
    let prefix = root.join("payload");
    for path in archive::payload(target)? {
        let file = prefix.join(path);
        fs::create_dir_all(file.parent().unwrap())?;
        let mut bytes = [0; 32];
        let arm = target.starts_with("aarch64-");
        if target.ends_with("darwin") {
            bytes[..4].copy_from_slice(&0xfeedfacfu32.to_le_bytes());
            bytes[4..8]
                .copy_from_slice(&(if arm { 0x100000cu32 } else { 0x1000007 }).to_le_bytes());
            bytes[12] = if path == "bin/ebo" { 2 } else { 6 };
        } else {
            bytes[..7].copy_from_slice(b"\x7fELF\x02\x01\x01");
            bytes[16] = 3;
            bytes[18] = if arm { 183 } else { 62 };
        }
        fs::write(file, bytes)?;
    }
    fs::write(prefix.join("version.json"), serde_json::to_vec(&info)?)?;
    fs::write(prefix.join("unrelated"), "exclude")?;
    Ok((info, prefix))
}

#[test]
fn layout_and_repeatability() -> Result<()> {
    for target in [
        MAC,
        LINUX,
        "x86_64-apple-darwin",
        "aarch64-unknown-linux-gnu",
    ] {
        let root = tempfile::tempdir()?;
        let folder = root.path();
        let (info, prefix) = fixture(folder, target, true)?;
        let bundle = archive::create(&prefix, folder, &info, &vec![])?;
        assert_eq!(
            bundle,
            folder.join(format!(
                "ebo-1.2.3-alpha.1-dev.aaaaaaaaaaaa.dirty-{target}.tar.gz"
            ))
        );
        fs::File::open(prefix.join("LICENSE"))?.set_modified(std::time::UNIX_EPOCH)?;
        let other = archive::create(&prefix, &prefix, &info, &vec![])?;
        assert_eq!(fs::read(&bundle)?, fs::read(other)?);
        let checked = archive::inspect(folder, target, None, None)?;
        assert_eq!(checked.info, info);
        run(Command::new("tar")
            .arg("-xzf")
            .arg(bundle)
            .arg("-C")
            .arg(folder))?;
        checked.check_files(&folder.join(info.name()?))?;
    }
    Ok(())
}

#[test]
fn integrity_and_identity() -> Result<()> {
    for dirty in [true, false] {
        let tmp = tempfile::tempdir()?;
        let dir = tmp.path();
        let (info, prefix) = fixture(dir, MAC, dirty)?;
        let bundle = archive::create(&prefix, dir, &info, &vec![])?;
        let sums = bundle.with_extension("gz.sha256");
        let hash = fs::read_to_string(&sums)?;
        archive::inspect(dir, MAC, None, Some(&hash[..64]))?;
        assert!(archive::inspect(dir, MAC, None, Some(&"0".repeat(64))).is_err());
        assert!(archive::inspect(dir, "x86_64-apple-darwin", None, None).is_err());
        assert!(archive::inspect(dir, MAC, Some(&info.revision), None).is_err() == dirty);
        assert!(archive::inspect(dir, MAC, Some(&"b".repeat(40)), None).is_err());
        fs::write(&sums, "wrong filename")?;
        assert!(archive::inspect(dir, MAC, None, None).is_err());
        fs::write(&sums, hash)?;
        fs::OpenOptions::new()
            .append(true)
            .open(bundle)?
            .write_all(b"extra")?;
        assert!(archive::inspect(dir, MAC, None, None).is_err());
    }
    Ok(())
}

#[test]
fn altered_installation() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let (info, prefix) = fixture(dir, MAC, true)?;
    let bundle = archive::create(&prefix, dir, &info, &vec![])?;
    let checked = archive::inspect(dir, MAC, None, None)?;
    run(Command::new("tar")
        .arg("-xzf")
        .arg(bundle)
        .arg("-C")
        .arg(dir))?;
    let installed = dir.join(info.name()?);
    for path in archive::payload(MAC)? {
        let file = installed.join(path);
        let bytes = fs::read(&file)?;
        fs::write(&file, "changed")?;
        assert!(checked.check_files(&installed).is_err());
        fs::write(&file, bytes)?;
    }
    for (file, mode, valid) in [
        ("bin/ebo", 0o600, false),
        ("bin/ebo", 0o700, true),
        ("include/ebo.h", 0o666, false),
        ("include/ebo.h", 0o644, true),
    ] {
        fs::set_permissions(installed.join(file), fs::Permissions::from_mode(mode))?;
        assert_eq!(checked.check_files(&installed).is_ok(), valid);
    }
    let lib = installed.join("lib");
    fs::rename(&lib, dir.join("elsewhere"))?;
    symlink(dir.join("elsewhere"), lib)?;
    assert!(checked.check_files(&installed).is_err());
    Ok(())
}

#[test]
fn invalid_payloads() -> Result<()> {
    for target in ["wasm32-wasip1", "x86_64-unknown-linux-musl"] {
        assert!(archive::payload(target).is_err());
    }
    for name in ["bin/ebo", "lib/libebo_ffi.dylib"] {
        for invalid in ["missing", "wrong cpu", "path"] {
            let tmp = tempfile::tempdir()?;
            let dir = tmp.path();
            let (info, prefix) = fixture(dir, MAC, true)?;
            let file = prefix.join(name);
            match invalid {
                "missing" => fs::remove_file(file)?,
                "wrong cpu" => {
                    let mut data = fs::read(&file)?;
                    data[4] = 7;
                    fs::write(file, data)?;
                }
                _ => fs::OpenOptions::new()
                    .append(true)
                    .open(file)?
                    .write_all(b"/build/source.rs")?,
            }
            assert!(archive::create(&prefix, dir, &info, &vec![("/build".into(), "")]).is_err());
        }
    }
    Ok(())
}

#[test]
fn tags() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let (mut info, _) = fixture(tmp.path(), MAC, false)?;
    let tag = format!("v{}", info.version);
    package::match_tag(&info, &tag, &info.revision, &tag)?;
    assert!(package::match_tag(&info, "v0.0.0", &info.revision, &tag).is_err());
    assert!(package::match_tag(&info, &tag, &info.revision, "").is_err());
    assert!(package::match_tag(&info, &tag, "wrong", &tag).is_err());
    info.channel = "tagged".into();
    assert_eq!(info.name()?, format!("ebo-1.2.3-alpha.1-{MAC}"));
    info.dirty = true;
    assert!(package::match_tag(&info, &tag, &info.revision, &tag).is_err());
    assert!(info.name().is_err());
    Ok(())
}

#[test]
fn linux_loader_and_exports() -> Result<()> {
    let needed = "(NEEDED) Shared library: [libc.so.6]";
    package::elf(needed, "")?;
    assert!(package::elf(needed, "warning").is_err());
    assert!(package::elf("no dynamic section", "").is_err());
    for invalid in [
        "(RPATH) [$ORIGIN]",
        "(RUNPATH) [/tmp/build]",
        "(NEEDED) [../lib.so]",
        "(SONAME) [/tmp/lib.so]",
    ] {
        assert!(package::elf(&format!("{needed}\n{invalid}"), "").is_err());
    }
    let symbols = "ebo_call_v1 T 130 20\nebo_free_v1 T 150 10\nebo_parse_all T 160 20";
    package::exports(symbols, "")?;
    for name in ["ebo_call_v1", "ebo_free_v1"] {
        assert!(package::exports(&symbols.replace(name, &format!("{name}_other")), "").is_err());
    }
    Ok(())
}

#[test]
fn version_requires_both_flags_and_quiet_loader() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let cli = dir.path().join("ebo");
    for flag in ["--version", "-V"] {
        for failure in ["", "echo warning >&2", "exit 1", "echo bad"] {
            fs::write(
                &cli,
                format!("#!/bin/sh\necho ebo 1\nif [ \"$1\" = {flag} ]; then :; {failure}\nfi\n"),
            )?;
            fs::set_permissions(&cli, fs::Permissions::from_mode(0o755))?;
            assert_eq!(
                verify::version(&cli, "1", dir.path()).is_ok(),
                failure.is_empty()
            );
        }
    }
    Ok(())
}

#[test]
fn reject_unexpected_member_modes_even_with_matching_digest() -> Result<()> {
    use flate2::{Compression, write::GzEncoder};
    use sha2::{Digest, Sha256};
    let tmp = tempfile::tempdir()?;
    let (info, prefix) = fixture(tmp.path(), MAC, false)?;
    let bundle = tmp.path().join(format!("{}.tar.gz", info.name()?));
    let out = GzEncoder::new(fs::File::create_new(&bundle)?, Compression::fast());
    let mut tar = tar::Builder::new(out);
    for file in archive::payload(MAC)? {
        let data = fs::read(prefix.join(file))?;
        let mut h = tar::Header::new_ustar();
        h.set_mode(match file {
            "include/ebo.h" => 0o666,
            "bin/ebo" | "lib/libebo_ffi.dylib" => 0o755,
            _ => 0o644,
        });
        h.set_size(data.len() as u64);
        tar.append_data(&mut h, format!("{}/{file}", info.name()?), &data[..])?;
    }
    tar.into_inner()?.finish()?;
    let digest = Sha256::digest(fs::read(&bundle)?);
    fs::write(
        bundle.with_extension("gz.sha256"),
        format!("{digest:x}  {}.tar.gz\n", info.name()?),
    )?;
    let error = archive::inspect(tmp.path(), MAC, None, None).err().unwrap();
    assert!(error.to_string().contains("permissions for include/ebo.h"));
    Ok(())
}
