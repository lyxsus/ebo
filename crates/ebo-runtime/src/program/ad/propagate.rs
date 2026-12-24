//! Forward and transposed actions of the same local linear maps. A zero
//! at this point does not prove that a derivative is identically zero.
use super::super::array::Result;
use super::graph::{Rule, Tape, Unary, Var};
use crate::exact::Op;

fn accumulate(slot: &mut Option<Var>, v: Var) -> Result<()> {
    *slot = Some(match slot.take() {
        Some(prev) => prev.add(&v)?,
        None => v,
    });
    Ok(())
}

fn unary_partial(x: &Var, y: &Var, f: Unary) -> Result<Var> {
    match f {
        Unary::Neg => x.full(-1.),
        Unary::Exp => Ok(y.clone()),
        Unary::Log => x.scalar(1.)?.div(x),
        Unary::Sqrt => x.scalar(0.5)?.div(y),
        Unary::Sin => x.unary(Unary::Cos),
        Unary::Cos => x.unary(Unary::Sin)?.unary(Unary::Neg),
        Unary::Tanh => x.scalar(1.)?.sub(&y.mul(y)?),
        Unary::Sigmoid => y.mul(&x.scalar(1.)?.sub(y)?),
        Unary::Erf => x
            .mul(x)?
            .unary(Unary::Neg)?
            .unary(Unary::Exp)?
            .scale(2. / std::f64::consts::PI.sqrt()),
        Unary::Relu => {
            if x.array().data.iter().any(|v| v == 0.) {
                return Err("relu has no derivative at zero".into());
            }
            x.tape.literal(x.array().map(|v| f64::from(v > 0.))?)
        }
    }
}

fn pointwise(y: &Var, op: &Op, a: &Var, b: &Var, right: bool, g: &Var) -> Result<Var> {
    match op {
        Op::Add => Ok(g.clone()),
        Op::Sub if right => g.unary(Unary::Neg),
        Op::Sub => Ok(g.clone()),
        Op::Mul => g.mul(if right { a } else { b }),
        Op::Div if right => g.mul(y)?.div(b)?.unary(Unary::Neg),
        Op::Div => g.div(b),
        Op::Pow if right => g.mul(y)?.mul(&a.unary(Unary::Log)?),
        Op::Pow => {
            // Evaluating zero times 0^-1 is invalid even though the
            // constant exponent zero has an everywhere constant primal.
            let exp = b.sub(&b.scalar(1.)?)?;
            // Only replace the undefined base at (0, 0). Zero-valued
            // exponents elsewhere may have a nonzero outer derivative.
            let safe = if a.array().data.iter().any(|v| v == 0.)
                && b.array().data.iter().any(|v| v == 0.)
            {
                let mut mask = a.array().map(|x| f64::from(x == 0.))?;
                let zeros = b.array().map(|x| f64::from(x == 0.))?;
                mask = mask.binary(&zeros, &Op::Mul)?;
                a.add(&a.tape.literal(mask)?)?
            } else {
                a.clone()
            };
            g.mul(b)?.mul(&safe.binary(&exp, Op::Pow)?)
        }
        _ => Err("missing pointwise derivative".into()),
    }
}

#[derive(Clone, Copy)]
pub(super) enum Mode {
    Forward,
    Reverse,
}

fn edge(y: &Var, rule: &Rule, index: usize, g: &Var, mode: Mode) -> Result<Var> {
    let get = |id| y.tape.get(id);
    let reverse = matches!(mode, Mode::Reverse);
    match rule {
        Rule::Leaf | Rule::Replay(..) | Rule::Partial(_) => unreachable!(),
        Rule::Mean(batch) => {
            let partial = get(batch.start + index);
            // Every differentiable tensor operation preserves precision.
            // A leaf in another precision is disconnected, including
            // when its zero derivative is returned in a product tree.
            if partial.layout().p != y.layout().p {
                if partial.array().data.iter().any(|v| v != 0.) {
                    return Err("batchMean cross-precision derivative".into());
                }
                return if reverse {
                    partial.full(0.)
                } else {
                    y.full(0.)
                };
            }
            let value = partial.mul(g)?;
            if reverse {
                Ok(value)
            } else {
                value.total(false)
            }
        }
        Rule::Second(_) => Err("batchMean supports derivatives through order two".into()),
        Rule::Alias(_) => Ok(g.clone()),
        Rule::Route {
            parent,
            ids,
            scatter,
        } => {
            let out = if reverse {
                get(*parent).layout()
            } else {
                y.layout()
            };
            g.route(out, ids.clone(), reverse ^ *scatter)
        }
        Rule::Unary(x, f) => g.mul(&unary_partial(&get(*x), y, *f)?),
        Rule::Binary(a, b, op) => pointwise(y, op, &get(*a), &get(*b), index == 1, g),
        Rule::Stack(rows) => {
            let parent = get(rows[index]);
            let n = parent.layout().len();
            let ids = (index * n..(index + 1) * n).collect::<Vec<_>>().into();
            if reverse {
                g.route(parent.layout(), ids, false)
            } else {
                g.route(y.layout(), ids, true)
            }
        }
        Rule::Solve(id, _, cutoff) => {
            let a = get(*id);
            if reverse {
                let lambda = a.t()?.solve(g, *cutoff)?;
                if index == 1 {
                    Ok(lambda)
                } else {
                    lambda.product(&y.t()?)?.unary(Unary::Neg)
                }
            } else if index == 1 {
                a.solve(g, *cutoff)
            } else {
                a.solve(&g.product(y)?, *cutoff)?.unary(Unary::Neg)
            }
        }
        Rule::Affine(_, w, adjoint) => g.affine(w, *adjoint ^ reverse),
        Rule::Matmul(a, b) => {
            let (a, b) = (get(*a), get(*b));
            match (reverse, index) {
                (false, 0) => g.matmul(&b, y.layout()),
                (false, _) => a.matmul(g, y.layout()),
                (true, 0) => g.matmul(&b.t()?, a.layout()),
                (true, _) => a.t()?.matmul(g, b.layout()),
            }
        }
    }
}

impl Tape {
    /// Keep the slice both reachable from the inputs and needed by the
    /// outputs. Inactive constants (e.g. integer powers) need no derivative.
    pub(super) fn propagate(
        &self,
        x: &[Var],
        y: &[Var],
        seeds: &[Var],
        mode: Mode,
        engine: &mut super::Engine,
    ) -> Result<Vec<Var>> {
        // Later nodes can be seeds or other rows of a Jacobian.
        // Traverse only the graph that could contribute to these roots.
        let n = x.iter().chain(y).map(|v| v.id + 1).max().unwrap_or(0);
        let mut input = vec![false; n];
        let mut needed = vec![false; n];
        for v in x {
            input[v.id] = true
        }
        for v in y {
            needed[v.id] = true
        }
        // Partial leaves of one chunked reduction are contiguous and
        // share their parents. Scan those parents once per block rather
        // than constructing a dense parameters-by-parameters edge list.
        let mut previous = None;
        for i in (0..n).rev() {
            if needed[i] && !input[i] {
                let rule = self.get(i).rule();
                if let Rule::Partial(b) = &rule
                    && previous.replace(b.start) == Some(b.start)
                {
                    continue;
                }
                for p in rule.parents() {
                    needed[p] = true
                }
            }
        }
        let mut active = input.clone();
        let mut last = None;
        for i in 0..n {
            if needed[i] && !input[i] {
                let rule = self.get(i).rule();
                active[i] = if let Rule::Partial(b) = &rule {
                    if let Some((start, value)) = last
                        && start == b.start
                    {
                        value
                    } else {
                        let value = b.inputs.iter().any(|&j| active[j]);
                        last = Some((b.start, value));
                        value
                    }
                } else {
                    rule.parents().iter().any(|&j| active[j])
                }
            }
        }
        let (source, target) = match mode {
            Mode::Forward => (x, y),
            Mode::Reverse => (y, x),
        };
        if source.len() != seeds.len() {
            return Err("derivative seed structure mismatch".into());
        }
        let mut d = vec![None; n];
        for (v, seed) in source.iter().zip(seeds) {
            if v.layout().shape != seed.layout().shape || v.layout().p != seed.layout().p {
                return Err("derivative seed shape or dtype mismatch".into());
            }
            seed.layout().check_identity_axes(&v.layout())?;
            accumulate(&mut d[v.id], seed.align(&v.layout())?)?;
        }
        let mut visited = None;
        for k in 0..n {
            let i = match mode {
                Mode::Forward => k,
                Mode::Reverse => n - 1 - k,
            };
            if !needed[i] || !active[i] || input[i] {
                continue;
            }
            let z = self.get(i);
            let rule = z.rule();
            if let Rule::Partial(block) = &rule {
                // All sibling partials are adjacent. Every source seed is
                // therefore available before the first sibling is visited.
                if visited.replace(block.start) != Some(block.start) {
                    let source = |j: usize| match mode {
                        Mode::Forward => block.inputs[j],
                        Mode::Reverse => block.start + j,
                    };
                    if (0..block.inputs.len())
                        .any(|j| d.get(source(j)).is_some_and(Option::is_some))
                    {
                        let result = block.action(engine, self, mode, &d)?;
                        for (j, value) in result.into_iter().enumerate() {
                            let target = match mode {
                                Mode::Forward => block.start + j,
                                Mode::Reverse => block.inputs[j],
                            };
                            if target < n && needed[target] && active[target] {
                                accumulate(&mut d[target], value)?;
                            }
                        }
                    }
                }
                continue;
            }
            for (index, p) in rule.parents().into_iter().enumerate() {
                if !active[p] {
                    continue;
                }
                let (from, to) = match mode {
                    Mode::Forward => (p, i),
                    Mode::Reverse => (i, p),
                };
                if let Some(g) = d[from].as_ref() {
                    let pushed = if let Rule::Replay(parent, instance, id, site) = &rule {
                        use super::{Env, Value};
                        let name = match mode {
                            Mode::Forward => "jvp",
                            Mode::Reverse => "vjp",
                        };
                        let arg = self.get(*parent).array().value()?;
                        let seed = g.array().value()?;
                        let old = engine.tape.take();
                        let replay = engine.differentiate_array(
                            &Env::default(),
                            site,
                            name,
                            &Value::Function(*instance, *id),
                            &arg,
                            Some(&seed),
                        );
                        engine.tape = old;
                        let result = replay.map_err(|e| e.to_string())?;
                        self.read(&result, g.layout().p)?
                    } else {
                        edge(&z, &rule, index, g, mode)?
                    };
                    accumulate(&mut d[to], pushed)?
                }
            }
        }
        target
            .iter()
            .map(|v| match &d[v.id] {
                Some(g) => Ok(g.clone()),
                None => v.full(0.),
            })
            .collect()
    }
}
