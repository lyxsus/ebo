//! Name resolution is structural. It can follow a module, projection, re-export
//! or alias without evaluating a function, constructing data or asking the host.
use crate::{
    Binding, BindingId, KindOfBinding as K, ModuleId, Program, Result,
    exports::shadowed,
    resources::{literal_key, root_name},
    standard::{self, Native},
};
use ebo_syntax::{Kind, Node, is_public, labels};
use std::{
    cell::RefCell,
    collections::{BTreeSet, HashMap, HashSet},
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    Declaration(BindingId),
    Standard(Native),
    Module(ModuleId),
    Resources(ModuleId, String),
    Projection(Box<Target>, BTreeSet<String>),
    Record(ModuleId, Node),
    Field(ModuleId, Node),
    Vocabulary(BindingId),
    Term(BindingId, String),
    Dynamic,
}

/// What names of modules stand for in a linked program. Lowering and checking
/// ask for the same few names thousands of times.
#[derive(Default)]
pub(crate) struct Known {
    paths: RefCell<HashMap<String, Vec<(ModuleId, Target)>>>,
    /// The choice among several declarations that are the same.
    unique: RefCell<HashMap<String, Vec<(ModuleId, BindingId)>>>,
}

fn known<T: Clone>(
    answers: &RefCell<HashMap<String, Vec<(ModuleId, T)>>>,
    module: ModuleId,
    name: &str,
) -> Option<T> {
    let answers = answers.borrow();
    let (_, answer) = answers.get(name)?.iter().find(|(m, _)| *m == module)?;
    Some(answer.clone())
}

fn learn<T>(
    answers: &RefCell<HashMap<String, Vec<(ModuleId, T)>>>,
    module: ModuleId,
    name: &str,
    answer: T,
) {
    let mut answers = answers.borrow_mut();
    let answers = answers.entry(name.to_owned()).or_default();
    answers.push((module, answer));
}

impl Program {
    pub fn root_module(&self, mut module: ModuleId) -> ModuleId {
        while let Some(parent) = self.module(module).parent {
            module = parent;
        }
        module
    }

    /// A unique lexical binding can be absent, shadowed by a parameter or
    /// ambiguous. Never use import order to decide the last case.
    pub fn lexical(&self, owner: ModuleId, name: &str, site: &Node) -> Result<Option<BindingId>> {
        self.lexical_at(owner, name, site, 0)
    }
    fn lexical_at(
        &self,
        owner: ModuleId,
        name: &str,
        site: &Node,
        depth: usize,
    ) -> Result<Option<BindingId>> {
        if depth > 80 {
            return Err(self.error(owner, site, "M005", "cyclic scope lookup"));
        }
        let mut at = Some(owner);
        while let Some(id) = at {
            let m = self.module(id);
            if let Some(&id) = m.locals.get(name) {
                return Ok(Some(id));
            }
            if let Some(ids) = m.opens.get(name) {
                let cache = self.known.as_ref().filter(|_| ids.len() > 1);
                if let Some(id) = cache.and_then(|c| known(&c.unique, id, name)) {
                    return Ok(Some(id));
                }
                let found = self.unique_id(owner, site, name, ids, depth + 1)?;
                if let Some(cache) = cache {
                    learn(&cache.unique, id, name, found);
                }
                return Ok(Some(found));
            }
            at = m.parent;
        }
        Ok(None)
    }

    /// Whether several opened modules give this name, so that a lookup can
    /// fail. Few names are, and the test is much cheaper than a lookup.
    pub(crate) fn contested(&self, owner: ModuleId, name: &str) -> bool {
        let mut at = Some(owner);
        while let Some(id) = at {
            let m = self.module(id);
            if m.locals.contains_key(name) {
                return false;
            }
            if let Some(ids) = m.opens.get(name) {
                return ids.len() > 1;
            }
            at = m.parent;
        }
        false
    }

    fn unique_id(
        &self,
        owner: ModuleId,
        site: &Node,
        name: &str,
        ids: &BTreeSet<BindingId>,
        depth: usize,
    ) -> Result<BindingId> {
        let id = *ids.first().expect("nonempty declarations");
        if ids.len() == 1 {
            return Ok(id);
        }
        let mut variants = Vec::new();
        for &choice in ids {
            let leaves = self.terminals(choice);
            for leaf in leaves {
                let mut target = self.target_of(leaf, depth + 1)?;
                if target == Target::Dynamic {
                    target = Target::Declaration(leaf)
                }
                if !variants.contains(&target) {
                    variants.push(target);
                }
            }
        }
        if variants.len() == 1 {
            return Ok(id);
        }
        let mut e = self.error(
            owner,
            site,
            if variants.is_empty() { "M005" } else { "M004" },
            format!(
                "{} export {name}",
                if variants.is_empty() {
                    "ungrounded"
                } else {
                    "ambiguous"
                }
            ),
        );
        let mut origins = BTreeSet::new();
        for &choice in ids {
            origins.insert(self.site(choice));
            for leaf in self.terminals(choice) {
                origins.insert(self.site(leaf));
            }
        }
        e.notes.extend(origins);
        e.notes
            .push("qualify the name or select one declaration explicitly".into());
        Err(e)
    }

    pub fn public_id(
        &self,
        module: ModuleId,
        name: &str,
        owner: ModuleId,
        site: &Node,
    ) -> Result<Option<BindingId>> {
        self.module(module)
            .exports
            .get(name)
            .map(|ids| self.unique_id(owner, site, name, ids, 0))
            .transpose()
    }

    pub fn resolve_name(&self, owner: ModuleId, path: &str, site: &Node) -> Result<Target> {
        self.path_target(owner, path, site, 0)
    }

    pub fn resolve_expr(&self, owner: ModuleId, node: &Node) -> Result<Target> {
        self.expr_target(owner, node, 0)
    }

    pub fn native(&self, owner: ModuleId, node: &Node) -> Option<String> {
        match self.resolve_expr(owner, node).ok()? {
            Target::Standard(Native::Declaration(name)) => Some(*name),
            _ => None,
        }
    }

    fn path_target(
        &self,
        owner: ModuleId,
        path: &str,
        site: &Node,
        depth: usize,
    ) -> Result<Target> {
        let name = ebo_syntax::first_part(path);
        if name.is_empty() || shadowed(site, name) {
            return Ok(Target::Dynamic);
        }
        // What `project` stands for depends on where it is.
        let cache = self.known.as_ref().filter(|_| name != "project");
        if let Some(target) = cache.and_then(|c| known(&c.paths, owner, path)) {
            return Ok(target);
        }
        let target = self.module_target(owner, path, site, depth)?;
        if let Some(cache) = cache {
            learn(&cache.paths, owner, path, target.clone());
        }
        Ok(target)
    }

    /// The same for a name that no parameter hides.
    fn module_target(
        &self,
        owner: ModuleId,
        path: &str,
        site: &Node,
        depth: usize,
    ) -> Result<Target> {
        let m = self.module(owner);
        let mut parts = path.split("::");
        let name = parts.next().unwrap();
        let sealed = m.explicit()
            && (matches!(name, "std" | "host" | "self" | "packages" | "src")
                || (name == "project"
                    && (path.contains("::")
                        || site
                            .first_token()
                            .is_some_and(|t| t.text().starts_with("project::"))
                        || site.kind() == Kind::Lookup
                        || matches!(
                            site.parent().map(|p| p.kind()),
                            Some(Kind::Destructure | Kind::Projection)
                        ))));
        let mut base = if !sealed && let Some(id) = self.lexical_at(owner, name, site, depth)? {
            self.target_of(id, depth + 1)?
        } else if matches!(name, "std" | "host") {
            Target::Standard(Native::Namespace(Box::new(name.into())))
        } else if name == "self" && m.explicit() {
            let mut scope = owner;
            while !self.module(scope).is_resource() {
                scope = self.module(scope).parent.unwrap();
            }
            Target::Module(scope)
        } else if root_name(name)
            && (sealed
                || path.contains("::")
                || name != "project"
                || site.kind() != Kind::Reference
                || site.parent().is_none_or(|p| p.kind() != Kind::Call))
        {
            if let Some((prefix, &target)) = m
                .resources
                .iter()
                .filter(|(key, _)| {
                    path == **key
                        || path
                            .strip_prefix(key.as_str())
                            .is_some_and(|s| s.starts_with("::"))
                })
                .max_by_key(|(key, _)| key.len())
            {
                parts = path[prefix.len()..].trim_start_matches("::").split("::");
                if prefix == path {
                    return Ok(Target::Module(target));
                }
                Target::Module(target)
            } else {
                Target::Resources(owner, name.into())
            }
        } else if !m.explicit() && standard::is_builtin(name) {
            Target::Standard(Native::Declaration(Box::new(name.into())))
        } else {
            return Ok(Target::Dynamic);
        };
        for key in parts {
            base = self.select_target(owner, site, base, key, depth + 1)?;
        }
        Ok(base)
    }

    /// The declaration reached through transparent aliases and re-exports.
    /// A computed definition is opaque even when it returns a known value.
    pub fn declaration_target(&self, id: BindingId) -> Result<Target> {
        self.target_of(id, 0)
    }

    fn target_of(&self, id: BindingId, depth: usize) -> Result<Target> {
        let b = self.binding(id);
        let owner = b.owner;
        if depth > 80 {
            return Err(self.error(
                owner,
                &b.statement,
                "M005",
                format!("cyclic or over-deep alias {}", b.key()),
            ));
        }
        if self.alias_targets(id).is_some() {
            let leaves = self.terminals(id);
            if leaves.len() == 1 {
                return self.target_of(*leaves.first().unwrap(), depth + 1);
            }
            if leaves.is_empty() {
                return Err(self.error(
                    owner,
                    &b.statement,
                    "M005",
                    format!("ungrounded alias {}", b.key()),
                ));
            }
            if self.module(owner).explicit() {
                let unique = self.unique_id(owner, &b.statement, b.key(), &leaves, depth + 1)?;
                return self.target_of(unique, depth + 1);
            }
            return Ok(Target::Dynamic);
        }
        let target = match b.kind {
            K::Module(m) => Target::Module(m),
            K::Rdf => {
                let m = self.module(owner);
                let iri = m
                    .vocabularies
                    .resolve(&b.statement)
                    .map_err(|d| m.source.diagnostic(d))?
                    .value;
                Target::Term(self.terms[&iri], iri.as_str().to_owned())
            }
            K::Vocabulary => Target::Vocabulary(id),
            K::Member => {
                let source = b.statement.first_child().unwrap();
                let ns = self.expr_target(owner, &source, depth + 1)?;
                self.select_target(owner, &b.statement, ns, b.key(), depth + 1)?
            }
            K::Value
                if b.annotation().is_none()
                    || b.body().is_some_and(|n| n.kind() == Kind::Record) =>
            {
                self.expr_target(owner, &b.body().unwrap(), depth + 1)?
            }
            _ => Target::Dynamic,
        };
        Ok(if target == Target::Dynamic {
            Target::Declaration(id)
        } else {
            target
        })
    }

    fn expr_target(&self, owner: ModuleId, node: &Node, depth: usize) -> Result<Target> {
        if depth > 80 {
            return Err(self.error(
                owner,
                node,
                "M005",
                "cyclic or over-deep namespace expression",
            ));
        }
        let m = self.module(owner);
        Ok(match node.kind() {
            Kind::Group => self.expr_target(owner, &node.first_child().unwrap(), depth + 1)?,
            Kind::Reference => {
                self.path_target(owner, node.first_token().unwrap().text(), node, depth + 1)?
            }
            Kind::Call if node.children().count() == 2 => {
                let mut parts = node.children();
                let head = parts.next().unwrap();
                if matches!(head.kind(), Kind::Reference | Kind::Lookup | Kind::Select)
                    && let Target::Standard(Native::Declaration(op)) =
                        self.expr_target(owner, &head, depth + 1)?
                    && op.as_str() == "exports"
                {
                    let ns = self.expr_target(owner, &parts.next().unwrap(), depth + 1)?;
                    match ns {
                        Target::Module(_)
                        | Target::Projection(..)
                        | Target::Standard(Native::Namespace(_)) => ns,
                        _ => Target::Dynamic,
                    }
                } else {
                    Target::Dynamic
                }
            }
            Kind::Import => m
                .imports
                .get(&node.text_range())
                .copied()
                .map(Target::Module)
                .unwrap_or(Target::Dynamic),
            Kind::Lookup | Kind::Select => {
                let mut kids = node.children();
                let mut base = if node.kind() == Kind::Lookup {
                    self.path_target(owner, node.first_token().unwrap().text(), node, depth + 1)?
                } else {
                    self.expr_target(owner, &kids.next().unwrap(), depth + 1)?
                };
                if let Some(key) = kids.next() {
                    let Some(key) = literal_key(&key) else {
                        return Ok(Target::Dynamic);
                    };
                    if let Target::Resources(m, root) = &base
                        && let Some(id) = self.module(*m).literal_resource(root, &key)
                    {
                        Target::Module(id)
                    } else {
                        self.select_target(owner, node, base, &key, depth + 1)?
                    }
                } else {
                    let token = node.last_token().unwrap();
                    for name in token.text().split("::").skip(1) {
                        base = self.select_target(owner, node, base, name, depth + 1)?;
                    }
                    base
                }
            }
            Kind::Projection => {
                let src = self.expr_target(owner, &node.first_child().unwrap(), depth + 1)?;
                Target::Projection(
                    Box::new(src),
                    labels(node).map(|t| t.text().into()).collect(),
                )
            }
            Kind::Block => m
                .blocks
                .get(&node.text_range())
                .copied()
                .filter(|&child| {
                    !self
                        .module(child)
                        .statements
                        .iter()
                        .any(|n| n.kind() == Kind::ResultExpr)
                })
                .map(Target::Module)
                .unwrap_or(Target::Dynamic),
            Kind::Record | Kind::Tuple
                if node
                    .children()
                    .any(|n| matches!(n.kind(), Kind::NamedArgument | Kind::Spread)) =>
            {
                Target::Record(owner, node.clone())
            }
            _ => Target::Dynamic,
        })
    }

    pub fn member_target(
        &self,
        owner: ModuleId,
        site: &Node,
        base: Target,
        name: &str,
    ) -> Result<Target> {
        self.select_target(owner, site, base, name, 0)
    }

    fn select_target(
        &self,
        owner: ModuleId,
        site: &Node,
        base: Target,
        name: &str,
        depth: usize,
    ) -> Result<Target> {
        if depth > 80 {
            return Err(self.error(owner, site, "M005", "cyclic namespace selector"));
        }
        let missing = || self.error(owner, site, "M003", format!("missing export {name}"));
        match base {
            Target::Module(m) => {
                let module = self.module(m);
                if let Some(ids) = module.exports.get(name) {
                    let id = self.unique_id(owner, site, name, ids, depth + 1)?;
                    self.target_of(id, depth + 1)
                } else if module
                    .source
                    .archive()
                    .is_some_and(|a| a.tensors().contains_key(name))
                {
                    Ok(Target::Dynamic)
                } else {
                    let mut error = self.missing(owner, site, m, name);
                    if module.locals.contains_key(name) {
                        error.message.push_str(" (private binding)")
                    }
                    Err(error)
                }
            }
            Target::Standard(Native::Namespace(ns)) => standard::resolve(&ns, name)
                .map(Target::Standard)
                .ok_or_else(|| {
                    let mut error = missing();
                    if let Some(home) = standard::home(name) {
                        error.message = format!("{ns} has no {name}. It is in {home}");
                    } else if let Some(near) = standard::members(&ns)
                        .and_then(|m| crate::nearest(name, m.keys().map(String::as_str)))
                    {
                        error.message = format!("{ns} has no {name}. Did you mean {near}?");
                    }
                    error
                }),
            Target::Resources(m, root) => self
                .module(m)
                .resources
                .get(&format!("{root}::{name}"))
                .copied()
                .map(Target::Module)
                .ok_or_else(missing),
            Target::Projection(source, allowed) => {
                if !allowed.contains(name) {
                    return Err(missing());
                }
                self.select_target(owner, site, *source, name, depth + 1)
            }
            Target::Vocabulary(id) => Ok(Target::Term(id, name.into())),
            Target::Record(m, record) => {
                let mut dynamic = false;
                for item in record.children() {
                    if item.kind() == Kind::NamedArgument
                        && item.first_token().unwrap().text() == name
                    {
                        let field = item.first_child().unwrap();
                        let target = self.expr_target(m, &field, depth + 1)?;
                        return Ok(if target == Target::Dynamic {
                            Target::Field(m, item)
                        } else {
                            target
                        });
                    }
                    if item.kind() == Kind::Spread {
                        let src = self.expr_target(m, &item.first_child().unwrap(), depth + 1)?;
                        if let Some(names) = self.member_keys(&src, depth + 1)? {
                            if names.contains(name) {
                                return self.select_target(owner, site, src, name, depth + 1);
                            }
                        } else {
                            dynamic = true
                        }
                    }
                }
                if dynamic {
                    Ok(Target::Dynamic)
                } else {
                    let has: Vec<_> = record
                        .children()
                        .filter(|n| n.kind() == Kind::NamedArgument)
                        .filter_map(|n| Some(n.first_token()?.text().to_owned()))
                        .collect();
                    let mut error = missing();
                    error.message = format!(
                        "missing field {name}: the record has {}",
                        has.join(", ")
                    );
                    Err(error)
                }
            }
            _ => Ok(Target::Dynamic),
        }
    }

    pub fn keys(&self, target: &Target) -> Result<Option<BTreeSet<String>>> {
        self.member_keys(target, 0)
    }

    fn member_keys(&self, target: &Target, depth: usize) -> Result<Option<BTreeSet<String>>> {
        Ok(Some(match target {
            Target::Module(m) => {
                let module = self.module(*m);
                let mut names: BTreeSet<_> = module.exports.keys().cloned().collect();
                if let Some(archive) = module.source.archive() {
                    names.extend(
                        archive
                            .tensors()
                            .keys()
                            .filter(|k| ebo_syntax::is_name(k))
                            .cloned(),
                    );
                }
                names
            }
            Target::Standard(Native::Namespace(namespace)) => standard::members(namespace)
                .unwrap()
                .keys()
                .cloned()
                .collect(),
            Target::Projection(_, keys) => keys.clone(),
            Target::Record(m, node) => {
                let mut names = BTreeSet::new();
                for child in node.children() {
                    if child.kind() == Kind::NamedArgument {
                        names.insert(child.first_token().unwrap().text().into());
                    } else if child.kind() == Kind::Spread {
                        let ns = self.expr_target(*m, &child.first_child().unwrap(), depth + 1)?;
                        let Some(other) = self.member_keys(&ns, depth + 1)? else {
                            return Ok(None);
                        };
                        names.extend(other);
                    } else {
                        return Ok(None);
                    }
                }
                names
            }
            _ => return Ok(None),
        }))
    }
}
impl Program {
    // First discover export names. Then connect their declarations. A cycle
    // can contribute new names, but cannot manufacture new declarations.
    pub(crate) fn resolve_openings(&mut self) -> Result<()> {
        let entries: Vec<_> = self
            .modules
            .iter()
            .enumerate()
            .flat_map(|(m, scope)| scope.declarations.iter().cloned().map(move |n| (m, n)))
            .collect();
        let mut seen = HashSet::new();
        let mut explicit = HashSet::new();
        for (i, m) in self.modules.iter().enumerate() {
            explicit.extend(m.exports.keys().map(|name| (i, name.clone())));
            for node in m.declarations.iter().filter(|n| n.kind() == Kind::Expose) {
                explicit.extend(labels(node).map(|t| (i, t.text().to_owned())));
            }
        }
        loop {
            let mut progress = false;
            let mut pending = None;
            for (owner, node) in &entries {
                let owner = *owner;
                if node.kind() == Kind::Expose {
                    for label in labels(node) {
                        let name = label.text();
                        let m = &mut self.modules[owner];
                        let ids = if let Some(id) = m.locals.get(name) {
                            BTreeSet::from([*id])
                        } else if let Some(ids) = m.opens.get(name) {
                            ids.clone()
                        } else {
                            pending = Some(m.source.error(
                                "M003",
                                label.text_range(),
                                format!("cannot expose unbound name {name}"),
                            ));
                            continue;
                        };
                        let exports = m.exports.entry(name.into()).or_default();
                        let before = exports.len();
                        exports.extend(ids);
                        progress |= exports.len() > before;
                    }
                    continue;
                }
                let expr = node.first_child().unwrap();
                let names = match self.resolve_expr(owner, &expr).and_then(|t| self.keys(&t)) {
                    Ok(Some(names)) => names,
                    Ok(None) => {
                        pending=Some(self.error(owner,&expr,"M002","opening requires a statically known set of names. Use a projection or destructuring"));
                        continue;
                    }
                    Err(e) => {
                        pending = Some(e);
                        continue;
                    }
                };
                for name in names {
                    if !seen.insert((owner, node.text_range(), name.clone())) {
                        continue;
                    }
                    let local = !self.module(owner).locals.contains_key(&name);
                    let public = is_public(node) && !explicit.contains(&(owner, name.clone()));
                    if !local && !public {
                        continue;
                    }
                    let id = self.bindings.len();
                    let token = labels(&expr)
                        .find(|t| t.text() == name)
                        .unwrap_or_else(|| node.first_token().unwrap());
                    self.bindings.push(Binding {
                        owner,
                        name: token,
                        kind: K::Member,
                        statement: node.clone(),
                        opened_name: Some(name.clone()),
                    });
                    if local {
                        self.modules[owner]
                            .opens
                            .entry(name.clone())
                            .or_default()
                            .insert(id);
                    }
                    if public {
                        self.modules[owner]
                            .exports
                            .entry(name)
                            .or_default()
                            .insert(id);
                    }
                    progress = true;
                }
            }
            if !progress {
                if let Some(e) = pending {
                    return Err(e);
                }
                break;
            }
        }
        // Ground module re-exports as a finite graph. Inline scopes and
        // computed projections retain their runtime environment.
        let mut edges = Vec::new();
        for (id, b) in self.bindings().filter(|(_, b)| b.kind == K::Member) {
            let mut source = self.resolve_expr(b.owner, &b.statement.first_child().unwrap())?;
            while let Target::Projection(inner, names) = source {
                if !names.contains(b.key()) {
                    return Err(self.error(
                        b.owner,
                        &b.statement,
                        "M003",
                        format!("missing export {}", b.key()),
                    ));
                }
                source = *inner;
            }
            if let Target::Module(m) = source
                && self.module(m).parent.is_none()
                && self.module(m).source.archive().is_none()
                && !b
                    .statement
                    .first_child()
                    .is_some_and(|n| n.to_string().starts_with("self"))
            {
                let ids: Vec<_> = self.module(m).declarations(b.key()).collect();
                if ids.is_empty() {
                    return Err(self.missing(b.owner, &b.statement, m, b.key()));
                }
                edges.push((id, ids));
            }
        }
        self.aliases.extend(edges);
        Ok(())
    }

    pub(crate) fn check_selectors(&self, owner: ModuleId) -> Result<()> {
        let m = self.module(owner);
        for node in m.nodes() {
            match node.kind() {
                Kind::Destructure | Kind::Projection => {
                    let source = node.first_child().unwrap();
                    let base = self.resolve_expr(owner, &source)?;
                    for label in labels(&node) {
                        self.member_target(owner, &node, base.clone(), label.text())
                            .map_err(|mut e| {
                                e.site = m.source.site(label.text_range());
                                e
                            })?;
                    }
                }
                Kind::Expose => {
                    for label in labels(&node) {
                        self.public_id(owner, label.text(), owner, &node)?;
                    }
                }
                Kind::Select | Kind::Lookup => {
                    self.resolve_expr(owner, &node)?;
                }
                Kind::Reference if !crate::is_structural(&node) => {
                    let t = node.first_token().unwrap();
                    if t.kind() == Kind::Path {
                        self.resolve_expr(owner, &node)?;
                    } else if t.kind() == Kind::Name
                        && self.contested(owner, t.text())
                        && !shadowed(&node, t.text())
                    {
                        self.lexical(owner, t.text(), &node)?;
                    }
                }
                _ => (),
            }
        }
        Ok(())
    }
}
