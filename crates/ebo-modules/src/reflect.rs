//! A linked program as RDF: its definitions, what each one uses and calls,
//! and which host requests it can reach. Nothing is evaluated.
use crate::{BindingId, KindOfBinding, ModuleId, Program, Target, docs, library, standard};
use ebo_syntax::{Kind, Node, TextRange};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};

/// What refers to something: a named definition, or a statement of the file.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum User {
    Definition(BindingId),
    File(ModuleId),
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Used {
    Definition(BindingId),
    Standard(&'static str),
}

/// Each reference, and whether it is ever the function of a call.
type Uses = BTreeMap<User, BTreeMap<Used, bool>>;

impl Program {
    /// The facts about some files. Private definitions are included, and
    /// `ebo:exports` marks the public ones.
    pub fn reflect(&self, files: &[ModuleId]) -> String {
        let uses = self.uses();
        let mut out = String::new();
        for &file in files {
            let mut written = BTreeSet::new();
            out.push_str(&self.facts(file));
            for name in self.module(file).exports() {
                written.extend(self.candidates(file, name).iter().map(|c| c.binding));
            }
            let iri = self.module_iri(file);
            for other in self.imported(file) {
                writeln!(
                    out,
                    "{iri} <{}imports> {}.",
                    docs::DOC,
                    self.module_iri(other)
                )
                .unwrap();
            }
            self.write_uses(&mut out, &uses, User::File(file), &iri);
            for id in self.definitions_in(file) {
                if !written.contains(&id) {
                    out.push_str(&self.binding_facts(id));
                }
                self.write_uses(
                    &mut out,
                    &uses,
                    User::Definition(id),
                    &self.definition_iri(id),
                );
            }
        }
        out
    }

    /// The facts about one definition, with what it uses.
    pub fn reflect_binding(&self, id: BindingId) -> String {
        let mut out = self.binding_facts(id);
        if self.module(self.binding(id).owner).parent.is_none() {
            let iri = self.definition_iri(id);
            self.write_uses(&mut out, &self.uses(), User::Definition(id), &iri);
        }
        out
    }

    /// Every linked Ebo file.
    pub fn files(&self) -> Vec<ModuleId> {
        (0..self.modules().len())
            .filter(|&id| {
                let m = self.module(id);
                m.parent.is_none()
                    && m.source.archive().is_none()
                    && m.source.rdf_content().is_none()
            })
            .collect()
    }

    /// The named functions and values at the top level of a file.
    pub fn definitions_in(&self, file: ModuleId) -> impl Iterator<Item = BindingId> + '_ {
        self.bindings().filter_map(move |(id, b)| {
            (b.owner == file && matches!(b.kind, KindOfBinding::Function | KindOfBinding::Value))
                .then_some(id)
        })
    }

    fn imported(&self, file: ModuleId) -> BTreeSet<ModuleId> {
        let files = self.modules().iter().enumerate();
        files
            .filter(|(owner, _)| self.root_module(*owner) == file)
            .flat_map(|(_, m)| {
                let named = m.resources.values().chain(m.literal_resources.values());
                m.imports.values().chain(named)
            })
            .map(|&m| self.root_module(m))
            .collect()
    }

    fn write_uses(&self, out: &mut String, uses: &Uses, user: User, subject: &str) {
        let iri = |used: &Used| match used {
            Used::Definition(id) => self.definition_iri(*id),
            Used::Standard(iri) => format!("<{iri}>"),
        };
        for (used, called) in uses.get(&user).into_iter().flatten() {
            writeln!(out, "{subject} <{}uses> {}.", docs::DOC, iri(used)).unwrap();
            if *called {
                writeln!(out, "{subject} <{}calls> {}.", docs::DOC, iri(used)).unwrap();
            }
        }
        // Requests that only the host can answer, through any chain of uses.
        let mut todo = vec![user];
        let mut seen = BTreeSet::new();
        let mut requests = BTreeSet::new();
        while let Some(next) = todo.pop() {
            if !seen.insert(next) {
                continue;
            }
            for used in uses.get(&next).into_iter().flat_map(BTreeMap::keys) {
                match used {
                    Used::Definition(id) => todo.push(User::Definition(*id)),
                    Used::Standard(iri) => {
                        let name = iri.rsplit('#').next().unwrap_or(iri);
                        if standard::resolve("host", name).is_some() || name == "resolveCells" {
                            requests.insert(*iri);
                        }
                    }
                }
            }
        }
        for request in requests {
            writeln!(out, "{subject} <{}requests> <{request}>.", docs::DOC).unwrap();
        }
    }

    fn uses(&self) -> Uses {
        let mut out = Uses::new();
        let mut spans = BTreeMap::<ModuleId, Vec<(TextRange, BindingId)>>::new();
        for (id, b) in self.bindings() {
            if matches!(b.kind, KindOfBinding::Function | KindOfBinding::Value)
                && self.module(b.owner).parent.is_none()
            {
                let span = (b.statement.text_range(), id);
                spans.entry(b.owner).or_default().push(span);
            }
        }
        for (owner, m) in self.modules().iter().enumerate() {
            let file = self.root_module(owner);
            for node in m.nodes() {
                if !matches!(node.kind(), Kind::Reference | Kind::Lookup | Kind::Select)
                    || (m.explicit() && crate::is_structural(&node))
                {
                    continue;
                }
                let Some((used, exact)) = self.used(owner, &node) else {
                    continue;
                };
                let enclosing = spans.get(&file).and_then(|spans| {
                    spans
                        .iter()
                        .find(|(span, _)| span.contains_range(node.text_range()))
                });
                let user = enclosing.map_or(User::File(file), |(_, id)| User::Definition(*id));
                let called = exact
                    && node.parent().is_some_and(|p| {
                        p.kind() == Kind::Call && p.first_child().as_ref() == Some(&node)
                    });
                *out.entry(user).or_default().entry(used).or_default() |= called;
            }
        }
        out
    }

    /// The top-level definition or standard name that a reference reaches.
    /// The flag is false when the reference only looks something up in it.
    fn used(&self, owner: ModuleId, node: &Node) -> Option<(Used, bool)> {
        let target = self.resolve_expr(owner, node).ok();
        if let Some(Target::Standard(standard::Native::Declaration(name))) = &target {
            return Some((Used::Standard(&library::entry(name)?.iri), true));
        }
        let (id, exact) = match target {
            Some(Target::Declaration(id)) => (id, true),
            // A name bound to a record, captured in a pattern or searched with
            // a computed key, as in `tools::(name)`.
            _ if matches!(node.kind(), Kind::Reference | Kind::Lookup) => {
                let token = node.first_token()?;
                let text = token.text();
                let name = text.strip_prefix('$').unwrap_or(text).split("::").next()?;
                if crate::scope::parameter(node, name).is_some() {
                    return None;
                }
                (self.lexical(owner, name, node).ok()??, false)
            }
            _ => return None,
        };
        let b = self.binding(id);
        (matches!(b.kind, KindOfBinding::Function | KindOfBinding::Value)
            && self.module(b.owner).parent.is_none())
        .then_some((Used::Definition(id), exact))
    }
}
