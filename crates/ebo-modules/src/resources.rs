//! Static dependency discovery. Neither a computed selector nor an RDF name
//! authorizes an I/O operation. The host resolves one literal request at a time.
use crate::{import_path, string};
use ebo_syntax::{
    Kind, Node, NodeOrToken, TextRange,
    find::{Plain, declares, find},
    labels,
};

#[derive(Clone, Debug)]
pub struct Request {
    pub range: TextRange,
    pub path: String,
    // Logical prefix used for lookup. None for the legacy import forms.
    pub root: Option<String>,
    /// A literal source path is distinct from a logical stem of the same spelling.
    pub literal_path: bool,
}

impl Request {
    pub fn resource(&self, consumed: Option<usize>) -> Option<String> {
        let root = self.root.as_ref()?;
        if let Some(n) = consumed
            && root.starts_with("project::")
        {
            Some(
                root.split("::")
                    .take(n.saturating_add(1))
                    .collect::<Vec<_>>()
                    .join("::"),
            )
        } else {
            Some(root.clone())
        }
    }
}

pub fn is_structural(node: &Node) -> bool {
    node.ancestors()
        .skip(1)
        .take_while(|p| p.kind() != Kind::Block)
        .any(|p| {
            matches!(
                p.kind(),
                Kind::Fact
                    | Kind::NamedGraph
                    | Kind::Triple
                    | Kind::Field
                    | Kind::Namespace
                    | Kind::VocabularyImport
            )
        })
}

pub(crate) fn literal_key(node: &Node) -> Option<String> {
    if node.kind() == Kind::Reference && node.first_token()?.kind() == Kind::Iri {
        let text = node.to_string();
        return Some(text[1..text.len() - 1].to_owned());
    }
    string(node)
}

pub(crate) fn root_name(name: &str) -> bool {
    matches!(name, "src" | "project" | "packages")
}

pub(crate) fn defines_local(scope: &Node, name: &str) -> bool {
    let kinds = [
        Kind::Definition,
        Kind::Namespace,
        Kind::Import,
        Kind::Destructure,
        Kind::VocabularyImport,
    ];
    declares(scope, &kinds, name)
}

pub(crate) fn hidden(node: &Node, name: &str) -> bool {
    node.ancestors().any(|scope| match scope.kind() {
        Kind::Root | Kind::Block => defines_local(&scope, name),
        _ => super::scope::parameter_of(&scope, name).is_some(),
    })
}

fn resource(base: &str, key: &str, literal: bool, range: TextRange) -> Request {
    let name = format!("{base}::{key}");
    let path = if base == "src" && literal {
        key.to_string()
    } else if base == "project" && literal {
        format!("project-path:{key}")
    } else {
        name.clone()
    };
    Request {
        path,
        root: Some(name),
        literal_path: literal && matches!(base, "src" | "project"),
        range,
    }
}

/// This is also used by the offline package collector. Only source locations
/// explicitly present in the syntax can become dependency edges.
pub fn requests(root: &Node) -> std::result::Result<Vec<Request>, TextRange> {
    let mut out = Vec::new();
    let wanted = |n: Plain| match n.kind() {
        Kind::Import => true,
        Kind::Reference | Kind::Lookup => n
            .start()
            .is_some_and(|text| root_name(ebo_syntax::first_part(text))),
        _ => false,
    };
    for node in find(root, wanted, |_| true) {
        if node.kind() == Kind::Import {
            let range = node.text_range();
            let path = import_path(&node).ok_or(range)?;
            out.push(Request {
                path,
                range,
                root: None,
                literal_path: false,
            });
            continue;
        }
        if !matches!(node.kind(), Kind::Reference | Kind::Lookup) {
            continue;
        }
        let Some(t) = node.first_token() else {
            continue;
        };
        let mut parts = t.text().split("::");
        let base = parts.next().unwrap();
        if !root_name(base) || is_structural(&node) || hidden(&node, base) {
            continue;
        }
        if let Some(first) = parts.next() {
            let key = if base == "project" {
                t.text().split_once("::").unwrap().1
            } else {
                first
            };
            out.push(resource(base, key, false, node.text_range()));
        } else if node.kind() == Kind::Lookup {
            if let Some(key) = node.first_child().and_then(|c| literal_key(&c)) {
                out.push(resource(base, &key, true, node.text_range()));
            }
        } else if let Some(parent) = node.parent()
            && matches!(parent.kind(), Kind::Destructure | Kind::Projection)
        {
            for label in labels(&parent) {
                out.push(resource(base, label.text(), false, label.text_range()));
            }
        }
    }
    Ok(out)
}
/// The deepest node that covers exactly this range.
fn innermost(root: &Node, range: TextRange) -> Option<Node> {
    if !root.text_range().contains_range(range) {
        return None;
    }
    let found = match root.covering_element(range) {
        NodeOrToken::Node(n) => n,
        NodeOrToken::Token(t) => t.parent()?,
    };
    (found.text_range() == range).then_some(found)
}

// Demand the source alone if every syntactically observed use asks exclusively
// for its graph or syntax. Unknown consumers require the full namespace. A
// second full edge can upgrade this request before resolution is finalized.
impl crate::Program {
    pub(crate) fn facet_requests(
        &self,
        owner: usize,
        requests: &[Request],
        linked: bool,
    ) -> std::collections::HashSet<String> {
        use std::{
            cell::LazyCell,
            collections::{HashMap, HashSet},
        };
        if requests.is_empty() {
            return HashSet::new();
        }
        let module = self.module(owner);
        let root = &module.root;
        // Most imports are settled by where they stand, without these walks.
        let known = LazyCell::new(|| {
            // Linker bindings do not exist yet in the provisional pass. Index the
            // explicit declarations by lexical scope so two blocks using the
            // same local spelling do not promote each other's data-only imports.
            let mut locals = HashMap::<TextRange, HashMap<String, TextRange>>::new();
            let mut names = HashSet::new();
            let declares = |n: Plain| {
                matches!(
                    n.kind(),
                    Kind::Definition
                        | Kind::Namespace
                        | Kind::Destructure
                        | Kind::Import
                        | Kind::VocabularyImport
                )
            };
            for n in find(root, declares, |_| true) {
                if let Some(parent) = n
                    .parent()
                    .filter(|p| matches!(p.kind(), Kind::Root | Kind::Block))
                {
                    let local = locals.entry(parent.text_range()).or_default();
                    for label in labels(&n) {
                        names.insert(label.text().to_owned());
                        local.insert(label.text().to_owned(), n.text_range());
                    }
                }
            }
            let declaration = |node: &Node, name: &str| {
                for n in node.ancestors().skip(1) {
                    match n.kind() {
                        Kind::Root | Kind::Block => {
                            if let Some(&range) =
                                locals.get(&n.text_range()).and_then(|m| m.get(name))
                            {
                                return Some(range);
                            }
                        }
                        _ if super::scope::parameter_of(&n, name).is_some() => return None,
                        _ => {}
                    }
                }
                None
            };
            let mut uses = HashMap::<TextRange, Vec<Node>>::new();
            let mut public = HashSet::new();
            let base = |text: &str| names.contains(text.split("::").next().unwrap_or(text));
            let uses_one = |n: Plain| match n.kind() {
                Kind::Expose => true,
                Kind::Reference | Kind::Lookup => n.start().is_some_and(base),
                _ => false,
            };
            for n in find(root, uses_one, |_| true) {
                if n.kind() == Kind::Expose {
                    public.extend(labels(&n).filter_map(|t| declaration(&n, t.text())));
                }
                if matches!(n.kind(), Kind::Reference | Kind::Lookup) && !is_structural(&n) {
                    let token = n.first_token().unwrap();
                    let base = ebo_syntax::first_part(token.text());
                    if let Some(def) = declaration(&n, base) {
                        uses.entry(def).or_default().push(n);
                    }
                }
            }
            (uses, public)
        });
        let consumes = |site: &Node| {
            let mut site = site.clone();
            while let Some(p) = site.parent()
                && matches!(p.kind(), Kind::Spread | Kind::Group)
            {
                site = p
            }
            let Some(parent) = site.parent() else {
                return false;
            };
            if parent.kind() == Kind::Index && parent.first_child() == Some(site.clone()) {
                return true;
            }
            if parent.kind() == Kind::GraphBody && site.kind() == Kind::Spread {
                return true;
            }
            if parent.kind() != Kind::Call {
                return false;
            }
            let mut args = parent.children();
            let head = args.next().unwrap();
            let Some(position) = args.position(|n| n == site) else {
                return false;
            };
            if !linked {
                // Defer call arguments until the callee identity is known.
                return true;
            }
            let mut scope = owner;
            let blocks = head
                .ancestors()
                .filter(|n| n.kind() == Kind::Block)
                .collect::<Vec<_>>();
            for block in blocks.iter().rev() {
                let Some(&id) = self.module(scope).blocks.get(&block.text_range()) else {
                    return false;
                };
                scope = id;
            }
            match self.native(scope, &head).as_deref() {
                Some("dataset") => true,
                Some("selectGraph" | "syntax" | "match" | "validate" | "snapshot" | "subjects") => {
                    position == 0
                }
                _ => false,
            }
        };
        let is_facet = |req: &Request| {
            let Some(node) = innermost(root, req.range) else {
                return false;
            };
            if node.kind() == Kind::Reference
                && req.root.as_deref().is_some_and(|key| {
                    let name = node.first_token().unwrap();
                    name.text() != key
                        || (linked && module.resources.get(key) != module.imports.get(&req.range))
                })
            {
                return false;
            }
            // Follow private aliases in the defining file. Reaching even
            // one public, opaque or qualified use requires a full namespace.
            let mut pending = vec![&node];
            let mut visited = HashSet::new();
            while let Some(site) = pending.pop() {
                if consumes(site) {
                    continue;
                }
                let mut term = site.clone();
                while let Some(group) = term.parent().filter(|n| n.kind() == Kind::Group) {
                    term = group;
                }
                let Some(def) = term.parent().filter(|n| n.kind() == Kind::Definition) else {
                    return false;
                };
                if ebo_syntax::is_public(&def)
                    || (!module.explicit() && def.parent().as_ref() == Some(root))
                    || def.first_child() != Some(term)
                {
                    return false;
                }
                let label = def.first_token().unwrap();
                let (uses, public) = &*known;
                if public.contains(&def.text_range()) || !visited.insert(def.text_range()) {
                    return false;
                }
                let Some(refs) = uses.get(&def.text_range()) else {
                    return false;
                };
                for r in refs {
                    if r.kind() != Kind::Reference
                        || r.first_token().unwrap().text() != label.text()
                    {
                        return false;
                    }
                    pending.push(r)
                }
            }
            true
        };
        let mut static_only: HashSet<_> = requests.iter().map(|req| req.path.clone()).collect();
        for req in requests {
            if !is_facet(req) {
                static_only.remove(&req.path);
            }
        }
        static_only
    }
}
