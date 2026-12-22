//! Dense AD. Only the derivative call owns the arena. Parameter lists
//! describe product spaces and keep each leaf's layout and precision.
mod graph;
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
        "jvp" | "vjp" => (3, &[]),
        "valueAndGrad" => (2, &[]),
        "tanh" | "erf" | "sigmoid" | "relu" => (1, &[]),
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
    fn derivative(&self, name: &str, seed: Option<&Value>, tracked: bool) -> Result<Value> {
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
        if self.differentiating || self.tape.is_some() {
            return Err(fault(
                self,
                "nested gradients are outside first-order execution".into(),
            ));
        }
        let tape = Tape::default();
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
        let y = self.applied(env, node, f, arg);
        self.tape = None;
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
            .derivative(name, seed, false)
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
        if matches!(name, "jvp" | "vjp" | "gradient" | "valueAndGrad") {
            return self.differentiate_array(env, node, name, &xs[0], &xs[1], xs.get(2));
        }
        apply(name, &xs).map_err(|e| self.error(env, node, "N003", e))
    }
}
