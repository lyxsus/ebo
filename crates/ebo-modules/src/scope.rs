//! Lexical identities for navigation. A name component gets a target only
//! when its binding is statically known. A vocabulary suffix is an RDF
//! identifier and never an editor reference to a same-spelled local.
mod members;
use crate::{
    BindingId, KindOfBinding, ModuleId, Program, Target, library, library::Doc,
    resources::literal_key,
};
use ebo_syntax::{Entry, Kind, Node, TextRange, TextSize, Token, find::has_parameter, parse};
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

pub(crate) fn parameter_of(scope: &Node, name: &str) -> Option<Token> {
    // Most scopes around a name don't have it, and this finds out quickly.
    if !has_parameter(scope, name) {
        return None;
    }
    match scope.kind() {
        Kind::Lambda => scope.first_token().filter(|t| t.text() == name),
        Kind::Definition => scope
            .children()
            .filter(|n| n.kind() == Kind::Parameters)
            .flat_map(|p| p.children())
            .filter_map(|p| p.first_token())
            .find(|t| t.text() == name),
        _ => None,
    }
}

/// Walk outwards in lexical order. An inner declaration can hide a
/// parameter of an enclosing function, including inside a captured block.
pub(crate) fn parameter(node: &Node, name: &str) -> Option<Token> {
    for scope in node.ancestors() {
        if let Some(token) = parameter_of(&scope, name) {
            return Some(token);
        }
        if scope.kind() == Kind::Block && super::resources::defines_local(&scope, name) {
            break;
        }
    }
    None
}

impl Program {
    pub fn declaration(&self, id: BindingId) -> Site {
        let b = self.binding(id);
        Site {
            module: self.root_module(b.owner),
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
            if matches!(
                self.binding(id).kind,
                KindOfBinding::Selective(_) | KindOfBinding::Member
            ) && let Some(aliases) = self.alias_targets(id)
            {
                todo.extend(aliases);
            } else if self.binding(id).kind == KindOfBinding::Member
                && self.binding(id).statement.kind() == Kind::Open
            {
                let b = self.binding(id);
                if let Some(src) = b.statement.first_child()
                    && let Ok(mut base) = self.resolve_expr(b.owner, &src)
                {
                    while let Target::Projection(inner, _) = base {
                        base = *inner;
                    }
                    if let Target::Module(m) = base {
                        todo.extend(self.module(m).declarations(b.key()))
                    }
                }
            } else {
                out.push(self.declaration(id));
            }
        }
        out
    }

    /// Places in a file that name a standard module or declaration, with what
    /// the library says about each.
    pub fn standard_uses(&self, module: ModuleId) -> Vec<(TextRange, &'static Doc)> {
        let mut out = Vec::new();
        for (owner, m) in self.modules().iter().enumerate() {
            if self.root_module(owner) != module {
                continue;
            }
            for node in m.nodes() {
                if node.kind() == Kind::Projection
                    && let Some(source) = node.first_child()
                    && let Ok(base) = self.resolve_expr(owner, &source)
                {
                    self.standard_projection(owner, &node, &base, &mut out);
                }
                // A predicate or class in explicit mode is RDF, not a call.
                if !matches!(node.kind(), Kind::Reference | Kind::Lookup | Kind::Select)
                    || (m.explicit() && crate::is_structural(&node))
                {
                    continue;
                }
                let token = if node.kind() == Kind::Select {
                    node.last_token()
                } else {
                    node.first_token()
                };
                if let Some(token) = token
                    && let Ok(target) = self.resolve_expr(owner, &node)
                    && let Some(entry) = library::of(&target)
                {
                    out.push((token.text_range(), entry));
                }
            }
        }
        out
    }

    fn standard_projection(
        &self,
        owner: ModuleId,
        node: &Node,
        target: &Target,
        out: &mut Vec<(TextRange, &'static Doc)>,
    ) {
        for item in node.children().filter(|c| c.kind() == Kind::ProjectionItem) {
            let Some(key) = item
                .children_with_tokens()
                .filter_map(|t| t.into_token())
                .filter(|t| matches!(t.kind(), Kind::Path | Kind::Name))
                .last()
            else {
                continue;
            };
            let mut base = target.clone();
            for part in key.text().split("::") {
                base = self.selection(owner, &item, &base, part).1;
            }
            if let Some(entry) = library::of(&base) {
                out.push((key.text_range(), entry));
            }
            if let Some(nested) = item.first_child() {
                self.standard_projection(owner, &nested, &base, out)
            }
        }
    }

    fn token_site(&self, owner: ModuleId, token: &Token) -> Site {
        Site {
            module: self.root_module(owner),
            range: token.text_range(),
        }
    }

    fn projection_sites(
        &self,
        owner: ModuleId,
        node: &Node,
        target: &Target,
        out: &mut Vec<Usage>,
    ) {
        for item in node.children().filter(|c| c.kind() == Kind::ProjectionItem) {
            let Some(key) = item
                .children_with_tokens()
                .filter_map(|t| t.into_token())
                .filter(|t| matches!(t.kind(), Kind::Path | Kind::Name))
                .last()
            else {
                continue;
            };
            let mut base = target.clone();
            let mut start = key.text_range().start();
            for part in key.text().split("::") {
                let (definitions, next) = self.selection(owner, &item, &base, part);
                let range = TextRange::at(start, TextSize::of(part));
                if !definitions.is_empty() {
                    out.push(Usage {
                        site: Site {
                            module: self.root_module(owner),
                            range,
                        },
                        definitions,
                        declaration: false,
                    })
                }
                start = range.end() + TextSize::from(2);
                base = next;
            }
            if let Some(nested) = item.first_child() {
                self.projection_sites(owner, &nested, &base, out)
            }
        }
    }

    pub fn usages(&self) -> Vec<Usage> {
        let mut out = Vec::new();
        for (id, binding) in self.bindings() {
            if binding.statement.kind() == Kind::Open {
                continue;
            }
            out.push(Usage {
                site: self.declaration(id),
                definitions: self.definitions(&[id]),
                declaration: true,
            });
        }
        for (owner, m) in self.modules().iter().enumerate() {
            let module = self.root_module(owner);
            for node in m.nodes() {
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
                if node.kind() == Kind::NamedArgument
                    && node
                        .parent()
                        .is_some_and(|p| matches!(p.kind(), Kind::Tuple | Kind::Record))
                    || node.kind() == Kind::ShapeField
                {
                    let site = self.token_site(owner, &node.first_token().unwrap());
                    out.push(Usage {
                        site,
                        definitions: vec![site],
                        declaration: true,
                    });
                }
                if node.kind() == Kind::Expose {
                    for key in ebo_syntax::labels(&node) {
                        if let Ok(Some(id)) = self.lexical(owner, key.text(), &node) {
                            out.push(Usage {
                                site: self.token_site(owner, &key),
                                definitions: self.definitions(&[id]),
                                declaration: false,
                            });
                        }
                    }
                }
                if node.kind() == Kind::Projection
                    && let Some(source) = node.first_child()
                    && let Ok(base) = self.resolve_expr(owner, &source)
                {
                    self.projection_sites(owner, &node, &base, &mut out);
                }
                if node.kind() == Kind::Import
                    && let Some(id) = m.imports.get(&node.text_range())
                    && let Some(file) = node
                        .descendants_with_tokens()
                        .filter_map(|e| e.into_token())
                        .find(|t| t.kind() == Kind::StringLit)
                {
                    out.push(Usage {
                        site: self.token_site(owner, &file),
                        definitions: vec![Site {
                            module: *id,
                            range: TextRange::default(),
                        }],
                        declaration: false,
                    });
                }
                if !matches!(node.kind(), Kind::Reference | Kind::Lookup | Kind::Select) {
                    continue;
                }
                let t = if node.kind() == Kind::Select {
                    node.last_token().unwrap()
                } else {
                    node.first_token().unwrap()
                };
                if node.kind() != Kind::Select
                    && !matches!(t.kind(), Kind::Name | Kind::Path | Kind::Capture)
                {
                    continue;
                }
                // An RDF predicate/class/value in explicit mode is independent
                // of same-spelled locals. A qualified prefix can still be a binding.
                let structural = m.explicit() && crate::is_structural(&node);
                if structural && t.kind() == Kind::Name {
                    continue;
                }
                if node.parent().is_some_and(|p| {
                    p.kind() == Kind::ShapeField && p.first_child().as_ref() == Some(&node)
                }) {
                    continue;
                }
                let suffix = node.kind() == Kind::Select;
                let mut previous = if suffix {
                    self.resolve_expr(owner, &node.first_child().unwrap())
                        .unwrap_or(Target::Dynamic)
                } else {
                    Target::Dynamic
                };
                let text = if suffix && t.kind() != Kind::Path {
                    ""
                } else {
                    t.text().trim_start_matches('$')
                };
                let mut start = t.text_range().end() - TextSize::of(text);
                let mut prefix = String::new();
                let mut resource_path = false;
                for (index, part) in text.split("::").enumerate() {
                    let site = Site {
                        module,
                        range: TextRange::at(start, TextSize::of(part)),
                    };
                    start = site.range.end() + TextSize::from(2);
                    if part.is_empty() {
                        if suffix { continue } else { break }
                    }
                    if !prefix.is_empty() {
                        prefix.push_str("::")
                    }
                    prefix.push_str(part);
                    let definitions = if index == 0 && !suffix {
                        if let Some(p) = parameter(&node, part) {
                            out.push(Usage {
                                site,
                                definitions: vec![self.token_site(owner, &p)],
                                declaration: false,
                            });
                            break;
                        }
                        let ids: Vec<_> = self
                            .lexical(owner, part, &node)
                            .ok()
                            .flatten()
                            .into_iter()
                            .collect();
                        previous = self
                            .resolve_name(owner, part, &node)
                            .unwrap_or(Target::Dynamic);
                        resource_path = matches!(previous, Target::Resources(..));
                        self.definitions(&ids)
                    } else if resource_path && let Some(&id) = m.resources.get(&prefix) {
                        previous = Target::Module(id);
                        resource_path = false;
                        vec![Site {
                            module: id,
                            range: TextRange::default(),
                        }]
                    } else {
                        let (sites, target) = self.selection(owner, &node, &previous, part);
                        previous = if !suffix && matches!(previous, Target::Resources(..)) {
                            self.resolve_name(owner, &prefix, &node).unwrap_or(target)
                        } else {
                            target
                        };
                        sites
                    };
                    if !definitions.is_empty() {
                        out.push(Usage {
                            site,
                            definitions,
                            declaration: false,
                        })
                    }
                }
                if matches!(node.kind(), Kind::Lookup | Kind::Select)
                    && let Some(key) = node.children().nth(usize::from(suffix))
                    && let Some(name) = literal_key(&key)
                {
                    let definitions = if let Target::Resources(m, root) = &previous
                        && let Some(module) = self.module(*m).literal_resource(root, &name)
                    {
                        vec![Site {
                            module,
                            range: Default::default(),
                        }]
                    } else {
                        self.selection(owner, &node, &previous, &name).0
                    };
                    if !definitions.is_empty() {
                        out.push(Usage {
                            site: Site {
                                module,
                                range: key.text_range(),
                            },
                            definitions,
                            declaration: false,
                        })
                    }
                }
            }
        }
        out
    }

    /// Completion at the innermost lexical scope. Only public members of a
    /// namespace and selected labels of a projection are visible externally.
    /// The names that `completions` offers, without their descriptions.
    /// Describing them parses the library, which the parser cannot do while
    /// one of its own names is being reported as unknown: it would wait for
    /// itself.
    pub(crate) fn visible_names(&self, mut module: ModuleId, offset: TextSize) -> BTreeSet<String> {
        while let Some((_, child)) = self
            .module(module)
            .blocks
            .iter()
            .find(|(r, _)| r.contains_inclusive(offset))
        {
            module = *child;
        }
        let m = self.module(module);
        let mut visible = BTreeSet::new();
        let mut current = Some(module);
        while let Some(id) = current {
            let scope = self.module(id);
            visible.extend(scope.locals.keys().cloned());
            visible.extend(scope.opens.keys().cloned());
            current = scope.parent;
        }
        if m.explicit() {
            visible.extend(["std", "src", "project", "packages", "host", "self"].map(String::from));
        }
        let site = m
            .root
            .descendants()
            .filter(|n| n.text_range().contains_inclusive(offset))
            .last()
            .unwrap_or_else(|| m.root.clone());
        let bound = site.ancestors().flat_map(|n| parameters(&n));
        visible.extend(bound.map(|token| token.text().into()));
        visible
    }

    pub fn completions(
        &self,
        mut module: ModuleId,
        offset: TextSize,
        qualifier: Option<&str>,
    ) -> BTreeMap<String, String> {
        while let Some((_, child)) = self
            .module(module)
            .blocks
            .iter()
            .find(|(r, _)| r.contains_inclusive(offset))
        {
            module = *child;
        }
        let m = self.module(module);
        let scopes = m
            .root
            .descendants()
            .filter(|n| n.text_range().contains_inclusive(offset))
            .collect::<Vec<_>>();
        let site = scopes.last().unwrap_or(&m.root);
        let mut visible = BTreeMap::new();
        if let Some(path) = qualifier {
            // For a postfix selector the editor trims the incomplete suffix.
            // Resolve the actual receiver, including literal filenames and projections.
            if path.is_empty() {
                if let Some(receiver) = scopes.iter().find(|n| {
                    n.text_range().end() == offset
                        && matches!(
                            n.kind(),
                            Kind::Lookup
                                | Kind::Select
                                | Kind::Projection
                                | Kind::Group
                                | Kind::Block
                                | Kind::Record
                                | Kind::Call
                        )
                }) && let Ok(target) = self.resolve_expr(module, receiver)
                {
                    return self.member_hints(module, receiver, &target);
                }
                return visible;
            }
            let mut parts = path.split("::");
            let name = parts.next().unwrap();
            if parameter(site, name).is_some() {
                return visible;
            }
            let mut target = if crate::resources::root_name(name) && m.explicit() {
                Target::Resources(module, name.into())
            } else {
                self.resolve_name(module, name, site)
                    .unwrap_or(Target::Dynamic)
            };
            let mut prefix = name.to_string();
            for part in parts {
                prefix.push_str("::");
                prefix.push_str(part);
                if matches!(target, Target::Resources(..)) {
                    target = self
                        .resolve_name(module, &prefix, site)
                        .unwrap_or(Target::Dynamic);
                } else {
                    target = self.selection(module, site, &target, part).1;
                }
            }
            return self.member_hints(module, site, &target);
        }
        let mut current = Some(module);
        while let Some(id) = current {
            let scope = self.module(id);
            for (name, &b) in &scope.locals {
                visible
                    .entry(name.clone())
                    .or_insert_with(|| self.signature(b));
            }
            for (name, ids) in &scope.opens {
                visible.entry(name.clone()).or_insert_with(|| {
                    if let Ok(target) = self.resolve_name(module, name, site)
                        && let Some(signature) =
                            library::of(&target).and_then(|d| d.signature.clone())
                    {
                        return signature;
                    }
                    if let Ok(Some(id)) = self.lexical(module, name, site) {
                        let origins = self.definitions(&[id]);
                        return origins
                            .first()
                            .and_then(|s| self.detail(*s))
                            .unwrap_or_else(|| self.signature(id));
                    }
                    format!(
                        "ambiguous · {} declarations. Qualify or bind explicitly",
                        ids.len()
                    )
                });
            }
            current = scope.parent;
        }
        if m.explicit() {
            for root in ["std", "src", "project", "packages", "host", "self"] {
                visible
                    .entry(root.into())
                    .or_insert_with(|| "namespace root".to_string());
            }
        }
        for token in site.ancestors().flat_map(|n| parameters(&n)) {
            visible.insert(token.text().into(), "parameter".into());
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
            return Err("expected one unqualified Ebo binding name".into());
        }
        let source = self.module(target.module);
        let old = &source.source.text[target.range];
        if old.is_empty() {
            return Err("a module path must be renamed in its package".into());
        }
        if let Some(parent) = source
            .root
            .token_at_offset(target.range.start())
            .right_biased()
            .and_then(|t| t.parent())
            && parent
                .ancestors()
                .take(2)
                .any(|n| matches!(n.kind(), Kind::ShapeField | Kind::NamedArgument))
        {
            return Err("structural field names participate in data contracts. Rename the schema explicitly".into());
        }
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
            if &self.module(u.site.module).source.text[u.site.range] != old {
                return Err("a literal selector or alias requires an explicit edit".into());
            }
            if u.definitions.len() != 1 {
                return Err("ambiguous reference has several definitions".into());
            }
            if !edits.contains(&u.site) {
                edits.push(u.site);
            }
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
                        && n.first_child()
                            .is_some_and(|key| literal_key(&key).is_none())
                        || n.kind() == Kind::Select
                            && n.children()
                                .nth(1)
                                .is_some_and(|key| literal_key(&key).is_none())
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
                                && !usages.iter().any(|u| {
                                    u.site
                                        == Site {
                                            module: self.root_module(i),
                                            range,
                                        }
                                })
                                && !module
                                    .vocabularies
                                    .get(ebo_syntax::first_part(t.text()))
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
