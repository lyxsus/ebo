use crate::{BindingId, KindOfBinding, ModuleId, Program, Result, Target, string};
use ebo_core::Iri;
use ebo_syntax::{Kind, Node};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// One grounded definition after following positive aliases. In the legacy
/// profile equal static IRIs coalesce. Explicit modules use declaration identity.
#[derive(Clone, Debug)]
pub struct Candidate {
    pub binding: BindingId,
    pub iri: Option<Iri>,
    pub origins: BTreeSet<BindingId>,
}

impl Program {
    pub(super) fn resolve_exports(&mut self) -> Result<()> {
        // Each edge forwards a whole namespace or a single named export.
        // Only new (module, name, declaration) facts enter the worklist.
        let mut forward = vec![Vec::new(); self.modules.len()];
        let mut queue = VecDeque::new();
        for (module, m) in self.modules.iter_mut().enumerate() {
            for (name, ids) in &m.exports {
                for &id in ids {
                    queue.push_back((module, name.clone(), id));
                }
            }
            let mut keep = Vec::new();
            for node in std::mem::take(&mut m.statements) {
                if m.explicit() || !is_reexport(&node) {
                    keep.push(node);
                    continue;
                }
                let invalid =
                    || {
                        m.source.error("M002", node.text_range(),
                    "expected reexport(importedModule) or reexport(importedModule, \"name\")")
                    };
                let mut args = node.children().skip(1);
                let arg = args.next().ok_or_else(invalid)?;
                let name = arg
                    .first_token()
                    .filter(|_| arg.kind() == Kind::Reference)
                    .ok_or_else(invalid)?;
                let binding = m.locals.get(name.text()).ok_or_else(invalid)?;
                let KindOfBinding::Module(dep) = self.bindings[*binding].kind else {
                    return Err(invalid());
                };
                let filter = args
                    .next()
                    .map(|n| string(&n).ok_or_else(invalid))
                    .transpose()?;
                if args.next().is_some() {
                    return Err(invalid());
                }
                forward[dep].push((module, filter));
            }
            m.statements = keep;
        }
        while let Some((source, name, id)) = queue.pop_front() {
            for (dest, filter) in &forward[source] {
                if filter.as_ref().is_some_and(|n| n != &name) {
                    continue;
                }
                if self.modules[*dest]
                    .exports
                    .entry(name.clone())
                    .or_default()
                    .insert(id)
                {
                    queue.push_back((*dest, name.clone(), id));
                }
            }
        }

        self.resolve_openings()?;
        let mut paths = Vec::new();
        for id in 0..self.bindings.len() {
            let binding = self.binding(id);
            let owner = binding.owner;
            let name = binding.name.text();
            match binding.kind {
                KindOfBinding::Selective(dep) => {
                    let targets: Vec<_> = self.module(dep).declarations(name).collect();
                    if targets.is_empty() {
                        return Err(self.missing(owner, &binding.statement, dep, name));
                    }
                    self.aliases.insert(id, targets);
                }
                KindOfBinding::Value
                    if binding.annotation().is_none() && !self.module(owner).explicit() =>
                {
                    let mut body = binding.body().unwrap();
                    while body.kind() == Kind::Group {
                        body = body.first_child().unwrap();
                    }
                    if body.kind() != Kind::Reference {
                        continue;
                    }
                    let token = body.first_token().unwrap();
                    if let Some(other) = self.module(owner).locals.get(token.text()) {
                        self.aliases.insert(id, vec![*other]);
                    } else if token.kind() == Kind::Path {
                        paths.push((id, owner, body));
                    }
                }
                _ => (),
            }
        }
        // Resolving a member may expose another module, including through
        // an alias declared later. Each successful pass binds a new edge.
        loop {
            let mut pending = Vec::new();
            let count = paths.len();
            for (id, owner, body) in paths {
                if let Some(ids) = self.static_path(owner, &body)? {
                    self.aliases.insert(id, ids);
                } else {
                    pending.push((id, owner, body));
                }
            }
            if pending.len() == count || pending.is_empty() {
                break;
            }
            paths = pending;
        }
        // Check the static part of a selector without invoking the call.
        for (owner, module) in self.modules.iter().enumerate() {
            if module.explicit() {
                self.check_selectors(owner)?;
                continue;
            }
            for reference in module
                .nodes()
                .filter(|n| matches!(n.kind(), Kind::Reference | Kind::Lookup))
            {
                let token = reference.first_token().unwrap();
                if token.kind() == Kind::Path
                    && !shadowed(&reference, token.text().split("::").next().unwrap())
                {
                    self.static_path(owner, &reference)?;
                }
            }
        }
        Ok(())
    }

    fn static_path(&self, owner: ModuleId, node: &Node) -> Result<Option<Vec<BindingId>>> {
        let token = node.first_token().unwrap();
        let mut parts = token.text().split("::");
        let Some(&base) = self.module(owner).locals.get(parts.next().unwrap()) else {
            return Ok(None);
        };
        let mut ids = vec![base];
        for name in parts {
            let [parent] = ids.as_slice() else {
                return Ok(None);
            };
            let Some(dep) = self.static_module(*parent) else {
                return Ok(None);
            };
            ids = self.module(dep).declarations(name).collect();
            if ids.is_empty() {
                return Err(self.missing(owner, node, dep, name));
            }
        }
        Ok(Some(ids))
    }

    pub(crate) fn missing(
        &self,
        owner: ModuleId,
        use_site: &Node,
        target: ModuleId,
        member: &str,
    ) -> crate::Problem {
        let module = self.module(target);
        let mut problem = self.error(
            owner,
            use_site,
            "M003",
            format!("missing export {member} in {}", module.source.location),
        );
        for name in module.exports().take(6) {
            for id in module.declarations(name) {
                problem
                    .notes
                    .push(format!("exports {name} at {}", self.site(id)));
            }
        }
        problem
    }

    /// Positive aliases have least-fixed-point semantics. Traverse only the
    /// demanded component, recording declarations rather than unrolling paths
    /// through cycles. Strict expressions remain opaque until forced.
    pub fn terminals(&self, id: BindingId) -> BTreeSet<BindingId> {
        let mut seen = BTreeSet::new();
        let mut result = BTreeSet::new();
        let mut todo = vec![id];
        while let Some(binding) = todo.pop() {
            if !seen.insert(binding) {
                continue;
            }
            if let Some(targets) = self.aliases.get(&binding) {
                todo.extend(targets);
            } else {
                result.insert(binding);
            }
        }
        result
    }

    pub fn alias_targets(&self, id: BindingId) -> Option<&[BindingId]> {
        self.aliases.get(&id).map(Vec::as_slice)
    }

    pub fn static_module(&self, id: BindingId) -> Option<ModuleId> {
        let origins = self.terminals(id);
        if origins.len() == 1
            && let KindOfBinding::Module(module) = self.binding(*origins.first()?).kind
        {
            return Some(module);
        }
        None
    }

    pub fn candidates(&self, module: ModuleId, name: &str) -> Vec<Candidate> {
        let mut known = BTreeMap::new();
        let explicit = self.module(module).explicit();
        let mut identities = Vec::new();
        let mut candidates: Vec<Candidate> = Vec::new();
        for origin in self.module(module).declarations(name) {
            for leaf in self.terminals(origin) {
                let identity = if explicit {
                    self.declaration_target(leaf)
                        .unwrap_or(Target::Declaration(leaf))
                } else {
                    Target::Declaration(leaf)
                };
                let id = match identity {
                    Target::Declaration(id) | Target::Vocabulary(id) => id,
                    _ => leaf,
                };
                let b = self.binding(id);
                let m = self.module(b.owner);
                let iri = b
                    .body()
                    .filter(|_| b.kind == KindOfBinding::Value && b.annotation().is_none())
                    .filter(|body| body.kind() == Kind::Reference)
                    .filter(|body| {
                        let token = body.first_token().unwrap();
                        token.kind() == Kind::Iri
                            || !token.text().contains("::")
                            || token
                                .text()
                                .split_once("::")
                                .is_some_and(|(p, _)| m.vocabulary(p).is_some())
                    })
                    .and_then(|n| m.vocabularies.resolve(&n).ok())
                    .map(|v| v.value);
                let key = if explicit {
                    let index = identities
                        .iter()
                        .position(|existing| existing == &identity)
                        .unwrap_or_else(|| {
                            identities.push(identity);
                            identities.len() - 1
                        });
                    (None, Some(index))
                } else {
                    (iri.clone(), iri.is_none().then_some(id))
                };
                let index = *known.entry(key).or_insert_with(|| {
                    candidates.push(Candidate {
                        binding: id,
                        iri,
                        origins: BTreeSet::new(),
                    });
                    candidates.len() - 1
                });
                candidates[index].origins.extend([origin, leaf, id]);
            }
        }
        candidates
    }
}

fn is_reexport(node: &Node) -> bool {
    node.kind() == Kind::Call
        && node.first_child().is_some_and(|head| {
            head.kind() == Kind::Reference && head.first_token().unwrap().text() == "reexport"
        })
}

pub(crate) fn shadowed(node: &Node, name: &str) -> bool {
    super::scope::parameter(node, name).is_some()
}
