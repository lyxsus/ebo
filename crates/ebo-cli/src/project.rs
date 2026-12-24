use crate::app::{Result, link};
use ebo_modules::{library, standard};

use std::{fmt::Write, fs, path::Path};
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn path(p: &Path) -> Result<&str> {
    p.to_str().ok_or("expected UTF-8 path".into())
}

pub fn tests(root: &Path) -> Result<bool> {
    let mut files = vec![root.join("main.ebo")];
    let dir = root.join("tests");
    if dir.try_exists().map_err(err)? {
        if dir.is_symlink() {
            return Err("refusing symlink test directory".into());
        }
        for file in fs::read_dir(dir).map_err(err)? {
            let file = file.map_err(err)?;
            if file.file_type().map_err(err)?.is_file()
                && file.path().extension().is_some_and(|s| s == "ebo")
            {
                files.push(file.path())
            }
        }
    }
    files.sort();
    let mut passed = true;
    let mut suites = 0;
    for file in files {
        let name = path(&file)?;
        let p = link(name)?;
        if p.module(0)
            .locals
            .keys()
            .any(|n| n.starts_with("test_") || n.starts_with("property_"))
        {
            println!("{name}");
            passed &= crate::tools::suite(name, false)?;
            suites += 1;
        }
    }
    if suites == 0 {
        return Err("no tests discovered".into());
    }
    Ok(passed)
}

pub use ebo_runtime::artifact::docs;
pub fn doc(args: Vec<String>) -> Result<bool> {
    let file = match args.as_slice() {
        [file, flag] | [flag, file] if flag == "--rdf" => file,
        _ => return Err(crate::USAGE.into()),
    };
    print!("{}", link(file)?.facts(0));
    Ok(true)
}

/// `ebo doc std`, `ebo doc std::text` and `ebo doc std::text::replace`.
pub fn library_doc(args: Vec<String>) -> Result<bool> {
    let (name, rdf) = match args.as_slice() {
        [name] => (name, false),
        [name, flag] | [flag, name] if flag == "--rdf" => (name, true),
        _ => return Err(crate::USAGE.into()),
    };
    if rdf {
        let facts = library::facts(name).ok_or_else(|| format!("no standard module {name}"))?;
        crate::write_stdout(&facts)?;
        return Ok(true);
    }
    let mut out = String::new();
    if name == "std" {
        for group in standard::members("std").unwrap().keys() {
            let doc = library::module(group).unwrap();
            writeln!(out, "std::{group}  {}", doc.comment).unwrap();
        }
    } else if let Some(doc) = library::module(name) {
        writeln!(out, "## {name}\n\n{}", doc.comment).unwrap();
        for item in library::declared(name) {
            let title = item.signature.as_ref().unwrap_or(&item.label);
            writeln!(out, "\n### `{title}`\n\n{}", item.comment).unwrap();
        }
    } else {
        let item = name.rsplit_once("::").and_then(|(path, last)| {
            standard::resolve(path, last)?;
            library::entry(last)
        });
        let item = item.ok_or_else(|| format!("no standard module or name {name}"))?;
        writeln!(out, "{}", item.text()).unwrap();
    }
    crate::write_stdout(&out)?;
    Ok(true)
}
pub fn release(args: Vec<String>) -> Result<bool> {
    let [dir, dest] = args.as_slice() else {
        return Err(crate::USAGE.into());
    };
    let root = Path::new(dir);
    if !tests(root)? {
        return Err("project checks failed".into());
    }
    let file = root.join("main.ebo");
    crate::bundle::build(path(&file)?, dest, true)
}

pub fn publish(args: Vec<String>) -> Result<bool> {
    let [root, registry] = args.as_slice() else {
        return Err("publish DIR REGISTRY".into());
    };
    let manifest = fs::read_to_string(Path::new(root).join("package.ebo")).map_err(err)?;
    let m = ebo_modules::package::Manifest::parse(&manifest)?;
    if !m
        .name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
        || m.name.is_empty()
        || m.entry.as_deref().unwrap_or("main.ebo") != "main.ebo"
        || !m.dependencies.is_empty()
    {
        return Err("expected self-contained named package with main.ebo".into());
    }
    let folder = Path::new(registry).join(m.name);
    if folder.is_symlink() {
        return Err("registry symlink".into());
    }
    fs::create_dir_all(&folder).map_err(err)?;
    let dest = folder.join(m.version.to_string());
    if dest.try_exists().map_err(err)? {
        return Err("version already published".into());
    }
    let scratch = tempfile::tempdir().map_err(err)?;
    let artifact = scratch.path().join("release");
    release(vec![root.clone(), path(&artifact)?.into()])?;
    let checked: ebo_runtime::artifact::Release =
        serde_json::from_slice(&fs::read(artifact).map_err(err)?).map_err(err)?;
    let stage = tempfile::tempdir_in(&folder).map_err(err)?;
    for (name, unit) in checked.bundle.units {
        if !Path::new(&name)
            .components()
            .all(|c| matches!(c, std::path::Component::Normal(_)))
            || !name.ends_with(".ebo")
        {
            return Err("invalid source path".into());
        }
        let file = stage.path().join(name);
        fs::create_dir_all(file.parent().unwrap()).map_err(err)?;
        fs::write(file, unit.source).map_err(err)?;
    }
    fs::write(stage.path().join("package.ebo"), manifest).map_err(err)?;
    link(path(&stage.path().join("main.ebo"))?)?;
    fs::rename(stage.path(), &dest).map_err(err)?;
    println!("Published {} {}", dest.display(), checked.sha256);
    Ok(true)
}
