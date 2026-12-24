//! Project-local authority. Static linking may read module source, while
//! loading a graph is a separate operation available only to a local caller.
use ebo_modules::{Source, content_id};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};
use tempfile::NamedTempFile;
use url::Url;

pub(super) const MAX_MODULE_BYTES: u64 = 8 * 1024 * 1024;

#[derive(Default, Deserialize)]
#[serde(deny_unknown_fields)]
struct Manifest {
    #[serde(default)]
    imports: BTreeMap<String, String>,
}

pub(super) type Fetch = fn(&Url) -> Result<Vec<u8>, String>;

/// Reads the data files of a project.
#[derive(Clone)]
pub struct Reader {
    root: PathBuf,
}

pub struct Host {
    files: Reader,
    manifest: Manifest,
    fetch: Option<Fetch>,
    project: crate::packages::Project,
}

impl Reader {
    pub fn local_path(&self, from: &str, path: &str) -> Result<PathBuf, String> {
        if path.is_empty()
            || path.contains([':', '\\', '\0'])
            || Path::new(path).is_absolute()
            || from.starts_with("https://")
            || from.starts_with("ebo-pkg:")
        {
            return Err("only relative local files within the project are allowed".into());
        }
        let dir = Path::new(from).parent().ok_or("invalid importing module")?;
        let path = dir.join(path).canonicalize().map_err(|e| e.to_string())?;
        if !path.starts_with(&self.root) || !path.is_file() {
            return Err("source must be a regular file inside the project root".into());
        }
        Ok(path)
    }

    fn data(&self, from: &str, path: &str) -> Result<Source, String> {
        let path = self.local_path(from, path)?;
        let text = fs::read_to_string(&path).map_err(|e| e.to_string())?;
        let mut source = Source::new(path.to_str().ok_or("dependency path must be UTF-8")?, text);
        if source.location.ends_with(".ebo") {
            source.resource_iri = crate::packages::resource(&source.location)?;
        }
        Ok(source)
    }

    pub fn graph(&self, from: &str, path: &str) -> Result<Source, String> {
        self.data(from, path)
            .map_err(|s| format!("cannot load {path:?} ({s})"))
    }
}

impl Host {
    pub fn open(path: &str, text: &str, network: bool) -> Result<(Self, Source), String> {
        let path = Path::new(path).canonicalize().map_err(|e| e.to_string())?;
        let base = path.parent().ok_or("expected a source file")?;
        let mut root = base;
        let mut manifest = Manifest::default();
        for folder in base.ancestors() {
            if crate::packages::boundary(folder) {
                root = folder;
                break;
            }
            let file = folder.join("ebo.json");
            if file.try_exists().map_err(|e| e.to_string())? {
                if file.is_symlink() || !file.is_file() {
                    return Err(format!(
                        "expected a regular project file {}",
                        file.display()
                    ));
                }
                let bytes = fs::read(&file).map_err(|e| e.to_string())?;
                manifest = serde_json::from_slice(&bytes)
                    .map_err(|e| format!("{} ({e})", file.display()))?;
                for (location, pin) in &manifest.imports {
                    let url = remote(None, location)?;
                    if url.as_str() != location || !valid_pin(pin) {
                        return Err(format!(
                            "expected a canonical HTTPS URL and lowercase SHA-256 pin in {}",
                            file.display()
                        ));
                    }
                }
                root = folder;
                break;
            }
            if folder.join(".git").exists() {
                break;
            }
        }
        let project = crate::packages::Project::open(root)?;
        let mut entry = Source::new(path.to_str().ok_or("source path must be UTF-8")?, text)
            .with_profile(project.profile());
        entry.resource_iri = crate::packages::resource(&entry.location)?;
        Ok((
            Self {
                files: Reader { root: root.into() },
                manifest,
                project,
                fetch: network.then_some(download),
            },
            entry,
        ))
    }

    pub fn configure(
        &mut self,
        entry: &mut Source,
        profile: ebo_modules::Profile,
        locked: bool,
    ) -> Result<(), String> {
        self.project.configure(entry, profile, locked)
    }
    pub fn verify_link(&self, program: &ebo_modules::Program) -> Result<(), String> {
        self.project.verify_link(program)
    }
    /// The start of every local source location in this project.
    pub fn root_prefix(&self) -> String {
        self.files.root.join("").display().to_string()
    }
    /// What reads data files here. It can go to another thread.
    pub fn reader(&self) -> Reader {
        self.files.clone()
    }
    pub fn local_path(&self, from: &str, path: &str) -> Result<PathBuf, String> {
        self.files.local_path(from, path)
    }
    pub fn graph(&self, from: &str, path: &str) -> Result<Source, String> {
        self.files.graph(from, path)
    }

    pub fn import(&self, from: &str, path: &str) -> Result<Source, String> {
        if let Some(result) = self.project.import(from, path) {
            return result;
        }
        let base = from.starts_with("https://").then_some(from);
        let url = remote(base, path)?;
        let pin = self
            .manifest
            .imports
            .get(url.as_str())
            .ok_or_else(|| format!("missing SHA-256 pin for {url} in ebo.json or package.lock.ebo. Run ebo package fetch --allow-network"))?;
        let cache = self.cache_dir()?;
        let file = cache.join(format!("{pin}.ebo"));
        let bytes = if file.try_exists().map_err(|e| e.to_string())? {
            if file.is_symlink() || !file.is_file() {
                return Err("invalid module cache entry".into());
            }
            bounded(fs::File::open(file).map_err(|e| e.to_string())?)?
        } else {
            let fetch = self.fetch.ok_or_else(||format!("no verified cache entry for {url} (offline, use --allow-network to fetch pinned modules)"))?;
            let bytes = fetch(&url)?;
            verify(&bytes, pin)?;
            std::str::from_utf8(&bytes).map_err(|e| e.to_string())?;
            fs::create_dir_all(&cache).map_err(|e| e.to_string())?;
            let mut tmp = NamedTempFile::new_in(&cache).map_err(|e| e.to_string())?;
            tmp.write_all(&bytes).map_err(|e| e.to_string())?;
            tmp.persist(&file).map_err(|e| e.to_string())?;
            bytes
        };
        verify(&bytes, pin)?;
        Ok(Source::new(
            url.to_string(),
            String::from_utf8(bytes).map_err(|e| e.to_string())?,
        ))
    }

    fn cache_dir(&self) -> Result<PathBuf, String> {
        let parent = self.files.root.join(".ebo");
        let cache = parent.join("cache");
        if parent.is_symlink() || cache.is_symlink() {
            return Err("module cache must stay within the project root".into());
        }
        Ok(cache)
    }
}

pub(super) fn remote(base: Option<&str>, path: &str) -> Result<Url, String> {
    let url = match base {
        Some(b) => Url::parse(b).and_then(|u| u.join(path)),
        None => Url::parse(path),
    }
    .map_err(|_| "invalid module URL")?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return Err("remote imports require HTTPS without credentials or fragments".into());
    }
    Ok(url)
}

pub(super) fn valid_pin(pin: &str) -> bool {
    pin.len() == 64
        && pin
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(super) fn verify(bytes: &[u8], pin: &str) -> Result<(), String> {
    if content_id(bytes) != pin {
        return Err(format!("module SHA-256 mismatch (expected {pin})"));
    }
    Ok(())
}

pub(super) fn bounded(reader: impl Read) -> Result<Vec<u8>, String> {
    match most(reader, MAX_MODULE_BYTES)? {
        (bytes, true) => Ok(bytes),
        _ => Err("module larger than 8 MiB".into()),
    }
}

/// At most this many bytes, and whether they are all.
pub(super) fn most(reader: impl Read, limit: u64) -> Result<(Vec<u8>, bool), String> {
    let mut bytes = Vec::new();
    let read = reader.take(limit + 1).read_to_end(&mut bytes);
    read.map_err(|e| e.to_string())?;
    let whole = bytes.len() as u64 <= limit;
    bytes.truncate(limit as usize);
    Ok((bytes, whole))
}

pub(super) fn download(url: &Url) -> Result<Vec<u8>, String> {
    let agent = ureq::AgentBuilder::new()
        .redirects(0)
        .timeout(Duration::from_secs(20))
        .build();
    let response = agent.get(url.as_str()).call().map_err(|e| e.to_string())?;
    if response.status() != 200 {
        return Err(format!("expected HTTP 200, got {}", response.status()));
    }
    bounded(response.into_reader())
}

/// Explicit, local evaluation of a single checked export for host commands.
pub fn selected(path: &str, name: &str) -> Result<ebo_runtime::program::Value, String> {
    selected_with_ranker(path, name, None)
}
pub fn selected_with_ranker(
    path: &str,
    name: &str,
    ranker: Option<ebo_runtime::interactive::Ranker<'_>>,
) -> Result<ebo_runtime::program::Value, String> {
    selected_options(path, name, ranker, false, false)
}

pub fn selected_options(
    path: &str,
    name: &str,
    ranker: Option<ebo_runtime::interactive::Ranker<'_>>,
    locked: bool,
    reference: bool,
) -> Result<ebo_runtime::program::Value, String> {
    let source = fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let (mut host, mut entry) = Host::open(path, &source, false)?;
    host.configure(&mut entry, ebo_modules::Profile::Auto, locked)?;
    let program = ebo_modules::Program::link(entry, |from, req| host.import(from, req))
        .map_err(|e| e.to_string())?;
    host.verify_link(&program)?;
    let mut reader = |from: &str, req: &str| host.graph(from, req);
    let mut engine = ebo_runtime::program::Engine::new(&program, &mut reader);
    engine.set_fusion(!reference);
    if let Some(ranker) = ranker {
        use ebo_runtime::interactive::Ranker;
        engine = match ranker {
            Ranker::Fixed(model) => engine.with_scorer(model.clone(), None),
            Ranker::Live(template) => engine.with_live_ranker(template.clone()),
        }
        .map_err(|e| e.to_string())?;
    }
    let mut report = engine.run_checked(Some(name)).map_err(|e| e.to_string())?;
    Ok(report.values.pop().unwrap().1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verified_fetch_populates_the_offline_cache_and_checks_its_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let url = "https://example.invalid/lib/x.ebo";
        let pin = content_id(b"x = 1.");
        let root = dir.path().to_owned();
        let project = crate::packages::Project::open(&root).unwrap();
        let mut host = Host {
            files: Reader { root },
            manifest: Manifest::default(),
            project,
            fetch: Some(|_| panic!("no pin")),
        };
        assert!(
            host.import("local", url)
                .unwrap_err()
                .contains("missing SHA-256")
        );
        host.manifest.imports.insert(url.into(), pin.clone());
        host.fetch = None;
        assert!(host.import("local", url).unwrap_err().contains("offline"));
        host.fetch = Some(|_| Ok(b"wrong".to_vec()));
        assert!(host.import("local", url).unwrap_err().contains("mismatch"));
        assert!(!host.cache_dir().unwrap().exists());
        host.fetch = Some(|url| {
            assert_eq!(url.path(), "/lib/x.ebo");
            Ok(b"x = 1.".to_vec())
        });
        assert_eq!(host.import("local", url).unwrap().text(), "x = 1.");
        host.fetch = None;
        assert_eq!(
            host.import("https://example.invalid/lib/y.ebo", "./x.ebo")
                .unwrap()
                .location,
            url
        );
        assert!(host.graph(url, "./secret.ttl").is_err());
        assert!(host.import(url, "http://example.invalid/unsafe").is_err());
        fs::write(
            host.cache_dir().unwrap().join(format!("{pin}.ebo")),
            "other",
        )
        .unwrap();
        assert!(host.import("local", url).unwrap_err().contains("mismatch"));
    }
}
