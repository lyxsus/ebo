//! Host capabilities are installed once, before any module binding is forced.
//! No source expression can load a model or grant itself a return route.
use super::{Engine, Env, Value};
use crate::{
    Ground,
    neural::{Backward, Dtype, Execution, Frame, Grant, Model},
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

fn pullback(model: &Model, grant: &Grant, frame: &Frame, cotangents: &Keyed) -> Result<Backward> {
    model.authorize(grant)?;
    let tape = model.forward(frame, Execution::Full)?;
    if &axis(tape.scores(), 0)? != cotangents.axis() {
        return Err(Fault::new(
            "N002",
            "gradient requires the ordered keys of this score frame",
        ));
    }
    let header = model.cotangent_header(tape.scores())?;
    let values = cotangents
        .values()
        .iter()
        .map(|n| n.to_f64().ok_or_else(|| err("cotangent outside Float64")))
        .collect::<Result<_>>()?;
    tape.backward(&Frame::new(header, values)?, grant)
}

impl Engine<'_> {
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
        self.live_ranker = Some(ranker);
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
            match (name, args) {
                ("frame", [Value::Graph(data)]) => {
                    Ok(Value::Frame(Frame::from_dataset(&data.dataset)?.into()))
                }
                ("featureGradients", [Value::Backward(b)]) => {
                    Ok(Value::Frame(b.features.clone().into()))
                }
                ("parameterGradients", [Value::Backward(b)]) => {
                    Ok(Value::Frame(b.parameters.clone().into()))
                }
                ("scoreFrame" | "framePullback" | "propose", [Value::Frame(x), rest @ ..]) => {
                    let (model, grant) = self
                        .scorer
                        .as_ref()
                        .ok_or_else(|| denied("a host model is required. Supply --model"))?;
                    match (name, rest) {
                        ("scoreFrame", []) => Ok(Value::Frame(
                            model.forward(x, Execution::Full)?.scores().clone().into(),
                        )),
                        ("framePullback", [Value::Keyed(dy)]) => {
                            let permit = grant.as_ref().ok_or_else(|| {
                                denied("framePullback requires --allow-backward for this route")
                            })?;
                            Ok(Value::Backward(pullback(model, permit, x, dy)?.into()))
                        }
                        ("propose", [Value::Iri(s), Value::Iri(p), Value::Iri(o)]) => {
                            let proposal = model.propose(x, s.as_str(), p.as_str(), o.as_str())?;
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
