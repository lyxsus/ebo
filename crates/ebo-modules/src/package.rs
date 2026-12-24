//! Shared data-only package schema, version constraints and logical paths.
//! `package.ebo` in `ebo-runtime` holds the rules for paths and versions.
//! The caller supplies a membership predicate for resource discovery.
//! This module does no filesystem access and grants no authority.
use ebo_data::Dataset;
use oxrdf::{
    NamedOrBlankNode, Term,
    vocab::{rdf, xsd},
};
use serde::{Deserialize, de::DeserializeOwned};
use serde_json::{Value as Json, json};
use std::collections::{BTreeMap, HashMap};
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

    /// The nodes as `package.ebo` in `ebo-runtime` reads them.
    fn nodes(&self) -> Json {
        // In a fixed order, so that a manifest always gets the same message.
        let mut triples: Vec<_> = self.triples.iter().collect();
        triples.sort_by_cached_key(|(subject, _)| subject.to_string());
        let nodes = triples.into_iter().map(|(subject, row)| {
            let (id, named) = match subject {
                NamedOrBlankNode::NamedNode(n) => (n.as_str().to_string(), true),
                NamedOrBlankNode::BlankNode(b) => (b.to_string(), false),
            };
            let fields: Vec<_> = row
                .iter()
                .map(|(key, value)| {
                    let (kind, value) = match value {
                        Term::NamedNode(n) => ("iri", n.as_str().to_string()),
                        Term::BlankNode(b) => ("blank", b.to_string()),
                        Term::Literal(l) if l.datatype() == xsd::STRING => {
                            ("text", l.value().to_string())
                        }
                        _ => ("other", value.to_string()),
                    };
                    json!({"key": key, "kind": kind, "value": value})
                })
                .collect();
            json!({"id": id, "named": named, "fields": fields})
        });
        nodes.collect::<Vec<_>>().into()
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
        Some(Term::Literal(l)) if l.datatype() == xsd::STRING => Ok(l.value().into()),
        _ => Err(format!("expected a string for {key}")),
    }
}
#[derive(Clone, Debug, Deserialize)]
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
        let answer = ebo_package("manifest", vec![doc.nodes()])?;
        let checked: Checked = serde_json::from_value(answer).map_err(|e| e.to_string())?;
        Ok(Self {
            base,
            name: checked.name,
            version: checked.version,
            edition: checked.edition,
            entry: checked.entry,
            dependencies: checked
                .dependencies
                .into_iter()
                .map(|d| (d.alias, d.dependency))
                .collect(),
            mappings: checked
                .mappings
                .into_iter()
                .map(|m| (m.alias, m.source))
                .collect(),
        })
    }
}

/// A manifest as `package.ebo` in `ebo-runtime` answers it.
#[derive(Deserialize)]
struct Checked {
    name: String,
    version: String,
    edition: String,
    entry: Option<String>,
    dependencies: Vec<Named>,
    mappings: Vec<Mapping>,
}

#[derive(Deserialize)]
struct Named {
    alias: String,
    #[serde(flatten)]
    dependency: Dependency,
}

#[derive(Deserialize)]
struct Mapping {
    alias: String,
    source: String,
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
