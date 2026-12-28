//! Host-selected neural execution with an independent full CPU reference.
//! Store execution evidence apart from RDF frame contents and identities.
#[cfg(all(feature = "metal", target_os = "macos"))]
pub mod graph_sparse;
pub mod graph_vectors;
#[cfg(all(feature = "metal", target_os = "macos"))]
mod job;
#[cfg(all(feature = "metal", target_os = "macos"))]
mod metal;
#[cfg(all(feature = "metal", target_os = "macos"))]
use super::{Activation, ChoiceScope};
#[cfg(all(feature = "metal", target_os = "macos"))]
use job::Job;
#[cfg(all(feature = "metal", target_os = "macos"))]
pub use metal::Resident;
#[cfg(all(feature = "metal", target_os = "macos"))]
pub(crate) use metal::{Mapped, Matrix, Packed4, dense, dense_impl};

use super::{
    Backward, Dtype, Execution, Frame, Grant, Model, Result, Tolerance, invalid, math::Math,
    mismatch, numeric,
};
use crate::{
    Ground,
    algebra::Plan,
    tensor::{Algebra, Axis, Permission, Precision, Relation},
    view::View,
};
use serde::Serialize;
use serde_json::{Value as Json, json};
use std::{cell::RefCell, rc::Rc};

/// Say whether the backend was omitted at build time, rather than on this host.
#[cfg(not(all(feature = "metal", target_os = "macos")))]
pub(crate) fn metal_unavailable(platform: &'static str) -> &'static str {
    if cfg!(feature = "metal") {
        platform
    } else {
        "Metal backend is not enabled in this build"
    }
}

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Device {
    #[default]
    Cpu,
    Auto,
    Metal,
}

#[derive(Clone, Default)]
pub struct Runner {
    requested: Device,
    reports: Rc<RefCell<Vec<Json>>>,
    failure: Rc<RefCell<Option<crate::reason::Fault>>>,
}

#[derive(Debug)]
pub struct Output {
    pub input: Frame,
    pub scores: Frame,
    pub backward: Option<Backward>,
    pub training: Option<Training>,
}

#[derive(Debug)]
pub struct Training {
    pub before: f64,
    pub after: f64,
    pub rate: f64,
    pub model: Model,
    pub scores: Frame,
    pub gradients: Backward,
    // The next feature contract has the new model revision. The graph
    // factors remain immutable across updates and contain no host grant.
    next_input: Frame,
    factors: Option<Rc<Sparse>>,
}

/// The original model is never mutated. Each call consumes a fresh
/// authorized reverse pass tied to the forward score axis.
#[derive(Clone, Copy)]
pub enum Pass<'a> {
    Forward,
    Backward {
        grant: &'a Grant,
        cotangents: &'a [f64],
    },
    Train {
        grant: &'a Grant,
        targets: &'a [f64],
        rate: f64,
    },
}

#[derive(Debug)]
struct Sparse {
    revision: String,
    edges: String,
    rows: Vec<u32>,
    left: Vec<u32>,
    cols: Vec<u32>,
    right: Vec<u32>,
}

impl Sparse {
    fn new(a: &Relation, b: &Relation, revision: String, edges: String) -> Result<Self> {
        if a.columns() != Some(b.rows())
            || a.algebra() != Algebra::Boolean
            || b.algebra() != Algebra::Boolean
        {
            return Err(mismatch(
                "expected two Boolean relations with a shared RDF axis",
            ));
        }
        let columns = b
            .columns()
            .ok_or_else(|| mismatch("missing feature columns"))?;
        let mut rows = vec![0; a.rows().keys().len() + 1];
        let mut left = Vec::with_capacity(a.entries().len());
        for &(r, k) in a.entries().keys() {
            rows[r + 1] += 1;
            left.push(k as u32);
        }
        let mut cols = vec![0; columns.keys().len() + 1];
        for &(_, c) in b.entries().keys() {
            cols[c + 1] += 1;
        }
        for starts in [&mut rows, &mut cols] {
            for i in 1..starts.len() {
                starts[i] += starts[i - 1];
            }
        }
        let mut cursor = cols.clone();
        let mut right = vec![0; b.entries().len()];
        for &(k, c) in b.entries().keys() {
            right[cursor[c] as usize] = k as u32;
            cursor[c] += 1;
        }
        Ok(Self {
            revision,
            edges,
            rows,
            left,
            cols,
            right,
        })
    }
}

struct Raw {
    device: String,
    passes: Vec<&'static str>,
    counts: Option<Vec<f64>>,
    scores: Vec<f64>,
    dx: Vec<f64>,
    dw: Vec<f64>,
    updated: Vec<f64>,
    rescored: Vec<f64>,
}

fn axis(keys: &[String], view: &View) -> Result<Axis> {
    let entries = keys
        .iter()
        .map(|k| Ground::Iri(oxrdf::NamedNode::new_unchecked(k.as_str()).into()))
        .collect();
    Axis::new("rdf", entries, view.identity())
}

fn loss(scores: &Frame, targets: &[f64]) -> Result<f64> {
    let total: f64 = scores
        .values()
        .iter()
        .zip(targets)
        .zip(&scores.header().mask)
        .filter(|(_, ok)| **ok)
        .map(|((&y, &t), _)| 0.5 * (y - t) * (y - t))
        .sum();
    if !total.is_finite() {
        return Err(numeric("loss outside Float64"));
    }
    Ok(total)
}

fn revised(model: &Model, params: &[f64]) -> Result<Model> {
    let mut next = model.clone();
    let (&bias, weights) = params.split_last().ok_or_else(|| invalid("empty update"))?;
    next.bias = bias;
    next.weights = weights.to_owned();
    next.expected.revision = format!("urn:ebo:update:{}", next.identity()?);
    next.validate()?;
    Ok(next)
}

impl Training {
    pub fn report(&self) -> Json {
        json!({"lossBefore":self.before,"lossAfter":self.after,"rate":self.rate,
            "weights":self.model.weights,"bias":self.model.bias,"revision":self.model.expected.revision,
            "scores":self.scores.values(),"parameterGradients":self.gradients.parameters.values(),
            "featureGradients":self.gradients.features.values()})
    }
}

fn cpu(
    model: &Model,
    input: &Frame,
    sparse: Option<&Sparse>,
    grant: Option<&Grant>,
    incoming: Option<&[f64]>,
    rate: Option<f64>,
) -> Result<Raw> {
    let tape = model.forward(input, Execution::Full)?;
    let mut raw = Raw {
        device: "CPU reference".into(),
        passes: if sparse.is_some() {
            vec!["counts", "forward"]
        } else {
            vec!["forward"]
        },
        counts: sparse.map(|_| input.values().to_vec()),
        scores: tape.scores().values().to_vec(),
        dx: vec![],
        dw: vec![],
        updated: vec![],
        rescored: vec![],
    };
    if let Some(dy) = incoming {
        let values = derivatives(model, &raw.scores, dy, rate.is_some())?;
        let frame = Frame::new(model.cotangent_header(tape.scores())?, values)?;
        let grad = tape.backward(
            &frame,
            grant.ok_or_else(|| super::denied("missing return grant"))?,
        )?;
        raw.dx = grad.features.values().to_vec();
        raw.dw = grad.parameters.values().to_vec();
        raw.passes.extend(["reverse", "parameters"]);
        if let Some(r) = rate {
            let math = Math(model.precision);
            raw.updated = model
                .weights
                .iter()
                .chain([&model.bias])
                .zip(&raw.dw)
                .map(|(&x, &d)| math.sub(math.cast(x)?, math.mul(d, r)?))
                .collect::<Result<Vec<_>>>()?;
            let next = revised(model, &raw.updated)?;
            let next_input = Frame::new(next.expected.clone(), input.values().to_vec())?;
            raw.rescored = next
                .forward(&next_input, Execution::Full)?
                .scores()
                .values()
                .to_vec();
            raw.passes.push("rescore");
        }
    }
    Ok(raw)
}

fn derivatives(model: &Model, scores: &[f64], incoming: &[f64], train: bool) -> Result<Vec<f64>> {
    if !train {
        return Ok(incoming.to_vec());
    }
    let math = Math(model.precision);
    scores
        .iter()
        .zip(incoming)
        .zip(&model.expected.mask)
        .map(
            |((&y, &t), &active)| {
                if active { math.sub(y, t) } else { Ok(0.) }
            },
        )
        .collect()
}

#[cfg(any(all(feature = "metal", target_os = "macos"), test))]
fn compare(raw: &Raw, reference: &Raw, tolerance: Tolerance, exact_scores: bool) -> Result<f64> {
    if raw.counts != reference.counts {
        return Err(numeric("feature counts differ from exact RDF contraction"));
    }
    if exact_scores
        && raw
            .scores
            .iter()
            .zip(&reference.scores)
            .any(|(x, y)| x.to_bits() != y.to_bits())
    {
        return Err(numeric("this observation requires identical score bits"));
    }
    let mut max = 0.0f64;
    for (a, b) in [
        (&raw.scores, &reference.scores),
        (&raw.dx, &reference.dx),
        (&raw.dw, &reference.dw),
        (&raw.updated, &reference.updated),
        (&raw.rescored, &reference.rescored),
    ] {
        max = max.max(tolerance.check(a, b)?);
    }
    Ok(max)
}

impl Runner {
    pub fn new(requested: Device) -> Self {
        Self {
            requested,
            ..Self::default()
        }
    }
    /// Surface device errors even when a presentation layer can display
    /// a deterministic unranked fallback.
    pub fn check(&self) -> Result<()> {
        if let Some(error) = self.failure.borrow().as_ref() {
            return Err(error.clone());
        }
        Ok(())
    }
    pub fn requested(&self) -> Device {
        self.requested
    }
    pub fn receipts(&self) -> Vec<Json> {
        self.reports.borrow().clone()
    }
    /// Stream evidence out of long-lived sessions after each batch.
    pub fn take_receipts(&self) -> Vec<Json> {
        std::mem::take(&mut *self.reports.borrow_mut())
    }
    pub(crate) fn last_receipt(&self) -> Option<usize> {
        self.reports.borrow().len().checked_sub(1)
    }

    pub fn graph(
        &self,
        model: &Model,
        view: &View,
        plan: &Plan,
        snapshot: &str,
        pass: Pass<'_>,
    ) -> Result<Output> {
        model.validate()?;
        let [rows, cols] = &model.expected.axes;
        let (left, right, edges) =
            Relation::factors(view, plan, axis(rows, view)?, axis(cols, view)?)?;
        let exact = left.contract(&right, Algebra::Natural, Permission::Exact)?;
        let input = model.features_from_counts(snapshot, view, &exact)?;
        let sparse = Sparse::new(&left, &right, crate::execution::revision(view), edges)?;
        self.compute(model, &input, Some(Rc::new(sparse)), pass, false)
    }

    /// Reuse a frozen batch at the new parameter revision. Requiring the
    /// original updated scores prevents a stale or cross-device cotangent
    /// from silently changing the point of differentiation.
    pub fn resume(&self, step: &Training, pass: Pass<'_>) -> Result<Output> {
        let binding = step
            .factors
            .as_deref()
            .map(|s| (s.revision.as_str(), s.edges.as_str()));
        step.scores
            .header()
            .require(&step.model.bound_score_header(&step.next_input, binding)?)?;
        let result = self.compute(
            &step.model,
            &step.next_input,
            step.factors.clone(),
            pass,
            false,
        )?;
        if step.scores.encode()?.id() != result.scores.encode()?.id() {
            return Err(mismatch(
                "continued training requires the same forward score receipt",
            ));
        }
        Ok(result)
    }

    pub fn run(&self, model: &Model, input: &Frame, pass: Pass<'_>) -> Result<Output> {
        self.compute(model, input, None, pass, false)
    }

    pub fn exact_scores(&self, model: &Model, input: &Frame) -> Result<Frame> {
        self.compute(model, input, None, Pass::Forward, true)
            .map(|r| r.scores)
    }

    fn compute(
        &self,
        model: &Model,
        input: &Frame,
        factors: Option<Rc<Sparse>>,
        pass: Pass<'_>,
        exact_scores: bool,
    ) -> Result<Output> {
        let sparse = factors.as_deref();
        let binding = sparse.map(|s| (s.revision.as_str(), s.edges.as_str()));
        let header = model.bound_score_header(input, binding)?;
        let (grant, vector, rate) = match pass {
            Pass::Forward => (None, None, None),
            Pass::Backward { grant, cotangents } => (Some(grant), Some(cotangents), None),
            Pass::Train {
                grant,
                targets,
                rate,
            } => (
                Some(grant),
                Some(targets),
                Some(Math(model.precision).cast(rate)?),
            ),
        };
        if let Some(g) = grant {
            model.authorize(g)?;
        }
        if rate.is_some_and(|r| r <= 0.0) {
            return Err(invalid("learning rate must be positive"));
        }
        let incoming = vector
            .map(|v| {
                if v.len() != header.dimensions[0] {
                    return Err(mismatch("upstream vector length differs from score axis"));
                }
                v.iter()
                    .map(|&x| Math(model.precision).cast(x))
                    .collect::<Result<Vec<_>>>()
            })
            .transpose()?;
        let values = incoming.as_deref();
        let reference = cpu(model, input, sparse, grant, values, rate)?;
        let tolerance = Tolerance::for_dtype(model.precision);
        let hardware = || -> Result<(Raw, f64)> {
            if model.precision != Precision::Float32 || model.expected.dtype == Dtype::Float64 {
                return Err(numeric(
                    "Metal requires a Float32 model with Int32 or Float32 features",
                ));
            }
            #[cfg(all(feature = "metal", target_os = "macos"))]
            {
                let job = Job::new(model, input, sparse, values, rate);
                let raw = metal::run(&job).map_err(numeric)?;
                let error = compare(&raw, &reference, tolerance, exact_scores)?;
                Ok((raw, error))
            }
            #[cfg(not(all(feature = "metal", target_os = "macos")))]
            {
                Err(numeric(metal_unavailable(
                    "Metal is unavailable on this platform",
                )))
            }
        };
        let (raw, actual, fallback, max) = if self.requested == Device::Cpu {
            (reference, Device::Cpu, None, 0.)
        } else {
            match hardware() {
                Ok((raw, max)) => (raw, Device::Metal, None, max),
                Err(e) if self.requested == Device::Auto => {
                    (reference, Device::Cpu, Some(e.message), 0.)
                }
                Err(e) => {
                    self.failure.replace(Some(e.clone()));
                    return Err(e);
                }
            }
        };
        let counts = if let Some(v) = raw.counts {
            Frame::new(input.header().clone(), v)?
        } else {
            input.clone()
        };
        let scores = Frame::new(header, raw.scores)?;
        let mut out = Output {
            input: counts,
            scores,
            backward: None,
            training: None,
        };
        if let Some(v) = values {
            let dy = derivatives(model, out.scores.values(), v, rate.is_some())?;
            let incoming = Frame::new(model.cotangent_header(&out.scores)?, dy)?;
            let [fh, ph] = model.gradient_headers(&incoming)?;
            let grad = Backward {
                features: Frame::new(fh, raw.dx)?,
                parameters: Frame::new(ph, raw.dw)?,
                pooled: incoming
                    .values()
                    .iter()
                    .zip(&model.expected.mask)
                    .filter_map(|(&x, &keep)| keep.then_some(x))
                    .collect(),
            };
            if let Some(r) = rate {
                let next = revised(model, &raw.updated)?;
                let next_input = Frame::new(next.expected.clone(), input.values().to_vec())?;
                let scores =
                    Frame::new(next.bound_score_header(&next_input, binding)?, raw.rescored)?;
                out.training = Some(Training {
                    before: loss(&out.scores, v)?,
                    after: loss(&scores, v)?,
                    rate: r,
                    model: next,
                    scores,
                    gradients: grad,
                    next_input,
                    factors: factors.clone(),
                });
            } else {
                out.backward = Some(grad);
            }
        }
        self.reports.borrow_mut().push(json!({"requested":self.requested,"actual":actual,"device":raw.device,
            "fallback":fallback,"passes":raw.passes,"dimensions":model.expected.dimensions,"model":model.identity()?,
            "input":input.encode()?.id(),"snapshot":model.expected.snapshot,"draw":model.expected.draw,"precision":model.precision,
            "sparseWords":sparse.map(|s|s.rows.len()+s.cols.len()+s.left.len()+s.right.len()),
            "exactCounts":sparse.is_some(),"exactScores":exact_scores,"maxAbsError":max,
            "graphRevision":sparse.map(|s|&s.revision),"featurePlan":sparse.map(|s|&s.edges),
            "response":out.scores.encode()?.id(),"reference":"cpu-full","tolerance":tolerance}));
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Raw {
        Raw {
            device: "test".into(),
            passes: vec![],
            counts: Some(vec![2.]),
            scores: vec![0.0],
            dx: vec![1.],
            dw: vec![0.5, 1.],
            updated: vec![1.5, -0.5],
            rescored: vec![2.5],
        }
    }

    #[test]
    fn independent_observers_have_different_substitution_contracts() {
        let reference = sample();
        let tol = Tolerance::for_dtype(Precision::Float32);
        let mut candidate = sample();
        candidate.scores[0] = -0.;
        assert!(compare(&candidate, &reference, tol, false).is_ok());
        assert!(compare(&candidate, &reference, tol, true).is_err());
        candidate.scores[0] = 1e-7;
        assert_eq!(compare(&candidate, &reference, tol, false).unwrap(), 1e-7);
        assert!(compare(&candidate, &reference, tol, true).is_err());
        for bad in 0..6 {
            let mut c = sample();
            match bad {
                0 => c.counts = Some(vec![2.0000001]),
                1 => c.scores.clear(),
                2 => c.dx[0] = f64::NAN,
                3 => c.dw[1] += 1.,
                4 => c.updated[0] = f64::INFINITY,
                _ => c.rescored[0] = -2.5,
            }
            assert!(compare(&c, &reference, tol, false).is_err());
        }
    }
}
