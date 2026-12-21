//! Partial evaluation visits a shared node once per substitution. Only the
//! selected branch of a conditional is demanded. The result can be the next
//! input, without retaining the work needed to compute a folded subtree.
use super::{
    Atom, BigInt, Expr, Number, Op, Result, Zero, checked, exhausted, integer, invalid, obligation,
    undefined, unsupported,
};
use num_integer::Integer;
use num_traits::{Signed, ToPrimitive};
use std::collections::{BTreeMap, HashMap};

#[derive(Clone, Debug)]
pub struct Step {
    pub id: usize,
    pub operation: String,
    pub site: String,
    pub inputs: Vec<usize>,
    pub value: String,
    pub reused: usize,
    /// Distinct source occurrences that shared this computation.
    pub also_at: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Reduction {
    pub site: String,
    pub input: Expr,
    pub bindings: BTreeMap<String, Atom>,
    pub result: Expr,
    pub steps: Vec<Step>,
    pub root: usize,
}

// Only combine pure arithmetic with the exact same inputs, in one call.
// A slot participates by name, never by its current numeric value. In
// particular, equal observations of two independent slots do not unify them.
#[derive(Eq, PartialEq, Hash)]
enum Key {
    Slot(String),
    Literal(Atom),
    Arithmetic(&'static str, Vec<usize>),
}

struct Reducer<'a> {
    shared: HashMap<Key, usize>,
    bindings: &'a BTreeMap<String, Atom>,
    field: Option<u32>,
    memo: HashMap<usize, (Expr, usize)>,
    trace: bool,
    steps: Vec<Step>,
}

impl Expr {
    pub fn reduce(&self, bindings: BTreeMap<String, Atom>) -> Result<Reduction> {
        let free = self.variables();
        if let Some(name) = bindings.keys().find(|k| !free.contains(*k)) {
            return Err(invalid(format!(
                "unused binding {name}. Free variables are {}",
                super::atom::joined(&free)
            )));
        }
        let mut r = Reducer {
            bindings: &bindings,
            field: None,
            shared: HashMap::new(),
            memo: HashMap::new(),
            trace: true,
            steps: vec![],
        };
        let (result, root) = r.visit(self)?;
        Ok(Reduction {
            site: self.site().into(),
            input: self.clone(),
            result,
            root,
            steps: r.steps,
            bindings,
        })
    }
    pub(crate) fn evaluate(
        &self,
        bindings: &BTreeMap<String, Atom>,
        field: Option<u32>,
    ) -> Result<Atom> {
        let mut r = Reducer {
            bindings,
            field,
            shared: HashMap::new(),
            memo: HashMap::new(),
            trace: false,
            steps: vec![],
        };
        r.visit(self)?
            .0
            .value()
            .cloned()
            .ok_or_else(|| unsupported("expression still has free variables"))
    }
    pub(crate) fn fold(&self) -> Result<Expr> {
        Reducer {
            bindings: &BTreeMap::new(),
            field: None,
            shared: HashMap::new(),
            memo: HashMap::new(),
            trace: false,
            steps: vec![],
        }
        .visit(self)
        .map(|v| v.0)
    }
}

impl Reducer<'_> {
    fn reuse(&mut self, id: usize, at: &Expr) -> (Expr, usize) {
        let (v, k) = self.memo[&id].clone();
        if self.trace {
            let step = &mut self.steps[k];
            step.reused += 1;
            if at.site() != step.site && !step.also_at.iter().any(|s| s == at.site()) {
                step.also_at.push(at.site().into());
            }
        }
        (v, k)
    }
    fn share(&mut self, e: &Expr, key: Key) -> Option<(Expr, usize)> {
        if let Some(&id) = self.shared.get(&key) {
            let result = self.reuse(id, e);
            self.memo.insert(e.id(), result.clone());
            return Some(result);
        }
        self.shared.insert(key, e.id());
        None
    }
    fn visit(&mut self, e: &Expr) -> Result<(Expr, usize)> {
        if self.memo.contains_key(&e.id()) {
            return Ok(self.reuse(e.id(), e));
        }
        if self.trace {
            let key = match e.op() {
                Op::Var(x) => Some(Key::Slot(x.clone())),
                Op::Value(a @ (Atom::Num(_) | Atom::Decimal(..) | Atom::Bool(_))) => {
                    Some(Key::Literal(a.clone()))
                }
                _ => None,
            };
            if let Some(reused) = key.and_then(|k| self.share(e, k)) {
                return Ok(reused);
            }
        }
        let mut inputs = Vec::new();
        let mut rule = e.op().label();
        let out = match e.op() {
            Op::Value(_) => e.clone(),
            Op::Blocked {
                failure, reason, ..
            } => {
                return Err(super::Error {
                    failure: *failure,
                    message: format!("{} · {reason}", e.site()),
                });
            }
            Op::Var(x) => match self.bindings.get(x) {
                Some(a) => Expr::constant(a.clone()),
                None => {
                    rule = "free";
                    e.clone()
                }
            },
            op => {
                let mut args = vec![];
                let mut chosen = None;
                let mut skip = false;
                for (i, arg) in e.args().iter().enumerate() {
                    if let Some(k) = chosen
                        && i != k
                    {
                        continue;
                    }
                    let (v, k) = self.visit(arg)?;
                    inputs.push(k);
                    if i == 0 && matches!(op, Op::If | Op::And | Op::Or | Op::Implies | Op::Require)
                    {
                        if let Some(condition) = v.value() {
                            let b = condition.boolean()?;
                            match op {
                                Op::If => chosen = Some(if b { 1 } else { 2 }),
                                Op::Require if !b => {
                                    return Err(obligation(format!(
                                        "undischarged obligation {}",
                                        e.args()[0]
                                    )));
                                }
                                Op::Require => chosen = Some(1),
                                Op::And if !b => {
                                    skip = true;
                                    args.push(Expr::constant(Atom::Bool(false)));
                                    break;
                                }
                                Op::Or if b => {
                                    skip = true;
                                    args.push(Expr::constant(Atom::Bool(true)));
                                    break;
                                }
                                Op::Implies if !b => {
                                    skip = true;
                                    args.push(Expr::constant(Atom::Bool(true)));
                                    break;
                                }
                                _ => (),
                            }
                        } else {
                            // Substitution still crosses a suspended branch.
                            // Do not even check its denominators until chosen.
                            let subst = self
                                .bindings
                                .iter()
                                .map(|(k, v)| (k.clone(), Expr::constant(v.clone())))
                                .collect();
                            args.push(v);
                            for tail in &e.args()[1..] {
                                args.push(tail.replace(&subst)?)
                            }
                            break;
                        }
                    }
                    args.push(v);
                }
                if self.trace
                    && matches!(
                        op,
                        Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Pow | Op::Neg | Op::Pos
                    )
                    && let Some(hit) = self.share(e, Key::Arithmetic(op.label(), inputs.clone()))
                {
                    return Ok(hit);
                }
                if skip || chosen.is_some() {
                    rule = if skip {
                        "short circuit"
                    } else if matches!(op, Op::Require) {
                        "discharge"
                    } else {
                        "select"
                    };
                    args.pop().unwrap()
                } else if let Some(values) =
                    args.iter().map(Expr::value).collect::<Option<Vec<_>>>()
                {
                    Expr::constant(compute(op, &values, self.field)?)
                } else {
                    rule = "residual";
                    e.rebuild(args)?
                }
            }
        };
        let id = self.steps.len();
        if self.trace {
            self.steps.push(Step {
                id,
                operation: rule.into(),
                site: e.site().into(),
                inputs,
                value: out.to_string(),
                reused: 0,
                also_at: vec![],
            })
        }
        self.memo.insert(e.id(), (out.clone(), id));
        Ok((out, id))
    }
}

pub(super) fn power(n: &Number, k: &Number) -> Result<Number> {
    let Some(exp) = k
        .to_integer()
        .to_i32()
        .filter(|e| k.is_integer() && e.unsigned_abs() <= 16384)
    else {
        return Err(unsupported(
            "power requires an integer exponent of magnitude at most 16384",
        ));
    };
    if exp <= 0 && n.is_zero() {
        return Err(undefined("zero raised to a nonpositive power"));
    }
    let growth = n.numer().bits().max(n.denom().bits()).saturating_sub(1);
    if growth * u64::from(exp.unsigned_abs()) > super::MAX_BITS {
        return Err(exhausted("power exceeds the exact arithmetic limit"));
    }
    checked(n.pow(exp))
}

fn numeric_compare(op: &Op, a: &Atom, b: &Atom) -> Result<Atom> {
    use Op::*;
    let order = match (a, b) {
        (Atom::Num(x) | Atom::Decimal(x, _), Atom::Num(y) | Atom::Decimal(y, _)) => x.cmp(y),
        _ if matches!(op, Eq | Ne) => return Ok(Atom::Bool((a == b) == matches!(op, Eq))),
        _ => return Err(invalid("ordering requires numeric operands")),
    };
    Ok(Atom::Bool(match op {
        Eq => order.is_eq(),
        Ne => order.is_ne(),
        Lt => order.is_lt(),
        Le => order.is_le(),
        Gt => order.is_gt(),
        Ge => order.is_ge(),
        _ => unreachable!(),
    }))
}

fn field_integer(n: &Number, p: u32) -> Result<BigInt> {
    if !n.is_integer() {
        return Err(unsupported(
            "finite field enumeration requires integer constants",
        ));
    }
    Ok(n.numer().mod_floor(&BigInt::from(p)))
}

// Decimal arithmetic uses exact fractions. The sign at a zero result
// is observable, so a decimal must not acquire an integer rewrite token.
fn decimal(op: &Op, args: &[&Atom]) -> Result<Atom> {
    let numbers = args
        .iter()
        .map(|a| match a {
            Atom::Decimal(n, _) => Atom::Num(n.clone()),
            other => (*other).clone(),
        })
        .collect::<Vec<_>>();
    let Atom::Num(result) = compute(op, &numbers.iter().collect::<Vec<_>>(), None)? else {
        return Err(invalid("expected a decimal operation"));
    };
    let neg = |i: usize| {
        matches!(args[i], Atom::Decimal(_, true))
            || matches!(args[i],Atom::Num(x)|Atom::Decimal(x,_) if x.is_negative())
    };
    let negative_zero = result.is_zero()
        && match op {
            Op::Neg => !neg(0),
            Op::Pos => neg(0),
            Op::Add => neg(0) && neg(1),
            Op::Sub => neg(0) && !neg(1),
            Op::Mul | Op::Div => neg(0) != neg(1),
            Op::Pow => neg(0) && numbers[1].number()?.numer().is_odd(),
            Op::Max => neg(0) && neg(1),
            _ => false,
        };
    Ok(Atom::Decimal(result, negative_zero))
}

pub(crate) fn compute(op: &Op, args: &[&Atom], field: Option<u32>) -> Result<Atom> {
    use Op::*;
    if matches!(op, List) {
        return Ok(Atom::List(args.iter().copied().cloned().collect()));
    }
    let a = args[0];
    let b = || args[1];
    if let Some(p) = field
        && !matches!(op, In | And | Or | Implies | Not | Typed(_))
    {
        if matches!(op, Eq | Ne) {
            let eq = field_integer(a.number()?, p)? == field_integer(b().number()?, p)?;
            return Ok(Atom::Bool(eq == matches!(op, Eq)));
        }
        if !matches!(op, Add | Sub | Mul | Pow | Neg | Pos) {
            return Err(unsupported(
                "the finite field fragment supports polynomial equalities",
            ));
        }
    }
    if field.is_none()
        && matches!(op, Add | Sub | Mul | Div | Neg | Pos | Pow | Max)
        && args.iter().any(|a| matches!(a, Atom::Decimal(..)))
    {
        return decimal(op, args);
    }
    let n = match op {
        Neg => -a.number()?,
        Pos => a.number()?.clone(),
        Div => {
            let d = b().number()?;
            if d.is_zero() {
                return Err(undefined("division requires a nonzero denominator"));
            }
            a.number()? / d
        }
        Add => a.number()? + b().number()?,
        Sub => a.number()? - b().number()?,
        Mul => match (a, b()) {
            (Atom::Imaginary(x), Atom::Imaginary(y)) => -(x * y),
            _ => a.number()? * b().number()?,
        },
        Pow if matches!(a, Atom::Imaginary(_)) && *b().number()? == integer(2) => {
            let Atom::Imaginary(x) = a else {
                unreachable!()
            };
            -(x * x)
        }
        Pow => power(a.number()?, b().number()?)?,
        Not => return Ok(Atom::Bool(!a.boolean()?)),
        Sign => {
            return Ok(Atom::Bool(match a {
                Atom::Decimal(q, neg) => q.is_negative() || *neg,
                _ => a.number()?.is_negative(),
            }));
        }
        And | Or | Implies => {
            let (x, y) = (a.boolean()?, b().boolean()?);
            return Ok(Atom::Bool(match op {
                And => x && y,
                Or => x || y,
                _ => !x || y,
            }));
        }
        Eq | Ne | Lt | Le | Gt | Ge => return numeric_compare(op, a, b()),
        In => return Ok(Atom::Bool(b().contains(a)?)),
        Range => {
            let (l, r) = (a.number()?, b().number()?);
            if !l.is_integer() || !r.is_integer() {
                return Err(invalid("range endpoints must be integers"));
            }
            return Ok(Atom::Range(l.to_integer(), r.to_integer()));
        }
        Typed(d) => {
            if !d.contains(a) {
                return Err(obligation(format!("{a} does not satisfy {d}")));
            }
            return Ok(a.clone());
        }
        At => {
            let Atom::List(xs) = a else {
                return Err(invalid("at expects a list"));
            };
            return xs
                .get(b().index()?)
                .cloned()
                .ok_or_else(|| undefined("index outside the list"));
        }
        Max if args.len() == 2 => a.number()?.max(b().number()?).clone(),
        Max => {
            let Atom::List(xs) = a else {
                return Err(invalid("max expects a list"));
            };
            xs.iter()
                .map(Atom::number)
                .collect::<Result<Vec<_>>>()?
                .into_iter()
                .max()
                .cloned()
                .ok_or_else(|| undefined("max of an empty list"))?
        }
        Vector => {
            let Atom::List(xs) = a else {
                return Err(invalid("vec requires a list of exact entries"));
            };
            return Ok(Atom::Vector(
                xs.iter()
                    .map(|v| v.number().cloned())
                    .collect::<Result<_>>()?,
            ));
        }
        Dot => {
            let (Atom::Matrix(m), Atom::Vector(v)) = (a, b()) else {
                return Err(unsupported("@ expects a matrix and vector"));
            };
            return m.multiply(v).map(Atom::Vector);
        }
        Union => {
            let (Atom::Set(x), Atom::Set(y)) = (a, b()) else {
                return Err(invalid("union expects two RDF sets"));
            };
            return Ok(Atom::Set(x.union(y).cloned().collect()));
        }
        Next(r) => {
            let Atom::Set(xs) = a else {
                return Err(invalid("successors expects an RDF set"));
            };
            return Ok(Atom::Set(r.image(xs)));
        }
        Value(_) | Var(_) | Blocked { .. } | List | Require | If => {
            unreachable!("handled by demand")
        }
    };
    Ok(Atom::Num(if let Some(p) = field {
        integer(field_integer(&n, p)?)
    } else {
        checked(n)?
    }))
}
