//! Host capabilities are installed once, before any module binding is forced.
//! No source expression can load a model or grant itself a return route.
use super::{Engine, Env, Value};
use crate::{
    Ground,
    neural::{
        Dtype, Frame, Grant, Model,
        device::{Pass, Runner},
    },
    reason::Fault,
    tensor::{Axis, Float, Keyed, Precision},
    view::Data,
};
use num_traits::ToPrimitive;
use oxrdf::NamedNode;
use rdfx_syntax::Node;
use std::sync::Arc;

type Result<T> = std::result::Result<T, Fault>;
fn err(msg: &str) -> Fault {
    Fault::new("N001", msg)
}
fn denied(msg: &str) -> Fault {
    Fault::new("N004", msg)
}

pub(super) fn axis(frame: &Frame, dimension: usize) -> Result<Axis> {
    let h = frame.header();
    // The same row labels can occur under another model, mask or draw.
    // Bind the axis to the content of this exact forward receipt.
    let keys = h.axes[dimension]
        .iter()
        .map(|key| Ground::Iri(Arc::new(NamedNode::new_unchecked(key.as_str()))))
        .collect();
    Axis::new(
        format!("{} axis {dimension}", h.space),
        keys,
        format!("urn:rdfx:receipt:{}", frame.encode()?.id()),
    )
}

pub(super) fn entries(f: &Frame) -> Result<Value> {
    let scalar = |&v: &f64| match f.header().dtype {
        Dtype::Int32 => Ok(Value::Integer(v as i64)),
        Dtype::Float32 => Float::new(Precision::Float32, v).map(Value::Float),
        Dtype::Float64 => Float::new(Precision::Float64, v).map(Value::Float),
    };
    f.rows()
        .map(|r| r.iter().map(scalar).collect::<Result<_>>().map(Value::List))
        .collect::<Result<_>>()
        .map(Value::List)
}

fn reverse(
    model: &Model,
    grant: Option<&Grant>,
    vector: &Keyed,
    rate: Option<&Value>,
    previous: Option<&Frame>,
    mut compute: impl FnMut(Pass<'_>) -> Result<crate::neural::device::Output>,
) -> Result<Value> {
    let permit = grant
        .ok_or_else(|| denied("reverse execution requires --allow-backward for this route"))?;
    model.authorize(permit)?;
    let forward;
    let scores = match previous {
        Some(frame) => frame,
        None => {
            forward = compute(Pass::Forward)?;
            &forward.scores
        }
    };
    if &axis(scores, 0)? != vector.axis() {
        return Err(Fault::new(
            "N002",
            "gradient requires the ordered keys of this score frame",
        ));
    }
    let v = vector
        .values()
        .iter()
        .map(|n| n.to_f64().ok_or_else(|| err("cotangent outside Float64")))
        .collect::<Result<Vec<_>>>()?;
    let pass = if let Some(vrate) = rate {
        let rate = match vrate {
            Value::Float(x) => x.value(),
            _ => super::tensor::number(vrate)?
                .to_f64()
                .ok_or_else(|| err("learning rate outside Float64"))?,
        };
        Pass::Train {
            grant: permit,
            targets: &v,
            rate,
        }
    } else {
        Pass::Backward {
            grant: permit,
            cotangents: &v,
        }
    };
    let output = compute(pass)?;
    if axis(&output.scores, 0)? != *vector.axis() {
        return Err(Fault::new(
            "N002",
            "score identity changed during reverse execution",
        ));
    }
    if let Some(training) = output.training {
        Ok(Value::Training(training.into()))
    } else {
        Ok(Value::Backward(
            output
                .backward
                .ok_or_else(|| err("missing pullback"))?
                .into(),
        ))
    }
}

impl Engine<'_> {
    pub fn with_device(mut self, runner: Runner) -> Result<Self> {
        if !self.cache.is_empty()
            || self.device.is_some()
            || self.live_ranker.is_some()
            || self.scorer.is_some()
        {
            return Err(denied("install the device before any scorer or evaluation"));
        }
        self.device = Some(runner);
        Ok(self)
    }

    /// Install one validated local scorer. The authorization is never a
    /// member of the language namespace. Bindings cannot change it.
    pub fn with_scorer(mut self, model: Model, grant: Option<Grant>) -> Result<Self> {
        if !self.cache.is_empty() || self.scorer.is_some() || self.live_ranker.is_some() {
            return Err(denied("set a scorer only on a fresh engine"));
        }
        model.validate()?;
        if let Some(g) = &grant {
            model.authorize(g)?;
        }
        self.scorer = Some((model, grant));
        Ok(self)
    }

    /// Enable only local ranking. This does not authorize ordinary model
    /// calls, message dispatch or backward routes.
    pub fn with_live_ranker(mut self, ranker: crate::interactive::LiveRanker) -> Result<Self> {
        if !self.cache.is_empty() || self.scorer.is_some() || self.live_ranker.is_some() {
            return Err(denied("set a ranker only on a fresh engine"));
        }
        self.live_ranker = Some(if let Some(device) = &self.device {
            ranker.with_device(device.clone())
        } else {
            ranker
        });
        Ok(self)
    }

    pub(super) fn message_value(
        &mut self,
        env: &Env,
        node: &Node,
        name: &str,
        args: &[Value],
    ) -> rdfx_modules::Result<Value> {
        let result = (|| -> Result<Value> {
            let runner = self.device.clone().unwrap_or_default();
            match (name, args) {
                ("continueTraining", [Value::Training(step), Value::Keyed(targets), rate]) => {
                    let grant = self.scorer.as_ref().and_then(|(_, g)| g.as_ref());
                    reverse(
                        &step.model,
                        grant,
                        targets,
                        Some(rate),
                        Some(&step.scores),
                        |pass| runner.resume(step, pass),
                    )
                }
                ("updatedScores", [Value::Training(step)]) => {
                    Ok(Value::Frame(step.scores.clone().into()))
                }
                ("lossBefore" | "lossAfter", [Value::Training(step)]) => {
                    Ok(Value::Float(Float::new(
                        Precision::Float64,
                        if name == "lossBefore" {
                            step.before
                        } else {
                            step.after
                        },
                    )?))
                }
                ("featureGradients", [Value::Training(step)]) => {
                    Ok(Value::Frame(step.gradients.features.clone().into()))
                }
                ("parameterGradients", [Value::Training(step)]) => {
                    Ok(Value::Frame(step.gradients.parameters.clone().into()))
                }
                (
                    "scoreGraph" | "graphPullback" | "trainGraph",
                    [
                        Value::Snapshot(view),
                        Value::Pattern(plan),
                        Value::Iri(snapshot),
                        rest @ ..,
                    ],
                ) => {
                    let (model, grant) = self
                        .scorer
                        .as_ref()
                        .ok_or_else(|| denied("a host model is required. Supply --model"))?;
                    let compute =
                        |pass: Pass<'_>| runner.graph(model, view, plan, snapshot.as_str(), pass);
                    match (name, rest) {
                        ("scoreGraph", []) => {
                            Ok(Value::Frame(compute(Pass::Forward)?.scores.into()))
                        }
                        ("graphPullback", [Value::Keyed(dy)]) => {
                            reverse(model, grant.as_ref(), dy, None, None, compute)
                        }
                        ("trainGraph", [Value::Keyed(targets), rate]) => {
                            reverse(model, grant.as_ref(), targets, Some(rate), None, compute)
                        }
                        _ => Err(err("expected keyed vector on the prediction axis")),
                    }
                }
                ("frame", [Value::Graph(data)]) => {
                    Ok(Value::Frame(Frame::from_dataset(&data.dataset)?.into()))
                }
                ("featureGradients", [Value::Backward(b)]) => {
                    Ok(Value::Frame(b.features.clone().into()))
                }
                ("parameterGradients", [Value::Backward(b)]) => {
                    Ok(Value::Frame(b.parameters.clone().into()))
                }
                (
                    "scoreFrame" | "framePullback" | "trainFrame" | "propose",
                    [Value::Frame(x), rest @ ..],
                ) => {
                    let (model, grant) = self
                        .scorer
                        .as_ref()
                        .ok_or_else(|| denied("a host model is required. Supply --model"))?;
                    match (name, rest) {
                        ("scoreFrame", []) => Ok(Value::Frame(
                            runner.run(model, x, Pass::Forward)?.scores.into(),
                        )),
                        ("framePullback", [Value::Keyed(dy)]) => {
                            reverse(model, grant.as_ref(), dy, None, None, |pass| {
                                runner.run(model, x, pass)
                            })
                        }
                        ("trainFrame", [Value::Keyed(targets), rate]) => {
                            reverse(model, grant.as_ref(), targets, Some(rate), None, |pass| {
                                runner.run(model, x, pass)
                            })
                        }
                        ("propose", [Value::Iri(s), Value::Iri(p), Value::Iri(o)]) => {
                            let proposal = model.propose_on(
                                x,
                                s.as_str(),
                                p.as_str(),
                                o.as_str(),
                                self.device.as_ref(),
                            )?;
                            let text = proposal.as_rdfx()?;
                            let data =
                                Data::load(&format!("{}.rdfx", proposal.id()), text.as_bytes())
                                    .map_err(|s| err(&s))?;
                            Ok(self.own_graph(env, data))
                        }
                        _ => Err(err("expected keyed cotangents or an IRI assertion")),
                    }
                }
                _ => Err(err("invalid frame operation")),
            }
        })();
        result.map_err(|e| self.fault(env, node, e))
    }
}
