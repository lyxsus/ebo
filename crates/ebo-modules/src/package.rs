//! Shared data-only package schema, version constraints and logical paths.
//! `package.ebo` in `ebo-runtime` holds the rules for paths and versions.
//! The caller supplies a membership predicate for resource discovery.
//! This module does no filesystem access and grants no authority.
use ebo_data::Dataset;
use oxrdf::{NamedOrBlankNode, Term, vocab::rdf};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value as Json, json};
use std::collections::{BTreeMap, HashMap, HashSet};
type Result<T> = std::result::Result<T, String>;

const VOCAB: &str = "ebo:project/";

/// Read a closed configuration graph. No calls, mixed sources, implicit
/// vocabulary, graph selection, or arbitrary object-to-string conversion.
pub struct Document {
    triples: HashMap<NamedOrBlankNode, HashMap<String, Term>>,
}
impl Document {
    pub fn parse(text: &str, base: &str) -> Result<Self> {
        let dataset = Dataset::parse(text).map_err(|e| {
            format!(
                "data-only Ebo required at {:?} [{}] {}",
                e.range, e.code, e.message
            )
        })?;
        if dataset.named_graphs().len() != 0 {
            return Err("configuration must use the default graph".into());
        }
        let mut triples = HashMap::<NamedOrBlankNode, HashMap<String, Term>>::new();
        let graph = dataset.default_graph();
        for t in graph.triples() {
            let property = t.predicate.as_str();
            let key = if property == rdf::TYPE.as_str() {
                "type"
            } else if property == rdf::FIRST.as_str() {
                "#first"
            } else if property == rdf::REST.as_str() {
                "#rest"
            } else {
                property
                    .strip_prefix(base)
                    .ok_or_else(|| format!("unknown property {property}"))?
            };
            if graph.origins(t).len() != 1
                || triples
                    .entry(t.subject.into_owned())
                    .or_default()
                    .insert(key.into(), t.object.into_owned())
                    .is_some()
            {
                return Err(format!("duplicate property {} on {}", key, t.subject));
            }
        }
        Ok(Self { triples })
    }

    pub fn rows(&self) -> impl Iterator<Item = (&str, &HashMap<String, Term>)> {
        self.triples.iter().filter_map(|(s, row)| match s {
            NamedOrBlankNode::NamedNode(n) => Some((n.as_str(), row)),
            _ => None,
        })
    }
    pub fn row(&self, name: &str) -> Result<&HashMap<String, Term>> {
        self.rows()
            .find(|(s, _)| *s == name)
            .map(|(_, row)| row)
            .ok_or_else(|| format!("missing definition of {name}"))
    }
    fn list<'a>(&'a self, mut value: Option<&'a Term>) -> Result<Vec<String>> {
        let mut keys = Vec::new();
        let mut seen = HashSet::new();
        while let Some(node) = value {
            if let Term::NamedNode(n) = node
                && n.as_str() == rdf::NIL.as_str()
            {
                break;
            }
            let Term::BlankNode(blank) = node else {
                return Err("expected a list of dependency or mapping aliases".into());
            };
            if !seen.insert(blank.clone()) {
                return Err("cyclic dependency list".into());
            }
            let row = self
                .triples
                .get(&NamedOrBlankNode::BlankNode(blank.clone()))
                .ok_or("invalid list cell")?;
            if row.len() != 2 || !row.contains_key("#rest") {
                return Err("invalid list item".into());
            }
            let name = iri(row, "#first")?
                .strip_prefix(VOCAB)
                .ok_or("expected an alias in the project vocabulary")?;
            if !ebo_syntax::is_name(name) {
                return Err(format!("invalid alias {name}"));
            }
            keys.push(name.into());
            value = row.get("#rest")
        }
        Ok(keys)
    }
}

type Row = HashMap<String, Term>;
pub fn iri<'a>(row: &'a Row, key: &str) -> Result<&'a str> {
    match row.get(key) {
        Some(Term::NamedNode(n)) => Ok(n.as_str()),
        _ => Err(format!("expected an IRI for {key}")),
    }
}
pub fn text(row: &Row, key: &str) -> Result<String> {
    match row.get(key) {
        Some(Term::Literal(l)) if l.datatype() == oxrdf::vocab::xsd::STRING => Ok(l.value().into()),
        _ => Err(format!("expected a string for {key}")),
    }
}
fn optional(row: &Row, key: &str) -> Result<Option<String>> {
    row.contains_key(key).then(|| text(row, key)).transpose()
}
fn check(row: &Row, kind: &str, names: &[&str]) -> Result<()> {
    if iri(row, "type")? != format!("{VOCAB}{kind}") {
        return Err(format!("expected {kind}"));
    }
    for key in row.keys() {
        if key != "type" && !names.contains(&key.as_str()) {
            return Err(format!("unknown {kind} field {key}"));
        }
    }
    Ok(())
}

#[derive(Clone, Debug)]
pub struct Dependency {
    pub source: String,
    pub requirement: String,
    pub revision: Option<String>,
}
#[derive(Clone, Debug)]
pub struct Manifest {
    pub base: Option<String>,
    pub name: String,
    pub version: String,
    pub edition: String,
    pub entry: Option<String>,
    pub dependencies: BTreeMap<String, Dependency>,
    pub mappings: BTreeMap<String, String>,
}
impl Manifest {
    pub fn resource(&self, relative: &str) -> Result<Option<String>> {
        let Some(base) = &self.base else {
            return Ok(None);
        };
        let mut u = url::Url::parse(base).map_err(|e| e.to_string())?;
        let mut segments = u.path_segments_mut().map_err(|_| "invalid package base")?;
        segments.pop_if_empty();
        for s in relative.split('/') {
            if matches!(s, "" | "." | "..") {
                return Err("invalid logical resource component".into());
            }
            segments.push(s);
        }
        drop(segments);
        Ok(Some(u.into()))
    }
    pub fn standalone(name: &str, entry: &str) -> Self {
        Self {
            base: None,
            name: name.into(),
            version: "0.0.0".into(),
            edition: "2027".into(),
            entry: Some(entry.into()),
            dependencies: Default::default(),
            mappings: Default::default(),
        }
    }
    pub fn parse(src: &str) -> Result<Self> {
        // A package base identifies modules. Decode metadata against the
        // reserved vocabulary, replacing only the actual namespace token.
        let mut schema = src.to_owned();
        let mut base = None;
        let parsed = ebo_syntax::parse(src, ebo_syntax::Entry::Dataset);
        if let Some(n) = parsed.root().children().find(|n| {
            n.kind() == ebo_syntax::Kind::Namespace
                && n.first_token().is_some_and(|t| t.text() == "::")
        }) && let Some(token) = n.last_token()
            && token.kind() == ebo_syntax::Kind::Iri
            && token.text() != "<ebo:project/>"
        {
            let value = &token.text()[1..token.text().len() - 1];
            let u = url::Url::parse(value).map_err(|e| e.to_string())?;
            if u.cannot_be_a_base()
                || u.query().is_some()
                || u.fragment().is_some()
                || !value.ends_with('/')
                || !u.username().is_empty()
                || u.password().is_some()
            {
                return Err(
                    "expected a package base ending in / without query, credentials or fragment"
                        .into(),
                );
            }
            base = Some(u.to_string());
            schema.replace_range(
                usize::from(token.text_range().start())..usize::from(token.text_range().end()),
                "<ebo:project/>",
            );
        }
        let doc = Document::parse(&schema, VOCAB)?;
        let row = doc.row("ebo:project/project")?;
        check(
            row,
            "Package",
            &[
                "name",
                "version",
                "edition",
                "entry",
                "dependencies",
                "mappings",
            ],
        )?;
        let name = text(row, "name")?;
        if name.is_empty()
            || !name
                .chars()
                .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '.'))
            || matches!(name.as_str(), "." | "..")
        {
            return Err(format!("invalid package name {name:?}"));
        }
        let version = text(row, "version")?;
        if !is_version(&version) {
            return Err(format!("invalid package version {version:?}"));
        }
        let edition = text(row, "edition")?;
        if !matches!(edition.as_str(), "2027" | "legacy") {
            return Err(format!("unsupported Ebo edition {edition}"));
        }
        let entry = optional(row, "entry")?;
        let mut dependencies = BTreeMap::new();
        let mut mappings = BTreeMap::new();
        let mut used = HashSet::from(["project".to_string()]);
        for key in ["dependencies", "mappings"] {
            for alias in doc.list(row.get(key))? {
                if !used.insert(alias.clone()) {
                    return Err(format!("duplicate alias {alias}"));
                }
                let item = doc.row(&format!("{VOCAB}{alias}"))?;
                let source = match item.get("source") {
                    Some(Term::NamedNode(n)) => n.as_str().to_string(),
                    _ => text(item, "source")?,
                };
                if source.trim().is_empty() || source.contains(['\0', '\r', '\n']) {
                    return Err(format!("invalid source for {alias}"));
                }
                if key == "mappings" {
                    check(item, "Mapping", &["source"])?;
                    mappings.insert(alias, source);
                } else {
                    check(item, "Dependency", &["source", "version", "revision"])?;
                    let requirement = optional(item, "version")?.unwrap_or_else(|| "*".into());
                    choose(&requirement, &[]).map_err(|e| format!("{alias} {e}"))?;
                    let revision = optional(item, "revision")?;
                    dependencies.insert(
                        alias,
                        Dependency {
                            source,
                            requirement,
                            revision,
                        },
                    );
                }
            }
        }
        for (key, _) in doc.rows() {
            if !key
                .strip_prefix(VOCAB)
                .is_some_and(|alias| used.contains(alias))
            {
                return Err(format!("unlisted manifest resource {key}"));
            }
        }
        Ok(Self {
            base,
            name,
            version,
            edition,
            entry,
            dependencies,
            mappings,
        })
    }
}

#[derive(Deserialize)]
struct Group {
    paths: Vec<String>,
    parts: Option<usize>,
    search: bool,
}

unsafe extern "Rust" {
    // In `ebo-runtime`, as the parser is.
    safe fn ebo_package(function: &'static str, arguments: Vec<Json>) -> Result<Json>;
}

fn ask<T: DeserializeOwned>(
    function: &'static str,
    arguments: Vec<Json>,
    field: &str,
) -> Result<T> {
    let mut answer = ebo_package(function, arguments)?;
    serde_json::from_value(answer[field].take()).map_err(|e| e.to_string())
}

pub fn is_version(text: &str) -> bool {
    matches!(
        ebo_package("version", vec![text.into()]),
        Ok(answer) if answer["valid"] == true
    )
}

/// The versions among some names, oldest first, and those that a requirement
/// admits, newest first.
#[derive(Deserialize)]
pub struct Versions {
    pub known: Vec<String>,
    pub fit: Vec<String>,
}

/// A bare complete version is exact. Explicit ranges intersect. Semver's
/// prerelease opt-in and zero-major compatibility rules apply.
pub fn choose(requirement: &str, names: &[String]) -> Result<Versions> {
    let answer = ebo_package("choose", vec![requirement.into(), names.into()])?;
    serde_json::from_value(answer).map_err(|e| e.to_string())
}

pub fn admits(requirement: &str, version: &str) -> Result<bool> {
    Ok(!choose(requirement, &[version.into()])?.fit.is_empty())
}

pub fn normalize(base: &str, path: &str) -> Result<String> {
    ask("normalize", vec![base.into(), path.into()], "path")
}

pub fn locate(
    from: &str,
    request: &str,
    manifest: Option<&Manifest>,
    mut exists: impl FnMut(&str) -> Result<bool>,
) -> Result<(String, Option<usize>)> {
    let mappings = manifest.map_or_else(Vec::new, |m| {
        m.mappings
            .iter()
            .map(|(alias, source)| json!({"alias": alias, "source": source}))
            .collect()
    });
    let mut answer = ebo_package(
        "locate",
        vec![from.into(), request.into(), mappings.into()],
    )?;
    let groups: Vec<Group> =
        serde_json::from_value(answer["groups"].take()).map_err(|e| e.to_string())?;
    for mut group in groups {
        let mut found = Vec::new();
        for path in group.paths {
            if !group.search || exists(&path)? {
                found.push(path)
            }
        }
        group.paths = found;
        match group.paths.len() {
            0 => {}
            1 => return Ok((group.paths.remove(0), group.parts)),
            _ => {
                return Err(format!(
                    "ambiguous module {request}: {}. Use a literal selector or a package.ebo mapping",
                    group.paths.join(", ")
                ));
            }
        }
    }
    Err(answer["otherwise"].as_str().unwrap_or_default().into())
}
