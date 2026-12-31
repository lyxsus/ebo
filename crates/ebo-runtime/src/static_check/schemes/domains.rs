//! Closed native input domains. Delay the membership check until all row
//! and scalar equalities have been solved. A free type keeps its obligations
//! in the public scheme, including intersections from multiple uses.
use super::super::semantic::contracts;
use super::{BTreeMap, Id, Result, Signature, Types};
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct Domains {
    pub(super) checks: Vec<(Id, String)>,
    pub(super) bounds: BTreeMap<Id, Bound>,
}

#[derive(Default)]
pub(in crate::static_check) struct Bound {
    pub(in crate::static_check) policies: BTreeSet<String>,
    pub(in crate::static_check) allowed: BTreeSet<String>,
}

impl Types {
    pub(super) fn domain_result(&mut self, op: &str, inputs: &[Id]) -> Result<Id> {
        let c = contracts::native(op).ok_or("missing domain contract")?;
        let mut length = None;
        match (c.get("argumentMode"), inputs) {
            (Some("each"), [_, ..]) | (Some("one"), [_]) => {
                self.domains
                    .checks
                    .extend(inputs.iter().map(|&ty| (ty, op.into())));
            }
            (Some("elements"), [list]) => {
                let item = self.var();
                let domain = self.make("List", vec![item]);
                if let Some((name, slots)) = &self.nodes[self.root(*list)]
                    && name == "FixedList"
                {
                    let slots = slots.clone();
                    length = Some(slots.len());
                    for v in slots {
                        self.unify(item, v)?;
                    }
                } else {
                    self.unify(*list, domain)?;
                    length = self
                        .shapes
                        .known_length(*self.origins.get(list).unwrap_or(list));
                }
                self.domains.checks.push((item, op.into()));
            }
            _ => return Err(format!("invalid arguments to {op}")),
        }
        let args = c
            .get("elementKind")
            .map(|k| {
                let element = self.make(k, vec![]);
                if let Some(wrapper) = c.get("elementWrapper") {
                    self.make(wrapper, vec![element])
                } else {
                    element
                }
            })
            .into_iter()
            .collect();
        let result = self.make(c.get("resultKind").ok_or("missing domain result")?, args);
        if let Some(n) = length {
            self.shapes.remember_length(result, n);
        }
        if let Some(check) = c.get("valueCheck") {
            self.shapes
                .residuals
                .insert(format!("{op} requires {check}"));
        }
        self.contracts.insert(op.into());
        Ok(result)
    }

    pub(super) fn resolve_domains(&mut self) -> Result<()> {
        let mut pending = std::mem::take(&mut self.domains.checks);
        let mut visited = BTreeSet::new();
        while let Some((id, op)) = pending.pop() {
            let ty = self.root(id);
            if !visited.insert((ty, op.clone())) {
                continue;
            }
            let c = contracts::native(&op).ok_or("missing input contract")?;
            let Some((name, args)) = &self.nodes[ty] else {
                let bound = self.domains.bounds.entry(ty).or_default();
                if bound.policies.is_empty() {
                    bound.allowed.extend(c.accepted.iter().cloned());
                } else {
                    bound.allowed.retain(|k| c.accepted.contains(k));
                }
                if self.lacks.contains_key(&ty) {
                    bound.allowed.retain(|k| k == "Record");
                }
                if bound.allowed.is_empty() {
                    return Err(format!("incompatible input domains for {op}"));
                }
                bound.policies.insert(op);
                continue;
            };
            if name == "IfSettled"
                && matches!(&self.nodes[self.root(args[1])],Some((n,_)) if n=="Path")
            {
                self.shapes
                    .residuals
                    .insert(format!("{op} requires settled path values"));
                pending.push((args[0], op));
                continue;
            }
            if name.starts_with("case:") {
                pending.extend(args.iter().map(|&id| (id, op.clone())));
                continue;
            }
            let kind = if name.starts_with("record:") || name.starts_with("row:") {
                "Record"
            } else if name == "FixedList" {
                "List"
            } else {
                name.as_str()
            };
            if !c.accepted.iter().any(|v| v == kind) {
                return Err(format!("{op} cannot consume {kind}"));
            }
            if c.get("recursiveElements") == Some("true") && matches!(kind, "List" | "Record") {
                pending.extend(args.iter().map(|&id| (id, op.clone())));
            }
        }
        Ok(())
    }
}

impl Signature {
    pub(in crate::static_check) fn bound(&self, ty: Id) -> Option<&Bound> {
        self.types.domains.bounds.get(&ty)
    }
}
