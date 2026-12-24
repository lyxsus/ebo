use crate::app::{Result, call};
use ebo_modules::{Program, Source};
use ebo_runtime::artifact::{Bundle, Release, Unit, load};
use std::{collections::BTreeMap, fs, path::Path};
fn err(e: impl std::fmt::Display) -> String {
    e.to_string()
}
/// The entry program and every source that it imports.
pub(crate) fn collect(path: &str) -> Result<Bundle> {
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
                source: s.text().to_owned(),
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
    Ok(b)
}
pub(super) fn build(path: &str, out: &str, release: bool) -> Result<bool> {
    let b = collect(path)?;
    let linked = b.link()?;
    let output = Path::new(out);
    let mut tmp = tempfile::NamedTempFile::new_in(
        output
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new(".")),
    )
    .map_err(err)?;
    let units = b.units.len();
    if release {
        let digest = ebo_modules::content_id(&serde_json::to_vec(&b).map_err(err)?);
        let api = crate::project::docs(&linked)?;
        serde_json::to_writer(
            &mut tmp,
            &Release {
                bundle: b,
                sha256: digest,
                api,
            },
        )
        .map_err(err)?;
    } else {
        serde_json::to_writer(&mut tmp, &b).map_err(err)?;
    }
    tmp.persist_noclobber(output).map_err(err)?;
    println!("Bundled {} sources", units);
    Ok(true)
}
pub fn run(args: Vec<String>, build_mode: bool) -> Result<bool> {
    match args.as_slice() {
        [path, out] if build_mode => build(path, out, false),
        [path, out, flag] if build_mode && flag == "--executable" => {
            crate::executable::build(path, out)
        }
        [path, f, json] if !build_mode => {
            let p = load(fs::File::open(path).map_err(err)?)?;
            println!("{}", call(&p, f, serde_json::from_str(json).map_err(err)?)?);
            Ok(true)
        }
        _ => Err(crate::USAGE.into()),
    }
}
