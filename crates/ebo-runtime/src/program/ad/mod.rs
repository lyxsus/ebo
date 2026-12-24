//! Dense AD. Only the derivative call owns the arena. Parameter lists and records
//! describe product spaces and keep each leaf's layout and precision.
pub(super) mod adapter;
mod batch;
mod graph;
mod kernels;
pub(super) use kernels::Kernels;
mod loss;
pub(super) use loss::loss;
mod ops;
mod propagate;
use super::{
    Engine, Env, Value,
    array::{self, Result},
    calls::Args,
};
use crate::{exact::Op, tensor::Precision};
use ebo_syntax::Node;
pub(super) use graph::Tape;
pub use graph::Var;
pub(super) use ops::{apply, index};
use propagate::Mode;
use std::collections::BTreeMap;

pub(super) fn signature(name: &str, n: usize) -> Option<(usize, &'static [&'static str])> {
    Some(match name {
        "recompute" => (2, &[]),
        "batchMean" => (3, &["chunkSize"]),
        "gradient" if n == 2 => (2, &[]),
        "jvp" | "vjp" | "hvp" => (3, &[]),
        "jacobian" | "hessian" => (if n == 2 { 2 } else { 1 }, &[]),
        "valueAndGrad" => (2, &[]),
        "causalSoftmax" | "tanh" | "erf" | "sigmoid" | "relu" => (1, &[]),
        _ => return None,
    })
}
pub(super) fn tracked(xs: &[Value]) -> bool {
    xs.iter().any(|v| matches!(v, Value::Tracked(_)))
}

pub(super) fn operands(xs: &[Value]) -> Result<(Tape, Precision)> {
    match xs.iter().find_map(|x| {
        if let Value::Tracked(v) = x {
            Some(v)
        } else {
            None
        }
    }) {
        Some(v) => Ok((v.tape.clone(), v.layout().p)),
        None => Ok((Tape::default(), array::precision(xs)?)),
    }
}

pub(super) fn arithmetic(op: Op, values: &[Value]) -> Result<Value> {
    let (t, p) = operands(values)?;
    let x = t.read(&values[0], p)?;
    let out = match (&op, values) {
        (Op::Neg, [_]) => x.unary(graph::Unary::Neg)?,
        (Op::Pos, [_]) => x,
        (Op::Dot, [_, y]) => x.product(&t.read(y, p)?)?,
        (Op::Max | Op::Min, [_, y]) => {
            let y = t.read(y, p)?;
            if x.layout().rank() != 0 || y.layout().rank() != 0 {
                return Err(format!("{} expects scalar arguments", op.label()));
            }
            let (a, b) = (x.array().data.at(0), y.array().data.at(0));
            if a == b && x.id != y.id {
                return Err(format!(
                    "{} has different derivative paths at a tie",
                    op.label()
                ));
            }
            let first = if op == Op::Max { a >= b } else { a <= b };
            if first { x } else { y }
        }
        (Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Pow, [_, y]) => {
            x.binary(&t.read(y, p)?, op)?
        }
        _ => {
            return Err(
                "unsupported differentiation through a comparison or discrete operation".into(),
            );
        }
    };
    Ok(Value::Tracked(Box::new(out)))
}

#[derive(Clone, PartialEq)]
enum Tree {
    Leaf(usize),
    List(Vec<Tree>),
    Record(BTreeMap<String, Tree>),
}
impl Tree {
    fn read(
        tape: &Tape,
        v: &Value,
        vars: &mut Vec<Var>,
        input: bool,
        p: Precision,
    ) -> Result<Self> {
        Self::from_value(v, &mut |leaf| {
            let x = tape.read(leaf, p)?;
            let i = vars.len();
            // Independent formal arguments stay distinct even if their
            // present values or their enclosing variables coincide.
            vars.push(if input { x.alias()? } else { x });
            Ok(i)
        })
    }
    fn from_value(v: &Value, leaf: &mut impl FnMut(&Value) -> Result<usize>) -> Result<Self> {
        match v {
            Value::Record(xs) => xs
                .iter()
                .map(|(k, v)| {
                    Ok((
                        k.clone(),
                        Self::from_value(v, leaf).map_err(|e| format!("field {k}: {e}"))?,
                    ))
                })
                .collect::<Result<_>>()
                .map(Self::Record),
            Value::List(xs) => xs
                .iter()
                .map(|x| Self::from_value(x, leaf))
                .collect::<Result<_>>()
                .map(Self::List),
            _ => leaf(v).map(Self::Leaf),
        }
    }
    fn build(&self, vars: &[Var], tracked: bool) -> Result<Value> {
        self.build_with(&|i| {
            if tracked {
                Ok(Value::Tracked(Box::new(vars[i].clone())))
            } else {
                vars[i].primal()
            }
        })
    }
    fn build_with(&self, leaf: &impl Fn(usize) -> Result<Value>) -> Result<Value> {
        match self {
            Self::Record(xs) => xs
                .iter()
                .map(|(k, x)| Ok((k.clone(), x.build_with(leaf)?)))
                .collect::<Result<_>>()
                .map(Value::Record),
            Self::Leaf(i) => leaf(*i),
            Self::List(xs) => xs
                .iter()
                .map(|x| x.build_with(leaf))
                .collect::<Result<_>>()
                .map(Value::List),
        }
    }
    fn seed(&self, seed: &Value, primal: &[Var], out: &mut Vec<Var>) -> Result<()> {
        match (self, seed) {
            (Self::Record(fields), Value::Record(xs)) if fields.keys().eq(xs.keys()) => {
                for (k, t) in fields {
                    t.seed(&xs[k], primal, out)
                        .map_err(|e| format!("field {k}: {e}"))?;
                }
            }
            (Self::Leaf(i), v) if !matches!(v, Value::List(_) | Value::Record(_)) => {
                let x = &primal[*i];
                let s = x.tape.read(v, x.layout().p)?;
                if let Value::Float(f) = v
                    && f.precision() != x.layout().p
                {
                    return Err("derivative seed dtype mismatch".into());
                }
                out.push(s)
            }
            (Self::List(tree), Value::List(xs)) if tree.len() == xs.len() => {
                for (t, x) in tree.iter().zip(xs) {
                    t.seed(x, primal, out)?
                }
            }
            _ => return Err("derivative seed structure mismatch".into()),
        }
        Ok(())
    }
}

struct Trace {
    input: Tree,
    output: Tree,
    xs: Vec<Var>,
    ys: Vec<Var>,
    tape: Tape,
}

impl Trace {
    /// Each output leaf contains an input tree. One sweep constructs one
    /// row of all its blocks without re-evaluating the user function.
    fn jacobian(&self, tracked: bool, engine: &mut Engine) -> Result<Value> {
        fn tree(t: &Tree, leaves: &[Value]) -> Value {
            match t {
                Tree::Record(fields) => Value::Record(
                    fields
                        .iter()
                        .map(|(k, t)| (k.clone(), tree(t, leaves)))
                        .collect(),
                ),
                Tree::Leaf(i) => leaves[*i].clone(),
                Tree::List(list) => Value::List(list.iter().map(|t| tree(t, leaves)).collect()),
            }
        }
        let m: usize = self.ys.iter().map(|x| x.layout().len()).sum();
        let n: usize = self.xs.iter().map(|x| x.layout().len()).sum();
        if m > 1024
            || m.saturating_mul(n) > super::tensor_cells()
            || self.ys.len().saturating_mul(self.xs.len()) > 4096
        {
            return Err("Jacobian materialization budget exceeded. Use jvp, vjp or hvp".into());
        }
        let mut blocks = Vec::new();
        for y in &self.ys {
            let l = y.layout();
            let mut rows = vec![vec![]; self.xs.len()];
            for i in 0..l.len() {
                let mut basis = vec![0.; l.len()];
                basis[i] = 1.;
                let seed = self.tape.literal(array::Array::new(l.clone(), basis)?)?;
                let d = self.tape.propagate(
                    &self.xs,
                    std::slice::from_ref(y),
                    &[seed],
                    Mode::Reverse,
                    engine,
                )?;
                for (block, row) in rows.iter_mut().zip(d) {
                    block.push(row);
                }
            }
            let vars = self
                .xs
                .iter()
                .zip(rows)
                .map(|(x, rows)| x.stack(&l, &rows))
                .collect::<Result<Vec<_>>>()?;
            blocks.push(self.input.build(&vars, tracked)?);
        }
        Ok(tree(&self.output, &blocks))
    }
    fn derivative(
        &self,
        name: &str,
        seed: Option<&Value>,
        tracked: bool,
        engine: &mut Engine,
    ) -> Result<Value> {
        if name == "jacobian" {
            return self.jacobian(tracked, engine);
        }
        let (out, mode, sources, targets) = if name == "jvp" {
            (&self.output, Mode::Forward, &self.input, &self.xs)
        } else {
            (&self.input, Mode::Reverse, &self.output, &self.ys)
        };
        let mut directions = vec![];
        if let Some(seed) = seed {
            sources.seed(seed, targets, &mut directions)?;
        } else {
            if !matches!(self.output, Tree::Leaf(_)) || self.ys[0].layout().rank() != 0 {
                return Err(
                    "gradient requires a scalar output. Use vjp with an explicit cotangent".into(),
                );
            }
            directions.push(self.ys[0].full(1.)?);
        }
        let dy = self
            .tape
            .propagate(&self.xs, &self.ys, &directions, mode, engine)?;
        let value = out.build(&dy, tracked)?;
        if name == "valueAndGrad" {
            return Ok(Value::List(
                vec![self.output.build(&self.ys, tracked)?, value].into(),
            ));
        }
        Ok(value)
    }
}

impl Engine<'_> {
    pub(in crate::program) fn differentiate_array(
        &mut self,
        env: &Env,
        node: &Node,
        name: &str,
        f: &Value,
        x: &Value,
        seed: Option<&Value>,
    ) -> ebo_modules::Result<Value> {
        let fault = |this: &Self, msg: String| this.error(env, node, "N003", msg);
        if self.differentiating {
            return Err(fault(
                self,
                "checkTraining has a separate scalar probe and cannot nest derivatives".into(),
            ));
        }
        let outer = self.tape.clone();
        let tape = outer
            .clone()
            .unwrap_or_else(|| Tape::new(self.kernels.clone()));
        let mut xs = vec![];
        let input =
            Tree::read(&tape, x, &mut xs, true, Precision::Float64).map_err(|e| fault(self, e))?;
        if xs.is_empty() {
            return Err(fault(
                self,
                "a derivative requires a nonempty input tree".into(),
            ));
        }
        let arg = input.build(&xs, true).map_err(|e| fault(self, e))?;
        let frame_mark = self.ad_frames.len();
        self.tape = Some(tape.clone());
        self.ad_depth += 1;
        let y = self.applied(env, node, f, arg);
        self.ad_depth -= 1;
        self.tape = outer;
        self.release_frames(frame_mark);
        let mut ys = vec![];
        let output =
            Tree::read(&tape, &y?, &mut ys, false, xs[0].layout().p).map_err(|e| fault(self, e))?;
        let trace = Trace {
            input,
            output,
            xs,
            ys,
            tape,
        };
        trace
            .derivative(name, seed, self.tape.is_some(), self)
            .map_err(|e| fault(self, e))
    }
    pub(super) fn ad_builtin(
        &mut self,
        env: &Env,
        node: &Node,
        name: &str,
        args: &Args,
    ) -> ebo_modules::Result<Value> {
        let xs = args
            .positional
            .iter()
            .map(|x| self.eval(env, x))
            .collect::<ebo_modules::Result<Vec<_>>>()?;
        if name == "recompute" {
            let Value::Function(instance, id) = xs[0] else {
                return Err(self.error(
                    env,
                    node,
                    "N003",
                    "checkpoint expects a module-level function",
                ));
            };
            if self
                .program
                .module(self.module_of(instance))
                .parent
                .is_some()
            {
                return Err(self.error(
                    env,
                    node,
                    "N003",
                    "checkpoint cannot capture a local frame",
                ));
            }
            // Preserve higher derivatives on the ordinary outer tape.
            if self.ad_depth != 1 || self.in_batch || !matches!(xs[1], Value::Tracked(_)) {
                return self.applied(env, node, &xs[0], xs[1].clone());
            }
            let Value::Tracked(x) = &xs[1] else {
                unreachable!()
            };
            let fault = |this: &Self, e: String| this.error(env, node, "N003", e);
            let raw = x.array().value().map_err(|e| fault(self, e))?;
            let saved = self.tape.take();
            let mark = self.ad_frames.len();
            let result = self.applied(env, node, &xs[0], raw);
            self.release_frames(mark);
            self.tape = saved;
            let y = array::Array::read(&result?, x.layout().p).map_err(|e| fault(self, e))?;
            return x
                .tape
                .push(y, graph::Rule::Replay(x.id, instance, id, node.clone()))
                .map(|v| Value::Tracked(Box::new(v)))
                .map_err(|e| fault(self, e));
        }
        if name == "batchMean" {
            let size = args
                .named
                .get("chunkSize")
                .ok_or_else(|| self.error(env, node, "N003", "batchMean requires chunkSize"))?;
            let size = self.eval(env, size)?;
            return self
                .batch_mean(env, node, &xs, &size)
                .map_err(|e| self.error(env, node, "N003", e));
        }
        if matches!(name, "jacobian" | "hessian" | "hvp") {
            let mut f = xs[0].clone();
            if !super::neural::callable(&f) {
                return Err(self.error(env, node, "N003", "expected a differentiable function"));
            }
            if name != "jacobian" {
                f = Value::Gradient(std::rc::Rc::new(f));
            }
            if xs.len() == 1 {
                return Ok(Value::Jacobian(std::rc::Rc::new(f)));
            }
            let mode = if name == "hvp" { "jvp" } else { "jacobian" };
            return self.differentiate_array(env, node, mode, &f, &xs[1], xs.get(2));
        }
        if matches!(name, "jvp" | "vjp" | "gradient" | "valueAndGrad") {
            return self.differentiate_array(env, node, name, &xs[0], &xs[1], xs.get(2));
        }
        apply(name, &xs).map_err(|e| self.error(env, node, "N003", e))
    }
}

pub(super) fn solve(xs: &[Value], threshold: Option<&Value>) -> Result<Value> {
    let (t, p) = operands(xs)?;
    let cutoff = threshold
        .map(|v| {
            super::tensor::cast(v, Precision::Float64)
                .map(|x| x.value())
                .map_err(|e| e.message)
        })
        .transpose()?;
    Ok(Value::Tracked(Box::new(
        t.read(&xs[0], p)?.solve(&t.read(&xs[1], p)?, cutoff)?,
    )))
}
/// Row-major scalar gather. A repeated parameter occurrence remains a
/// repeated tape edge, so its pullback adds all corresponding contributions.
pub(super) fn feature_stack(
    values: &[Value],
    shape: Vec<usize>,
    axes: super::labeled::Axes,
) -> Result<Value> {
    let (tape, p) = operands(values)?;
    let layout = array::Layout::new(shape, axes, p)?;
    let rows = values
        .iter()
        .map(|x| tape.read(x, p))
        .collect::<Result<Vec<_>>>()?;
    if rows
        .iter()
        .any(|v| v.layout().p != p || v.layout().rank() != 0)
    {
        return Err("expected same-precision scalar features".into());
    }
    let first = rows.first().ok_or("cannot infer an empty tracked block")?;
    first
        .stack(&layout, &rows)
        .map(|v| Value::Tracked(Box::new(v)))
}
