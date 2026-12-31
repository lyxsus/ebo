//! Explanations are indexed by the key columns selected by the caller.
//! A partial key selects a group. Negative explanations require all columns.
use super::super::semantic::contracts;
use super::{Id, Kind, Node, Program, Result, Scope, Signature, Types};
use std::collections::BTreeSet;

impl Types {
    pub(super) fn explanation(
        &mut self,
        p: &Program,
        m: usize,
        n: &Node,
        s: &Scope,
        d: usize,
        parts: &[Node],
    ) -> Result<Id> {
        let plan = self.plan.clone().unwrap();
        let op = p
            .native(m, &n.first_child().ok_or("missing explanation head")?)
            .ok_or("unknown explanation operation")?;
        let policy = contracts::native(&op).ok_or("missing explanation policy")?;
        let [source, keys @ ..] = parts else {
            return Err("missing explanation input".into());
        };
        let input = self.expr(p, m, source, s, d + 1)?;
        let (kind, args) = self.nodes[self.root(input)]
            .clone()
            .ok_or("unresolved explanation input")?;
        if policy.preserves.contains(&kind) && keys.is_empty() {
            return Ok(input);
        }
        if !policy.accepted.contains(&kind) {
            if !keys.is_empty() || kind == "Question" {
                return Err("only row sources accept explanation keys".into());
            }
            let result = policy.get("otherResult").ok_or("expected rows or a path")?;
            if kind == "IfSettled"
                && matches!(&self.nodes[self.root(args[1])],Some((name,_)) if name=="Path")
            {
                let scalar = self.make(result, vec![]);
                return Ok(self.make("IfSettled", vec![scalar, args[1]]));
            }
            return Ok(self.make(result, vec![]));
        }
        let mut selected = BTreeSet::new();
        for key in keys {
            if key.kind() != Kind::NamedArgument
                || !selected.insert(
                    key.first_token()
                        .ok_or("missing explanation key")?
                        .text()
                        .to_owned(),
                )
            {
                return Err("invalid explanation key".into());
            }
            let ty = self.expr(
                p,
                m,
                &key.first_child().ok_or("missing explanation value")?,
                s,
                d + 1,
            )?;
            if self.nodes[self.root(ty)].is_none() {
                let term = self.make("Term", vec![]);
                self.annotated.insert(ty);
                self.unify(ty, term)?;
            } else {
                self.require_ground_key(ty)?;
            }
        }
        let origin = *self.origins.get(&input).unwrap_or(&input);
        let columns = plan.columns.get(n).or_else(|| {
            self.row_sources
                .get(&origin)
                .and_then(|n| plan.columns.get(n))
        });
        let single = self.make(
            policy
                .get("keyedResult")
                .ok_or("missing single result policy")?,
            vec![],
        );
        self.shapes
            .residuals
            .insert("explanation requires runtime evidence for the selected keys".into());
        if let Some(columns) = columns {
            if !selected.is_subset(columns) {
                return Err("unknown explanation key".into());
            }
            if selected == *columns {
                return Ok(single);
            }
            let group = policy
                .get("groupedResult")
                .ok_or("incomplete explanation key")?;
            return Ok(self.make(group, vec![]));
        }
        let Some(group) = policy.get("groupedResult") else {
            self.shapes
                .residuals
                .insert("explanation must cover every output column".into());
            return Ok(single);
        };
        let many = self.make(group, vec![]);
        let result = self.make(&format!("explain:{}", self.nodes.len()), vec![single, many]);
        self.explanations.insert(result, n.clone());
        Ok(result)
    }
}

impl Signature {
    pub(in crate::static_check) fn explanation_site(&self, id: Id) -> Option<&Node> {
        self.types.explanations.get(&id)
    }
}
