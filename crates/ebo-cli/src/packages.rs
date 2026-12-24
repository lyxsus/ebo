//! Projects with packages. `lang/packages.ebo` in ebo-runtime reads their
//! manifests, locks and modules, and gets them with `ebo package fetch`. A
//! normal run needs no registry, Git client or HTTP client.
use crate::{
    app::Result,
    host,
    system::{
        packages::{Files, modules, profile_name, run, source},
        values::{field, list, record, text, word},
    },
};
use ebo_modules::{Profile, Program, Source, package, standard};
use ebo_runtime::program::Value;
use std::path::Path;

const MANIFEST: &str = "package.ebo";
const LOCK: &str = "package.lock.ebo";

pub fn boundary(folder: &Path) -> bool {
    [MANIFEST, LOCK]
        .iter()
        .any(|n| folder.join(n).exists() || folder.join(n).is_symlink())
}

pub fn root_for(base: &Path) -> &Path {
    for folder in base.ancestors() {
        if boundary(folder) || folder.join("ebo.json").exists() {
            return folder;
        }
        if folder.join(".git").exists() {
            break;
        }
    }
    base
}

pub fn resource(path: &str) -> Result<String> {
    if path == "-" {
        return Ok(ebo_core::resource_iri(""));
    }
    let file = Path::new(path).canonicalize().map_err(|e| e.to_string())?;
    let root = root_for(file.parent().ok_or("missing parent")?);
    let own = file.file_name().is_some_and(|n| n != MANIFEST && n != LOCK);
    if own && boundary(root) {
        let place = place(root, Value::Null, false)?;
        let manifest = run("manifest", vec![place], &mut offline())?;
        let relative = file.strip_prefix(root).ok().and_then(|p| p.to_str());
        let relative = relative.ok_or("expected a UTF-8 path inside the project root")?;
        if let Ok(Value::String(base)) = field(&manifest, "base") {
            return package::resource(base.as_str(), relative);
        }
    }
    Ok(ebo_core::resource_iri(
        file.to_str().ok_or("expected UTF-8 file path")?,
    ))
}

pub fn in_project(path: &str) -> bool {
    Path::new(path)
        .canonicalize()
        .ok()
        .is_some_and(|p| p.parent().is_some_and(|parent| boundary(root_for(parent))))
}

/// A project as `lang/project.ebo` keeps it.
pub struct Project {
    /// Its folder and what a program may do there.
    place: Value,
    state: Value,
}

fn place(root: &Path, registry: Value, network: bool) -> Result<Value> {
    Ok(record([
        ("root", text(root.to_str().ok_or("a path is not UTF-8")?)),
        ("registry", registry),
        ("network", Value::Bool(network)),
        ("library", text(standard::REVISION)),
    ]))
}

impl Project {
    pub fn open(root: &Path) -> Result<Self> {
        let place = place(root, Value::Null, false)?;
        let state = match boundary(root) {
            true => run("open", vec![place.clone()], &mut offline())?,
            false => record([
                ("manifest", Value::Null),
                ("lock", Value::Null),
                ("locked", Value::Bool(false)),
            ]),
        };
        Ok(Self { place, state })
    }

    pub fn profile(&self) -> Profile {
        let manifest = field(&self.state, "manifest");
        match manifest.and_then(|m| word(field(m, "edition")?)) {
            Ok("legacy") => Profile::Legacy,
            Ok(_) => Profile::Explicit,
            Err(_) => Profile::Auto,
        }
    }

    fn call(&self, start: &'static str, more: Vec<Value>) -> Result<Value> {
        let mut arguments = vec![self.place.clone(), self.state.clone()];
        arguments.extend(more);
        run(start, arguments, &mut offline())
    }

    pub fn configure(&mut self, entry: &mut Source, profile: Profile, locked: bool) -> Result<()> {
        if profile != Profile::Auto {
            entry.profile = profile
        }
        if locked {
            let location = text(entry.location.as_str());
            self.state = self.call("configure", vec![location, profile_name(entry.profile)])?;
        }
        Ok(())
    }

    /// A module that a program imports, or nothing for an old project whose
    /// URLs are in `ebo.json`.
    pub fn import(&self, from: &str, request: &str) -> Option<Result<Source>> {
        match self.call("load", vec![text(from), text(request)]) {
            Ok(Value::Null) => None,
            found => Some(found.and_then(|found| source(&found))),
        }
    }

    pub fn verify_link(&self, program: &Program) -> Result<()> {
        if !matches!(field(&self.state, "locked")?, Value::Bool(true)) {
            return Ok(());
        }
        self.call("verify", vec![modules(program)]).map(|_| ())
    }
}

fn offline() -> Files {
    Files::new(host::download)
}

pub fn command(command: &str, args: Vec<String>) -> Result<bool> {
    let arguments = vec![text(command), list(args.into_iter().map(text))];
    run("start", arguments, &mut offline())?;
    Ok(true)
}

#[cfg(test)]
mod tests;
