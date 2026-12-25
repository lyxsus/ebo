//! The contents of the files that a program loads, written into its Lean file as
//! stated inputs. A file that cannot be written this way is left out, so `load`
//! of it stays unknown.
use crate::view::Data;
use ebo_modules::Program;
use ebo_syntax::Kind;
use std::collections::{BTreeMap, HashMap};
use std::path::Path;

/// Lean's proofs walk every triple, so a large file is left out.
const LIMIT: usize = 2000;

fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn blank<'a>(seen: &mut HashMap<&'a str, usize>, name: &'a str, file: usize) -> String {
    let next = seen.len();
    let number = *seen.entry(name).or_insert(next);
    format!(".blank ⟨{}, {number}⟩", 1_000_000_000 + file)
}

/// The triples of the default graph as Lean terms.
fn triples(data: &Data, file: usize) -> Option<Vec<String>> {
    if data.dataset.named_graphs().len() != 0 {
        return None;
    }
    let mut seen = HashMap::new();
    let mut out = vec![];
    for t in data.dataset.default_graph().triples() {
        let subject = match t.subject {
            oxrdf::NamedOrBlankNodeRef::NamedNode(n) => format!(".iri {}", quoted(n.as_str())),
            oxrdf::NamedOrBlankNodeRef::BlankNode(b) => blank(&mut seen, b.as_str(), file),
        };
        let object = match t.object {
            oxrdf::TermRef::NamedNode(n) => format!(".iri {}", quoted(n.as_str())),
            oxrdf::TermRef::BlankNode(b) => blank(&mut seen, b.as_str(), file),
            oxrdf::TermRef::Literal(l) => match l.language() {
                None => format!(
                    ".literal (.typed {} {})",
                    quoted(l.value()),
                    quoted(l.datatype().as_str())
                ),
                Some(language) if l.direction().is_none() => format!(
                    ".literal (.tagged {} {} none)",
                    quoted(l.value()),
                    quoted(language)
                ),
                Some(_) => return None,
            },
            _ => return None,
        };
        out.push(format!(
            "⟨{subject}, {}, {object}⟩",
            quoted(t.predicate.as_str())
        ));
        if out.len() > LIMIT {
            return None;
        }
    }
    Some(out)
}

/// The path of each `load("…")` in the program's files, with what it reads now.
/// A path that reads differently from two places is left out.
fn inputs(program: &Program) -> BTreeMap<String, Vec<String>> {
    let mut found: BTreeMap<String, Option<Vec<String>>> = BTreeMap::new();
    for (file, &id) in program.files().iter().enumerate() {
        let module = program.module(id);
        let owner = Path::new(&module.source.location);
        for node in module.root.descendants() {
            if node.kind() != Kind::Call {
                continue;
            }
            let text = node.text().to_string();
            let Some(rest) = text.trim().strip_prefix("load(") else {
                continue;
            };
            let Some(path) = rest
                .trim()
                .strip_prefix('"')
                .and_then(|r| r.strip_suffix(')'))
                .and_then(|r| r.trim().strip_suffix('"'))
                .filter(|p| !p.contains(['"', '\\']))
            else {
                continue;
            };
            let at = owner.parent().unwrap_or(Path::new(".")).join(path);
            let read = std::fs::canonicalize(&at).ok().and_then(|at| {
                let bytes = std::fs::read(&at).ok()?;
                let at = at.to_str()?;
                let data = Data::load_at(at, &format!("file://{at}"), &bytes).ok()?;
                triples(&data, file)
            });
            match found.get(path) {
                None => {
                    found.insert(path.to_owned(), read);
                }
                Some(old) if *old != read => {
                    found.insert(path.to_owned(), None);
                }
                Some(_) => {}
            }
        }
    }
    found
        .into_iter()
        .filter_map(|(path, read)| Some((path, read?)))
        .collect()
}

/// Put the inputs before the answers of a translated file.
pub fn with_inputs(program: &Program, text: String) -> String {
    let inputs = inputs(program);
    let answers = "#answers program\n";
    if inputs.is_empty() || !text.contains(answers) {
        return text;
    }
    let files: Vec<_> = inputs
        .iter()
        .map(|(path, triples)| {
            format!("  ({}, [\n    {}])", quoted(path), triples.join(",\n    "))
        })
        .collect();
    text.replace(
        answers,
        &format!(
            "/-! Assumed: the files that the program loads hold these triples. -/\n\
             def inputs : List (String × Rdf.Graph) := [\n{}]\n\n\
             def loaded : Ebo.Program := program.loaded inputs\n\n\
             #answers loaded\n",
            files.join(",\n")
        ),
    )
}
