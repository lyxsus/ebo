use super::LiveRanker;
use super::{Key, Render, Result, err, hash, reason};
use crate::{
    Ground,
    algebra::{Plan, Rows},
    incremental::Watch,
    neural::{Execution, Frame, Header, Model},
    tensor::{Algebra, Axis, Permission, Relation},
    view::View,
};
use serde_json::{Value, json};
use std::rc::Rc;

#[derive(Clone, Copy)]
pub enum Ranker<'a> {
    Fixed(&'a Model),
    Live(&'a LiveRanker),
}

// Portable label for the current set of visible facts and observation policy.
// An exact local request also binds the View instance, including its history.
fn version(view: &View) -> String {
    // Allocation labels are private to a load. Number anonymous terms in
    // declaration order for replay of the same source. This is a portable
    // *display* fingerprint. It cannot grant cross-load blank-node identity.
    if view.data.dataset.blank_count() != 0 {
        let dataset = &view.data.dataset;
        let slot = dataset.graphs().position(|(n, _)| n == &view.name);
        return format!(
            "urn:ebo:cards:{}",
            hash((dataset.to_ebo(), slot, view.coverage(),))
        );
    }
    let mut facts: Vec<_> = view
        .facts()
        .map(|f| f.triple.each_ref().map(Ground::text))
        .collect();
    facts.sort();
    let coverage = view.coverage_key();
    format!(
        "urn:ebo:cards:{}",
        hash((view.name.to_string(), view.profile.name(), coverage, facts))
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
    input: Option<Rc<Frame>>,
    evaluated: usize,
    batch: Option<usize>,
    watch: Option<Rc<Watch>>,
    feature_watch: Option<Rc<Watch>>,
    local_scores: Option<Rc<std::collections::BTreeMap<Ground, f64>>>,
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
        Self::from_rows(view, policy, scope, rows, None)
    }
    pub fn from_watch(watch: Rc<Watch>, scope: String) -> Result<Self> {
        if watch.columns().len() != 1 {
            return Err(err("cards require one public reviewer column"));
        }
        Self::from_rows(
            watch.view.clone(),
            watch.plan.clone(),
            scope,
            watch.current(),
            Some(watch),
        )
    }
    fn from_rows(
        view: Rc<View>,
        policy: Plan,
        scope: String,
        rows: Rc<Rows>,
        watch: Option<Rc<Watch>>,
    ) -> Result<Self> {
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
            input: None,
            evaluated: 0,
            batch: None,
            watch,
            feature_watch: None,
            local_scores: None,
        })
    }
    pub fn scope(&self) -> &str {
        &self.scope
    }
    /// Actual pointwise evaluations and reused rows in this local forward pass.
    pub fn rank_work(&self) -> Option<(usize, usize)> {
        self.input.as_ref().map(|frame| {
            (
                self.evaluated,
                frame.header().dimensions[0] - self.evaluated,
            )
        })
    }
    pub fn ranker_input(&self) -> Option<&Frame> {
        self.input.as_deref()
    }
    /// Index in the current run's device log. Reused rows produce no
    /// dispatch. Multiple occurrences can have the same snapshot digest.
    pub fn device_batch(&self) -> Option<usize> {
        self.batch
    }
    pub fn watch(&self) -> Option<&Watch> {
        self.watch.as_deref()
    }
    pub fn feature_watch(&self) -> Option<&Watch> {
        self.feature_watch.as_deref()
    }
    pub fn render(&self) -> &Render {
        &self.render
    }
    /// Independently saturate, evaluate and rank with the supplied host model.
    pub fn rebuild(&self, model: Option<&Model>) -> Result<Render> {
        self.rebuild_with(model.map(Ranker::Fixed))
    }
    pub fn rebuild_with(&self, ranker: Option<Ranker<'_>>) -> Result<Render> {
        if let Some(w) = &self.watch {
            w.verify()?;
        }
        if let Some(w) = &self.feature_watch {
            w.verify()?;
        }
        let reference = self.fresh()?;
        let fresh = match &self.features {
            Some((plan, keys)) => reference.score_impl(ranker, plan, keys.clone(), None, true),
            None if self.local_scores.is_some() => {
                reference.apply_local(self.local_scores.clone().unwrap())?
            }
            None => reference,
        };
        if self.input != fresh.input {
            return Err(err("ranker inputs differ from fresh lowering"));
        }
        Ok(fresh.render)
    }
    fn fresh(&self) -> Result<Self> {
        let fresh = self.view.rebuilt(false)?;
        Self::new(fresh.into(), self.policy.clone(), self.scope.clone())
    }

    /// Additional display fields must cover precisely this policy result in
    /// this graph instance. A key with a matching spelling is insufficient.
    pub fn check_details(&self, axis: &Axis) -> Result<()> {
        if !axis.belongs_to(&self.view)
            || axis.keys().len() != self.rows.keys.len()
            || axis
                .keys()
                .iter()
                .any(|k| !self.rows.keys.contains_key(std::slice::from_ref(k)))
        {
            return Err(err(
                "card details require the exact keys and snapshot of the card query",
            ));
        }
        Ok(())
    }
    pub fn uses_local_scores(&self) -> bool {
        self.local_scores.is_some()
    }

    pub(crate) fn with_scores(
        &self,
        axis: &Axis,
        scores: std::collections::BTreeMap<Ground, f64>,
    ) -> Result<Self> {
        if !axis.belongs_to(&self.view) {
            return Err(err("score axis belongs to a different snapshot"));
        }
        self.clone().apply_local(Rc::new(scores))
    }

    fn apply_local(mut self, scores: Rc<std::collections::BTreeMap<Ground, f64>>) -> Result<Self> {
        if scores.len() != self.render.items.len()
            || self.rows.keys.keys().any(|k| !scores.contains_key(&k[0]))
        {
            return Err(err("score keys must exactly match eligible card keys"));
        }
        let by_iri = scores
            .iter()
            .map(|(k, v)| Ok((super::iri(k)?, *v)))
            .collect::<Result<std::collections::BTreeMap<_, _>>>()?;
        for item in &mut self.render.items {
            item.score = Some(
                *by_iri
                    .get(&item.key[1])
                    .ok_or_else(|| err("missing score"))?,
            );
        }
        self.render.items.sort_by(|a, b| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(a.key.cmp(&b.key))
        });
        for (i, item) in self.render.items.iter_mut().enumerate() {
            item.rank = i + 1
        }
        self.render.ranking = "Ebo · keyed scores, canonical key order on ties".into();
        self.input = None;
        self.batch = None;
        self.features = None;
        self.feature_watch = None;
        self.local_scores = Some(scores);
        Ok(self)
    }

    /// This scripted host only previews a local event. It re-evaluates the
    /// selected policy against the current snapshot and cannot send messages.
    pub fn local_recheck(&self, key: &Key) -> Result<bool> {
        Ok(self
            .fresh()?
            .render
            .items
            .iter()
            .any(|item| &item.key == key))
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
        self.prepare_with(model, pattern, columns, None)
    }

    fn prepare_with(
        &self,
        model: &Model,
        pattern: &Plan,
        columns: Vec<Ground>,
        watch: Option<&Watch>,
    ) -> Result<Ranking> {
        if model.expected.query != self.scope || model.expected.mask.iter().any(|&keep| !keep) {
            return Err(err(
                "ranker must cover the entire eligible pool for this query",
            ));
        }
        let rows = self.rows.keys.keys().map(|k| k[0].clone()).collect();
        let axis = |keys| Axis::new("rdf", keys, self.view.identity());
        let (rows, cols) = (axis(rows)?, axis(columns.clone())?);
        let counts = match watch {
            Some(w) => Relation::watched_counts(w, rows, cols)?,
            None => Relation::lower(
                &self.view,
                pattern,
                rows,
                cols,
                Algebra::Natural,
                Permission::Exact,
            )?,
        };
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
        next.local_scores = None;
        next.features = Some(request.features.clone());
        next.input = Some(Rc::new(request.input.clone()));
        next.evaluated = request.input.header().dimensions[0];
        next.batch = None;
        next.feature_watch = None;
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
        self.score(model.map(Ranker::Fixed), features, columns, None)
    }
    pub fn rank_watch(
        &self,
        ranker: Option<Ranker<'_>>,
        watch: Rc<Watch>,
        columns: Vec<Ground>,
    ) -> Result<Self> {
        if !Rc::ptr_eq(&self.view, &watch.view) {
            return Err(err("feature watch belongs to another snapshot"));
        }
        Relation::check_watched_features(&watch)?;
        let mut out = self.score(ranker, &watch.plan, columns, Some(&watch));
        out.feature_watch = Some(watch);
        Ok(out)
    }
    pub(crate) fn score(
        &self,
        ranker: Option<Ranker<'_>>,
        features: &Plan,
        columns: Vec<Ground>,
        watch: Option<&Watch>,
    ) -> Self {
        self.score_impl(ranker, features, columns, watch, false)
    }
    fn score_impl(
        &self,
        ranker: Option<Ranker<'_>>,
        features: &Plan,
        columns: Vec<Ground>,
        watch: Option<&Watch>,
        reference: bool,
    ) -> Self {
        let outcome = (|| {
            let bound;
            let model = match ranker.ok_or_else(|| err("no ranker supplied"))? {
                Ranker::Fixed(m) => m,
                Ranker::Live(template) => {
                    bound = template.bind(self)?;
                    &bound
                }
            };
            let request = self.prepare_with(model, features, columns.clone(), watch)?;
            if let Some(Ranker::Live(host)) = ranker
                && !reference
            {
                let (scores, evaluated, batch) =
                    host.score(model, request.input(), watch.is_some())?;
                let mut result = self.ranked(&request, &scores)?;
                result.evaluated = evaluated;
                result.batch = batch;
                Ok(result)
            } else {
                // Rebuilds and pinned models always take the full path.
                let tape = model.forward(request.input(), Execution::Full)?;
                self.ranked(&request, tape.scores())
            }
        })();
        let mut result = outcome.unwrap_or_else(|e| {
            let mut next = self.clone();
            next.input = None;
            next.batch = None;
            next.feature_watch = None;
            next.render.items.sort_by(|a, b| a.key.cmp(&b.key));
            for (i, v) in next.render.items.iter_mut().enumerate() {
                v.score = None;
                v.rank = i + 1;
            }
            next.render.ranking = format!("key order · {e}");
            next
        });
        result.local_scores = None;
        result.features = Some((features.clone(), columns));
        result
    }
}
