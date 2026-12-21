//! A request is ordinary data. A separate, non-serializable grant, checked
//! against the host policy, is needed to append one assignment and its receipt.
use super::{Key, Render, Result, err, hash, reason};
use crate::{
    Ground,
    algebra::Plan,
    reason::Regime,
    store::{Document, Edit, Revision, Store},
    view::View,
};
use oxrdf::{GraphName, NamedNode};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeSet, sync::Arc};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Intent {
    pub id: String,
    pub base: String,
    pub key: [String; 2],
    pub add: [String; 3],
}
impl Intent {
    pub fn digest(&self) -> String {
        hash(self)
    }
}
pub struct Grant(String);
impl Grant {
    /// Host decision for this exact proposal, including logical ID and base.
    pub fn approve(intent: &Intent) -> Self {
        Self(intent.digest())
    }
}
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Receipt {
    pub id: String,
    pub revision: String,
    pub sequence: u64,
    pub digest: String,
}
fn named(s: &str) -> Result<NamedNode> {
    NamedNode::new(s).map_err(|_| err("assignment requires named IRIs"))
}

pub struct Policy {
    pub scope: String,
    pub predicate: String,
    pub eligible: Plan,
    pub profile: Regime,
    pub complete: BTreeSet<rdfx_core::Iri>,
}
impl Policy {
    fn evaluate(&self, r: &Revision) -> Result<crate::algebra::Rows> {
        if self.eligible.columns.len() != 1 {
            return Err(err("assignment needs a one-column policy"));
        }
        let view = View::new(
            r.data.clone(),
            self.profile,
            GraphName::DefaultGraph,
            self.complete.clone(),
        )?;
        let rows = view.evaluate(&self.eligible)?;
        if !rows.unproven().is_empty()
            || rows
                .rejected
                .values()
                .any(crate::algebra::Reason::incomplete)
        {
            return Err(err("incomplete policy evidence"));
        }
        Ok(rows)
    }
    pub fn render(&self, r: &Revision) -> Result<Render> {
        Render::from_rows(&r.id, std::slice::from_ref(&self.scope), &self.evaluate(r)?)
    }
    fn check(&self, r: &Revision, i: &Intent) -> Result<()> {
        if i.id.is_empty()
            || i.id.len() > 128
            || i.key[0] != self.scope
            || i.add != [self.scope.clone(), self.predicate.clone(), i.key[1].clone()]
        {
            return Err(err("invalid intent ID, key or proposed patch"));
        }
        let k = Ground::Iri(Arc::new(named(&i.key[1])?));
        let rows = self.evaluate(r)?;
        let stale = r.id != i.base;
        if let Some(why) = rows.reason(&[k]) {
            return Err(err(format!(
                "{}ineligible: {}",
                if stale { "stale, " } else { "" },
                reason(why)
            )));
        }
        if stale {
            return Err(err("stale, still eligible but preview again"));
        }
        Ok(())
    }
    pub fn preview(&self, r: &Revision, id: &str, key: &Key) -> Result<Intent> {
        let [scope, subject] = key.as_slice() else {
            return Err(err("expected a two-part key"));
        };
        let proposal = Intent {
            id: id.into(),
            base: r.id.clone(),
            key: [scope.clone(), subject.clone()],
            add: [scope.clone(), self.predicate.clone(), subject.clone()],
        };
        named(scope)?;
        named(&self.predicate)?;
        self.check(r, &proposal)?;
        Ok(proposal)
    }
    fn lookup(store: &Store, i: &Intent) -> Result<(Revision, Option<Receipt>)> {
        let mut found = None;
        let head = store.replay(|r| {
            if let Some((id, digest)) = &r.completion
                && id == &i.id
            {
                if digest != &i.digest() || found.is_some() {
                    return Err(err("intent ID already used"));
                }
                found = Some(Receipt {
                    id: id.clone(),
                    digest: digest.clone(),
                    revision: r.id.clone(),
                    sequence: r.sequence,
                });
            }
            Ok(())
        })?;
        Ok((head, found))
    }
    pub fn deliver(&self, store: &Store, i: &Intent, grant: Option<&Grant>) -> Result<Receipt> {
        let digest = i.digest();
        if !grant.is_some_and(|g| g.0 == digest) {
            return Err(err("missing live approval for this intent"));
        }
        let (head, receipt) = Self::lookup(store, i)?;
        if let Some(done) = receipt {
            return Ok(done);
        }
        self.check(&head, i)?;
        let [s, p, o] = &i.add;
        let text = format!("{} {} {}.", named(s)?, named(p)?, named(o)?);
        let edit = Edit {
            add: Some(Document::new("assignment.rdfx", text)),
            ..Default::default()
        };
        match store.apply_intent(&head.id, i.id.clone(), digest.clone(), edit) {
            Ok(r) => Ok(Receipt {
                id: i.id.clone(),
                digest,
                revision: r.id,
                sequence: r.sequence,
            }),
            // A competing writer may have committed this exact attempt.
            Err(e) if e.code == "J003" => Self::lookup(store, i)?.1.ok_or(e),
            Err(e) => Err(e),
        }
    }
}
