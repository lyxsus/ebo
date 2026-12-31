//! Finite distributions, scalar differentiation and keyed route operations.
use super::{Dual, Engine, Env, Unary, Value, calls::Args, numeric::floating, tensor};
use crate::{
    exact::{Atom, Op},
    tensor::Precision,
};
use ebo_modules::Result;
use ebo_syntax::Node;
use serde::Serialize;
use std::{collections::BTreeMap, rc::Rc};

pub(super) const LIMIT: usize = 1 << 20;

// Charge scalar leaves, including one position per empty list. A nested
// list can expand through gather even with a tiny outer route.
pub(super) fn fits(value: &Value, remaining: &mut usize) -> bool {
    match value {
        Value::List(items) | Value::Tuple(items) if !items.is_empty() => {
            items.iter().all(|v| fits(v, remaining))
        }
        Value::Record(items) if !items.is_empty() => items.values().all(|v| fits(v, remaining)),
        _ if *remaining == 0 => false,
        _ => {
            *remaining -= 1;
            true
        }
    }
}
pub(super) fn signature(name: &str) -> Option<(usize, &'static [&'static str])> {
    Some(match name {
        "frame" | "scoreFrame" | "featureGradients" | "parameterGradients" => (1, &[]),
        "framePullback" => (2, &[]),
        "scoreGraph" | "trainFrame" | "continueTraining" => (3, &[]),
        "graphPullback" => (4, &[]),
        "trainGraph" => (5, &[]),
        "updatedScores" | "lossBefore" | "lossAfter" => (1, &[]),
        "propose" => (4, &[]),
        "log" | "exp" | "stopGradient" | "gradient" | "uniform" | "mean" | "sum" => (1, &[]),
        "expectation" | "gather" | "shard" | "topByScore" => (2, &[]),
        "scatterAdd" => (2, &["size"]),
        "checkTraining" => (3, &[]),
        _ => return None,
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TrainingCheck {
    inputs: Vec<f64>,
    forward: [Vec<f64>; 2],
    gradients: [Vec<f64>; 2],
    forward_equal: bool,
    gradients_equal: bool,
    accepted: bool,
    first_difference: Option<usize>,
    scope: &'static str,
}
pub(super) fn callable(v: &Value) -> bool {
    matches!(
        v,
        Value::Function(..)
            | Value::Partial(_)
            | Value::Remembered(_)
            | Value::Compiled(_)
            | Value::Unary(_)
            | Value::Gradient(_)
            | Value::Jacobian(_)
            | Value::Linear(..)
    ) || matches!(v,Value::Native(ebo_modules::standard::Native::Declaration(n)) if super::builtin_signature(n,1).is_some())
}
impl Engine<'_> {
    pub(super) fn applied(&mut self, env: &Env, site: &Node, f: &Value, x: Value) -> Result<Value> {
        let args = Args {
            positional: vec![site.clone()],
            named: BTreeMap::new(),
        };
        self.invoke(env, site, f.clone(), &args, Some(vec![x]))
    }

    pub(super) fn unary_call(
        &mut self,
        env: &Env,
        node: &Node,
        target: &Value,
        input: Value,
    ) -> Result<Value> {
        match target {
            Value::Unary(f)
                if matches!(
                    input,
                    Value::Tracked(_) | Value::Dense(_) | Value::Labeled(_)
                ) =>
            {
                let name = match f {
                    Unary::Exp => "exp",
                    Unary::Log => "log",
                    Unary::StopGradient => "stopGradient",
                };
                super::ad::apply(name, &[input]).map_err(|e| self.error(env, node, "N003", e))
            }
            Value::Unary(f) => f.apply(&input).map_err(|e| self.fault(env, node, e)),
            Value::Jacobian(f) => self.differentiate_array(env, node, "jacobian", f, &input, None),
            Value::Gradient(f) => self.differentiate_array(env, node, "gradient", f, &input, None),
            _ => Err(self.error(env, node, "N003", "expected a unary callable")),
        }
    }
    fn differentiate(&mut self, env: &Env, node: &Node, f: &Value, x: Value) -> Result<(f64, f64)> {
        if self.differentiating {
            return Err(self.error(
                env,
                node,
                "N003",
                "nested gradients are outside first-order execution",
            ));
        }
        let seed = Dual::seed(&x).map_err(|e| self.fault(env, node, e))?;
        self.differentiating = true;
        let y = self.applied(env, node, f, Value::Dual(seed));
        self.differentiating = false;
        let y = y?;
        if let Value::Dual(v) = y {
            return Ok((v.primal(), v.derivative()));
        }
        // A closed scalar output is constant along the seeded direction.
        let result = tensor::cast(&y, Precision::Float64).map_err(|e| self.fault(env, node, e))?;
        Ok((result.value(), 0.0))
    }
    pub(super) fn mapped(
        &mut self,
        env: &Env,
        node: &Node,
        f: &Value,
        values: Vec<Value>,
    ) -> Result<Vec<Value>> {
        if !callable(f) {
            return Err(self.error(env, node, "N001", "expected a callable"));
        }
        // Nested expectations share a budget. Charging each input separately
        // would still allow an exponential number of function applications.
        let left = (self.mapping_remaining.get())
            .checked_sub(values.len())
            .ok_or_else(|| {
                self.error(
                    env,
                    node,
                    "N001",
                    "map and expectation call budget exceeded",
                )
            })?;
        self.mapping_remaining.set(left);
        let mut remaining = LIMIT;
        let total = values.len();
        let mut task = self.map_task(self.module_of(env.instance), node, total);
        let result = values
            .into_iter()
            .enumerate()
            .map(|(index, v)| {
                let out = self.applied(env, node, f, v)?;
                if !fits(&out, &mut remaining) {
                    return Err(self.error(env, node, "N001", "map exceeds element budget"));
                }
                if let Some(task) = &mut task {
                    task.mapped(index + 1, total);
                }
                Ok(out)
            })
            .collect();
        if let Some(task) = task {
            task.finish_evaluation(&result);
        }
        result
    }

    fn training(
        &mut self,
        env: &Env,
        node: &Node,
        a: &Value,
        b: &Value,
        items: &[Value],
    ) -> Result<Value> {
        if items.is_empty() || items.len() > 4096 {
            return Err(self.error(env, node, "N001", "checkTraining needs 1 to 4096 probes"));
        }
        let mut inputs = vec![];
        let mut forward = [vec![], vec![]];
        let mut gradients = [vec![], vec![]];
        for x in items {
            inputs.push(
                tensor::cast(x, Precision::Float64)
                    .map_err(|e| self.fault(env, node, e))?
                    .value(),
            );
            for (i, f) in [a, b].into_iter().enumerate() {
                let y = self.applied(env, node, f, x.clone())?;
                let y = tensor::cast(&y, Precision::Float64)
                    .map_err(|e| self.fault(env, node, e))?
                    .value();
                let (primal, grad) = self.differentiate(env, node, f, x.clone())?;
                if y != primal {
                    return Err(self.error(
                        env,
                        node,
                        "N003",
                        "seeded execution changed the primal",
                    ));
                }
                forward[i].push(y);
                gradients[i].push(grad);
            }
        }
        let forward_equal = forward[0] == forward[1];
        let gradients_equal = gradients[0] == gradients[1];
        let first_difference = (0..inputs.len())
            .find(|&i| forward[0][i] != forward[1][i] || gradients[0][i] != gradients[1][i]);
        Ok(Value::TrainingCheck(
            TrainingCheck {
                inputs,
                forward,
                gradients,
                forward_equal,
                gradients_equal,
                first_difference,
                accepted: forward_equal && gradients_equal,
                scope: "supplied finite probes only",
            }
            .into(),
        ))
    }

    fn total(&self, env: &Env, node: &Node, xs: &[Value], mean: bool) -> Result<Value> {
        let mut sum = Value::Integer(0);
        for x in xs {
            sum = self.math_op(env, node, Op::Add, &[sum, x.clone()])?;
        }
        if mean {
            if xs.is_empty() {
                return Err(self.error(env, node, "N003", "mean of an empty collection"));
            }
            return self.math_op(env, node, Op::Div, &[sum, Value::Integer(xs.len() as i64)]);
        }
        Ok(sum)
    }

    pub(super) fn floating_dot(
        &self,
        env: &Env,
        node: &Node,
        a: &[Value],
        b: &[Value],
    ) -> Result<Value> {
        if a.len() != b.len() {
            return Err(self.error(env, node, "N003", "dot product length mismatch"));
        }
        let mut sum = Value::Integer(0);
        for (x, y) in a.iter().zip(b) {
            let p = self.math_op(env, node, Op::Mul, &[x.clone(), y.clone()])?;
            sum = self.math_op(env, node, Op::Add, &[sum, p])?;
        }
        Ok(sum)
    }

    pub(super) fn neural(
        &mut self,
        env: &Env,
        node: &Node,
        name: &str,
        args: &Args,
    ) -> Result<Value> {
        let values = args
            .positional
            .iter()
            .map(|v| self.eval(env, v))
            .collect::<Result<Vec<_>>>()?;
        let dense = matches!(values.first(), Some(Value::Dense(_) | Value::Labeled(_)));
        if name == "scatterAdd" && (dense || super::ad::tracked(&values)) {
            let n = args
                .named
                .get("size")
                .ok_or_else(|| self.error(env, node, "N003", "scatterAdd requires size"))?;
            let mut expanded = values;
            expanded.push(self.eval(env, n)?);
            return super::ad::apply(name, &expanded).map_err(|e| self.error(env, node, "N003", e));
        }
        if (super::ad::tracked(&values)
            && matches!(
                name,
                "exp" | "log" | "sum" | "mean" | "gather" | "stopGradient"
            ))
            || (dense && matches!(name, "exp" | "log" | "stopGradient"))
        {
            return super::ad::apply(name, &values).map_err(|e| self.error(env, node, "N003", e));
        }
        let error = |s: &str| self.error(env, node, "N001", s);
        let index = |v: &Value| {
            let n =
                tensor::natural(v).map_err(|_| error("expected a nonnegative integer index"))?;
            usize::try_from(n).map_err(|_| error("index exceeds addressable size"))
        };
        match (name, values.as_slice()) {
            (
                "frame" | "scoreFrame" | "featureGradients" | "parameterGradients"
                | "framePullback" | "propose" | "scoreGraph" | "graphPullback" | "trainFrame"
                | "trainGraph" | "continueTraining" | "updatedScores" | "lossBefore" | "lossAfter",
                args,
            ) => self.message_value(env, node, name, args),
            ("exp" | "log" | "stopGradient", [x]) => Unary::named(name)
                .unwrap()
                .apply(x)
                .map_err(|e| self.fault(env, node, e)),
            ("gradient", [f]) if callable(f) => Ok(Value::Gradient(Rc::new(f.clone()))),
            ("checkTraining", [a, b, Value::List(xs)]) => self.training(env, node, a, b, xs),
            ("uniform", [Value::List(items)]) if (1..=4096).contains(&items.len()) => {
                Ok(Value::Distribution(Rc::new(items.to_vec())))
            }
            ("expectation", [Value::Distribution(d), f]) => {
                let results = self.mapped(env, node, f, d.as_ref().clone())?;
                self.total(env, node, &results, true)
            }
            ("sum", [x]) if super::integers::integers(x).is_some() => {
                let t = super::integers::integers(x).unwrap();
                super::integers::sum(t).map_err(|e| error(&e))
            }
            ("sum" | "mean", [x @ (Value::Dense(_) | Value::Labeled(_))]) => {
                super::linalg::reduce(x, name == "mean").map_err(|e| error(&e))
            }
            ("sum" | "mean", [Value::Mapped(_, xs)]) => self.total(env, node, xs, name == "mean"),
            ("sum" | "mean", [Value::List(xs)]) => self.total(env, node, xs, name == "mean"),
            (
                "gather",
                [
                    x @ (Value::Dense(_) | Value::Bytes(_) | Value::Quantized(_)),
                    route,
                ],
            )
            | ("gather", [x @ Value::List(_), route @ Value::Dense(_)]) => {
                super::binary::gather(x, route, 0).map_err(|e| self.error(env, node, "B001", e))
            }
            ("gather" | "scatterAdd", [Value::List(xs), Value::List(route)]) => {
                let route = route.iter().map(index).collect::<Result<Vec<_>>>()?;
                if route.len() > LIMIT {
                    return Err(error("route exceeds element budget"));
                }
                if name == "gather" {
                    let mut remaining = LIMIT;
                    for &i in &route {
                        let v = xs
                            .get(i)
                            .ok_or_else(|| error("gather index out of bounds"))?;
                        if !fits(v, &mut remaining) {
                            return Err(error("gather exceeds element budget"));
                        }
                    }
                    return Ok(Value::List(
                        route.into_iter().map(|i| xs[i].clone()).collect(),
                    ));
                }
                let size = args
                    .named
                    .get("size")
                    .ok_or_else(|| error("scatterAdd requires size"))?;
                if xs.len() != route.len() {
                    return Err(error("each incoming gradient requires one route index"));
                }
                let size = self.eval(env, size)?;
                let size = tensor::natural(&size).map_err(|e| self.fault(env, node, e))?;
                if size > LIMIT as u64 {
                    return Err(self.error(
                        env,
                        node,
                        "N001",
                        "scatter size exceeds element budget",
                    ));
                }
                let mut output = vec![Value::Integer(0); size as usize];
                for (x, i) in xs.iter().zip(route) {
                    let slot = output.get_mut(i).ok_or_else(|| {
                        self.error(env, node, "N001", "scatter index out of bounds")
                    })?;
                    *slot = self.math_op(env, node, Op::Add, &[slot.clone(), x.clone()])?;
                }
                Ok(Value::List(output.into()))
            }
            ("shard", [Value::List(scores), Value::List(vals)])
                if scores.len() == vals.len() && scores.len() <= LIMIT =>
            {
                let zipped = scores
                    .iter()
                    .zip(vals)
                    .map(|(a, b)| Ok((tensor::number(a)?, tensor::number(b)?)))
                    .collect::<std::result::Result<Vec<_>, crate::reason::Fault>>()
                    .map_err(|e| self.fault(env, node, e))?;
                Ok(Value::Shard(zipped.into()))
            }
            ("topByScore", [Value::Shard(s), k]) => {
                let k = index(k)?;
                if k > s.len() {
                    return Err(error("requested more scores than available"));
                }
                let mut selected = s.as_ref().clone();
                selected.sort_by(|a, b| b.0.cmp(&a.0));
                selected.truncate(k);
                Ok(Value::Shard(selected.into()))
            }
            _ => Err(self.error(env, node, "N001", format!("unsupported inputs for {name}"))),
        }
    }
}
pub(super) fn floats(vs: &[Value]) -> bool {
    vs.iter().any(floating)
}
pub(super) fn unpair(s: &[(crate::exact::Number, crate::exact::Number)]) -> Value {
    Value::List(
        s.iter()
            .map(|(_, x)| Value::from_atom(Atom::Num(x.clone())))
            .collect(),
    )
}

#[test]
fn independent_draws_are_charged_across_the_whole_expression() {
    use ebo_modules::{Program, Source};
    let text = "v=expectation(uniform([0,1]),x=>expectation(uniform([0,1]),y=>x+y)).";
    let source = Source::new("nested.ebo", text.to_owned());
    let program = Program::link(source, |_, _| unreachable!()).unwrap();
    let mut reader = |_: &str, _: &str| unreachable!();
    let mut engine = Engine::new(&program, &mut reader);
    // Simulate an outer caller with only five applications remaining.
    // The expression needs two outer and four inner calls.
    engine.depth = 1;
    engine.mapping_remaining.set(5);
    let failure = engine
        .select("v")
        .err()
        .expect("must enforce shared budget");
    assert!(failure.message.contains("call budget"));
    engine.depth = 0;
    assert!(engine.select("v").is_ok());
    assert_eq!(engine.mapping_remaining.get(), LIMIT - 6);
}
