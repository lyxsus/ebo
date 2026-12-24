// Source lookup is the same in the editor and the evaluator. The only readable
// locations are keys in the in-memory project. Even HTTPS names are local pins.
use ebo_modules::{
    Profile, Source,
    package::{Manifest, locate},
};
use serde_json::Value;

pub fn manifest<'a>(files: &'a Value, location: &str) -> Option<(&'a str, &'a str)> {
    let mut dir = location;
    loop {
        let parent = dir.rsplit_once('/').map(|(name, _)| name);
        let key = parent.map_or_else(|| "package.ebo".into(), |p| format!("{p}/package.ebo"));
        if let Some((key, text)) = files.as_object()?.get_key_value(&key) {
            return Some((key, text.as_str()?));
        }
        dir = parent?;
    }
}

pub fn configure(files: &Value, mut source: Source) -> Result<Source, String> {
    if !source.location.ends_with("package.ebo")
        && let Some((_, body)) = manifest(files, &source.location)
    {
        source.profile = if Manifest::parse(body)?.edition == "legacy" {
            Profile::Legacy
        } else {
            Profile::Explicit
        };
    }
    Ok(source)
}

pub fn load(files: &Value, from: &str, path: &str) -> Result<Source, String> {
    if path.starts_with("https://") {
        return files[path]
            .as_str()
            .map(|text| Source::new(path, text))
            .ok_or_else(|| format!("Only bundled URLs are available offline: {path}"));
    }
    if from.starts_with("https://") || path.starts_with("packages::") {
        return Err("Fetch external packages with the native CLI".into());
    }
    let (root, package) = match manifest(files, from) {
        Some((name, text)) => (
            name.strip_suffix("package.ebo").unwrap(),
            Some(Manifest::parse(text)?),
        ),
        None if from.starts_with("file:///project/") => ("file:///project/", None),
        None if from.starts_with('/') => ("/", None),
        None => ("", None),
    };
    let relative = from
        .strip_prefix(root)
        .ok_or("outside the sample project")?;
    let (key, n) = locate(relative, path, package.as_ref(), |k| {
        Ok(files[format!("{root}{k}")].is_string())
    })?;
    let key = format!("{root}{key}");
    let text = files[&key]
        .as_str()
        .ok_or_else(|| format!("Missing project file {key}"))?;
    let mut source = configure(files, Source::new(key, text))?;
    source.components = n;
    Ok(source)
}

pub fn module(files: &Value, from: &str, path: &str) -> Result<Source, String> {
    let source = load(files, from, path)?;
    if source.location.ends_with(".ttl") || source.location.ends_with(".nt") {
        Ok(Source::rdf(
            source.location.clone(),
            source.into_text().into_bytes(),
        ))
    } else {
        Ok(source)
    }
}
