//! Explicit acquisition is separate from linking. A normal run needs no
//! registry, Git client or HTTP client to use a locked dependency graph.
mod git;
mod hydrate;
mod lock;
mod manifest;
pub(crate) mod paths;
mod replay;
mod resolve;

use crate::host::{self, Fetch};
use ebo_modules::{Profile, Source, content_id};
use lock::{Lock, Package, ROOT};
use manifest::{Dependency, Manifest};
use std::{
    env, fs,
    io::Write,
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

type Result<T> = std::result::Result<T, String>;
pub const MANIFEST: &str = "package.ebo";
pub const LOCK: &str = "package.lock.ebo";
const INSTANCE: &str = "ebo-pkg:";

fn quote(s: &str) -> String {
    serde_json::to_string(s).unwrap()
}
fn read_text(path: &Path) -> Result<String> {
    if path.is_symlink() || !path.is_file() {
        return Err(format!("expected regular file {}", path.display()));
    }
    let file = fs::File::open(path).map_err(|e| e.to_string())?;
    String::from_utf8(host::bounded(file)?).map_err(|e| e.to_string())
}
fn atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    if path.is_symlink() {
        return Err(format!("refusing a symlink at {}", path.display()));
    }
    let mut file = NamedTempFile::new_in(path.parent().ok_or("expected a file path")?)
        .map_err(|e| e.to_string())?;
    file.write_all(bytes).map_err(|e| e.to_string())?;
    file.as_file().sync_all().map_err(|e| e.to_string())?;
    file.persist(path).map_err(|e| e.to_string())?;
    Ok(())
}
fn cache_file(root: &Path, pin: &str) -> Result<PathBuf> {
    if !host::valid_pin(pin) {
        return Err("invalid cache pin".into());
    }
    let base = root.join(".ebo");
    let cache = base.join("cache");
    if base.is_symlink() || cache.is_symlink() {
        return Err("cache must remain in the project root".into());
    }
    Ok(cache.join(format!("{pin}.blob")))
}
fn store(root: &Path, bytes: &[u8]) -> Result<String> {
    let digest = content_id(bytes);
    let cache = cache_file(root, &digest)?;
    fs::create_dir_all(cache.parent().unwrap()).map_err(|e| e.to_string())?;
    atomic(&cache, bytes)?;
    Ok(digest)
}
fn cached(root: &Path, pin: &str, location: &str) -> Result<Vec<u8>> {
    let file = cache_file(root, pin)?;
    if file.is_symlink() || !file.is_file() {
        return Err(format!(
            "offline: missing cache entry for {location} (SHA-256 {pin}). Use ebo package fetch"
        ));
    }
    let bytes = fs::read(&file).map_err(|e| e.to_string())?;
    host::verify(&bytes, pin).map_err(|e| format!("{location}: {e}"))?;
    Ok(bytes)
}

pub fn boundary(folder: &Path) -> bool {
    [MANIFEST, LOCK]
        .iter()
        .any(|n| folder.join(n).exists() || folder.join(n).is_symlink())
}
fn root_for(base: &Path) -> &Path {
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
    if file.file_name().is_some_and(|n| n != MANIFEST && n != LOCK)
        && let Some(m) = project_manifest(root)?.0
        && let Some(iri) = m.resource(&paths::relative(root, &file)?)?
    {
        return Ok(iri);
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

fn identifier(root: &Path, location: &str) -> Result<String> {
    if let Some(id) = location.strip_prefix(INSTANCE) {
        Ok(id.into())
    } else if location.starts_with("https://") {
        Ok(location.into())
    } else {
        Ok(format!(
            "{ROOT}/{}",
            paths::relative(root, Path::new(location))?
        ))
    }
}

fn remote_selector(from: &str, path: &str) -> Result<String> {
    let path = if let Some(name) = path.strip_prefix("src::") {
        format!("{name}.ebo")
    } else {
        path.into()
    };
    let base = from.starts_with("https://").then_some(from);
    if base.is_some()
        && (path.starts_with("project:") || path.starts_with("packages:") || path.contains('\\'))
    {
        return Err("a remote resource cannot import local files".into());
    }
    Ok(host::remote(base, &path)?.to_string())
}

fn root_package(manifest: Option<&Manifest>, digest: &str, entry: &str) -> Package {
    Package {
        source: "workspace".into(),
        revision: String::new(),
        name: manifest.map_or("script", |m| &m.name).into(),
        version: manifest.map(|m| m.version.to_string()).unwrap_or_default(),
        edition: manifest.map_or("auto", |m| &m.edition).into(),
        entry: entry.into(),
        manifest: digest.into(),
    }
}
fn project_manifest(folder: &Path) -> Result<(Option<Manifest>, String)> {
    let file = folder.join(MANIFEST);
    if !file.try_exists().map_err(|e| e.to_string())? && !file.is_symlink() {
        return Ok((None, String::new()));
    }
    let text = read_text(&file)?;
    let manifest = Manifest::parse(&text).map_err(|e| format!("{}: {e}", file.display()))?;
    Ok((Some(manifest), content_id(text.as_bytes())))
}

#[derive(Default)]
pub struct Project {
    manifest: Option<Manifest>,
    lock: Option<Lock>,
    locked: bool,
}

impl Project {
    pub fn open(root: &Path) -> Result<Self> {
        let (manifest, digest) = project_manifest(root)?;
        let path = root.join(LOCK);
        let lock = if path.try_exists().map_err(|e| e.to_string())? || path.is_symlink() {
            let lock = Lock::parse(&read_text(&path)?).map_err(|e| format!("{LOCK}: {e}"))?;
            let meta = &lock.packages[ROOT];
            if *meta != root_package(manifest.as_ref(), &digest, &meta.entry) {
                return Err(
                    "stale package.lock.ebo: package.ebo changed. Run ebo package fetch".into(),
                );
            }
            Some(lock)
        } else {
            None
        };
        Ok(Self {
            manifest,
            lock,
            locked: false,
        })
    }
    pub fn profile(&self) -> Profile {
        match self.manifest.as_ref().map(|m| m.edition.as_str()) {
            Some("legacy") => Profile::Legacy,
            Some(_) => Profile::Explicit,
            None => Profile::Auto,
        }
    }
    fn check_entry(&self, root: &Path, entry: &Source) -> Result<()> {
        let lock = self
            .lock
            .as_ref()
            .ok_or("missing package.lock.ebo. Run ebo package fetch first")?;
        let meta = &lock.packages[ROOT];
        if paths::relative(root, Path::new(&entry.location))? != meta.entry
            || entry.profile != meta.profile()
        {
            return Err("stale lock for this entry or resolution profile".into());
        }
        Ok(())
    }

    pub fn configure(
        &mut self,
        root: &Path,
        entry: &mut Source,
        profile: Profile,
        locked: bool,
    ) -> Result<()> {
        self.locked = locked;
        if profile != Profile::Auto {
            entry.profile = profile
        }
        if locked {
            self.check_entry(root, entry)?;
            self.validate(root)?;
        }
        Ok(())
    }
}

pub fn command(command: &str, args: Vec<String>) -> Result<bool> {
    let mut args = args.into_iter();
    if command == "add" {
        let alias = args.next().ok_or(crate::USAGE)?;
        let mut dep = Dependency {
            source: format!("pkg:{alias}"),
            requirement: "*".into(),
            revision: None,
        };
        while let Some(arg) = args.next() {
            let value = args.next().ok_or(crate::USAGE)?;
            match arg.as_str() {
                "--source" => dep.source = value,
                "--version" => dep.requirement = value,
                "--revision" => dep.revision = Some(value),
                _ => return Err(crate::USAGE.into()),
            }
        }
        let here = env::current_dir().map_err(|e| e.to_string())?;
        let root = root_for(&here);
        let folder = if root.join(MANIFEST).exists() {
            root
        } else {
            &here
        };
        manifest::add(folder, &alias, dep)?;
        return crate::write_stdout(&format!(
            "Added {alias} to {MANIFEST}. Run ebo package fetch with your entry file.\n"
        ));
    }
    let mut update = false;
    let mut registry = env::var_os("EBO_REGISTRY").map(PathBuf::from);
    let (mut network, mut offline, mut locked) = (false, false, false);
    let mut path = None;
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--registry" => registry = Some(PathBuf::from(args.next().ok_or(crate::USAGE)?)),
            "--allow-network" => network = true,
            "--offline" => offline = true,
            "--locked" => locked = true,
            "--update" => update = true,
            s if path.is_none() && !s.starts_with('-') => path = Some(PathBuf::from(s)),
            _ => return Err(crate::USAGE.into()),
        }
    }
    if update && (locked || offline) {
        return Err("--update cannot be combined with --locked or --offline".into());
    }
    if network && offline {
        return Err("--offline and --allow-network conflict".into());
    }
    let path = path
        .ok_or(crate::USAGE)?
        .canonicalize()
        .map_err(|e| e.to_string())?;
    let root = root_for(path.parent().ok_or("expected entry file")?);
    let fetch = network.then_some(host::download as Fetch);
    if locked || offline && root.join(LOCK).exists() {
        let mut project = Project::open(root)?;
        let entry = Source::new(
            path.to_str().ok_or("UTF-8 entry required")?,
            read_text(&path)?,
        )
        .with_profile(project.profile());
        project.recover(root, entry, registry.as_deref(), fetch)?;
        return crate::write_stdout("Verified package.lock.ebo and all cached resources\n");
    }
    let lock = resolve::fetch(root, &path, registry.as_deref(), fetch, update)?;
    crate::write_stdout(&format!(
        "Wrote {LOCK} ({} packages, {} pinned files, {} imports)\n",
        lock.packages.len() - 1,
        lock.files.len(),
        lock.links.len()
    ))
}
#[cfg(test)]
mod tests {
    use super::*;
    use ebo_modules::Program;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use url::Url;
    static CALLS: AtomicUsize = AtomicUsize::new(0);
    fn modules(url: &Url) -> Result<Vec<u8>> {
        CALLS.fetch_add(1, Ordering::Relaxed);
        Ok(match url.as_str() {
            "https://modules.invalid/api/main.ebo" => {
                br#"pub result = src::"../shared.ebo"::number. explode = 1 / 0."#.to_vec()
            }
            "https://modules.invalid/shared.ebo" => b"pub number = 12.".to_vec(),
            "https://modules.invalid/other.ebo" => b"pub another = 3.".to_vec(),
            _ => return Err(format!("unexpected network request {url}")),
        })
    }
    #[test]
    fn nested_urls_require_acquisition_and_replay_without_network_or_execution() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let path = root.join("script.ebo");
        let src = r#"a = src::<https://modules.invalid/api/main.ebo>. b = src::("https://modules.invalid/api/main.ebo"). result = a::result + b::result."#;
        fs::write(&path, src).unwrap();
        assert!(
            resolve::fetch(root, &path, None, None, false)
                .unwrap_err()
                .contains("offline")
        );
        assert_eq!(CALLS.load(Ordering::Relaxed), 0);
        let lock = resolve::fetch(root, &path, None, Some(modules), false).unwrap();
        assert_eq!(CALLS.load(Ordering::Relaxed), 2);
        assert_eq!(lock.files.len(), 2);
        let mut project = Project::open(root).unwrap();
        let mut entry = Source::new(path.to_str().unwrap(), src);
        project
            .configure(root, &mut entry, Profile::Auto, true)
            .unwrap();
        let graph = Program::link(entry.clone(), |from, req| {
            project.import(root, from, req).unwrap()
        })
        .unwrap();
        project.verify_link(root, &graph).unwrap();
        assert_eq!(graph.modules().len(), 3);
        let mut deny = |_: &str, _: &str| -> Result<Source> { panic!("no host reads expected") };
        let mut engine = ebo_runtime::program::Engine::new(&graph, &mut deny);
        let report = engine.run_checked(Some("result")).unwrap();
        assert!(matches!(
            report.values[0].1,
            ebo_runtime::program::Value::Integer(24)
        ));
        let changed: Fetch = |url| {
            if url.path() == "/shared.ebo" {
                Ok(b"pub number = 123.".to_vec())
            } else {
                modules(url)
            }
        };
        assert!(
            resolve::fetch(root, &path, None, Some(changed), false)
                .unwrap_err()
                .contains("SHA-256 mismatch")
        );
        assert_eq!(fs::read_to_string(root.join(LOCK)).unwrap(), lock.render());
        let cache = cache_file(root, &lock.files["https://modules.invalid/shared.ebo"]).unwrap();
        fs::rename(&cache, root.join("old")).unwrap();
        assert!(
            project
                .recover(root, entry.clone(), None, Some(changed))
                .unwrap_err()
                .contains("mismatch")
        );
        assert!(!cache.exists());
        // A stale URL in an old lock can never initiate I/O by itself.
        let stale = Source::new(path.to_str().unwrap(), "result = 1.");
        project
            .recover(
                root,
                stale,
                None,
                Some(|_| panic!("unreferenced URL fetched")),
            )
            .unwrap_err();
        assert!(!cache.exists());
        project.recover(root, entry, None, Some(modules)).unwrap();
        project.validate(root).unwrap();
        assert_ne!(
            resolve::fetch(root, &path, None, Some(changed), true).unwrap(),
            lock
        );
    }

    #[test]
    fn alias_swaps_cannot_substitute_identical_local_packages() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        fs::write(root.join(MANIFEST), r#":: = <ebo:project/>.
            project: Package { name "app"; version "1.0.0"; edition "2027"; dependencies [east, west] }.
            east: Dependency { source "./east" }. west: Dependency { source "./west" }."#).unwrap();
        for name in ["east", "west"] {
            let dir = root.join(name);
            fs::create_dir(&dir).unwrap();
            fs::write(
                dir.join(MANIFEST),
                r#":: = <ebo:project/>.
                project: Package { name "same"; version "1.0.0"; edition "2027" }."#,
            )
            .unwrap();
            fs::write(dir.join("lib.ebo"), "pub v = 9.").unwrap();
        }
        let main = root.join("main.ebo");
        fs::write(&main, "x = packages::west::v. y = packages::east::v.").unwrap();
        let mut lock = resolve::fetch(root, &main, None, None, false).unwrap();
        Project::open(root).unwrap().validate(root).unwrap();
        let mut aliases = lock.bindings.values_mut();
        let a = aliases.next().unwrap();
        let b = aliases.next().unwrap();
        assert_ne!(a.target, b.target);
        std::mem::swap(&mut a.target, &mut b.target);
        fs::write(root.join(LOCK), lock.render()).unwrap();
        assert!(
            Project::open(root)
                .unwrap()
                .validate(root)
                .unwrap_err()
                .contains("locked source mismatch")
        );
    }

    #[test]
    fn remote_module_has_no_local_privileges() {
        for path in [
            "file:///private.ebo",
            "project::secrets",
            "packages::local",
            "http://example.invalid",
        ] {
            assert!(remote_selector("https://example.invalid/app.ebo", path).is_err());
        }
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path();
        let main = root.join("main.ebo");
        fs::write(&main, "out = packages::api::result.").unwrap();
        fs::write(
            root.join(MANIFEST),
            r#":: = <ebo:project/>.
        project: Package { name "user"; edition "2027"; version "1.0.0"; dependencies [api] }.
        api: Dependency { source <https://api.invalid/v3/package.ebo>; version "^3" }."#,
        )
        .unwrap();
        let web: Fetch = |url| {
            assert_eq!(url.host_str(), Some("api.invalid"));
            let bytes: &[u8] = match url.path() {
                "/v3/package.ebo" => br#":: = <ebo:project/>.
                    project: Package { name "demo"; version "3.4.0"; edition "2027"; dependencies [base] }.
                    base: Dependency { source "./support/package.ebo"; version "~1.2" }."#,
                "/v3/lib.ebo" => br#"pub result = src::"./tools.ebo"::value + packages::base::n."#,
                "/v3/tools.ebo" => b"pub value = 7.",
                "/v3/support/package.ebo" => br#":: = <ebo:project/>.
                    project: Package { name "support"; version "1.2.0"; edition "2027" }."#,
                "/v3/support/lib.ebo" => b"pub n = 2.",
                _ => panic!("unexpected read {url}")
            };
            Ok(bytes.to_vec())
        };
        let lock = resolve::fetch(root, &main, None, Some(web), false).unwrap();
        let pins = lock.url_pins().unwrap();
        assert_eq!(pins.len(), 5);
        for name in ["package.ebo", "lib.ebo"] {
            let url = format!("https://api.invalid/v3/{name}");
            let mut direct = lock.clone();
            direct.files.insert(url.clone(), pins[&url].clone());
            Lock::parse(&direct.render()).unwrap();
            direct.files.insert(url.clone(), content_id(b"changed"));
            assert_eq!(
                Lock::parse(&direct.render()).unwrap_err(),
                format!("conflicting pins at {url}")
            );
        }
        let mut p = Project::open(root).unwrap();
        let entry = Source::new(main.to_str().unwrap(), read_text(&main).unwrap())
            .with_profile(p.profile());
        fs::rename(root.join(".ebo/cache"), root.join("warm")).unwrap();
        p.recover(root, entry.clone(), None, None).unwrap_err();
        p.recover(root, entry.clone(), None, Some(web)).unwrap();
        p.validate(root).unwrap();
        assert_eq!(read_text(&root.join(LOCK)).unwrap(), lock.render());
        Program::link(entry, |from, req| p.import(root, from, req).unwrap()).unwrap();
    }
}
