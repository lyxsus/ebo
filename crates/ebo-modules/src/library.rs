//! Documentation of the standard library, written as RDF in `library/*.ebo`.
//! Editors, `ebo doc` and the website read these facts.
use crate::{
    Target,
    standard::{self, Native},
};
use std::{collections::BTreeMap, fmt::Write, sync::OnceLock};

const SOURCES: &[(&str, &str)] = &[
    ("topics", include_str!("../library/topics.ebo")),
    ("forms", include_str!("../library/forms.ebo")),
    ("host", include_str!("../library/host.ebo")),
    ("binary", include_str!("../library/binary.ebo")),
    ("collections", include_str!("../library/collections.ebo")),
    ("columns", include_str!("../library/columns.ebo")),
    ("csv", include_str!("../library/csv.ebo")),
    ("diff", include_str!("../library/diff.ebo")),
    ("discovery", include_str!("../library/discovery.ebo")),
    ("encoding", include_str!("../library/encoding.ebo")),
    ("http", include_str!("../library/http.ebo")),
    ("incremental", include_str!("../library/incremental.ebo")),
    ("json", include_str!("../library/json.ebo")),
    ("live", include_str!("../library/live.ebo")),
    ("logic", include_str!("../library/logic.ebo")),
    ("math", include_str!("../library/math.ebo")),
    ("nn", include_str!("../library/nn.ebo")),
    ("path", include_str!("../library/path.ebo")),
    ("prelude", include_str!("../library/prelude.ebo")),
    ("random", include_str!("../library/random.ebo")),
    ("rdf", include_str!("../library/rdf.ebo")),
    ("relations", include_str!("../library/relations.ebo")),
    ("session", include_str!("../library/session.ebo")),
    ("tensor", include_str!("../library/tensor.ebo")),
    ("text", include_str!("../library/text.ebo")),
    ("types", include_str!("../library/types.ebo")),
    ("ui", include_str!("../library/ui.ebo")),
    ("xml", include_str!("../library/xml.ebo")),
    ("zlib", include_str!("../library/zlib.ebo")),
];

pub(crate) const LABEL: &str = "http://www.w3.org/2000/01/rdf-schema#label";
pub(crate) const COMMENT: &str = "http://www.w3.org/2000/01/rdf-schema#comment";
pub(crate) const SIGNATURE: &str = "urn:ebo:doc:signature";

/// What the facts say about one module or name.
#[derive(Debug, Default)]
pub struct Doc {
    pub iri: String,
    pub label: String,
    pub comment: String,
    pub signature: Option<String>,
}

impl Doc {
    /// The signature, or the name of a module or type, then the description.
    pub fn text(&self) -> String {
        let mut text = self.signature.clone().unwrap_or_else(|| self.label.clone());
        let mut width = usize::MAX;
        for word in self.comment.split_whitespace() {
            let length = word.chars().count();
            if width.saturating_add(length + 1) > 76 {
                text.push('\n');
                width = 0;
            } else {
                text.push(' ');
                width += 1;
            }
            text.push_str(word);
            width += length;
        }
        text
    }
}

struct Library {
    entries: BTreeMap<String, Doc>,
    triples: String,
}

fn library() -> &'static Library {
    static LIBRARY: OnceLock<Library> = OnceLock::new();
    LIBRARY.get_or_init(|| {
        let mut entries = BTreeMap::<String, Doc>::new();
        let mut triples = String::new();
        let texts: Vec<_> = SOURCES.iter().map(|(_, source)| *source).collect();
        let parsed = ebo_syntax::parse_all(&texts, ebo_syntax::Entry::Dataset);
        for ((file, _), tree) in SOURCES.iter().zip(&parsed) {
            let data = ebo_data::Dataset::from_parse(tree)
                .unwrap_or_else(|e| panic!("library/{file}.ebo: {e:?}"));
            for t in data.default_graph().triples() {
                writeln!(triples, "{t}.").unwrap();
                let subject = t.subject.to_string();
                let iri = subject.trim_start_matches('<').trim_end_matches('>');
                let entry = entries.entry(iri.to_owned()).or_default();
                entry.iri = iri.to_owned();
                let oxrdf::TermRef::Literal(value) = t.object else {
                    continue;
                };
                let value = value.value().to_owned();
                match t.predicate.as_str() {
                    LABEL => entry.label = value,
                    COMMENT => entry.comment = value,
                    SIGNATURE => entry.signature = Some(value),
                    _ => (),
                }
            }
        }
        Library { entries, triples }
    })
}

/// Every fact, one triple to a line, which is also an Ebo dataset.
pub fn triples() -> &'static str {
    &library().triples
}

/// The facts about one module and the names it declares, or about all of `std`.
pub fn facts(path: &str) -> Option<String> {
    if path == "std" {
        return Some(triples().to_owned());
    }
    Some(about(&module(path)?.iri, &['>', '#']))
}

/// The facts about one standard name.
pub fn facts_of(name: &str) -> Option<String> {
    Some(about(&entry(name)?.iri, &['>']))
}

fn about(iri: &str, end: &[char]) -> String {
    let subject = format!("<{iri}");
    let mut out = String::new();
    for line in triples().lines() {
        if line
            .strip_prefix(&subject)
            .is_some_and(|rest| rest.starts_with(end))
        {
            out.push_str(line);
            out.push('\n');
        }
    }
    out
}

/// A module by its path, such as `std::text` or `host`.
pub fn module(path: &str) -> Option<&'static Doc> {
    let name = path.strip_prefix("std::").unwrap_or(path);
    let name = name.strip_suffix("::prelude").unwrap_or(name);
    library().entries.get(&format!("urn:ebo:std:{name}"))
}

/// A standard declaration, under the one module that declares it.
pub fn entry(name: &str) -> Option<&'static Doc> {
    let width = |prefix: &str| {
        name.strip_prefix(prefix)
            .is_some_and(|n| n.parse::<u8>().is_ok_and(|n| (1..=64).contains(&n)))
    };
    let (home, name) = if width("UInt") {
        ("std::types", "UIntN")
    } else if width("Int") {
        ("std::types", "IntN")
    } else {
        (standard::home(name)?, standard::label(name))
    };
    let home = home.strip_prefix("std::").unwrap_or(home);
    library().entries.get(&format!("urn:ebo:std:{home}#{name}"))
}

/// Resolve the public name in its namespace before looking up its identity.
pub fn member(path: &str, label: &str) -> Option<&'static Doc> {
    let Native::Declaration(name) = standard::members(path)?.get(label)? else {
        return None;
    };
    entry(name)
}

/// The module or declaration of the standard library that a name reaches.
pub fn of(target: &Target) -> Option<&'static Doc> {
    match target {
        Target::Standard(Native::Declaration(name)) => entry(name),
        Target::Standard(Native::Namespace(path)) => module(path),
        _ => None,
    }
}

/// The names that a module declares itself, in name order.
pub fn declared(path: &str) -> impl Iterator<Item = &'static Doc> {
    let prefix = format!("{}#", module(path).map_or("", |m| m.iri.as_str()));
    library()
        .entries
        .iter()
        .filter(move |(iri, _)| iri.starts_with(&prefix))
        .map(|(_, e)| e)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::standard::members;

    #[test]
    fn every_standard_name_and_module_is_documented() {
        for group in members("std").unwrap().keys() {
            let path = format!("std::{group}");
            let described = |e: Option<&Doc>| e.is_some_and(|e| !e.comment.is_empty());
            assert!(described(module(&path)), "{path} has no description");
            for (label, binding) in members(&path).unwrap() {
                if matches!(binding, Native::Declaration(_)) {
                    assert!(
                        described(member(&path, label)),
                        "{path}::{label} has no description"
                    );
                }
            }
        }
        assert!(module("host").is_some());
    }

    #[test]
    fn documented_names_exist() {
        for e in library().entries.values() {
            let Some((group, name)) = e
                .iri
                .strip_prefix("urn:ebo:std:")
                .and_then(|s| s.split_once('#'))
            else {
                continue;
            };
            assert_eq!(e.label, name);
            if !matches!(name, "IntN" | "UIntN") {
                let doc = member(&format!("std::{group}"), name);
                assert_eq!(doc.map(|e| &e.iri), Some(&e.iri), "{group}::{name}");
            }
        }
    }

    #[test]
    fn aliases_preserve_distinct_map_documentation() {
        let source = crate::Source::new(
            "main.ebo",
            "...std::prelude. live = std::live. stage = live::map. items = map.",
        );
        let program = crate::Program::link(source, |_, _| unreachable!()).unwrap();
        for (alias, module, home) in [
            ("stage", "std::live", "live"),
            ("items", "std::prelude", "collections"),
        ] {
            let id = program.module(0).locals[alias];
            let target = program.declaration_target(id).unwrap();
            let expected = format!("urn:ebo:std:{home}#map");
            assert_eq!(of(&target).unwrap().iri, expected);
            assert_eq!(member(module, "map").unwrap().iri, expected);
        }
    }
}
