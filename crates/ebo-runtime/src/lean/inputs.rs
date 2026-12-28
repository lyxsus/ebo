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

/// One blank-node scope for a file, including its named graphs and any
/// embedded triples. A quoted triple contributes a term, never a new fact.
fn parts<'a>(
    t: oxrdf::TripleRef<'a>,
    seen: &mut HashMap<&'a str, usize>,
    file: usize,
    depth: usize,
) -> Option<(String, String, String)> {
    let subject = match t.subject {
        oxrdf::NamedOrBlankNodeRef::NamedNode(n) => format!(".iri {}", quoted(n.as_str())),
        oxrdf::NamedOrBlankNodeRef::BlankNode(b) => blank(seen, b.as_str(), file),
    };
    let object = match t.object {
        oxrdf::TermRef::NamedNode(n) => format!(".iri {}", quoted(n.as_str())),
        oxrdf::TermRef::BlankNode(b) => blank(seen, b.as_str(), file),
        oxrdf::TermRef::Literal(l) => match l.language() {
            None => format!(
                ".literal (.typed {} {})",
                quoted(l.value()),
                quoted(l.datatype().as_str())
            ),
            Some(language) => {
                let direction = match l.direction() {
                    None => "none",
                    Some(oxrdf::BaseDirection::Ltr) => "(some .ltr)",
                    Some(oxrdf::BaseDirection::Rtl) => "(some .rtl)",
                };
                format!(
                    ".literal (.tagged {} {} {direction})",
                    quoted(l.value()),
                    quoted(language)
                )
            }
        },
        oxrdf::TermRef::Triple(inner) => {
            let (s, p, o) = parts(inner.into(), seen, file, depth.checked_sub(1)?)?;
            format!(".quoted ({s}) {p} ({o})")
        }
    };
    Some((subject, quoted(t.predicate.as_str()), object))
}

struct Input {
    default: String,
    named: Vec<String>,
    cost: usize,
    has_blanks: bool,
}

fn graph_terms<'a>(
    g: &'a ebo_data::Graph,
    seen: &mut HashMap<&'a str, usize>,
    file: usize,
) -> Option<String> {
    let mut rows = Vec::new();
    for t in g.triples() {
        let (s, p, o) = parts(t, seen, file, 16)?;
        rows.push(format!("⟨{s}, {p}, {o}⟩"));
    }
    Some(format!("[\n    {}]", rows.join(",\n    ")))
}

fn triples(data: &Data, file: usize) -> Option<Input> {
    let cost = data
        .dataset
        .triple_count()
        .checked_add(data.dataset.named_graphs().len())?;
    if cost > LIMIT {
        return None;
    }
    let mut seen = HashMap::new();
    let default = graph_terms(data.dataset.default_graph(), &mut seen, file)?;
    let mut named = Vec::new();
    for (name, g) in data.dataset.named_graphs() {
        let label = match name {
            oxrdf::GraphName::NamedNode(n) => format!(".iri {}", quoted(n.as_str())),
            oxrdf::GraphName::BlankNode(b) => blank(&mut seen, b.as_str(), file),
            oxrdf::GraphName::DefaultGraph => return None,
        };
        let rows = graph_terms(g, &mut seen, file)?;
        named.push(format!("({label}, {rows})"));
    }
    Some(Input {
        default,
        named,
        cost,
        has_blanks: !seen.is_empty(),
    })
}

// Bound both the amount read and the amount handed to the kernel.
const MAX_FILES: usize = 16;
const MAX_BYTES: u64 = 256 * 1024;

fn local(root: &Path, owner: &str, path: &str) -> Option<std::path::PathBuf> {
    if path.is_empty() || path.contains([':', '\\', '\0']) || Path::new(path).is_absolute() {
        return None;
    }
    let owner = Path::new(owner);
    if !owner.is_absolute() || !owner.starts_with(root) {
        return None;
    }
    let dir = owner.parent()?.canonicalize().ok()?;
    if !dir.starts_with(root) {
        return None;
    }
    let file = dir.join(path).canonicalize().ok()?;
    if !file.starts_with(root) || !file.is_file() {
        return None;
    }
    match file.extension()?.to_str()? {
        "ttl" | "nt" | "trig" => Some(file),
        // A package may give an Ebo dataset a different base IRI.
        "ebo"
            if !file.ancestors().skip(1).any(|dir| {
                ["package.ebo", "package.lock.ebo"]
                    .iter()
                    .any(|name| dir.join(name).exists())
            }) =>
        {
            Some(file)
        }
        _ => None,
    }
}

fn read(file: &Path, scope: usize) -> Option<Input> {
    use std::io::Read;
    let mut options = std::fs::File::options();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let input = options.open(file).ok()?;
    let meta = input.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return None;
    }
    let mut text = String::new();
    if input.take(MAX_BYTES + 1).read_to_string(&mut text).ok()? as u64 > MAX_BYTES {
        return None;
    }
    let at = file.to_str()?;
    let data = Data::load_at(at, &ebo_core::resource_iri(at), text.as_bytes()).ok()?;
    triples(&data, scope)
}

/// Only a direct call to the linked RDF operator with one string literal.
/// Module::nodes keeps each block in its own lexical environment. A generator
/// can bind a loop variable without a module declaration, so leave it out.
fn inputs(program: &Program, root: &Path) -> BTreeMap<String, Input> {
    let mut repeated = std::collections::BTreeSet::new();
    let mut paths = BTreeMap::new();
    let files = program.files();
    for (owner, module) in program.modules().iter().enumerate() {
        if !files.contains(&program.root_module(owner)) {
            continue;
        }
        for call in module.nodes().filter(|n| n.kind() == Kind::Call) {
            let mut args = call.children();
            let (Some(head), Some(arg), None) = (args.next(), args.next(), args.next()) else {
                continue;
            };
            if head.kind() != Kind::Reference
                || ebo_modules::is_structural(&head)
                || program.native(owner, &head).as_deref() != Some("load")
            {
                continue;
            }
            let Some(path) = ebo_modules::string(&arg) else {
                continue;
            };
            if paths.len() == MAX_FILES && !paths.contains_key(&path) {
                return BTreeMap::new();
            }
            if paths.contains_key(&path) {
                repeated.insert(path.clone());
            }
            let loop_scope = call.ancestors().any(|p| {
                p.kind() == Kind::List && p.children().any(|n| n.kind() == Kind::Generator)
            });
            let file = if loop_scope {
                None
            } else {
                local(root, &module.source.location, &path)
            };
            // Lean indexes the assumptions by the literal alone. Reject any
            // conflicting resolution, even if the two files have equal bytes.
            paths
                .entry(path)
                .and_modify(|old| {
                    if *old != file {
                        *old = None;
                    }
                })
                .or_insert(file);
        }
    }
    let mut remaining = LIMIT;
    paths
        .into_iter()
        .enumerate()
        .filter_map(|(scope, (path, file))| {
            let rows = read(&file?, scope)?;
            // Separate calls can give blank nodes fresh identities. A
            // single constant cannot describe both observations.
            if rows.has_blanks && repeated.contains(&path) {
                return None;
            }
            remaining = remaining.checked_sub(rows.cost)?;
            Some((path, rows))
        })
        .collect()
}

/// Program::code assigns indices in file order and preorder within each
/// tree. These coordinates render subject selections and output annotations.
/// Neither the evaluator nor a proof term reads this table.
fn subject_sites(program: &Program, root: &Path) -> String {
    let mut rows = Vec::new();
    let mut index = 0usize;
    for owner in program.files() {
        let module = program.module(owner);
        let local = Path::new(&module.source.location)
            .canonicalize()
            .is_ok_and(|path| path.starts_with(root));
        for node in module.root.descendants() {
            let id = index;
            index += 1;
            if !local {
                continue;
            }
            let output = node.kind() == Kind::Reference
                && node.parent().is_some_and(|ann| {
                    ann.kind() == Kind::Annotation
                        && ann.parent().is_some_and(|p| p.kind() == Kind::Output)
                });
            let subjects = node.kind() == Kind::Call
                && node.first_child().is_some_and(|head| {
                    head.kind() == Kind::Reference
                        && (head.to_string().rsplit("::").next() == Some("subjects")
                            || program.native(owner, &head).as_deref() == Some("subjects"))
                });
            if output || subjects {
                let site = quoted(&module.source.site(node.text_range()));
                rows.push(format!("({id}, {site})"));
            }
        }
    }
    if rows.is_empty() {
        String::new()
    } else {
        format!(
            "\ndef «subject source locations» : Ebo.SourceSites := [{}]\n",
            rows.join(", ")
        )
    }
}

/// Opt-in only. Certify the original syntax and state the graph assumptions
/// separately. Leave unknown loads untouched rather than guessing their data.
pub fn with_inputs(program: &Program, text: String, root: &Path) -> String {
    let Some((before, after)) = text.rsplit_once("\n#answers program\n") else {
        return text;
    };
    if after.trim() != "end Program" || root.as_os_str().is_empty() {
        return text;
    }
    let Ok(root) = root.canonicalize() else {
        return text;
    };
    if !root.is_dir() {
        return text;
    }
    let sites = subject_sites(program, &root);
    let files = inputs(program, &root);
    if files.is_empty() {
        return format!("{before}{sites}\n#answers program\n{after}");
    }
    let named = files.values().any(|input| !input.named.is_empty());
    let (kind, command) = if named {
        ("Rdf.Dataset", "#answers_with_datasets")
    } else {
        ("Rdf.Graph", "#answers_with_inputs")
    };
    let rows = files
        .iter()
        .map(|(path, input)| {
            let path = quoted(path);
            if named {
                let others = input.named.join(",\n    ");
                format!("  ({path}, ⟨{}, [{others}]⟩)", input.default)
            } else {
                format!("  ({path}, {})", input.default)
            }
        })
        .collect::<Vec<_>>()
        .join(",\n");
    format!(
        "{before}{sites}\n/-! Assumed contents of local RDF inputs. -/\n\
            def inputs : List (String × {kind}) := [\n{rows}]\n\n\
            {command} program inputs\n{after}"
    )
}
