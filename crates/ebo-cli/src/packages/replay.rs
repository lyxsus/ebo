//! Recheck request edges and exact bytes on replay. No fallback from a
//! pinned module into the caller's filesystem or an ambient HTTP client.
use super::{
    Dependency, Fetch, INSTANCE, MANIFEST, Package, Project, Result, cache_file, cached, host,
    identifier,
    lock::{Link, ROOT},
    manifest::{Manifest, requirement_for},
    paths, read_text, remote_selector, store,
};
use ebo_modules::{Program, Source};
use semver::Version;
use std::{
    collections::{BTreeSet, VecDeque},
    fs,
    path::Path,
};

impl Project {
    pub(super) fn validate(&self, root: &Path) -> Result<()> {
        self.validate_sources(root, None)
    }
    // Only explicit fetch may populate the cache. A clean checkout can
    // bootstrap verified vendored dependencies without resolving new versions.
    pub(super) fn validate_sources(
        &self,
        root: &Path,
        mut recovery: Option<super::hydrate::Recovery<'_>>,
    ) -> Result<()> {
        let lock = self.lock.as_ref().ok_or("missing package.lock.ebo")?;
        let mut seen = BTreeSet::new();
        let mut bindings = BTreeSet::new();
        let mut queue = VecDeque::from([(
            ROOT.to_string(),
            self.manifest.clone(),
            Some(root.to_owned()),
        )]);
        while let Some((id, manifest, base)) = queue.pop_front() {
            if !seen.insert(id.clone()) {
                continue;
            }
            if let Some(base) = &base
                && id != ROOT
            {
                let prefix = format!("{id}/");
                for (loc, pin) in lock
                    .files
                    .range(prefix.clone()..)
                    .take_while(|(key, _)| key.starts_with(&prefix))
                {
                    let file = paths::file(base, &loc[prefix.len()..])?;
                    let bytes = fs::read(&file).map_err(|e| e.to_string())?;
                    host::verify(&bytes, pin)
                        .map_err(|e| format!("{} changed: {e}", file.display()))?;
                    if recovery.is_some()
                        && !cache_file(root, pin)?
                            .try_exists()
                            .map_err(|e| e.to_string())?
                    {
                        store(root, &bytes)?;
                    }
                }
            }
            let Some(manifest) = manifest else { continue };
            for (alias, dep) in manifest.dependencies {
                let edge = (id.clone(), alias.clone());
                bindings.insert(edge.clone());
                let binding = lock
                    .bindings
                    .get(&edge)
                    .ok_or_else(|| format!("missing lock binding for {alias}"))?;
                let key = &binding.target;
                let p = &lock.packages[key];
                let version = Version::parse(&p.version).map_err(|e| e.to_string())?;
                if *key == ROOT
                    || binding.requested != dep.requirement
                    || !requirement_for(&dep.requirement)?.matches(&version)
                {
                    return Err(format!(
                        "incompatible locked dependency {alias} {}",
                        dep.requirement
                    ));
                }
                let local = p
                    .verify_origin(root, base.as_deref(), &lock.packages[&id], &dep)
                    .map_err(|e| format!("{alias}: {e}"))?;
                if let Some(ref mut supplement) = recovery {
                    supplement
                        .package(lock, &id, &dep, key)
                        .map_err(|e| format!("fetch {alias}: {e}"))?;
                }
                let child = if p.manifest.is_empty() {
                    if p.name != "module" || p.version != "0.0.0" || p.edition != "2027" {
                        return Err(format!("invalid standalone module identity for {alias}"));
                    }
                    None
                } else {
                    if let Some(base) = &local {
                        let text = read_text(&base.join(MANIFEST))?;
                        host::verify(text.as_bytes(), &p.manifest)
                            .map_err(|e| format!("manifest changed for {alias}: {e}"))?;
                        if recovery.is_some()
                            && !cache_file(root, &p.manifest)?
                                .try_exists()
                                .map_err(|e| e.to_string())?
                        {
                            store(root, text.as_bytes())?;
                        }
                    }
                    let bytes = cached(root, &p.manifest, &format!("{alias}/{MANIFEST}"))?;
                    let manifest =
                        Manifest::parse(std::str::from_utf8(&bytes).map_err(|e| e.to_string())?)?;
                    if manifest.name != p.name
                        || manifest.version != version
                        || manifest.edition != p.edition
                        || match &manifest.entry {
                            Some(path) => paths::normalize("", path)? != p.entry,
                            None => !matches!(p.entry.as_str(), "lib.ebo" | "main.ebo"),
                        }
                    {
                        return Err(format!("manifest identity mismatch for {alias}"));
                    }
                    Some(manifest)
                };
                if !lock.files.contains_key(&format!("{key}/{}", p.entry)) {
                    return Err(format!("no pinned entrypoint for {alias}"));
                }
                queue.push_back((key.clone(), child, local));
            }
        }
        if seen.len() != lock.packages.len() || bindings.len() != lock.bindings.len() {
            return Err("unexpected or unreachable packages in lock".into());
        }
        for (name, pin) in &lock.files {
            // Standalone URLs are requested only as the linker reaches
            // literal requests in verified source, never by scanning pins.
            if recovery.is_some() && name.starts_with("https://") {
                continue;
            }
            cached(root, pin, name)?;
        }
        Ok(())
    }

    pub fn import(&self, root: &Path, from: &str, req: &str) -> Option<Result<Source>> {
        // Let the legacy, explicitly pinned URL reader handle old ebo.json projects.
        let web = from.starts_with("https://") || req.starts_with("https:");
        if web && self.lock.is_none() && !self.locked && !from.starts_with(INSTANCE) {
            return None;
        }
        if req.contains(':')
            && !web
            && !req.starts_with("src::")
            && !req.starts_with("project:")
            && !req.starts_with("project-path:")
            && !req.starts_with("packages::")
            && !from.starts_with(INSTANCE)
        {
            return None;
        }
        Some(self.read(root, from, req, None))
    }

    pub(super) fn read(
        &self,
        root: &Path,
        from: &str,
        req: &str,
        fetch: Option<Fetch>,
    ) -> Result<Source> {
        let origin = identifier(root, from)?;
        let web = from.starts_with("https://") || req.starts_with("https:");
        let local = !web && !from.starts_with(INSTANCE) && !req.starts_with("packages::");
        let link = self
            .lock
            .as_ref()
            .and_then(|lock| lock.links.get(&(origin.clone(), req.into())));
        if local {
            let src =
                paths::local(root, from, req, self.manifest.as_ref())?.with_profile(self.profile());
            if self.locked {
                let actual = Link {
                    target: identifier(root, &src.location)?,
                    components: src.components,
                };
                if Some(&actual) != link {
                    return Err(format!(
                        "stale or missing import {origin} -> {req} in package.lock.ebo"
                    ));
                }
            }
            return Ok(src);
        }
        let lock = self
            .lock
            .as_ref()
            .ok_or_else(|| format!("no pinned package for {req}. Use ebo package fetch"))?;
        let link = link
            .ok_or_else(|| format!("no locked import {origin} -> {req}. Use ebo package fetch"))?;
        let dest = &link.target;
        let pin = lock
            .files
            .get(dest)
            .ok_or_else(|| format!("missing lock digest for {dest}"))?;
        if web {
            if remote_selector(from, req)? != *dest || link.components.is_some() {
                return Err(format!("incorrect URL resolution for {req}"));
            }
            if let Some(fetch) = fetch
                && !cache_file(root, pin)?
                    .try_exists()
                    .map_err(|e| e.to_string())?
            {
                let bytes = fetch(&host::remote(None, dest)?)?;
                host::verify(&bytes, pin)?;
                store(root, &bytes)?;
            }
            return paths::decode(dest, cached(root, pin, dest)?);
        }
        let data = cached(root, pin, dest)?;
        let (owner, relative) = origin.split_once('/').ok_or("invalid owner")?;
        let (target, file) = dest.split_once('/').ok_or("invalid locked target")?;
        let package = lock
            .packages
            .get(target)
            .ok_or("unknown package instance")?;
        if target == ROOT {
            return Err("external code cannot read the workspace".into());
        }
        if let Some(alias) = req.strip_prefix("packages::") {
            if lock
                .bindings
                .get(&(owner.into(), alias.into()))
                .is_none_or(|b| b.target != target)
                || package.entry != file
                || link.components.is_some()
            {
                return Err(format!("invalid binding for {alias}"));
            }
        } else {
            let manifest = if package.manifest.is_empty() {
                None
            } else {
                let bytes = cached(root, &package.manifest, &format!("{target}/{MANIFEST}"))?;
                Some(Manifest::parse(
                    std::str::from_utf8(&bytes).map_err(|e| e.to_string())?,
                )?)
            };
            let (path, n) = paths::locate(relative, req, manifest.as_ref(), |key| {
                Ok(lock.files.contains_key(&format!("{target}/{key}")))
            })?;
            if target != owner || path != file || n != link.components {
                return Err(format!("incorrect package resolution for {req}"));
            }
        }
        let mut src =
            paths::decode(&format!("{INSTANCE}{dest}"), data)?.with_profile(package.profile());
        if !package.manifest.is_empty() {
            let bytes = cached(root, &package.manifest, &format!("{target}/{MANIFEST}"))?;
            if let Some(iri) =
                Manifest::parse(std::str::from_utf8(&bytes).map_err(|e| e.to_string())?)?
                    .resource(file)?
            {
                src.resource_iri = iri;
            }
        }
        src.components = link.components;
        Ok(src)
    }

    pub fn verify_link(&self, root: &Path, graph: &Program) -> Result<()> {
        if !self.locked {
            return Ok(());
        }
        let lock = self.lock.as_ref().ok_or("missing package.lock.ebo")?;
        let mut actual = BTreeSet::new();
        for m in graph
            .modules()
            .iter()
            .filter(|m| m.parent.is_none() && !m.facet_only)
        {
            let from = identifier(root, &m.source.location)?;
            for r in ebo_modules::requests(&m.root).map_err(|_| "invalid dependency")? {
                let key = (from.clone(), r.path);
                let Some(&id) = m.imports.get(&r.range) else {
                    return Err("unresolved static import".into());
                };
                let dest = identifier(root, &graph.module(id).source.location)?;
                if lock.links.get(&key).is_none_or(|l| l.target != dest) {
                    return Err(format!("unverified import {} -> {dest}", key.0));
                }
                actual.insert(key);
            }
        }
        if let Some((owner, path)) = lock.links.keys().find(|(from, req)| {
            from.starts_with("project/") && !actual.contains(&(from.clone(), req.clone()))
        }) {
            return Err(format!("stale lock: removed import {owner} -> {path}"));
        }
        Ok(())
    }
}
// Package IDs commit to the selected bytes. Independently check the edge
// from the declaring package. Even two sources with identical files and
// matching version requirements can represent distinct module instances.
impl Package {
    fn verify_origin(
        &self,
        root: &Path,
        base: Option<&Path>,
        parent: &Self,
        dep: &Dependency,
    ) -> Result<Option<std::path::PathBuf>> {
        let source = dep.source.as_str();
        let git = dep.revision.is_some() || source.ends_with(".git");
        let workspace = parent.source == "workspace";
        let web_parent = parent.source.starts_with("https://") && parent.revision.is_empty();
        let mut local = None;
        let mut inherited = "";
        let expected = if let Some(name) = source.strip_prefix("pkg:") {
            if self.name != name || dep.revision.is_some() || self.manifest.is_empty() {
                return Err("registry source mismatch".into());
            }
            format!("pkg:{name}@{}", self.version)
        } else if web_parent || source.starts_with("https:") {
            let url = host::remote(web_parent.then_some(parent.source.as_str()), source)?;
            if !git {
                let leaf = url
                    .path_segments()
                    .and_then(Iterator::last)
                    .unwrap_or_default();
                if leaf.is_empty() || leaf == MANIFEST {
                    if self.manifest.is_empty() {
                        return Err("missing URL manifest".into());
                    }
                } else if !self.manifest.is_empty() || leaf != self.entry {
                    return Err("URL entry mismatch".into());
                }
            }
            url.to_string()
        } else {
            if source.contains([':', '\\', '\0']) || Path::new(source).is_absolute() {
                return Err("expected a relative dependency path".into());
            }
            let expected = if workspace {
                let path = root.join(source);
                if git && !path.try_exists().map_err(|e| e.to_string())? {
                    // A warm, immutable Git pin can be used after removing
                    // its checkout. No filesystem acquisition is inferred.
                    if !self.source.starts_with("local:") {
                        return Err("expected a local Git source".into());
                    }
                    self.source.clone()
                } else {
                    let path = path.canonicalize().map_err(|e| e.to_string())?;
                    format!("local:{}", super::resolve::portable(root, &path)?)
                }
            } else {
                if git {
                    return Err("local Git sources require a direct project declaration".into());
                }
                inherited = &parent.revision;
                format!("{}/{}", parent.source, paths::normalize("", source)?)
            };
            if let Some(base) = base
                && !git
            {
                let path = base
                    .join(source)
                    .canonicalize()
                    .map_err(|e| e.to_string())?;
                if !workspace && !path.starts_with(base) {
                    return Err("local dependency escaped declared root".into());
                }
                if path.is_file() && path.file_name().is_some_and(|n| n != MANIFEST) {
                    if !self.manifest.is_empty() || path.file_name().unwrap() != self.entry.as_str()
                    {
                        return Err("local entry mismatch".into());
                    }
                } else if self.manifest.is_empty() {
                    return Err("missing local manifest".into());
                }
                local = Some(if path.is_file() {
                    path.parent().unwrap().to_path_buf()
                } else {
                    path
                });
            }
            expected
        };
        if expected != self.source {
            return Err(format!(
                "locked source mismatch: expected {expected}, got {}",
                self.source
            ));
        }
        if git {
            let commit =
                |s: &str| matches!(s.len(), 40 | 64) && s.bytes().all(|b| b.is_ascii_hexdigit());
            if !commit(&self.revision)
                || self.manifest.is_empty()
                || dep
                    .revision
                    .as_deref()
                    .is_some_and(|r| commit(r) && !r.eq_ignore_ascii_case(&self.revision))
            {
                return Err("missing or incompatible immutable Git commit".into());
            }
        } else if inherited != self.revision {
            return Err("unexpected locked revision".into());
        }
        Ok(local)
    }
}
