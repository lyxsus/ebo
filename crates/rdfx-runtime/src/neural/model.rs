//! A pointwise affine model with optional tanh and an explicit draw.
//! The returned tape is consumed by a single authorized reverse pass.
use super::{
    Dtype, Frame, Header, Result, Role, denied,
    frame::{AXIS, iri},
    invalid,
    math::Math,
    mismatch,
};
use crate::{
    Ground,
    tensor::{Algebra, Precision, Relation},
    view::View,
};
use rdfx_modules::content_id;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const BIAS: &str = "urn:rdfx:neural:bias";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Activation {
    Identity,
    Tanh,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ChoiceScope {
    Shared,
    PerRow,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Model {
    pub expected: Header,
    pub precision: Precision,
    pub weights: Vec<f64>,
    pub bias: f64,
    pub activation: Activation,
    pub score_key: String,
    pub score_space: String,
    pub choice_scope: ChoiceScope,
    /// Frozen multiplier(s) for the declared draw. No endpoint resamples.
    pub multipliers: Vec<f64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Execution {
    Full,
    Reuse,
}

/// Admitted by the host. Never decoded from a feature header.
#[derive(Debug)]
pub struct Grant(String);
impl Grant {
    pub fn for_route(id: impl Into<String>) -> Self {
        Self(id.into())
    }
}

#[derive(Debug)]
pub struct Forward<'m> {
    model: &'m Model,
    scores: Frame,
    route: Vec<Option<usize>>,
    // One contiguous feature row and one local Jacobian per evaluation.
    features: Vec<f64>,
    jacobian: Vec<f64>,
    weights: Vec<f64>,
}

#[derive(Debug)]
pub struct Backward {
    pub features: Frame,
    pub parameters: Frame,
    pub pooled: Vec<f64>,
}

impl Model {
    pub fn validate(&self) -> Result<()> {
        self.expected.validate()?;
        let [rows, cols] = self.expected.dimensions;
        if self.expected.role != Role::Features {
            return Err(invalid("model requires a feature contract"));
        }
        iri(&self.score_key)?;
        iri(&self.score_space)?;
        if cols >= AXIS || self.expected.axes[1].iter().any(|k| k == BIAS) {
            return Err(invalid(
                "parameter axis must have room for the reserved bias key",
            ));
        }
        if self.weights.len() != cols {
            return Err(mismatch("expected one model weight per feature"));
        }
        let required = if self.choice_scope == ChoiceScope::Shared {
            1
        } else {
            rows
        };
        if self.multipliers.len() != required {
            return Err(mismatch("wrong multiplier count for choice scope"));
        }
        let math = Math(self.precision);
        for &x in self
            .weights
            .iter()
            .chain(&self.multipliers)
            .chain([&self.bias])
        {
            math.cast(x)?;
        }
        Ok(())
    }
    /// Bind a graph-derived count matrix to this feature contract. The host
    /// supplies the public IRI it assigned to the local view and chooses the
    /// feature query. The relation must carry that actual view on both axes.
    /// This conversion does not infer a stable identifier from a file path.
    pub fn features_from_counts(
        &self,
        snapshot_iri: &str,
        view: &View,
        counts: &Relation,
    ) -> Result<Frame> {
        self.validate()?;
        let h = &self.expected;
        if h.snapshot != snapshot_iri {
            return Err(mismatch("stale snapshot for count features"));
        }
        if h.dtype != Dtype::Int32 || counts.algebra() != Algebra::Natural {
            return Err(mismatch(
                "count features require a Natural relation and Int32 contract",
            ));
        }
        let columns = counts
            .columns()
            .ok_or_else(|| mismatch("expected a feature matrix"))?;
        for (axis, expected) in [counts.rows(), columns].into_iter().zip(&h.axes) {
            if !axis.belongs_to(view) {
                return Err(mismatch(
                    "feature axis does not belong to the selected view",
                ));
            }
            if axis.space() != "rdf"
                || axis.keys().len() != expected.len()
                || !axis
                    .keys()
                    .iter()
                    .zip(expected)
                    .all(|(key, name)| matches!(key, Ground::Iri(iri) if iri.as_str() == name))
            {
                return Err(mismatch("expected RDF feature keys in contract order"));
            }
        }
        let [rows, cols] = h.dimensions;
        let mut values = vec![0.; rows * cols];
        for (&(r, c), &count) in counts.entries() {
            let n =
                i32::try_from(count).map_err(|_| super::numeric("feature count exceeds Int32"))?;
            values[r * cols + c] = f64::from(n);
        }
        Frame::new(h.clone(), values)
    }

    pub fn authorize(&self, grant: &Grant) -> Result<()> {
        self.validate()?;
        match &self.expected.return_path {
            Some(r) if r.id == grant.0 => Ok(()),
            _ => Err(denied(
                "backward requires a matching host grant and a declared route",
            )),
        }
    }
    /// A contract fingerprint includes the parameter values and frozen draws.
    pub fn identity(&self) -> Result<String> {
        self.validate()?;
        Ok(content_id(&serde_json::to_vec(self).map_err(invalid)?))
    }

    fn reply(&self, role: Role, parent: String) -> Result<Header> {
        let mut h = self.expected.clone();
        h.id = format!("urn:rdfx:neural:{role:?}:{parent}");
        h.role = role;
        h.dtype = Dtype::from(self.precision);
        h.return_path = None;
        h.parent = Some(parent);
        match role {
            Role::Scores | Role::Cotangents => {
                h.space = self.score_space.clone();
                h.axes[1] = vec![self.score_key.clone()];
            }
            Role::FeatureGradients => (),
            Role::ParameterGradients => {
                h.space = format!("urn:rdfx:parameters:{}", self.identity()?);
                h.axes[0] = vec![self.score_key.clone()];
                h.axes[1].push(BIAS.into());
                h.mask = vec![true];
            }
            Role::Features => return Err(invalid("a reply cannot be another feature request")),
        }
        h.dimensions = [h.axes[0].len(), h.axes[1].len()];
        h.validate()?;
        Ok(h)
    }
    pub fn score_header(&self, input: &Frame) -> Result<Header> {
        self.bound_score_header(input, None)
    }
    pub(super) fn bound_score_header(
        &self,
        input: &Frame,
        graph: Option<(&str, &str)>,
    ) -> Result<Header> {
        input.header().require(&self.expected)?;
        let binding = format!("{}:{}", self.identity()?, input.encode()?.id());
        let parent = match graph {
            Some((revision, edges)) => {
                crate::execution::digest(&("rdfx/counts/v1", binding, revision, edges))
            }
            None => content_id(binding.as_bytes()),
        };
        self.reply(Role::Scores, parent)
    }
    pub fn cotangent_header(&self, scores: &Frame) -> Result<Header> {
        if scores.header().role != Role::Scores {
            return Err(mismatch("expected scores"));
        }
        self.reply(Role::Cotangents, scores.encode()?.id())
    }
    pub fn gradient_headers(&self, incoming: &Frame) -> Result<[Header; 2]> {
        if incoming.header().role != Role::Cotangents {
            return Err(mismatch("expected cotangents"));
        }
        let parent = incoming.encode()?.id();
        Ok([
            self.reply(Role::FeatureGradients, parent.clone())?,
            self.reply(Role::ParameterGradients, parent)?,
        ])
    }

    pub fn forward(&self, frame: &Frame, plan: Execution) -> Result<Forward<'_>> {
        let header = self.score_header(frame)?;
        let math = Math(self.precision);
        let weights = self
            .weights
            .iter()
            .map(|&x| math.cast(x))
            .collect::<Result<Vec<_>>>()?;
        let bias = math.cast(self.bias)?;
        let rows = self.expected.dimensions[0];
        let mut route = Vec::with_capacity(rows);
        let mut features = vec![];
        let mut jacobian = vec![];
        let mut values = vec![0.; rows];
        let mut seen = HashMap::new();
        let reuse = plan == Execution::Reuse && self.choice_scope == ChoiceScope::Shared;
        for (i, row) in frame.rows().enumerate() {
            if !header.mask[i] {
                route.push(None);
                continue;
            }
            // Keep signed zeros distinct. Deduplication is conservative even
            // when different inputs would round to one representation.
            let bits = reuse.then(|| row.iter().map(|x| x.to_bits()).collect::<Vec<_>>());
            if let Some(&(index, y)) = bits.as_ref().and_then(|k| seen.get(k)) {
                route.push(Some(index));
                values[i] = y;
                continue;
            }
            let mut z = bias;
            for (&v, &w) in row.iter().zip(&weights) {
                let x = math.cast(v)?;
                features.push(x);
                z = math.add(z, math.mul(x, w)?)?;
            }
            let gate = math.cast(
                self.multipliers[if self.choice_scope == ChoiceScope::Shared {
                    0
                } else {
                    i
                }],
            )?;
            let (y, dy) = match self.activation {
                Activation::Identity => (z, 1.),
                Activation::Tanh => {
                    let y = math.tanh(z)?;
                    (y, math.sub(1., math.mul(y, y)?)?)
                }
            };
            values[i] = math.mul(gate, y)?;
            route.push(Some(jacobian.len()));
            jacobian.push(math.mul(gate, dy)?);
            if let Some(bits) = bits {
                seen.insert(bits, (jacobian.len() - 1, values[i]));
            }
        }
        Ok(Forward {
            model: self,
            scores: Frame::new(header, values)?,
            route,
            features,
            jacobian,
            weights,
        })
    }
}

impl Forward<'_> {
    pub fn scores(&self) -> &Frame {
        &self.scores
    }
    pub fn route(&self) -> &[Option<usize>] {
        &self.route
    }
    pub fn evaluated(&self) -> usize {
        self.jacobian.len()
    }
    pub fn tape_bytes(&self) -> usize {
        self.route.capacity() * size_of::<Option<usize>>()
            + (self.features.capacity() + self.jacobian.capacity() + self.weights.capacity())
                * size_of::<f64>()
    }
    pub fn backward(self, incoming: &Frame, grant: &Grant) -> Result<Backward> {
        self.model.authorize(grant)?;
        incoming
            .header()
            .require(&self.model.cotangent_header(&self.scores)?)?;
        let [feature_header, parameter_header] = self.model.gradient_headers(incoming)?;
        let [rows, cols] = feature_header.dimensions;
        let math = Math(self.model.precision);
        let mut pooled = vec![0.; self.evaluated()];
        let mut dx = vec![0.; rows * cols];
        for (i, (&grad, slot)) in incoming.values().iter().zip(self.route).enumerate() {
            if let Some(j) = slot {
                pooled[j] = math.add(pooled[j], grad)?;
                // The same primal input may have arrived through different
                // variables. Return each recipient's own feature cotangent.
                let dz = math.mul(grad, self.jacobian[j])?;
                for k in 0..cols {
                    dx[i * cols + k] = math.mul(dz, self.weights[k])?;
                }
            }
        }
        let mut dw = vec![0.; cols + 1];
        for (i, (&g, features)) in pooled
            .iter()
            .zip(self.features.chunks_exact(cols))
            .enumerate()
        {
            let dz = math.mul(g, self.jacobian[i])?;
            for (j, &x) in features.iter().enumerate() {
                dw[j] = math.add(dw[j], math.mul(dz, x)?)?;
            }
            dw[cols] = math.add(dw[cols], dz)?;
        }
        Ok(Backward {
            features: Frame::new(feature_header, dx)?,
            parameters: Frame::new(parameter_header, dw)?,
            pooled,
        })
    }
}
