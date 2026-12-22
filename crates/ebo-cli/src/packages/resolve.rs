//! Resolve each owner's aliases independently. Prefer the highest compatible
//! registry version whose entire declared dependency tree resolves.
use super::{
    Fetch, INSTANCE, LOCK, MANIFEST, Project, Result, atomic,
    git::Tree,
    host, identifier,
    lock::{Edge, Link, Lock, Package, ROOT},
    manifest::{Dependency, Manifest, requirement_for},
    paths, project_manifest, read_text, remote_selector, root_package, store,
};
use ebo_modules::{Program, Source};
use semver::Version;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};
use url::Url;

const MAX_PACKAGES: usize = 512;
const MAX_DEPTH: usize = 64;
const MAX_RESOURCES: usize = 8192;
const MAX_ATTEMPTS: usize = 4096;

#[derive(Clone)]
pub(super) enum Origin {
    Directory(PathBuf),
    Git(Rc<Tree>, String),
    Web(Url),
}

impl Origin {
    fn exists(&self, path: &str) -> Result<bool> {
        match self {
            Self::Directory(root) => root.join(path).try_exists().map_err(|e| e.to_string()),
            Self::Git(repo, prefix) => repo.exists(&paths::normalize(prefix, path)?),
            Self::Web(_) => Ok(path.ends_with(".ebo")),
        }
    }
    pub(super) fn read(&self, path: &str, fetch: Option<Fetch>) -> Result<Vec<u8>> {
        let path = paths::normalize("", path)?;
        match self {
            Self::Directory(root) => {
                let path = paths::file(root, &path)?;
                if path.extension().is_some_and(|e| e == "safetensors") {
                    fs::read(&path).map_err(|e| e.to_string())
                } else {
                    host::bounded(fs::File::open(&path).map_err(|e| e.to_string())?)
                }
            }
            Self::Git(repo, prefix) => repo.read(&paths::normalize(prefix, &path)?),
            Self::Web(base) => {
                let url = host::remote(Some(base.as_str()), &path)?;
                if !url.as_str().starts_with(base.as_str()) {
                    return Err("URL package path escaped its declared location".into());
                }
                fetch.ok_or_else(|| {
                    format!("offline: {url} requires ebo package fetch --allow-network")
                })?(&url)
            }
        }
    }
}

#[derive(Clone)]
struct Candidate {
    source: String,
    origin: Origin,
    revision: String,
    entry: Option<String>,
    registry: Option<(String, Version)>,
}
impl Candidate {
    fn directory(source: String, path: PathBuf) -> Result<Self> {
        let (path, entry) = if path.is_file() {
            let name = path
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or("invalid entry path")?;
            (
                path.parent().unwrap().to_path_buf(),
                (name != MANIFEST).then(|| name.to_string()),
            )
        } else {
            (path, None)
        };
        Ok(Self {
            source,
            origin: Origin::Directory(path),
            revision: String::new(),
            entry,
            registry: None,
        })
    }
}

#[derive(Default, Clone)]
struct State {
    lock: Lock,
    manifests: BTreeMap<String, Rc<Manifest>>,
    origins: BTreeMap<String, Origin>,
}

struct Resolver<'a> {
    root: &'a Path,
    registry: Option<&'a Path>,
    fetch: Option<Fetch>,
    state: State,
    attempts: usize,
}

pub(super) fn registry_folder(registry: Option<&Path>, name: &str) -> Result<PathBuf> {
    if name.is_empty()
        || matches!(name, "." | "..")
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.'))
    {
        return Err(format!("invalid registry name {name}"));
    }
    let registry =
        registry.ok_or("set --registry DIR or EBO_REGISTRY for registry dependencies")?;
    let registry = registry
        .canonicalize()
        .map_err(|e| format!("registry {} ({e})", registry.display()))?;
    let folder = registry.join(name);
    if folder.is_symlink() {
        return Err("registry package must stay inside the registry root".into());
    }
    Ok(folder)
}

impl Resolver<'_> {
    fn registry(&self, name: &str, dep: &Dependency) -> Result<Vec<Candidate>> {
        let folder = registry_folder(self.registry, name)?;
        let req = requirement_for(&dep.requirement)?;
        let mut versions = BTreeMap::new();
        for entry in fs::read_dir(&folder).map_err(|e| format!("registry {name} ({e})"))? {
            let entry = entry.map_err(|e| e.to_string())?;
            if !entry.file_type().map_err(|e| e.to_string())?.is_dir() {
                continue;
            }
            if let Ok(v) = Version::parse(&entry.file_name().to_string_lossy()) {
                versions.insert(v, entry.path());
            }
        }
        let available = versions
            .keys()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(", ");
        let mut candidates = Vec::new();
        for (version, path) in versions.into_iter().rev().filter(|(v, _)| req.matches(v)) {
            let mut candidate = Candidate::directory(format!("pkg:{name}@{version}"), path)?;
            candidate.registry = Some((name.into(), version));
            candidates.push(candidate);
        }
        if candidates.is_empty() {
            return Err(format!(
                "no version of {name} matches {} (available: {available})",
                dep.requirement
            ));
        }
        Ok(candidates)
    }

    fn candidates(&self, owner: &str, dep: &Dependency) -> Result<Vec<Candidate>> {
        let source = dep.source.as_str();
        if let Some(name) = source.strip_prefix("pkg:") {
            if dep.revision.is_some() {
                return Err("registry dependencies take a version, not a Git revision".into());
            }
            return self.registry(name, dep);
        }
        let git = source.ends_with(".git") || dep.revision.is_some();
        let parent = self.state.origins.get(owner);
        let web = match parent {
            Some(Origin::Web(base)) => Some(host::remote(Some(base.as_str()), source)?),
            _ if source.starts_with("https:") => Some(host::remote(None, source)?),
            _ => None,
        };
        if let Some(url) = web {
            if git {
                let tree = Tree::open(
                    None,
                    url.as_str(),
                    dep.revision.as_deref().unwrap_or("HEAD"),
                    self.fetch.is_some(),
                )?;
                return Ok(vec![Candidate {
                    source: url.to_string(),
                    revision: tree.revision.clone(),
                    origin: Origin::Git(Rc::new(tree), String::new()),
                    entry: None,
                    registry: None,
                }]);
            }
            if url.query().is_some() {
                return Err("a URL package requires a stable path without a query".into());
            }
            let name = url
                .path_segments()
                .and_then(Iterator::last)
                .ok_or("expected a URL package path")?;
            let entry = (!name.is_empty() && name != MANIFEST).then(|| name.to_string());
            let base = url.join(".").map_err(|e| e.to_string())?;
            return Ok(vec![Candidate {
                source: url.to_string(),
                revision: String::new(),
                origin: Origin::Web(base),
                entry,
                registry: None,
            }]);
        }
        if source.contains([':', '\\', '\0']) || Path::new(source).is_absolute() {
            return Err("expected a relative local dependency or HTTPS URL".into());
        }
        if owner == ROOT {
            let path = self
                .root
                .join(source)
                .canonicalize()
                .map_err(|e| format!("{source} ({e})"))?;
            let key = format!("local:{}", portable(self.root, &path)?);
            if git {
                let tree = Tree::open(
                    Some(&path),
                    "",
                    dep.revision.as_deref().unwrap_or("HEAD"),
                    false,
                )?;
                return Ok(vec![Candidate {
                    source: key,
                    revision: tree.revision.clone(),
                    origin: Origin::Git(Rc::new(tree), String::new()),
                    entry: None,
                    registry: None,
                }]);
            }
            return Ok(vec![Candidate::directory(key, path)?]);
        }
        if git {
            return Err("local Git dependencies must be declared directly by the project".into());
        }
        let rel = paths::normalize("", source)?;
        let parent_key = &self.state.lock.packages[owner].source;
        let key = format!("{parent_key}/{rel}");
        match parent {
            Some(Origin::Directory(root)) => {
                let path = root.join(&rel).canonicalize().map_err(|e| e.to_string())?;
                if !path.starts_with(root) {
                    return Err("dependency path escaped its package".into());
                }
                Ok(vec![Candidate::directory(key, path)?])
            }
            Some(Origin::Git(repo, prefix)) => {
                let path = paths::normalize(prefix, &rel)?;
                Ok(vec![Candidate {
                    source: key,
                    origin: Origin::Git(repo.clone(), path),
                    revision: repo.revision.clone(),
                    entry: None,
                    registry: None,
                }])
            }
            _ => Err("external code cannot import local packages".into()),
        }
    }

    fn register(&mut self, candidate: Candidate, req: &str, depth: usize) -> Result<String> {
        let Candidate {
            source,
            origin,
            revision,
            entry,
            registry,
        } = candidate;
        let (manifest, digest) = if let Some(ref entry) = entry {
            (Manifest::standalone("module", entry), String::new())
        } else {
            let bytes = origin.read(MANIFEST, self.fetch)?;
            let manifest =
                Manifest::parse(std::str::from_utf8(&bytes).map_err(|e| e.to_string())?)?;
            (manifest, store(self.root, &bytes)?)
        };
        if let Some((name, version)) = registry
            && (name != manifest.name || version != manifest.version)
        {
            return Err(format!("registry identity mismatch for {name} {version}"));
        }
        if !requirement_for(req)?.matches(&manifest.version) {
            return Err(format!(
                "{} {} does not satisfy {req}",
                manifest.name, manifest.version
            ));
        }
        let entry = match manifest.entry.as_deref() {
            Some(path) => paths::normalize("", path)?,
            None if origin.exists("lib.ebo")? => "lib.ebo".into(),
            None => "main.ebo".into(),
        };
        if !origin.exists(&entry)? {
            return Err(format!("missing package entry {entry}"));
        }
        let meta = Package {
            source,
            revision,
            name: manifest.name.clone(),
            version: manifest.version.to_string(),
            edition: manifest.edition.clone(),
            entry,
            manifest: digest,
        };
        let id = meta.id();
        if self.state.lock.packages.contains_key(&id) {
            return Ok(id);
        }
        if self.state.lock.packages.len() >= MAX_PACKAGES {
            return Err("too many packages".into());
        }
        self.state.lock.packages.insert(id.clone(), meta);
        self.state.origins.insert(id.clone(), origin);
        self.state.manifests.insert(id.clone(), Rc::new(manifest));
        self.dependencies(&id, depth + 1)?;
        Ok(id)
    }

    fn dependencies(&mut self, owner: &str, depth: usize) -> Result<()> {
        if depth > MAX_DEPTH {
            return Err("dependency chain too deep".into());
        }
        let manifest = self.state.manifests[owner].clone();
        for (alias, dep) in &manifest.dependencies {
            let context = format!(
                "{}@{} -> {alias} ({} {})",
                manifest.name, manifest.version, dep.source, dep.requirement
            );
            let candidates = self
                .candidates(owner, dep)
                .map_err(|e| format!("{context}: {e}"))?;
            let mut failures = Vec::new();
            let mut chosen = None;
            for candidate in candidates {
                self.attempts += 1;
                if self.attempts > MAX_ATTEMPTS {
                    return Err("package resolution budget exhausted".into());
                }
                let previous = self.state.clone();
                match self.register(candidate, &dep.requirement, depth) {
                    Ok(id) => {
                        chosen = Some(id);
                        break;
                    }
                    Err(e) => {
                        if failures.len() < 4 {
                            failures.push(e)
                        }
                        self.state = previous;
                    }
                }
            }
            let target = chosen.ok_or_else(|| format!("{context}: {}", failures.join(" or ")))?;
            self.state.lock.bindings.insert(
                (owner.into(), alias.clone()),
                Edge {
                    requested: dep.requirement.clone(),
                    target,
                },
            );
        }
        Ok(())
    }
    fn acquire(&mut self, id: &str, relative: &str) -> Result<Source> {
        let location = format!("{id}/{relative}");
        let bytes = if let Some(pin) = self.state.lock.files.get(&location) {
            super::cached(self.root, pin, &location)?
        } else {
            let bytes = self.state.origins[id].read(relative, self.fetch)?;
            self.state
                .lock
                .files
                .insert(location.clone(), store(self.root, &bytes)?);
            bytes
        };
        Ok(paths::decode(&format!("{INSTANCE}{location}"), bytes)?
            .with_profile(self.state.lock.packages[id].profile()))
    }
    fn url(&mut self, url: &str) -> Result<Source> {
        let bytes = if let Some(pin) = self.state.lock.files.get(url) {
            super::cached(self.root, pin, url)?
        } else {
            let fetch = self.fetch.ok_or_else(|| {
                format!("offline: {url} requires ebo package fetch --allow-network")
            })?;
            let bytes = fetch(&host::remote(None, url)?)?;
            self.state
                .lock
                .files
                .insert(url.into(), store(self.root, &bytes)?);
            bytes
        };
        paths::decode(url, bytes)
    }
    fn read(&mut self, from: &str, req: &str) -> Result<Source> {
        if self.state.lock.links.len() >= MAX_RESOURCES {
            return Err("too many imports".into());
        }
        let key = identifier(self.root, from)?;
        let source = if from.starts_with("https://") || req.starts_with("https:") {
            self.url(&remote_selector(from, req)?)?
        } else {
            let (owner, relative) = key.split_once('/').ok_or("invalid module identity")?;
            if let Some(alias) = req.strip_prefix("packages::") {
                let id = self
                    .state
                    .lock
                    .bindings
                    .get(&(owner.into(), alias.into()))
                    .ok_or_else(|| format!("undeclared package {alias}"))?
                    .target
                    .clone();
                let entry = self.state.lock.packages[&id].entry.clone();
                self.acquire(&id, &entry)?
            } else if owner == ROOT {
                paths::local(
                    self.root,
                    from,
                    req,
                    self.state.manifests.get(ROOT).map(Rc::as_ref),
                )?
                .with_profile(self.state.lock.packages[ROOT].profile())
            } else {
                let origin = &self.state.origins[owner];
                let (file, n) =
                    paths::locate(relative, req, Some(&self.state.manifests[owner]), |name| {
                        origin.exists(name)
                    })?;
                let mut source = self.acquire(owner, &file)?;
                source.components = n;
                source
            }
        };
        let link = Link {
            target: identifier(self.root, &source.location)?,
            components: source.components,
        };
        if let Some(prev) = self
            .state
            .lock
            .links
            .insert((key, req.into()), link.clone())
            && prev != link
        {
            return Err(format!("dependency {req} changed while resolving"));
        }
        Ok(source)
    }
}

/// Canonical local source identity relative to the project, including explicitly
/// declared siblings. No dependency may use this to enlarge its own read root.
pub(super) fn portable(root: &Path, path: &Path) -> Result<String> {
    for (up, parent) in root.ancestors().enumerate() {
        if let Ok(relative) = paths::relative(parent, path) {
            return Ok(format!("{}{}", "../".repeat(up), relative));
        }
    }
    Err("expected a UTF-8 path relative to this project".into())
}

pub(super) fn fetch(
    root: &Path,
    entry: &Path,
    registry: Option<&Path>,
    fetch: Option<Fetch>,
    update: bool,
) -> Result<Lock> {
    let (manifest, digest) = project_manifest(root)?;
    let meta = root_package(manifest.as_ref(), &digest, &paths::relative(root, entry)?);
    let profile = meta.profile();
    let mut resolver = Resolver {
        root,
        registry,
        fetch,
        state: State::default(),
        attempts: 0,
    };
    resolver.state.lock.packages.insert(ROOT.into(), meta);
    if let Some(manifest) = &manifest {
        resolver
            .state
            .manifests
            .insert(ROOT.into(), Rc::new(manifest.clone()));
        resolver.dependencies(ROOT, 0)?;
    }
    // Discover dependencies by linking, never by evaluating the program.
    let src = Source::new(
        entry.to_str().ok_or("expected UTF-8 source")?,
        read_text(entry)?,
    )
    .with_profile(profile);
    let graph =
        Program::link(src, |from, req| resolver.read(from, req)).map_err(|e| e.to_string())?;
    let packages = resolver
        .state
        .lock
        .packages
        .iter()
        .filter(|(id, _)| id.as_str() != ROOT)
        .map(|(id, p)| (id.clone(), p.entry.clone()))
        .collect::<Vec<_>>();
    let mut seen = graph
        .modules()
        .iter()
        .map(|m| m.source.location.clone())
        .collect::<std::collections::BTreeSet<_>>();
    for (id, path) in packages {
        if !seen.contains(&format!("{INSTANCE}{id}/{path}")) {
            let src = resolver.acquire(&id, &path)?;
            let graph = Program::link(src, |from, req| resolver.read(from, req))
                .map_err(|e| e.to_string())?;
            seen.extend(graph.modules().iter().map(|m| m.source.location.clone()));
        }
    }
    let text = resolver.state.lock.render();
    let lock = Lock::parse(&text)?;
    if !update && root.join(LOCK).try_exists().map_err(|e| e.to_string())? {
        let old = Lock::parse(&read_text(&root.join(LOCK))?)?;
        let pins = old.url_pins()?;
        for (url, pin) in lock.url_pins()? {
            if let Some(previous) = pins.get(&url)
                && pin != *previous
            {
                return Err(format!(
                    "SHA-256 mismatch at {url} (expected {previous}, got {pin}). Review the change before ebo package fetch --update"
                ));
            }
        }
    }
    let project = Project {
        manifest,
        lock: Some(lock.clone()),
        locked: true,
    };
    project.validate(root)?;
    project.verify_link(root, &graph)?;
    atomic(&root.join(LOCK), text.as_bytes())?;
    Ok(lock)
}
