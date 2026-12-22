//! Offline, relocatable Ebo sources. Bundle resolution has no host file reader.
use crate::app::{Result, call};
use ebo_modules::{Profile, Program, Source};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, path::Path};

#[derive(Serialize, Deserialize)]
struct Unit {
    source: String,
    profile: String,
    components: Option<usize>,
}
#[derive(Serialize, Deserialize)]
struct Bundle {
    format: String,
    entry: String,
    units: BTreeMap<String, Unit>,
    edges: BTreeMap<String, BTreeMap<String, String>>,
}
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
impl Bundle {
    fn source(&self, key: &str) -> Result<Source> {
        let u = self.units.get(key).ok_or("missing bundled source")?;
        let mut s = Source::new(key, u.source.clone()).with_profile(match u.profile.as_str() {
            "Auto" => Profile::Auto,
            "Explicit" => Profile::Explicit,
            "Legacy" => Profile::Legacy,
            _ => return Err("unknown edition".into()),
        });
        s.components = u.components;
        Ok(s)
    }
    fn link(&self) -> Result<Program> {
        if self.format != "ebo-source/1" {
            return Err("unsupported bundle".into());
        }
        Program::link(self.source(&self.entry)?, |from, path| {
            let k = self
                .edges
                .get(from)
                .and_then(|m| m.get(path))
                .ok_or("unbundled dependency")?;
            self.source(k)
        })
        .map_err(err)
    }
}
fn build(path: &str, out: &str) -> Result<bool> {
    let (host, entry) =
        crate::host::Host::open(path, &fs::read_to_string(path).map_err(err)?, false)?;
    let base = Path::new(&entry.location)
        .parent()
        .ok_or("no project directory")?;
    let relative = |loc: &str| {
        Path::new(loc)
            .strip_prefix(base)
            .map_err(|_| "expected modules under the entry directory".to_string())
            .map(|x| x.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/"))
    };
    let mut b = Bundle {
        format: "ebo-source/1".into(),
        entry: relative(&entry.location)?,
        units: BTreeMap::new(),
        edges: BTreeMap::new(),
    };
    let mut add = |s: &Source| -> Result<String> {
        if s.archive().is_some() || s.rdf_content().is_some() {
            return Err("expected Ebo source".into());
        }
        let key = relative(&s.location)?;
        b.units.insert(
            key.clone(),
            Unit {
                source: s.text.clone(),
                profile: format!("{:?}", s.profile),
                components: s.components,
            },
        );
        Ok(key)
    };
    add(&entry)?;
    Program::link(entry.clone(), |from, path| {
        let s = host.import(from, path)?;
        let target = add(&s)?;
        b.edges
            .entry(relative(from)?)
            .or_default()
            .insert(path.into(), target);
        Ok(s)
    })
    .map_err(err)?;
    b.link()?;
    let output = Path::new(out);
    let mut tmp = tempfile::NamedTempFile::new_in(
        output
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new(".")),
    )
    .map_err(err)?;
    serde_json::to_writer(&mut tmp, &b).map_err(err)?;
    tmp.persist_noclobber(output).map_err(err)?;
    println!("Bundled {} sources", b.units.len());
    Ok(true)
}
pub fn run(args: Vec<String>, build_mode: bool) -> Result<bool> {
    match args.as_slice() {
        [path, out] if build_mode => build(path, out),
        [path, f, json] if !build_mode => {
            let b: Bundle =
                serde_json::from_reader(fs::File::open(path).map_err(err)?).map_err(err)?;
            println!(
                "{}",
                call(&b.link()?, f, serde_json::from_str(json).map_err(err)?)?
            );
            Ok(true)
        }
        _ => Err("expected build FILE OUTPUT or invoke BUNDLE FUNCTION JSON_ARRAY".into()),
    }
}
