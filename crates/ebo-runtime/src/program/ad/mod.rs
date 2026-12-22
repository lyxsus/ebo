//! Dense AD. Only the derivative call owns the arena. Parameter lists
//! describe product spaces and keep each leaf's layout and precision.
pub(super) mod adapter;
mod graph;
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

pub(super) fn signature(name: &str, n: usize) -> Option<(usize, &'static [&'static str])> {
    Some(match name {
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
        (Op::Max, [_, y]) => {
            let y = t.read(y, p)?;
            if x.layout().rank() != 0 || y.layout().rank() != 0 {
                return Err("max expects scalar arguments".into());
            }
            let (a, b) = (x.array().data[0], y.array().data[0]);
            if a == b && x.id != y.id {
                return Err("max has different derivative paths at a tie".into());
            }
            if a >= b { x } else { y }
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
    Ok(Value::Tracked(out))
}

#[derive(Clone, PartialEq)]
enum Tree {
    Leaf(usize),
    List(Vec<Tree>),
}
impl Tree {
    fn read(
        tape: &Tape,
        v: &Value,
        vars: &mut Vec<Var>,
        input: bool,
        p: Precision,
    ) -> Result<Self> {
        match v {
            Value::List(xs) => Ok(Self::List(
                xs.iter()
                    .map(|x| Self::read(tape, x, vars, input, p))
                    .collect::<Result<_>>()?,
            )),
            _ => {
                let x = tape.read(v, p)?;
                let leaf = Self::Leaf(vars.len());
                // Independent formal arguments stay distinct even if their
                // present values or their enclosing variables coincide.
                vars.push(if input { x.alias()? } else { x });
                Ok(leaf)
            }
        }
    }
    fn build(&self, vars: &[Var], tracked: bool) -> Result<Value> {
        match self {
            Self::Leaf(i) if tracked => Ok(Value::Tracked(vars[*i].clone())),
            Self::Leaf(i) => vars[*i].primal(),
            Self::List(xs) => xs
                .iter()
                .map(|x| x.build(vars, tracked))
                .collect::<Result<_>>()
                .map(Value::List),
        }
    }
    fn seed(&self, seed: &Value, primal: &[Var], out: &mut Vec<Var>) -> Result<()> {
        match (self, seed) {
            (Self::Leaf(i), v) if !matches!(v, Value::List(_)) => {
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
    fn jacobian(&self, tracked: bool) -> Result<Value> {
        fn tree(t: &Tree, leaves: &[Value]) -> Value {
            match t {
                Tree::Leaf(i) => leaves[*i].clone(),
                Tree::List(list) => Value::List(list.iter().map(|t| tree(t, leaves)).collect()),
            }
        }
        let m: usize = self.ys.iter().map(|x| x.layout().len()).sum();
        let n: usize = self.xs.iter().map(|x| x.layout().len()).sum();
        if m > 1024
            || m.saturating_mul(n) > super::neural::LIMIT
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
    fn derivative(&self, name: &str, seed: Option<&Value>, tracked: bool) -> Result<Value> {
        if name == "jacobian" {
            return self.jacobian(tracked);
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
        let dy = self.tape.propagate(&self.xs, &self.ys, &directions, mode)?;
        let value = out.build(&dy, tracked)?;
        if name == "valueAndGrad" {
            return Ok(Value::List(vec![
                self.output.build(&self.ys, tracked)?,
                value,
            ]));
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
        let tape = outer.clone().unwrap_or_default();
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
        self.tape = Some(tape.clone());
        self.ad_depth += 1;
        let y = self.applied(env, node, f, arg);
        self.ad_depth -= 1;
        self.tape = outer;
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
            .derivative(name, seed, self.tape.is_some())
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
    Ok(Value::Tracked(
        t.read(&xs[0], p)?.solve(&t.read(&xs[1], p)?, cutoff)?,
    ))
}
