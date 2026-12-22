//! Resolve only documents supplied by the client. The package schema,
//! version semantics and import stem policy are shared with the CLI.
//! An open manifest provides metadata, never a filesystem or network grant.
use super::Session;
use ebo_modules::{
    Profile, Source, content_id,
    package::{self, Dependency, Document, Manifest, iri, text},
};
use lsp_types::Uri;
use url::Url;
type Result<T> = std::result::Result<T, String>;

fn directory(uri: &str) -> Result<Url> {
    Url::parse(uri)
        .and_then(|url| url.join("."))
        .map_err(|e| e.to_string())
}
fn join(base: &Url, relative: &str) -> Result<String> {
    let url = base.join(relative).map_err(|e| e.to_string())?;
    if !url.as_str().starts_with(base.as_str()) {
        return Err("source leaves the package root".into());
    }
    Ok(url.to_string())
}
fn profile(manifest: &Manifest) -> Profile {
    if manifest.edition == "legacy" {
        Profile::Legacy
    } else {
        Profile::Explicit
    }
}

impl Session {
    fn opened(&self, url: &str) -> Option<&str> {
        let uri = url.parse::<Uri>().ok()?;
        self.open.get(&uri).map(|d| d.analysis(&uri).source())
    }

    fn project(&self, location: &str) -> Result<Option<(Url, Manifest)>> {
        if !location.starts_with("file:") {
            return Ok(None);
        }
        let mut base = directory(location)?;
        loop {
            if let Some(source) = self.opened(&join(&base, "package.ebo")?) {
                return Ok(Some((base, Manifest::parse(source)?)));
            }
            let up = base.join("..").map_err(|e| e.to_string())?;
            if up == base {
                return Ok(None);
            }
            base = up;
        }
    }

    pub(super) fn configured(&self, mut source: Source) -> Result<Source> {
        if source.location.ends_with("package.ebo") || source.location.ends_with("package.lock.ebo")
        {
            return Ok(source);
        }
        if let Some((base, m)) = self.project(&source.location)? {
            if let Some(root) = &m.base
                && let Some(relative) = source.location.strip_prefix(base.as_str())
            {
                source.resource_iri = url::Url::parse(root)
                    .and_then(|u| u.join(relative))
                    .map_err(|e| e.to_string())?
                    .into();
            }
            source.profile = profile(&m)
        }
        Ok(source)
    }

    fn locked_resource(&self, base: &Url, alias: &str, dep: &Dependency) -> Result<String> {
        let src = self
            .opened(&join(base, "package.lock.ebo")?)
            .ok_or("open the project's package.lock.ebo to navigate this dependency")?;
        let graph = Document::parse(src, "ebo:lock/")?;
        let (_, edge) = graph
            .rows()
            .find(|(_, row)| {
                iri(row, "owner") == Ok("ebo:lock/project")
                    && text(row, "alias").is_ok_and(|s| s == alias)
            })
            .ok_or("no locked package alias")?;
        let package = graph.row(iri(edge, "target")?)?;
        if text(edge, "requirement")? != dep.requirement {
            return Err("stale package lock".into());
        }
        let hash = text(package, "manifest")?;
        let entry = text(package, "entry")?;
        let mut matches = Vec::new();
        for (uri, doc) in &self.open {
            if !uri.as_str().ends_with("/package.ebo") {
                continue;
            }
            let source = doc.analysis(uri).source();
            if content_id(source.as_bytes()) != hash {
                continue;
            }
            let m = Manifest::parse(source)?;
            if m.name != text(package, "name")?
                || m.version.to_string() != text(package, "version")?
                || !package::requirement_for(&dep.requirement)?.matches(&m.version)
            {
                continue;
            }
            let path = join(&directory(uri.as_str())?, &entry)?;
            if self.opened(&path).is_some() {
                matches.push(path)
            }
        }
        if matches.len() != 1 {
            return Err(format!(
                "open a unique locked package and entry for {alias}"
            ));
        }
        Ok(matches.pop().unwrap())
    }

    fn package_target(&self, base: &Url, m: &Manifest, alias: &str) -> Result<String> {
        let dep = m
            .dependencies
            .get(alias)
            .ok_or_else(|| format!("unknown package alias {alias}"))?;
        if dep.source.starts_with("pkg:") || dep.revision.is_some() || dep.source.ends_with(".git")
        {
            return self.locked_resource(base, alias, dep);
        }
        if dep.source.starts_with('/')
            || dep.source.contains('\\')
            || (dep.source.contains(':') && !dep.source.starts_with("https://"))
        {
            return Err("invalid package source".into());
        }
        let mut url = base.join(&dep.source).map_err(|e| e.to_string())?;
        if !url.username().is_empty() || url.password().is_some() || url.fragment().is_some() {
            return Err("invalid package URL".into());
        }
        if !url.path().ends_with(".ebo") {
            url.path_segments_mut()
                .map_err(|_| "invalid module path")?
                .pop_if_empty()
                .push("package.ebo");
        }
        if !url.path().ends_with("/package.ebo") {
            return Ok(url.to_string());
        }
        let target = self
            .opened(url.as_str())
            .ok_or_else(|| format!("open {url} to inspect this dependency"))?;
        let manifest = Manifest::parse(target)?;
        if !package::requirement_for(&dep.requirement)?.matches(&manifest.version) {
            return Err(format!("incompatible version for {alias}"));
        }
        join(
            &directory(url.as_str())?,
            manifest.entry.as_deref().unwrap_or("lib.ebo"),
        )
    }

    pub(super) fn import_buffer(&self, entry: &str, from: &str, request: &str) -> Result<Source> {
        let (location, consumed) = if from.starts_with("https://")
            || request.starts_with("https://")
        {
            let url = Url::parse(from)
                .and_then(|base| match request.strip_prefix("src::") {
                    Some(logical) => base.join(&format!("{logical}.ebo")),
                    None => base.join(request),
                })
                .map_err(|e| e.to_string())?;
            if url.scheme() != "https"
                || !url.username().is_empty()
                || url.password().is_some()
                || url.fragment().is_some()
            {
                return Err("expected an HTTPS dependency without credentials or fragment".into());
            }
            (url.to_string(), None)
        } else {
            let project = self.project(from)?;
            let root = match &project {
                Some((base, _)) => base.clone(),
                None => {
                    let local = directory(entry)?;
                    if from.starts_with(local.as_str()) {
                        local
                    } else {
                        directory(from)?
                    }
                }
            };
            let m = project.as_ref().map(|p| &p.1);
            if let Some(alias) = request.strip_prefix("packages::") {
                (
                    self.package_target(
                        &root,
                        m.ok_or("open package.ebo to resolve a package alias")?,
                        alias,
                    )?,
                    None,
                )
            } else {
                let relative = from
                    .strip_prefix(root.as_str())
                    .ok_or("invalid project root")?;
                let (path, n) = package::locate(relative, request, m, |p| {
                    Ok(self.opened(&join(&root, p)?).is_some())
                })?;
                (join(&root, &path)?, n)
            }
        };
        let text = self
            .opened(&location)
            .ok_or_else(|| format!("open {location} to resolve this dependency"))?;
        let mut src = if location.ends_with(".ttl") || location.ends_with(".nt") {
            Source::rdf(&location, text.as_bytes().to_vec())
        } else {
            self.configured(Source::new(&location, text))?
        };
        src.components = consumed;
        Ok(src)
    }
}
