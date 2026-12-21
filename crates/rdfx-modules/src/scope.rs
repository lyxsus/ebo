//! Lexical identities for navigation. A name component gets a target only
//! when its binding is statically known. A vocabulary suffix is an RDF
//! identifier and never an editor reference to a same-spelled local.
use crate::{BindingId, KindOfBinding, ModuleId, Program};
use rdfx_syntax::{Entry, Kind, Node, TextRange, TextSize, Token, parse};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Hash)]
pub struct Site {
    pub module: ModuleId,
    pub range: TextRange,
}

#[derive(Clone, Debug)]
pub struct Usage {
    pub site: Site,
    pub definitions: Vec<Site>,
    pub declaration: bool,
}

fn parameters(scope: &Node) -> Vec<Token> {
    match scope.kind() {
        Kind::Lambda => vec![scope.first_token().unwrap()],
        Kind::Definition => scope
            .children()
            .filter(|n| n.kind() == Kind::Parameters)
            .flat_map(|p| p.children())
            .map(|p| p.first_token().unwrap())
            .collect(),
        _ => vec![],
    }
}

fn parameter(node: &Node, name: &str) -> Option<Token> {
    node.ancestors()
        .flat_map(|scope| parameters(&scope))
        .find(|token| token.text() == name)
}

impl Program {
    pub fn declaration(&self, id: BindingId) -> Site {
        let b = self.binding(id);
        Site {
            module: b.owner,
            range: b.name.text_range(),
        }
    }

    fn definitions(&self, ids: &[BindingId]) -> Vec<Site> {
        let mut todo = ids.to_vec();
        let mut seen = BTreeSet::new();
        let mut out = Vec::new();
        while let Some(id) = todo.pop() {
            if !seen.insert(id) {
                continue;
            }
            if matches!(self.binding(id).kind, KindOfBinding::Selective(_)) {
                todo.extend(self.alias_targets(id).unwrap_or_default());
            } else {
                out.push(self.declaration(id));
            }
        }
        out
    }

    pub fn usages(&self) -> Vec<Usage> {
        let mut out = Vec::new();
        for (id, _) in self.bindings() {
            out.push(Usage {
                site: self.declaration(id),
                definitions: self.definitions(&[id]),
                declaration: true,
            });
        }
        for (module, m) in self.modules().iter().enumerate() {
            for node in m.parse.root().descendants() {
                for token in parameters(&node) {
                    let site = Site {
                        module,
                        range: token.text_range(),
                    };
                    out.push(Usage {
                        site,
                        definitions: vec![site],
                        declaration: true,
                    });
                }
                if node.kind() == Kind::Pattern {
                    // A signature variable names a local slot. Equal names in
                    // other patterns only join at a composition boundary.
                    let mut slots = BTreeMap::new();
                    for t in node
                        .descendants_with_tokens()
                        .filter_map(|v| v.into_token())
                        .filter(|t| {
                            t.kind() == Kind::Var
                                && t.parent()
                                    .unwrap()
                                    .ancestors()
                                    .find(|n| n.kind() == Kind::Pattern)
                                    .as_ref()
                                    == Some(&node)
                        })
                    {
                        let site = Site {
                            module,
                            range: t.text_range(),
                        };
                        let def = *slots.entry(t.text().to_owned()).or_insert(site);
                        out.push(Usage {
                            site,
                            definitions: vec![def],
                            declaration: site == def,
                        });
                    }
                }
                if !matches!(node.kind(), Kind::Reference | Kind::Lookup) {
                    continue;
                }
                let t = node.first_token().unwrap();
                if !matches!(t.kind(), Kind::Name | Kind::Path | Kind::Capture) {
                    continue;
                }
                let text = t.text().trim_start_matches('$');
                let mut start = t.text_range().end() - TextSize::of(text);
                let mut previous = None;
                for (position, part) in text.split("::").enumerate() {
                    if part.is_empty() {
                        break;
                    }
                    let site = Site {
                        module,
                        range: TextRange::at(start, TextSize::of(part)),
                    };
                    start = site.range.end() + TextSize::from(2);
                    let ids = if position == 0 {
                        if let Some(p) = parameter(&node, part) {
                            out.push(Usage {
                                site,
                                definitions: vec![Site {
                                    module,
                                    range: p.text_range(),
                                }],
                                declaration: false,
                            });
                            break;
                        }
                        let Some(&binding) = m.locals.get(part) else {
                            break;
                        };
                        vec![binding]
                    } else {
                        let Some(parent) = previous else { break };
                        self.module(parent).declarations(part).collect()
                    };
                    if ids.is_empty() {
                        break;
                    }
                    out.push(Usage {
                        site,
                        definitions: self.definitions(&ids),
                        declaration: false,
                    });
                    previous = if ids.len() == 1 {
                        self.static_module(ids[0])
                    } else {
                        None
                    };
                }
            }
        }
        out
    }

    /// Completion in a scope, optionally restricted to the exports selected
    /// by a static module path. No member names are minted for vocabularies.
    pub fn completions(
        &self,
        module: ModuleId,
        offset: TextSize,
        qualifier: Option<&str>,
    ) -> BTreeMap<String, String> {
        let m = self.module(module);
        let mut visible = BTreeMap::new();
        let root = m.parse.root();
        let scopes: Vec<_> = root
            .descendants()
            .filter(|n| n.text_range().contains_inclusive(offset))
            .collect();
        if let Some(path) = qualifier {
            let mut parts = path.split("::");
            let base = parts.next().unwrap();
            if scopes.iter().flat_map(parameters).any(|t| t.text() == base) {
                return visible;
            }
            let mut selected = m.locals.get(base).and_then(|&id| self.static_module(id));
            for part in parts {
                let Some(parent) = selected else {
                    return visible;
                };
                let ids: Vec<_> = self.module(parent).declarations(part).collect();
                selected = if ids.len() == 1 {
                    self.static_module(ids[0])
                } else {
                    None
                };
            }
            if let Some(dep) = selected {
                for name in self.module(dep).exports() {
                    let detail = self
                        .module(dep)
                        .declarations(name)
                        .map(|id| self.signature(id))
                        .collect::<Vec<_>>()
                        .join(" | ");
                    visible.insert(name.into(), detail);
                }
            }
        } else {
            for (name, &id) in &m.locals {
                visible.insert(name.clone(), self.signature(id));
            }
            for token in scopes.iter().flat_map(parameters) {
                visible.insert(token.text().into(), "parameter".into());
            }
        }
        visible
    }

    /// Rename only statically tracked identities, in every linked source.
    /// Decline a change if the target is a public join key or a dynamic use
    /// could escape the edit. Explicitly qualified RDF suffixes stay untouched.
    pub fn rename(&self, usages: &[Usage], target: Site, new: &str) -> Result<Vec<Site>, String> {
        let parsed = parse(new, Entry::Expression);
        let root = parsed.root();
        if !parsed.diagnostics.is_empty()
            || !root
                .first_token()
                .is_some_and(|t| t.kind() == Kind::Name && t.text() == new)
        {
            return Err("expected one unqualified RDFx binding name".into());
        }
        let source = self.module(target.module);
        let old = &source.source.text[target.range];
        if old.starts_with('?') {
            return Err(
                "logical slots may participate in implicit joins. Rename their schema explicitly"
                    .into(),
            );
        }
        let global = self
            .bindings()
            .any(|(id, _)| self.declaration(id) == target);
        let mut edits = Vec::new();
        for u in usages.iter().filter(|u| u.definitions.contains(&target)) {
            if u.definitions.len() != 1 {
                return Err("ambiguous reference has several definitions".into());
            }
            edits.push(u.site);
        }
        if edits.is_empty() {
            return Err("expected a lexical binding".into());
        }
        for (i, module) in self.modules().iter().enumerate() {
            let root = module.parse.root();
            if global {
                if module
                    .declarations(old)
                    .any(|b| self.declaration(b) == target)
                    && new != old
                    && module.declarations(new).next().is_some()
                {
                    return Err(format!("{new} is already exported here"));
                }
                for n in root.descendants() {
                    if n.kind() == Kind::Lookup
                        || (n.kind() == Kind::Call
                            && matches!(
                                n.first_token().unwrap().text(),
                                "moduleOf" | "mergeExports" | "candidates"
                            ))
                        || (n.kind() == Kind::Call
                            && n.first_token().unwrap().text() == "reexport"
                            && n.children().count() == 3)
                    {
                        return Err(
                            "computed or string-based lookup prevents a safe export rename".into(),
                        );
                    }
                    if n.kind() == Kind::Reference && n.first_token().unwrap().kind() == Kind::Path
                    {
                        let t = n.first_token().unwrap();
                        let mut offset = t.text_range().start();
                        for (j, name) in t.text().split("::").enumerate() {
                            let range = TextRange::at(offset, TextSize::of(name));
                            if j > 0
                                && name == old
                                && !t.text().starts_with("::")
                                && !usages.iter().any(|u| u.site == Site { module: i, range })
                                && !module
                                    .vocabularies
                                    .get(t.text().split("::").next().unwrap())
                                    .is_some()
                            {
                                return Err("a namespace parameter may select this export".into());
                            }
                            offset = range.end() + TextSize::from(2);
                        }
                    }
                }
            }
            if !edits.iter().any(|e| e.module == i) {
                continue;
            }
            let scope = if global {
                root
            } else {
                root.descendants()
                    .filter(|n| {
                        n.text_range().contains_range(target.range)
                            && matches!(n.kind(), Kind::Definition | Kind::Lambda)
                    })
                    .last()
                    .ok_or("missing lexical scope")?
            };
            // A bare RDF name would become a captured lexical name. Prefix
            // selection is safe because its suffix is not a lexical reference.
            if new != old
                && scope
                    .descendants_with_tokens()
                    .filter_map(|e| e.into_token())
                    .any(|t| {
                        matches!(t.kind(), Kind::Name | Kind::Capture | Kind::Path)
                            && t.text().trim_start_matches('$').split("::").next() == Some(new)
                    })
            {
                return Err(format!(
                    "{new} would shadow a lexical name or change RDF identity"
                ));
            }
        }
        Ok(edits)
    }
}
