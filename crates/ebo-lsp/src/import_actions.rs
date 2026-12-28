//! Offline import analysis for one linked program. IDs are local to that link.
use super::{Document, Session, range};
use ebo_analysis::imports::{Opening, Reference};
use ebo_modules::{Program, Site, Source, Target, Usage, standard::Native};
use ebo_syntax::{Kind, TextRange, TextSize, first_part, is_public};
use lsp_types::{Range, Uri};
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

struct Snapshot {
    openings: Vec<Opening>,
    usages: Vec<Usage>,
    standard: HashMap<Site, String>,
    uncertain: bool,
}

pub fn inventory(p: &Program, root: usize) -> Vec<Opening> {
    Snapshot::read(p, root).openings
}

impl Snapshot {
    fn read(p: &Program, root: usize) -> Self {
        let usages = p.usages();
        let mut standard = HashMap::new();
        let mut openings = Vec::new();
        let mut groups = HashMap::new();
        let mut uncertain = false;
        for (owner, m) in p.modules().iter().enumerate() {
            if m.parent.is_none() {
                for (span, doc) in p.standard_uses(owner) {
                    standard.insert(
                        Site {
                            module: owner,
                            range: span,
                        },
                        doc.iri.clone(),
                    );
                }
            }
            if p.root_module(owner) != root {
                continue;
            }
            // nodes() visits each statement once, including fully hidden opens.
            for node in m.nodes().filter(|n| n.kind() == Kind::Open) {
                let Some(expr) = node.first_child() else {
                    continue;
                };
                let Ok(Target::Standard(Native::Namespace(ns))) = p.resolve_expr(owner, &expr)
                else {
                    continue;
                };
                if ns.as_str() != "std" && !ns.starts_with("std::") {
                    continue;
                }
                let Some(keys) = ebo_modules::standard::members(&ns) else {
                    continue;
                };
                let mut item = Opening {
                    owner,
                    range: node.text_range(),
                    expression: expr.text().to_string(),
                    namespace: *ns,
                    members: keys.keys().cloned().collect(),
                    public: is_public(&node),
                    references: vec![],
                    shadowed: Default::default(),
                    overlapping: Default::default(),
                    ambiguous: Default::default(),
                    exported: Default::default(),
                };
                for key in keys.keys() {
                    if m.locals.contains_key(key) {
                        item.shadowed.insert(key.clone());
                    }
                    if m.opens.get(key).is_some_and(|ids| ids.len() > 1) {
                        item.overlapping.insert(key.clone());
                        if p.lexical(owner, key, &node).is_err() {
                            item.ambiguous.insert(key.clone());
                        }
                    }
                    if m.declarations(key)
                        .any(|id| p.binding(id).statement == node)
                    {
                        item.exported.insert(key.clone());
                    }
                }
                groups.insert((owner, item.range), openings.len());
                openings.push(item);
            }
        }
        for (owner, m) in p.modules().iter().enumerate() {
            if p.root_module(owner) != root {
                continue;
            }
            for node in m.nodes() {
                if !matches!(node.kind(), Kind::Reference | Kind::Lookup) {
                    continue;
                }
                let Some(t) = node.first_token() else {
                    continue;
                };
                if !matches!(t.kind(), Kind::Name | Kind::Path | Kind::Capture)
                    || (m.explicit() && ebo_modules::is_structural(&node) && t.kind() == Kind::Name)
                    || node.parent().is_some_and(|n| {
                        n.kind() == Kind::ShapeField && n.first_child().as_ref() == Some(&node)
                    })
                {
                    continue;
                }
                let path = t.text().trim_start_matches('$');
                let key = first_part(path);
                let Ok(id) = p.lexical(owner, key, &node) else {
                    uncertain = true;
                    continue;
                };
                let Some(binding) = id else { continue };
                let b = p.binding(binding);
                let Some(&index) = groups.get(&(b.owner, b.statement.text_range())) else {
                    continue;
                };
                // lexical() alone ignores parameters. resolve_name checks them
                // before consulting the module cache, including captured blocks.
                match p.resolve_name(owner, key, &node) {
                    Ok(Target::Dynamic) => continue,
                    Ok(target) if p.declaration_target(binding).ok() == Some(target.clone()) => {}
                    _ => {
                        uncertain = true;
                        continue;
                    }
                }
                let span = t.text_range();
                openings[index].references.push(Reference {
                    owner,
                    binding,
                    range: span,
                    member: key.into(),
                    path: path.into(),
                    standard_iri: standard
                        .get(&Site {
                            module: root,
                            range: span,
                        })
                        .cloned(),
                });
            }
        }
        Self {
            openings,
            usages,
            standard,
            uncertain,
        }
    }
}

// Collapse the replaced statement to one coordinate on both sides.
// Source IDs are checked against the ordered module graph before comparison.
struct Map {
    edit: TextRange,
}
impl Map {
    fn site(&self, site: Site) -> (usize, usize, usize) {
        let offset = |x: TextSize| {
            if site.module != 0 || x <= self.edit.start() {
                usize::from(x)
            } else if x < self.edit.end() {
                usize::from(self.edit.start())
            } else {
                usize::from(x - self.edit.len())
            }
        };
        (
            site.module,
            offset(site.range.start()),
            offset(site.range.end()),
        )
    }
    fn inside(&self, s: Site) -> bool {
        s.module == 0 && self.edit.contains_range(s.range)
    }
}

type Position = (usize, usize, usize);
type Declaration = (Position, String);
#[derive(PartialEq, Eq)]
enum Identity {
    Standard(Native),
    Declaration(Declaration),
    Module(usize),
    Vocabulary(Declaration),
    Term(Declaration, String),
    Parameter,
}

#[derive(Default, PartialEq, Eq)]
struct Facts {
    graph: Vec<(String, Option<usize>, bool, bool, Position)>,
    exports: Vec<(usize, String, Vec<(Position, String)>)>,
    references: Vec<(Position, Vec<Position>)>,
    native: Vec<(Position, String)>,
    targets: Vec<(usize, Position, Identity, Option<Declaration>)>,
    signatures: Vec<(Position, String, String, Option<Result<String, String>>)>,
}

fn facts(p: &Program, s: &Snapshot, map: Map) -> Option<Facts> {
    if s.uncertain {
        return None;
    }
    let mut f = Facts::default();
    let decl = |id| (map.site(p.declaration(id)), p.binding(id).key().to_owned());
    let parameters: HashSet<_> = p
        .modules()
        .iter()
        .enumerate()
        .flat_map(|(id, m)| {
            m.nodes()
                .filter(|n| matches!(n.kind(), Kind::Lambda | Kind::Parameter))
                .filter_map(move |n| {
                    Some(Site {
                        module: p.root_module(id),
                        range: n.first_token()?.text_range(),
                    })
                })
        })
        .collect();
    let locals: HashSet<_> = s
        .usages
        .iter()
        .filter(|u| {
            !u.declaration && u.definitions.len() == 1 && parameters.contains(&u.definitions[0])
        })
        .map(|u| u.site)
        .collect();
    for (owner, m) in p.modules().iter().enumerate() {
        let root = p.root_module(owner);
        let site = |span| Site {
            module: root,
            range: span,
        };
        if !m.parse.diagnostics.is_empty() {
            return None;
        }
        f.graph.push((
            m.source.location.clone(),
            m.parent,
            m.explicit(),
            m.facet_only,
            map.site(site(m.root.text_range())),
        ));
        for key in m.exports() {
            p.public_id(owner, key, owner, &m.root).ok()??;
            let mut ids = m.declarations(key).map(decl).collect::<Vec<_>>();
            ids.sort();
            f.exports.push((owner, key.into(), ids));
        }
        for n in m.nodes() {
            if map.inside(site(n.text_range())) {
                continue;
            }
            if matches!(n.kind(), Kind::Quotation | Kind::Lookup) {
                return None;
            }
            if !matches!(n.kind(), Kind::Reference | Kind::Select)
                || (m.explicit() && ebo_modules::is_structural(&n))
            {
                continue;
            }
            let at = site(n.text_range());
            let identity = match p.resolve_expr(owner, &n).ok()? {
                Target::Standard(native) => Identity::Standard(native),
                Target::Declaration(id) => Identity::Declaration(decl(id)),
                Target::Module(id) => Identity::Module(id),
                Target::Vocabulary(id) => Identity::Vocabulary(decl(id)),
                Target::Term(id, iri) => Identity::Term(decl(id), iri),
                Target::Dynamic
                    if locals.contains(&at)
                        && n.kind() == Kind::Reference
                        && n.first_token()?.kind() == Kind::Name =>
                {
                    Identity::Parameter
                }
                _ => return None,
            };
            let lexical = if n.kind() == Kind::Reference && identity != Identity::Parameter {
                p.lexical(owner, first_part(n.first_token()?.text()), &n)
                    .ok()?
                    .map(decl)
            } else {
                None
            };
            f.targets.push((owner, map.site(at), identity, lexical));
        }
    }
    for u in &s.usages {
        if u.declaration || map.inside(u.site) {
            continue;
        }
        let mut defs = u
            .definitions
            .iter()
            .copied()
            .filter(|d| !map.inside(*d))
            .map(|d| map.site(d))
            .collect::<Vec<_>>();
        defs.sort();
        // Native opens have no navigation definition. Destructuring gives
        // them a token. Compare their actual native targets separately.
        if !defs.is_empty() {
            f.references.push((map.site(u.site), defs));
        }
    }
    f.references.sort();
    for (&at, iri) in &s.standard {
        if !map.inside(at) {
            f.native.push((map.site(at), iri.clone()));
        }
    }
    f.native.sort();
    let info = ebo_runtime::static_check::analyze_types(p);
    if !info.diagnostics.is_empty() || !info.deferred.is_empty() {
        return None;
    }
    for (id, sort) in info.bindings {
        if !map.inside(p.declaration(id)) {
            f.signatures.push((
                map.site(p.declaration(id)),
                p.signature(id),
                sort.into(),
                info.schemes.get(&id).cloned(),
            ));
        }
    }
    f.signatures.sort();
    Some(f)
}

/// Verify one rewrite against a second link from the same offline host.
/// The returned range covers just the ellipsis, leaving all trivia in place.
pub fn checked_edit(
    p: &Program,
    selection: TextRange,
    relink: impl FnOnce(Source) -> Option<Program>,
) -> Option<(TextRange, String)> {
    let before = Snapshot::read(p, 0);
    if before.openings.iter().any(|o| !o.ambiguous.is_empty()) {
        return None;
    }
    for (owner, m) in p.modules().iter().enumerate() {
        for (name, ids) in &m.opens {
            if ids.len() > 1 {
                p.lexical(owner, name, &m.root).ok()?;
            }
        }
    }
    let item = before
        .openings
        .iter()
        .filter(|o| o.range.contains_range(selection))
        .min_by_key(|o| o.range.len())?;
    if item.public || !item.exported.is_empty() || !item.overlapping.is_empty() {
        return None;
    }
    let used = item.used();
    if used.is_empty()
        || used.len() == item.members.len()
        || used.iter().any(|k| !ebo_syntax::is_name(k))
    {
        return None;
    }
    let node = p
        .module(item.owner)
        .nodes()
        .find(|n| n.kind() == Kind::Open && n.text_range() == item.range)?;
    let dots = node.first_token()?;
    if dots.kind() != Kind::Ellipsis || node.first_child()?.kind() != Kind::Reference {
        return None;
    }
    let replacement = format!(
        "{{ {} }} = ",
        used.into_iter().collect::<Vec<_>>().join(", ")
    );
    let span = dots.text_range();
    let mut entry = p.module(0).source.as_ref().clone();
    let mut text = entry.text().to_owned();
    text.replace_range(
        usize::from(span.start())..usize::from(span.end()),
        &replacement,
    );
    let new_span = TextRange::at(
        item.range.start(),
        item.range.len() - span.len() + TextSize::of(&replacement),
    );
    entry.set_text(text);
    let after = relink(entry.clone())?;
    if after.module(0).source.text() != entry.text() || p.modules().len() != after.modules().len() {
        return None;
    }
    for (a, b) in p.modules().iter().zip(after.modules()) {
        if a.parent.is_none() && a.source.location != entry.location && a.digest != b.digest {
            return None;
        }
    }
    let changed = Snapshot::read(&after, 0);
    let m = after.module(item.owner);
    for r in &item.references {
        let id = *m.locals.get(&r.member)?;
        let binding = after.binding(id);
        if binding.statement.kind() != Kind::Destructure
            || binding.statement.text_range() != new_span
            || p.declaration_target(r.binding).ok()? != after.declaration_target(id).ok()?
        {
            return None;
        }
    }
    let old = facts(p, &before, Map { edit: item.range })?;
    let new = facts(&after, &changed, Map { edit: new_span })?;
    (old == new).then_some((span, replacement))
}

impl Session {
    pub(super) fn import_action(&self, uri: &Uri, version: i32, selection: Range) -> Option<Value> {
        let doc = self.open.get(uri)?;
        if doc.version != version {
            return None;
        }
        let file = doc.analysis(uri);
        let start = file.offset(
            selection.start.line as usize,
            selection.start.character as usize,
        )?;
        let end = file.offset(
            selection.end.line as usize,
            selection.end.character as usize,
        )?;
        if end < start || !file.parse.diagnostics.is_empty() {
            return None;
        }
        let p = self
            .linked(
                Source::new(uri.as_str(), file.source()).with_tree(file.parse.clone()),
                true,
            )
            .ok()?;
        let (span, text) = checked_edit(&p, TextRange::new(start, end), |entry| {
            // Reverse dependencies read the entry through import_buffer.
            // Give those reads the candidate bytes too. Database clones
            // share immutable file snapshots until set_source replaces one.
            let mut preview = Session::default();
            for (address, original) in &self.open {
                let mut database = original.database.clone();
                if address == uri {
                    database.set_source(address.as_str(), entry.text());
                }
                preview.open.insert(
                    address.clone(),
                    Document {
                        version: original.version,
                        database,
                        insights: Vec::new(),
                    },
                );
            }
            preview.linked(entry, true).ok()
        })?;
        Some(
            json!({"title":"Select used standard library names","kind":"refactor.rewrite",
            "edit":{"documentChanges":[{"textDocument":{"uri":uri,"version":version},
            "edits":[{"range":range(file,span),"newText":text}]}]}}),
        )
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use lsp_server::Notification;

    fn open(address: &str, text: &str) -> Notification {
        Notification::new(
            "textDocument/didOpen".into(),
            json!({"textDocument":{"uri":address,"languageId":"ebo","version":2,"text":text}}),
        )
    }

    #[test]
    fn reverse_clients_see_the_candidate_without_changing_the_live_buffer() {
        let mut session = Session::default();
        let uri: Uri = "file:///library.ebo".parse().unwrap();
        let original = "...std::collections. pub size = count.";
        session.notification(open(uri.as_str(), original));
        session.notification(open(
            "file:///consumer.ebo",
            r#"lib = import("library.ebo"). pub result = lib::size([1])."#,
        ));
        let action = session.import_action(&uri, 2, Range::default()).unwrap();
        assert_eq!(
            action["edit"]["documentChanges"][0]["edits"][0]["newText"],
            "{ count } = "
        );
        assert_eq!(session.open[&uri].analysis(&uri).source(), original);
        assert_eq!(session.open[&uri].version, 2);
    }

    #[test]
    fn edits_require_the_current_version_and_open_dependencies() {
        let mut session = Session::default();
        let uri: Uri = "file:///main.ebo".parse().unwrap();
        session.notification(open(
            uri.as_str(),
            "...std::collections. m = import(\"dep.ebo\"). x = count([1]).",
        ));
        assert!(session.import_action(&uri, 2, Range::default()).is_none());
        session.notification(open("file:///dep.ebo", "pub value = 1."));
        assert!(session.import_action(&uri, 1, Range::default()).is_none());
        let action = session.import_action(&uri, 2, Range::default()).unwrap();
        assert_eq!(
            action["edit"]["documentChanges"][0]["textDocument"]["version"],
            2
        );
    }
}
