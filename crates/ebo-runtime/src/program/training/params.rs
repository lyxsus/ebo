//! A product of independent trainable leaves. Arrays carry ordered axis
//! identities as well as values. The base model never enters the optimizer.
use super::super::{
    Value,
    array::{Array, Result},
    session,
};
use super::{Algorithm, Config, take};
use crate::tensor::Precision;
use serde_json::{Value as Json, json};
use std::collections::BTreeMap;

#[derive(Clone)]
pub(super) enum Params {
    List(Vec<Params>),
    Record(BTreeMap<String, Params>),
    Leaf(Box<[Array; 3]>),
}

fn array(value: &Value) -> Result<Array> {
    if !matches!(value, Value::Float(_) | Value::Dense(_) | Value::Labeled(_)) {
        return Err("expected a concrete Float32 or Float64 parameter or gradient".into());
    }
    let p = if let Value::Float(f) = value {
        f.precision()
    } else {
        Precision::Float64
    };
    Array::read(value, p)
}

impl Params {
    pub(super) fn new(value: &Value) -> Result<Self> {
        fn build(value: &Value, budget: &mut usize) -> Result<Params> {
            if let Value::Record(fields) = value {
                if fields.is_empty() {
                    return Err("empty parameter record".into());
                }
                return fields
                    .iter()
                    .map(|(k, v)| {
                        Ok((
                            k.clone(),
                            build(v, budget).map_err(|e| format!("parameter {k}: {e}"))?,
                        ))
                    })
                    .collect::<Result<_>>()
                    .map(Params::Record);
            }
            if let Value::List(items) = value {
                if items.is_empty() {
                    return Err("empty parameter group".into());
                }
                return items
                    .iter()
                    .map(|x| build(x, budget))
                    .collect::<Result<_>>()
                    .map(Params::List);
            }
            let p = array(value)?;
            if p.data.is_empty() {
                return Err("empty parameter tensor".into());
            }
            *budget = budget
                .checked_sub(p.data.len())
                .ok_or("training parameter budget exceeded")?;
            let zero = p.map(|_| 0.)?;
            Ok(Params::Leaf(Box::new([p, zero.clone(), zero])))
        }
        let mut budget = crate::program::tensor_cells();
        build(value, &mut budget)
    }
    pub(super) fn value(&self, index: usize) -> Result<Value> {
        match self {
            Self::Record(xs) => xs
                .iter()
                .map(|(k, x)| Ok((k.clone(), x.value(index)?)))
                .collect::<Result<_>>()
                .map(Value::Record),
            Self::Leaf(x) => x[index].value(),
            Self::List(xs) => xs
                .iter()
                .map(|x| x.value(index))
                .collect::<Result<_>>()
                .map(Value::List),
        }
    }
    pub(super) fn descriptor(&self) -> Result<Json> {
        match self {
            Self::Record(xs) => {
                let fields = xs
                    .iter()
                    .map(|(k, x)| Ok((k.clone(), x.descriptor()?)))
                    .collect::<Result<BTreeMap<_, _>>>()?;
                Ok(json!({"record":fields}))
            }
            Self::List(xs) => xs
                .iter()
                .map(Self::descriptor)
                .collect::<Result<_>>()
                .map(Json::Array),
            Self::Leaf(xs) => Ok(
                json!({"precision":format!("{:?}",xs[0].layout.p),"initial":session::wire(&xs[0].value()?)?}),
            ),
        }
    }
    pub(super) fn update(&self, g: &Value, c: &Config, step: u32) -> Result<Self> {
        match (self, g) {
            (Self::Record(xs), Value::Record(gs)) if xs.keys().eq(gs.keys()) => xs
                .iter()
                .map(|(k, p)| {
                    Ok((
                        k.clone(),
                        p.update(&gs[k], c, step)
                            .map_err(|e| format!("gradient {k}: {e}"))?,
                    ))
                })
                .collect::<Result<_>>()
                .map(Self::Record),
            (Self::Record(_), _) | (_, Value::Record(_)) => {
                Err("gradient parameter tree mismatch (record keys)".into())
            }
            (Self::List(xs), Value::List(gs)) if xs.len() == gs.len() => xs
                .iter()
                .zip(gs)
                .map(|(x, g)| x.update(g, c, step))
                .collect::<Result<_>>()
                .map(Self::List),
            (Self::List(_), _) | (_, Value::List(_)) => {
                Err("gradient parameter tree mismatch".into())
            }
            (Self::Leaf(xs), g) => {
                let [p, m, v] = xs.as_ref();
                let grad = array(g)?;
                if grad.layout.shape != p.layout.shape || grad.layout.p != p.layout.p {
                    return Err("gradient shape or dtype mismatch".into());
                }
                grad.layout.check_identity_axes(&p.layout)?;
                let grad = grad.aligned(&p.layout)?;
                let (mut next, mut mm, mut vv) = (vec![], vec![], vec![]);
                let factor1 = 1. - c.beta1.powf(f64::from(step));
                let factor2 = 1. - c.beta2.powf(f64::from(step));
                for (i, x) in p.data.iter().enumerate() {
                    let round = |v| p.layout.p.round(v);
                    let g = grad.data.at(i);
                    let (value, first, second) = match c.kind {
                        Algorithm::Sgd => {
                            let first = round(c.momentum * m.data.at(i) + (g + c.decay * x));
                            (x - c.rate * first, first, 0.)
                        }
                        Algorithm::Adamw => {
                            let first = round(c.beta1 * m.data.at(i) + (1. - c.beta1) * g);
                            let second = round(c.beta2 * v.data.at(i) + (1. - c.beta2) * g * g);
                            let dir = (first / factor1) / ((second / factor2).sqrt() + c.epsilon);
                            (x * (1. - c.rate * c.decay) - c.rate * dir, first, second)
                        }
                    };
                    next.push(value);
                    mm.push(first);
                    vv.push(second);
                }
                let pack = |data| Array::new(p.layout.clone(), data);
                Ok(Self::Leaf(Box::new([pack(next)?, pack(mm)?, pack(vv)?])))
            }
        }
    }

    /// The initial tree determines tensor count, dtype, layout and order.
    /// No allocation size is taken from the checkpoint.
    pub(super) fn encode(&self, out: &mut Vec<u8>, moments: bool) {
        match self {
            Self::Record(xs) => xs.values().for_each(|x| x.encode(out, moments)),
            Self::List(xs) => xs.iter().for_each(|x| x.encode(out, moments)),
            Self::Leaf(xs) => {
                for x in xs.iter().take(if moments { 3 } else { 1 }) {
                    for n in x.data.iter() {
                        match x.layout.p {
                            Precision::Float64 => out.extend(n.to_le_bytes()),
                            Precision::Float32 => out.extend((n as f32).to_le_bytes()),
                        }
                    }
                }
            }
        }
    }
    pub(super) fn decode(&self, input: &mut &[u8], cfg: Option<&Config>) -> Result<Self> {
        match self {
            Self::Record(xs) => xs
                .iter()
                .map(|(k, x)| Ok((k.clone(), x.decode(input, cfg)?)))
                .collect::<Result<_>>()
                .map(Self::Record),
            Self::List(xs) => xs
                .iter()
                .map(|x| x.decode(input, cfg))
                .collect::<Result<_>>()
                .map(Self::List),
            Self::Leaf(xs) => {
                let l = &xs[0].layout;
                let mut read = || {
                    let mut data = Vec::with_capacity(l.len());
                    for _ in 0..l.len() {
                        data.push(match l.p {
                            Precision::Float64 => f64::from_le_bytes(take(input)?),
                            Precision::Float32 => f32::from_le_bytes(take(input)?) as f64,
                        });
                    }
                    Array::new(l.clone(), data)
                };
                let Some(cfg) = cfg else {
                    return Ok(Self::Leaf(Box::new([
                        read()?,
                        xs[1].clone(),
                        xs[2].clone(),
                    ])));
                };
                let result = [read()?, read()?, read()?];
                if result[2]
                    .data
                    .iter()
                    .any(|x| x < 0. || (cfg.kind == Algorithm::Sgd && x != 0.))
                {
                    return Err("invalid optimizer second moment".into());
                }
                Ok(Self::Leaf(Box::new(result)))
            }
        }
    }
}
