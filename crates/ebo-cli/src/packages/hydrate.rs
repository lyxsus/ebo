//! Rehydrate exact registry and Git bytes without running the resolver.
//! Every filesystem or remote authority originates in a manifest edge.
//! Never turn a location string read from the lock into a free-standing path.
use super::{
    Dependency, Fetch, INSTANCE, MANIFEST, Package, Project, Result, cache_file, cached,
    git::Tree,
    host,
    lock::{Lock, ROOT},
    paths,
    resolve::{Origin, portable, registry_folder},
    store,
};
use std::{collections::BTreeMap, path::Path, rc::Rc};

#[derive(Clone)]
enum Archive {
    Registry { name: String, version: String },
    Git { source: String, commit: String },
    Web(url::Url),
}

pub(super) struct Recovery<'a> {
    root: &'a Path,
    registry: Option<&'a Path>,
    fetch: Option<Fetch>,
    archives: BTreeMap<String, (Archive, String)>,
}

impl<'a> Recovery<'a> {
    pub fn new(root: &'a Path, registry: Option<&'a Path>, fetch: Option<Fetch>) -> Self {
        Self {
            root,
            registry,
            fetch,
            archives: BTreeMap::new(),
        }
    }

    fn open(&self, source: &Archive, prefix: &str) -> Result<Origin> {
        match source {
            Archive::Web(base) => Ok(Origin::Web(base.clone())),
            Archive::Registry { name, version } => {
                let root = registry_folder(self.registry, name)?.join(version);
                if root.is_symlink() || !root.is_dir() {
                    return Err(format!("missing pinned registry package {name}@{version}"));
                }
                let root = root.canonicalize().map_err(|e| e.to_string())?;
                let child = root
                    .join(prefix)
                    .canonicalize()
                    .map_err(|e| e.to_string())?;
                if !child.starts_with(&root) {
                    return Err("registry dependency escaped its package".into());
                }
                Ok(Origin::Directory(if child.is_file() {
                    child.parent().unwrap().to_owned()
                } else {
                    child
                }))
            }
            Archive::Git { source, commit } => {
                let local = (!source.starts_with("https://")).then(|| self.root.join(source));
                let repo = Tree::open(local.as_deref(), source, commit, self.fetch.is_some())?;
                if repo.revision != *commit {
                    return Err("Git commit mismatch".into());
                }
                Ok(Origin::Git(Rc::new(repo), prefix.into()))
            }
        }
    }

    fn archive(
        &self,
        owner: &str,
        dep: &Dependency,
        p: &Package,
    ) -> Result<Option<(Archive, String)>> {
        if let Some(name) = dep.source.strip_prefix("pkg:") {
            return Ok(Some((
                Archive::Registry {
                    name: name.into(),
                    version: p.version.clone(),
                },
                String::new(),
            )));
        }
        if p.source.starts_with("https://") && p.revision.is_empty() {
            return Ok(Some((
                Archive::Web(host::remote(Some(&p.source), ".")?),
                String::new(),
            )));
        }
        if dep.revision.is_some() || dep.source.ends_with(".git") {
            if !p.source.starts_with("https://") {
                if owner != ROOT
                    || Path::new(&dep.source).is_absolute()
                    || dep.source.contains([':', '\\', '\0'])
                {
                    return Err("expected a declared project Git source or HTTPS URL".into());
                }
                let repo = self.root.join(&dep.source);
                if repo.exists() {
                    let path = repo.canonicalize().map_err(|e| e.to_string())?;
                    if p.source != format!("local:{}", portable(self.root, &path)?) {
                        return Err("locked Git source changed".into());
                    }
                }
            }
            return Ok(Some((
                Archive::Git {
                    source: if p.source.starts_with("https://") {
                        p.source.clone()
                    } else {
                        dep.source.clone()
                    },
                    commit: p.revision.clone(),
                },
                String::new(),
            )));
        }
        if !dep.source.contains(':')
            && let Some((provider, base)) = self.archives.get(owner)
        {
            let sub = paths::normalize("", &dep.source)?;
            return Ok(Some((provider.clone(), paths::normalize(base, &sub)?)));
        }
        Ok(None)
    }

    pub fn package(&mut self, lock: &Lock, owner: &str, dep: &Dependency, id: &str) -> Result<()> {
        if self.archives.contains_key(id) {
            return Ok(());
        }
        let p = &lock.packages[id];
        let Some((archive, base)) = self.archive(owner, dep, p)? else {
            return Ok(());
        };
        let prefix = format!("{id}/");
        let blobs = lock
            .files
            .range(prefix.clone()..)
            .take_while(|(key, _)| key.starts_with(&prefix))
            .map(|(loc, pin)| (&loc[prefix.len()..], pin.as_str()));
        let manifest = (!p.manifest.is_empty()).then_some((MANIFEST, p.manifest.as_str()));
        let mut provider = None;
        for (file, pin) in manifest.into_iter().chain(blobs) {
            if cache_file(self.root, pin)?
                .try_exists()
                .map_err(|e| e.to_string())?
            {
                continue;
            }
            // A fully cached lock does not require a checkout, registry or Git.
            if provider.is_none() {
                provider = Some(self.open(&archive, &base)?)
            }
            let bytes = provider.as_ref().unwrap().read(file, self.fetch)?;
            host::verify(&bytes, pin).map_err(|e| format!("{} {file}: {e}", p.name))?;
            store(self.root, &bytes)?;
        }
        self.archives.insert(id.into(), (archive, base));
        Ok(())
    }
}
// Load direct URLs by following the same declarations as initial resolution.
// A missing cache entry does not grant permission to read an obsolete URL.
impl Project {
    pub(super) fn recover(
        &mut self,
        root: &Path,
        entry: ebo_modules::Source,
        registry: Option<&Path>,
        fetch: Option<Fetch>,
    ) -> Result<()> {
        self.check_entry(root, &entry)?;
        self.locked = true;
        self.validate_sources(root, Some(Recovery::new(root, registry, fetch)))?;
        let link = |source| {
            ebo_modules::Program::link(source, |from, req| self.read(root, from, req, fetch))
                .map_err(|e| e.to_string())
        };
        let program = link(entry)?;
        self.verify_link(root, &program)?;
        let lock = self.lock.as_ref().unwrap();
        let mut seen = program
            .modules()
            .iter()
            .map(|m| m.source.location.clone())
            .collect::<std::collections::BTreeSet<_>>();
        for (id, p) in &lock.packages {
            if id == ROOT {
                continue;
            }
            let key = format!("{id}/{}", p.entry);
            let location = format!("{INSTANCE}{key}");
            if !seen.contains(&location) {
                // Declared dependencies can be unused in the selected entry.
                // Their public modules were also linked by the initial fetch.
                let src = paths::decode(&location, cached(root, &lock.files[&key], &key)?)?
                    .with_profile(p.profile());
                let other = link(src)?;
                seen.extend(other.modules().iter().map(|m| m.source.location.clone()));
            }
        }
        for (loc, pin) in &lock.files {
            if loc.starts_with("https://") {
                if !seen.contains(loc) {
                    return Err(format!("unreachable URL in lock: {loc}"));
                }
                cached(root, pin, loc)?;
            }
        }
        Ok(())
    }
}
