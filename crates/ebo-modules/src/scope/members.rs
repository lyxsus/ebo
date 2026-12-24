//! Source-level members for navigation. Resolve identities through the
//! ordinary linker. A record label or a shape field also has a source
//! location, even though neither is a lexical declaration.
use crate::{KindOfBinding as K, ModuleId, Program, Site, Target, standard::Native};
use ebo_syntax::{Kind, Node, Token};
use std::collections::{BTreeMap, BTreeSet};

impl Program {
    fn shape_body(&self, target: &Target) -> Option<(ModuleId, Node)> {
        let mut current = target.clone();
        let mut seen = BTreeSet::new();
        while let Target::Declaration(id) = current {
            if !seen.insert(id) {
                return None;
            }
            let b = self.binding(id);
            if b.kind != K::Value {
                return None;
            }
            let value = b.body()?;
            if value.kind() == Kind::Shape {
                return Some((b.owner, value));
            }
            if value.kind() != Kind::Call
                || self.native(b.owner, &value.first_child()?)?.as_str() != "view"
            {
                return None;
            }
            let shape = value.children().nth(1)?;
            if shape.kind() == Kind::Shape {
                return Some((b.owner, shape));
            }
            current = self.resolve_expr(b.owner, &shape).ok()?;
        }
        if let Target::Term(id, iri) = current {
            let m = self.binding(id).owner;
            let module = self.module(m);
            for decl in module
                .statements
                .iter()
                .filter(|n| n.kind() == Kind::TargetShape)
            {
                let target = module.vocabularies.resolve(&decl.first_child()?).ok()?;
                if target.value.as_str() == iri && decl.last_child()?.kind() == Kind::Shape {
                    return Some((m, decl.last_child()?));
                }
            }
        }
        None
    }
    fn record_label(
        &self,
        owner: ModuleId,
        record: &Node,
        name: &str,
        depth: usize,
    ) -> Option<Site> {
        if depth > 64 {
            return None;
        }
        for item in record.children() {
            if item.kind() == Kind::NamedArgument {
                let t = item.first_token()?;
                if t.text() == name {
                    return Some(self.token_site(owner, &t));
                }
            } else if item.kind() == Kind::Spread {
                let mut base = self.resolve_expr(owner, &item.first_child()?).ok()?;
                while let Target::Projection(inner, keys) = &base {
                    if !keys.contains(name) {
                        break;
                    }
                    base = (**inner).clone();
                }
                if let Target::Record(m, obj) = base
                    && let Some(site) = self.record_label(m, &obj, name, depth + 1)
                {
                    return Some(site);
                }
            }
        }
        None
    }
    fn shape_field(&self, target: &Target, name: &str) -> Option<(ModuleId, Token, Target)> {
        let (m, shape) = self.shape_body(target)?;
        for field in shape.children() {
            let mut elements = field.children();
            let label = elements.next()?.first_token()?;
            if label.text().rsplit("::").next()? != name {
                continue;
            }
            let next = elements.next()?;
            return Some((
                m,
                label,
                self.resolve_expr(m, &next).unwrap_or(Target::Dynamic),
            ));
        }
        None
    }
    pub(super) fn selection(
        &self,
        owner: ModuleId,
        node: &Node,
        base: &Target,
        key: &str,
    ) -> (Vec<Site>, Target) {
        let mut source = base;
        while let Target::Projection(inner, keys) = source {
            if !keys.contains(key) {
                return (vec![], Target::Dynamic);
            }
            source = inner
        }
        if let Some((m, label, next)) = self.shape_field(source, key) {
            return (vec![self.token_site(m, &label)], next);
        }
        let definitions = match source {
            Target::Module(m) => {
                self.definitions(&self.module(*m).declarations(key).collect::<Vec<_>>())
            }
            Target::Record(m, record) => {
                self.record_label(*m, record, key, 0).into_iter().collect()
            }
            _ => vec![],
        };
        let next = self
            .member_target(owner, node, source.clone(), key)
            .unwrap_or(Target::Dynamic);
        if matches!(source, Target::Resources(..))
            && let Target::Module(module) = &next
        {
            return (
                vec![Site {
                    module: *module,
                    range: Default::default(),
                }],
                next,
            );
        }
        (definitions, next)
    }

    pub(super) fn member_hints(
        &self,
        owner: ModuleId,
        node: &Node,
        target: &Target,
    ) -> BTreeMap<String, String> {
        let mut hints = BTreeMap::new();
        if let Some((_, shape)) = self.shape_body(target) {
            for field in shape.children() {
                if let Some(label) = field.first_token() {
                    hints.insert(
                        label.text().rsplit("::").next().unwrap().to_owned(),
                        field.to_string(),
                    );
                }
            }
        }
        if let Some(names) = self.keys(target).ok().flatten() {
            for name in names {
                let (definitions, member) = self.selection(owner, node, target, &name);
                let detail = match member {
                    Target::Standard(Native::Declaration(n)) => crate::library::entry(&n)
                        .and_then(|d| d.signature.clone())
                        .unwrap_or_else(|| format!("standard declaration {n}")),
                    Target::Standard(Native::Namespace(n)) => *n,
                    _ => definitions
                        .iter()
                        .filter_map(|s| self.detail(*s))
                        .collect::<Vec<_>>()
                        .join(" | "),
                };
                hints.insert(name.clone(), if detail.is_empty() { name } else { detail });
            }
        }
        if let Target::Resources(m, root) = target {
            let prefix = format!("{root}::");
            for key in self
                .module(*m)
                .resources
                .keys()
                .filter_map(|s| s.strip_prefix(&prefix))
            {
                hints.insert(key.into(), "linked resource".into());
            }
        }
        hints
    }

    pub fn detail(&self, site: Site) -> Option<String> {
        if let Some((id, _)) = self
            .bindings()
            .find(|(id, b)| b.statement.kind() != Kind::Open && self.declaration(*id) == site)
        {
            return Some(self.signature(id));
        }
        let m = self.module(site.module);
        let token = m.root.token_at_offset(site.range.start()).right_biased()?;
        let binding = token.parent()?.ancestors().find(|n| {
            matches!(
                n.kind(),
                Kind::ShapeField | Kind::NamedArgument | Kind::Parameter
            )
        })?;
        Some(binding.to_string())
    }
}
