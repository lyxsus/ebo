//! Resolve logical paths without enumerating a project. This is shared by
//! the mutable workspace, Git trees and immutable package instances.
use super::{Result, manifest::Manifest};
use ebo_modules::Source;
pub(super) use ebo_modules::package::{locate, normalize};
use std::{
    fs,
    path::{Path, PathBuf},
};

pub fn relative(root: &Path, file: &Path) -> Result<String> {
    file.strip_prefix(root)
        .ok()
        .and_then(|p| p.to_str())
        .map(str::to_owned)
        .ok_or_else(|| {
            format!(
                "expected a UTF-8 path inside the project root, got {}",
                file.display()
            )
        })
}

pub fn file(root: &Path, relative: &str) -> Result<PathBuf> {
    let file = root.join(normalize("", relative)?);
    let path = file
        .canonicalize()
        .map_err(|e| format!("{} ({e})", file.display()))?;
    if !path.starts_with(root) || !path.is_file() {
        return Err("source must be a regular file inside the project root".into());
    }
    Ok(path)
}

pub fn local(root: &Path, from: &str, path: &str, manifest: Option<&Manifest>) -> Result<Source> {
    let (relative, components) =
        locate(&relative(root, Path::new(from))?, path, manifest, |name| {
            root.join(name).try_exists().map_err(|e| e.to_string())
        })?;
    let path = file(root, &relative)?;
    let name = path.to_str().ok_or("source name must be UTF-8")?;
    let mut source = if name.ends_with(".safetensors") {
        Source::binary(name, ebo_binary::Bytes::snapshot(&path)?)?
    } else {
        let bytes = crate::host::bounded(fs::File::open(&path).map_err(|e| e.to_string())?)?;
        if name.ends_with(".safetensors.index.json") {
            if manifest.is_some() {
                return Err("indexed models require a local standalone project".into());
            }
            let index = std::str::from_utf8(&bytes).map_err(|e| e.to_string())?;
            let archive = ebo_binary::Archive::indexed(index, |key| {
                let shard = path.with_file_name(key);
                ebo_binary::Bytes::snapshot(&file(root, &self::relative(root, &shard)?)?)
            })?;
            Source::from_archive(name, archive)?
        } else {
            decode(name, bytes)?
        }
    };
    if let Some(m) = manifest
        && let Some(iri) = m.resource(&relative)?
    {
        source.resource_iri = iri;
    }
    source.components = components;
    Ok(source)
}

pub fn decode(name: &str, bytes: Vec<u8>) -> Result<Source> {
    let path = name.split('?').next().unwrap();
    if path.ends_with(".safetensors") {
        Source::binary(name, bytes.into())
    } else if path.ends_with(".ttl") || path.ends_with(".nt") {
        Ok(Source::rdf(name, bytes))
    } else {
        if bytes.len() as u64 > crate::host::MAX_MODULE_BYTES {
            return Err("module larger than 8 MiB".into());
        }
        Ok(Source::new(
            name,
            String::from_utf8(bytes).map_err(|e| e.to_string())?,
        ))
    }
}
