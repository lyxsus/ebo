use super::{Cards, Result, err, hash};
use crate::neural::{ChoiceScope, Dtype, Execution, Frame, Model};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
};

/// Only the host can opt into a live contract. Its original first axis is
/// an allowlist. The query, feature axis, model revision and draw stay fixed.
#[derive(Clone)]
pub struct LiveRanker {
    template: Model,
    allowed: BTreeSet<String>,
    runner: Option<crate::neural::device::Runner>,
    // Only the last successfully computed eligible batch is retained.
    previous: RefCell<BTreeMap<String, (Vec<u64>, f64)>>,
}

impl LiveRanker {
    pub fn new(template: Model) -> Result<Self> {
        template.validate()?;
        let h = &template.expected;
        if template.choice_scope != ChoiceScope::Shared
            || h.dtype != Dtype::Int32
            || h.return_path.is_some()
            || h.mask.iter().any(|keep| !keep)
        {
            return Err(err(
                "live ranking requires unmasked Int32 counts, a shared draw and no backward route",
            ));
        }
        let allowed = h.axes[0].iter().cloned().collect();
        Ok(Self {
            template,
            allowed,
            runner: None,
            previous: Default::default(),
        })
    }

    pub fn with_device(mut self, runner: crate::neural::device::Runner) -> Self {
        self.previous = Default::default();
        self.runner = Some(runner);
        self
    }

    pub fn bind(&self, cards: &Cards) -> Result<Model> {
        if cards.scope() != self.template.expected.query {
            return Err(err("live ranker belongs to another query"));
        }
        let keys = cards
            .rows()
            .keys
            .keys()
            .map(|row| row[0].text().to_owned())
            .collect::<Vec<_>>();
        if keys.is_empty() || keys.iter().any(|key| !self.allowed.contains(key)) {
            return Err(err(
                "empty shortlist or reviewer outside the live ranker allowlist",
            ));
        }
        let mut model = self.template.clone();
        let h = &mut model.expected;
        h.id = format!(
            "urn:rdfx:live:{}",
            hash((&h.id, &cards.render().base, &keys))
        );
        h.snapshot.clone_from(&cards.render().base);
        h.dimensions[0] = keys.len();
        h.mask = vec![true; keys.len()];
        h.axes[0] = keys;
        model.validate()?;
        Ok(model)
    }

    /// Within this immutable pointwise scorer, each score depends on the
    /// row, one fixed multiplier and the frozen parameters. No response
    /// packet or backward tape can cross the snapshot boundary.
    pub(super) fn score(
        &self,
        model: &Model,
        input: &Frame,
        reuse: bool,
    ) -> Result<(Frame, usize, Option<usize>)> {
        if !reuse {
            let scores = if let Some(runner) = &self.runner {
                runner.exact_scores(model, input)?
            } else {
                model.forward(input, Execution::Full)?.scores().clone()
            };
            return Ok((scores, model.expected.dimensions[0], self.last_receipt()));
        }
        let header = model.score_header(input)?;
        let mut values = vec![0.0; header.dimensions[0]];
        let mut changed = Vec::new();
        let mut batch = Vec::new();
        let mut current = BTreeMap::new();
        let keys = &header.axes[0];
        let prior = self.previous.borrow();
        for (i, (key, row)) in keys.iter().zip(input.rows()).enumerate() {
            let bits = row.iter().map(|v| v.to_bits()).collect::<Vec<_>>();
            if let Some((_, y)) = prior.get(key).filter(|(old, _)| old == &bits) {
                values[i] = *y;
            } else {
                changed.push(i);
                batch.extend_from_slice(row);
            }
            current.insert(key.clone(), (bits, values[i]));
        }
        drop(prior);
        if !changed.is_empty() {
            let mut part = model.clone();
            let h = &mut part.expected;
            h.axes[0] = changed.iter().map(|&i| keys[i].clone()).collect();
            h.id = format!("urn:rdfx:batch:{}", hash((&h.id, &h.axes[0])));
            h.dimensions[0] = changed.len();
            h.mask = vec![true; changed.len()];
            let frame = Frame::new(h.clone(), batch)?;
            let prediction = if let Some(runner) = &self.runner {
                runner.exact_scores(&part, &frame)?
            } else {
                part.forward(&frame, Execution::Full)?.scores().clone()
            };
            for (&i, &score) in changed.iter().zip(prediction.values()) {
                values[i] = score;
                current.get_mut(&keys[i]).unwrap().1 = score;
            }
        }
        let scores = Frame::new(header, values)?;
        self.previous.replace(current);
        let receipt = if changed.is_empty() {
            None
        } else {
            self.last_receipt()
        };
        Ok((scores, changed.len(), receipt))
    }

    fn last_receipt(&self) -> Option<usize> {
        self.runner.as_ref()?.last_receipt()
    }
}
