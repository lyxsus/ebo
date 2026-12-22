//! The weight matrix is [out, in]. Only the two projections are low rank.
use super::{
    super::{
        Engine, Env, Value,
        array::{Array, Layout, Result},
        binary,
        calls::Args,
        stream,
        weights::{Weight, matrix},
    },
    graph::Var,
    operands, tracked,
};
use crate::tensor::Precision;
use ebo_binary::DType;
use ebo_syntax::{Kind, Node};
use std::collections::BTreeMap;

pub(in crate::program) fn signature(name: &str) -> Option<(usize, &'static [&'static str])> {
    Some(match name {
        "quantize" | "linear" => (2, &[]),
        "fakeQuantize" => (2, &["backward"]),
        "quantizedWeight" => (2, &["axes"]),
        "freeze" | "dequantize" => (1, &[]),
        "loraInit" => (1, &["rank", "rng"]),
        "lora" => (5, &[]),
        "mergeLora" => (4, &[]),
        _ => return None,
    })
}

fn dtype(x: &Value) -> Result<DType> {
    let Value::String(s) = x else {
        return Err("expected Int4 or Int8".into());
    };
    s.parse()
}
fn freeze(v: &Value) -> Result<Value> {
    match v {
        Value::List(xs) => xs
            .iter()
            .map(freeze)
            .collect::<Result<_>>()
            .map(Value::List),
        Value::Tracked(x) => x.primal(),
        Value::Float(_) | Value::Labeled(_) | Value::Dense(_) | Value::Quantized(_) => {
            Ok(v.clone())
        }
        _ => Err("freeze expects numerical parameters or packed weights".into()),
    }
}

fn init(base: &Value, named: &BTreeMap<String, Value>) -> Result<Value> {
    let layout = match base {
        Value::Quantized(q) => q.layout(),
        Value::Tracked(v) => v.layout(),
        _ => Array::read(base, Precision::Float64)?.layout,
    };
    let (n, k) = matrix(&layout)?;
    let rank = binary::integer(named.get("rank").ok_or("loraInit requires rank")?)?;
    if rank == 0 || rank > n.min(k) {
        return Err("adapter rank must be between 1 and min(in,out)".into());
    }
    let Some(Value::Stream(rng)) = named.get("rng") else {
        return Err("loraInit requires an explicit random stream".into());
    };
    let feature = layout.axes[1]
        .as_ref()
        .map_or(Value::Integer(k as i64), |a| Value::Axis(a.clone()));
    let draw = stream::draw("normal", *rng, 0., &[feature, Value::Integer(rank as i64)])?;
    let a = Array::read(&draw, Precision::Float32)?;
    let divisor = (k as f64).sqrt();
    let left = Layout::new(vec![k, rank], vec![layout.axes[1].clone(), None], layout.p)?;
    let right = Layout::new(vec![rank, n], vec![None, layout.axes[0].clone()], layout.p)?;
    Ok(Value::List(vec![
        Array::new(left, a.data.iter().map(|v| v / divisor).collect())?.value()?,
        Array::new(right, vec![0.; rank * n])?.value()?,
    ]))
}

fn projection(name: &str, xs: &[Value]) -> Result<Value> {
    let (t, p) = operands(xs)?;
    let read = |i: usize| t.read(&xs[i], p);
    let base = usize::from(name != "mergeLora");
    let w = match &xs[base] {
        Value::Quantized(q) => t.literal(q.unpack()?)?,
        _ => read(base)?,
    };
    let (n, k) = matrix(&w.layout())?;
    let finish = |v: Var| {
        if tracked(xs) {
            Ok(Value::Tracked(v))
        } else {
            v.primal()
        }
    };
    if name == "linear" {
        return finish(read(0)?.product(&w.t()?)?);
    }
    let a = read(base + 1)?;
    let b = read(base + 2)?;
    let scale = t.read(&xs[base + 3], w.layout().p)?;
    let (m, r) = matrix(&a.layout())?;
    if m != k || matrix(&b.layout())? != (r, n) || r > n.min(k) || scale.layout().rank() != 0 {
        return Err("LoRA requires A[in,rank], B[rank,out] and a scalar scale".into());
    }
    let check = |x: &Var, i: usize, j: usize| {
        super::super::labeled::permutation(&x.layout().axes[i], &w.layout().axes[j])
    };
    check(&a, 0, 1)?;
    check(&b, 1, 0)?;
    if name == "mergeLora" {
        finish(w.add(&a.product(&b)?.t()?.mul(&scale)?)?)
    } else {
        let x = read(0)?;
        let base = x.product(&w.t()?)?;
        let delta = x.product(&a)?.product(&b)?.mul(&scale)?;
        finish(base.add(&delta)?)
    }
}

fn apply(name: &str, xs: &[Value], opts: &BTreeMap<String, Value>) -> Result<Value> {
    match (name, xs) {
        ("linear" | "lora" | "mergeLora", _) => projection(name, xs),
        ("loraInit", [base]) => init(base, opts),
        ("freeze", [x]) => freeze(x),
        ("quantize", [Value::Tracked(_), _]) => Err(
            "quantize is discrete. Use freeze or fakeQuantize with an explicit backward policy"
                .into(),
        ),
        ("quantize", [x, d]) => {
            Weight::pack(Array::read(x, Precision::Float64)?, dtype(d)?).map(Weight::value)
        }
        ("dequantize", [Value::Quantized(q)]) => q.unpack()?.value(),
        ("quantizedWeight", [Value::Dense(codes), scales]) => {
            Weight::restore(codes, scales, opts.get("axes")).map(Weight::value)
        }
        ("fakeQuantize", [x, d]) => {
            let policy = match opts.get("backward") {
                Some(Value::String(s)) if matches!(s.as_str(), "straightThrough" | "zero") => s,
                _ => return Err("choose backward: \"straightThrough\" or \"zero\"".into()),
            };
            let input = if let Value::Tracked(v) = x {
                v.array()
            } else {
                Array::read(x, Precision::Float64)?
            };
            let q = Weight::pack(input, dtype(d)?)?.unpack()?;
            match x {
                Value::Tracked(v) if policy == "straightThrough" => {
                    Ok(Value::Tracked(v.surrogate(q)?))
                }
                _ => q.value(),
            }
        }
        _ => Err(format!("invalid {name} arguments")),
    }
}
impl Engine<'_> {
    pub(in crate::program) fn adapter_builtin(
        &mut self,
        env: &Env,
        node: &Node,
        name: &str,
        args: &Args,
    ) -> ebo_modules::Result<Value> {
        let xs = args
            .positional
            .iter()
            .enumerate()
            .map(|(i, x)| {
                if i == 1
                    && matches!(name, "quantize" | "fakeQuantize")
                    && x.kind() == Kind::Reference
                {
                    let text = x.first_token().unwrap();
                    if !env.locals.contains_key(text.text())
                        && !self
                            .program
                            .module(self.module_of(env.instance))
                            .locals
                            .contains_key(text.text())
                        && text.text().parse::<DType>().is_ok()
                    {
                        return Ok(Value::String(text.text().into()));
                    }
                }
                self.eval(env, x)
            })
            .collect::<ebo_modules::Result<Vec<_>>>()?;
        let opts = args
            .named
            .iter()
            .map(|(k, x)| Ok((k.clone(), self.eval(env, x)?)))
            .collect::<ebo_modules::Result<BTreeMap<_, _>>>()?;
        apply(name, &xs, &opts).map_err(|e| self.error(env, node, "N005", e))
    }
}
