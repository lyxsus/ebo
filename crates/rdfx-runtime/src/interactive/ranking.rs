use super::{Key, Render, Result, err, hash, reason};
use crate::{
    Ground,
    algebra::{Plan, Rows},
    neural::{Execution, Frame, Header, Model},
    tensor::{Algebra, Axis, Permission, Relation},
    view::View,
};
use serde_json::{Value, json};
use std::rc::Rc;

// Portable label for the current set of visible facts and observation policy.
// An exact local request also binds the View instance, including its history.
fn version(view: &View) -> String {
    let mut facts: Vec<_> = view
        .facts()
        .map(|f| f.triple.each_ref().map(Ground::text))
        .collect();
    facts.sort();
    format!(
        "urn:rdfx:cards:{}",
        hash((
            view.name.to_string(),
            view.profile.name(),
            view.complete.iter().map(|x| x.as_str()).collect::<Vec<_>>(),
            facts
        ))
    )
}
#[derive(Clone)]
pub struct Cards {
    view: Rc<View>,
    scope: String,
    policy: Plan,
    rows: Rc<Rows>,
    render: Render,
    features: Option<(Plan, Vec<Ground>)>,
}

/// Host-owned request. Returned frames must match the original header and
/// the exact local view. Only the numeric scores may influence display order.
pub struct Ranking {
    view: Rc<View>,
    policy: Rc<crate::algebra::Operation>,
    expected: Header,
    input: Frame,
    features: (Plan, Vec<Ground>),
}
impl Ranking {
    pub fn input(&self) -> &Frame {
        &self.input
    }
}

impl Cards {
    pub fn new(view: Rc<View>, policy: Plan, scope: String) -> Result<Self> {
        if policy.columns.len() != 1 {
            return Err(err("cards require one public reviewer column"));
        }
        let rows = Rc::new(view.evaluate(&policy)?);
        let mut render = Render::from_rows(&version(&view), std::slice::from_ref(&scope), &rows)?;
        for item in &mut render.items {
            item.occurrence = hash((view.identity(), &item.key, &item.proof_revision));
        }
        Ok(Self {
            view,
            policy,
            scope,
            rows,
            render,
            features: None,
        })
    }
    pub fn render(&self) -> &Render {
        &self.render
    }
    /// Independently saturate, evaluate and rank with the supplied host model.
    pub fn rebuild(&self, model: Option<&Model>) -> Result<Render> {
        let v = &self.view;
        let fresh = View::new(
            v.data.clone(),
            v.profile,
            v.name.clone(),
            v.complete.clone(),
        )?;
        let reference = Self::new(fresh.into(), self.policy.clone(), self.scope.clone())?;
        Ok(match &self.features {
            Some((plan, keys)) => reference.rank_or_fallback(model, plan, keys.clone()).render,
            None => reference.render,
        })
    }
    pub fn rows(&self) -> Rc<Rows> {
        self.rows.clone()
    }
    pub fn select(&self, key: &Key) -> Result<Value> {
        let item = self
            .render
            .items
            .iter()
            .find(|x| &x.key == key)
            .ok_or_else(|| err("cannot select an absent key"))?;
        Ok(
            json!({"intent":"select","base":self.render.base,"key":key,"evidence":item.proof_revision}),
        )
    }
    pub fn recheck(&self, key: &Key, next: Rc<View>) -> Result<Value> {
        self.select(key)?;
        let current = Self::new(next, self.policy.clone(), self.scope.clone())?;
        let eligible = current.render.items.iter().any(|i| &i.key == key);
        let subject = Ground::Iri(std::sync::Arc::new(oxrdf::NamedNode::new_unchecked(
            key[1].as_str(),
        )));
        let stale = !Rc::ptr_eq(&self.view, &current.view);
        Ok(
            json!({"key":key,"base":self.render.base,"current":current.render.base,"stale":stale,
            "eligible":eligible,"accepted":eligible && !stale,"reason":current.rows.reason(&[subject]).map(reason)
               .or_else(||stale.then(||"stale selection, preview again".to_string()))}),
        )
    }

    pub fn prepare(&self, model: &Model, pattern: &Plan, columns: Vec<Ground>) -> Result<Ranking> {
        if model.expected.query != self.scope || model.expected.mask.iter().any(|&keep| !keep) {
            return Err(err(
                "ranker must cover the entire eligible pool for this query",
            ));
        }
        let rows = self.rows.keys.keys().map(|k| k[0].clone()).collect();
        let axis = |keys| Axis::new("rdf", keys, self.view.identity());
        let counts = Relation::lower(
            &self.view,
            pattern,
            axis(rows)?,
            axis(columns.clone())?,
            Algebra::Natural,
            Permission::Exact,
        )?;
        let input = model.features_from_counts(&self.render.base, &self.view, &counts)?;
        let expected = model.score_header(&input)?;
        Ok(Ranking {
            view: self.view.clone(),
            policy: self.policy.op.clone(),
            expected,
            input,
            features: (pattern.clone(), columns),
        })
    }

    pub fn ranked(&self, request: &Ranking, scores: &Frame) -> Result<Self> {
        if !Rc::ptr_eq(&self.view, &request.view)
            || !Rc::ptr_eq(&self.policy.op, &request.policy)
            || request.expected.query != self.scope
        {
            return Err(err("stale ranking request or changed eligibility policy"));
        }
        scores.header().require(&request.expected)?;
        let mut next = self.clone();
        next.features = Some(request.features.clone());
        let by_key: std::collections::BTreeMap<_, _> = scores.header().axes[0]
            .iter()
            .zip(scores.values())
            .collect();
        for item in &mut next.render.items {
            item.score = Some(
                **by_key
                    .get(&item.key[1])
                    .ok_or_else(|| err("missing eligible reviewer"))?,
            );
        }
        next.render.items.sort_by(|a, b| {
            b.score
                .unwrap()
                .total_cmp(&a.score.unwrap())
                .then_with(|| a.key.cmp(&b.key))
        });
        for (i, v) in next.render.items.iter_mut().enumerate() {
            v.rank = i + 1;
        }
        next.render.ranking = format!(
            "model {} {}",
            request.expected.model, request.expected.revision
        );
        Ok(next)
    }
    pub fn rank_or_fallback(
        &self,
        model: Option<&Model>,
        features: &Plan,
        columns: Vec<Ground>,
    ) -> Self {
        let outcome = (|| {
            let model = model.ok_or_else(|| err("no ranker supplied"))?;
            let request = self.prepare(model, features, columns.clone())?;
            let tape = model.forward(request.input(), Execution::Full)?;
            self.ranked(&request, tape.scores())
        })();
        let mut result = outcome.unwrap_or_else(|e| {
            let mut next = self.clone();
            next.render.items.sort_by(|a, b| a.key.cmp(&b.key));
            for (i, v) in next.render.items.iter_mut().enumerate() {
                v.score = None;
                v.rank = i + 1;
            }
            next.render.ranking = format!("key order · {e}");
            next
        });
        result.features = Some((features.clone(), columns));
        result
    }
}
