use crate::app::{Result, link};
use ebo_modules::{Program, content_id};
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

pub(super) fn docs(p: &Program) -> Result<String> {
    let mut out = String::from(":: = <urn:ebo:api:>.\n");
    let entry = p.module(0);
    for name in entry.exports() {
        let choices = p.candidates(0, name);
        let [candidate] = choices.as_slice() else {
            return Err(format!("expected one declaration for {name}"));
        };
        let id = candidate.binding;
        let origin = &p.module(p.binding(id).owner).digest;
        let iri = content_id(format!("{}:{origin}:{name}", entry.digest).as_bytes());
        let lit = oxrdf::Literal::new_simple_literal;
        writeln!(out,"<urn:ebo:export:{iri}>: Declaration {{ name {}; signature {}; sourceDigest {}; documentation {} }}.",lit(name.to_owned()),lit(p.signature(id)),lit(origin.clone()),lit(p.documentation(id))).unwrap();
    }
    ebo_data::Dataset::parse(&out).map_err(|_| "generated interface is not RDF")?;
    Ok(out)
}
pub fn doc(args: Vec<String>) -> Result<bool> {
    let [file, flag] = args.as_slice() else {
        return Err("expected doc FILE --rdf".into());
    };
    if flag != "--rdf" {
        return Err("expected --rdf".into());
    }
    print!("{}", docs(&link(file)?)?);
    Ok(true)
}
pub fn release(args: Vec<String>) -> Result<bool> {
    let [dir, dest] = args.as_slice() else {
        return Err("expected release DIR OUTPUT".into());
    };
    let root = Path::new(dir);
    if !tests(root)? {
        return Err("project checks failed".into());
    }
    let file = root.join("main.ebo");
    crate::bundle::build(path(&file)?, dest, true)
}
