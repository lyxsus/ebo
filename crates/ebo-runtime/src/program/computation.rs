//! Bridge the lexical Ebo evaluator and the pure reduction and solver kernel.
//! Every symbolic argument is already scoped. No solver resolves a name or
//! obtains host authority when replaying a residual.
mod contracts;
mod exchange;
mod finite;
mod graph;
mod pattern;

use super::{Demand, Engine, Env, Value, calls::Args};
use crate::exact::{
    self, Atom, Claim, Domain, Expr, Op, Reduction,
    word::{self, Packed, Word},
};
use ebo_modules::{Problem, Result};
use ebo_syntax::{Kind, Node};
use num_traits::ToPrimitive;
use std::{collections::BTreeMap, rc::Rc};

pub(super) fn signature(name: &str) -> Option<(usize, &'static [&'static str])> {
    Some(match name {
        "exists" => (2, &[]),
        "require" => (2, &["message"]),
        "encode" | "decode" => (1, &[]),
        "solve" | "witness" | "fixpoint" => (1, &["budget"]),
        "reduce" | "substitute" | "matrix" | "vec" | "prove" | "max" | "min" | "singleton"
        | "signbit" | "GF" | "count" => (1, &[]),
        "at" | "dropRows" | "forall" | "orient" | "simplify" | "union" => (2, &[]),
        "refine" | "checkRefinement" | "variant" | "caseOf" | "if" | "successors" | "objects" => {
            (3, &[])
        }
        _ => return None,
    })
}

impl Value {
    pub(super) fn from_atom(v: Atom) -> Self {
        match v {
            Atom::Num(ref n)
                if n.is_integer()
                    && let Some(i) = n.numer().to_i64() =>
            {
                Self::Integer(i)
            }
            Atom::Bool(b) => Self::Bool(b),
            Atom::Term(crate::Ground::Iri(i)) => Self::Iri(i),
            Atom::Term(t) => Self::Term(t),
            Atom::List(xs) => Self::List(xs.into_iter().map(Self::from_atom).collect()),
            v => Self::Exact(Box::new(v)),
        }
    }
    fn from_expr(e: Expr) -> Self {
        match e.value() {
            Some(a) => Self::from_atom(a.clone()),
            None => Self::Residual(e),
        }
    }
    pub(super) fn atom(&self) -> Option<Atom> {
        match self {
            Self::Exact(a) => Some(*a.clone()),
            Self::Bool(b) => Some(Atom::Bool(*b)),
            Self::Integer(n) => Some(Atom::Num(exact::integer(*n))),
            Self::Fixed(s) => Some(Atom::Set(s.values.clone())),
            Self::List(xs) => xs
                .iter()
                .map(Self::atom)
                .collect::<Option<_>>()
                .map(Atom::List),
            _ => self.as_ground().map(Atom::Term),
        }
    }
}

/// Whole numbers that fit a machine word, with an answer that fits too.
/// `None` leaves the step to exact arithmetic.
fn small(op: &Op, a: i64, b: i64) -> Option<Value> {
    Some(match op {
        Op::Add => Value::Integer(a.checked_add(b)?),
        Op::Sub => Value::Integer(a.checked_sub(b)?),
        Op::Mul => Value::Integer(a.checked_mul(b)?),
        Op::Eq => Value::Bool(a == b),
        Op::Ne => Value::Bool(a != b),
        Op::Lt => Value::Bool(a < b),
        Op::Le => Value::Bool(a <= b),
        Op::Gt => Value::Bool(a > b),
        Op::Ge => Value::Bool(a >= b),
        _ => return None,
    })
}

/// A step on two numbers when at least one is a fraction, and all parts are
/// small. `None` leaves the step to exact arithmetic.
pub(super) fn fraction(op: &Op, a: &Value, b: &Value) -> Option<Value> {
    let read = |v: &Value| match v {
        Value::Integer(n) => Some(Word::from(*n)),
        Value::Exact(atom) => Word::read(atom),
        _ => None,
    };
    Some(match word::apply(op, read(a)?, read(b)?)? {
        word::Answer::Truth(yes) => Value::Bool(yes),
        word::Answer::Number(n) => value(n),
    })
}

fn value(n: Word) -> Value {
    match n.integer() {
        Some(n) => Value::Integer(n),
        None => Value::Exact(Box::new(n.atom())),
    }
}

/// The word that machine code keeps for a number, or `NONE`.
pub(super) fn packed(v: &Value) -> Packed {
    match v {
        Value::Integer(n) => Packed::whole(*n),
        Value::Exact(atom) => Packed::read(atom),
        _ => Packed::NONE,
    }
}

pub(super) fn unpacked(n: Packed) -> Value {
    value(n.word())
}

impl Engine<'_> {
    pub(super) fn math_error(&self, env: &Env, n: &Node, e: exact::Error) -> Problem {
        self.error(env, n, e.code(), e.message)
    }

    fn expression_value(&self, env: &Env, n: &Node, v: &Value) -> Result<Expr> {
        match v {
            Value::Residual(x) => Ok(x.clone()),
            Value::List(xs) => {
                if let Some(values) = v.atom() {
                    return Ok(Expr::constant(values));
                }
                let elements = xs
                    .iter()
                    .map(|x| self.expression_value(env, n, x))
                    .collect::<Result<_>>()?;
                Expr::new(Op::List, elements, self.site(env, n))
                    .map_err(|e| self.math_error(env, n, e))
            }
            _ => v.atom().map(Expr::constant).ok_or_else(|| {
                self.error(
                    env,
                    n,
                    "K001",
                    format!("expected a pure expression, got {}", v.kind()),
                )
            }),
        }
    }

    fn atom_arg(&mut self, env: &Env, n: &Node) -> Result<Atom> {
        let v = self.eval(env, n)?;
        v.atom().ok_or_else(|| {
            self.error(
                env,
                n,
                "K001",
                format!("expected a closed value, got {}", v.kind()),
            )
        })
    }

    fn demand(&mut self, env: &Env, node: &Node, demand: Demand) -> Result<Value> {
        let saved = std::mem::replace(&mut self.demand, demand);
        let r = self.eval(env, node);
        self.demand = saved;
        r
    }
    pub(super) fn suspend(&mut self, env: &Env, n: &Node) -> Result<Value> {
        self.suspended += 1;
        let r = self.eval(env, n);
        self.suspended -= 1;
        r
    }

    /// Compile only the pure fragment under an unknown guard. An effect
    /// stays at its source site. It can neither run speculatively nor be
    /// smuggled into the solver through an apparently pure branch.
    pub(super) fn branch(&mut self, env: &Env, n: &Node) -> Result<Value> {
        let saved = std::mem::take(&mut self.evidence);
        let result = self.suspend(env, n);
        self.unresolved(env, n, saved, result)
    }

    /// The value of a branch under an unknown guard. `saved` is the evidence
    /// from before it ran.
    pub(super) fn unresolved(
        &mut self,
        env: &Env,
        n: &Node,
        saved: super::Evidence,
        result: Result<Value>,
    ) -> Result<Value> {
        let evidence = std::mem::replace(&mut self.evidence, saved);
        use exact::Failure;
        let (failure, reason) = match result {
            Err(e)
                if matches!(
                    e.code,
                    "K001" | "K002" | "K003" | "K004" | "K005" | "T001" | "T002"
                ) =>
            {
                (
                    match e.code {
                        "K001" => Failure::Invalid,
                        "K002" => Failure::Undefined,
                        "K003" => Failure::Unsupported,
                        "K004" => Failure::Exhausted,
                        _ => Failure::Obligation,
                    },
                    e.message,
                )
            }
            Err(e) => return Err(e),
            Ok(v) if evidence.failure.is_none() && self.expression_value(env, n, &v).is_ok() => {
                self.evidence.include(&evidence, self.strict)?;
                return Ok(v);
            }
            Ok(v) => (
                Failure::Unsupported,
                format!(
                    "resolve the guard before demanding this {} in a pure residual",
                    v.kind()
                ),
            ),
        };
        let blocked = Op::Blocked {
            failure,
            source: n.text().to_string(),
            reason,
        };
        Ok(Value::Residual(Expr::leaf(blocked, self.site(env, n))))
    }

    pub(super) fn math_op(&self, env: &Env, n: &Node, op: Op, values: &[Value]) -> Result<Value> {
        if let [Value::Integer(a), Value::Integer(b)] = values
            && self.demand != Demand::Trace
            && let Some(answer) = small(&op, *a, *b)
        {
            return Ok(answer);
        }
        if let [a, b] = values
            && self.demand != Demand::Trace
            && let Some(answer) = fraction(&op, a, b)
        {
            return Ok(answer);
        }
        if let (Op::Add, [Value::String(a), Value::String(b)]) = (&op, values) {
            return Ok(Value::String(format!("{a}{b}").into()));
        }
        if super::ad::tracked(values) {
            return super::ad::arithmetic(op, values).map_err(|e| self.error(env, n, "N003", e));
        }
        if let Some(done) = super::integers::arithmetic(&op, values) {
            return done.map_err(|e| self.error(env, n, "B002", e));
        }
        if super::array::use_reference(&op, values) {
            return super::array::arithmetic(&op, values)
                .map_err(|e| self.error(env, n, "O003", e));
        }
        if matches!(
            op,
            Op::Dot | Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Pow | Op::Neg | Op::Pos
        ) && values.iter().any(|v| matches!(v, Value::Dense(_)))
        {
            return super::transformer::arithmetic(&op, values, self.dense_metal)
                .map_err(|e| self.error(env, n, "B002", e));
        }
        // The explicit floating inference profile accepts fractional powers.
        if !self.inputs.is_empty()
            && op == Op::Pow
            && let [x, Value::Exact(atom)] = values
            && let Atom::Decimal(power, _) = &**atom
            && !power.is_integer()
        {
            return super::transformer::scalar(x)
                .and_then(|base| {
                    super::transformer::real((base as f64).powf(power.to_f64().unwrap_or(f64::NAN)))
                })
                .map_err(|e| self.error(env, n, "B002", e));
        }
        if values.iter().any(super::numeric::floating) {
            return super::numeric::arithmetic(&op, values).map_err(|e| self.fault(env, n, e));
        }
        if matches!(op, Op::Max | Op::Min)
            && let [Value::List(vs)] = values
            && vs.iter().any(super::numeric::floating)
        {
            let mut result = vs[0].clone();
            for v in &vs[1..] {
                result = self.math_op(env, n, op.clone(), &[result, v.clone()])?;
            }
            return Ok(result);
        }
        let args = values
            .iter()
            .map(|v| self.expression_value(env, n, v))
            .collect::<Result<Vec<_>>>()?;
        let ready = args.iter().all(|a| a.value().is_some());
        let e = Expr::new(op, args, self.site(env, n)).map_err(|e| self.math_error(env, n, e))?;
        if ready
            && !(self.demand == Demand::Law && e.op() == &Op::Implies)
            && !(self.demand == Demand::Trace
                && matches!(
                    e.op(),
                    Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Pow | Op::Neg | Op::Pos
                ))
        {
            match e.fold() {
                Ok(v) => return Ok(Value::from_expr(v)),
                Err(error) if self.suspended == 0 && self.demand != Demand::Goal => {
                    return Err(self.math_error(env, n, error));
                }
                Err(_) => (),
            }
        }
        Ok(Value::Residual(e))
    }
    pub(super) fn domain_arg(&mut self, env: &Env, n: &Node) -> Result<Value> {
        if let Some(d) = self
            .native_name(env, n)
            .and_then(|name| Domain::named(&name))
        {
            return Ok(Value::Exact(Box::new(Atom::Domain(d))));
        }
        self.eval(env, n)
    }
    fn budget(&mut self, env: &Env, args: &Args) -> Result<usize> {
        let Some(arg) = args.named.get("budget") else {
            return Ok(exact::DEFAULT_BUDGET);
        };
        let n = self
            .atom_arg(env, arg)?
            .index()
            .map_err(|e| self.math_error(env, arg, e))?;
        if n > exact::MAX_BUDGET {
            return Err(self.error(
                env,
                arg,
                "K001",
                format!("maximum budget is {}", exact::MAX_BUDGET),
            ));
        }
        Ok(n)
    }
    pub(super) fn explained(&mut self, env: &Env, n: &Node) -> Result<(Value, Vec<Rc<Reduction>>)> {
        let prior = std::mem::take(&mut self.evidence);
        let value = self.demand(env, n, Demand::Trace).and_then(|value| {
            if let Value::Residual(e) = value {
                let reduction = e
                    .reduce(BTreeMap::new())
                    .map_err(|err| self.math_error(env, n, err))?;
                Ok(self.record(env, n, reduction))
            } else {
                Ok(value)
            }
        });
        let current = std::mem::replace(&mut self.evidence, prior);
        self.evidence.include(&current, self.strict)?;
        Ok((value?, current.reductions.into_values().collect()))
    }

    fn record(&mut self, env: &Env, node: &Node, mut r: Reduction) -> Value {
        r.site = self.site(env, node);
        let out = Value::from_expr(r.result.clone());
        self.evidence.reductions.insert(self.next_check, Rc::new(r));
        self.next_check += 1;
        out
    }

    fn reduce_call(&mut self, env: &Env, node: &Node, args: &Args) -> Result<Value> {
        let n = &args.positional[0];
        let v = self.demand(env, n, Demand::Trace)?;
        let input = match &v {
            Value::Solution(s) if !s.status.resolved() => s.goal.clone(),
            _ => self.expression_value(env, n, &v)?,
        };
        let mut bindings = BTreeMap::new();
        let free = input.variables();
        for (label, arg) in &args.named {
            let name = format!("?{label}");
            if !free.contains(&name) {
                return Err(self.error(
                    env,
                    arg,
                    "K001",
                    format!("unused binding {name} in {input}"),
                ));
            }
            bindings.insert(name, self.atom_arg(env, arg)?);
        }
        if self.suspended > 0 {
            // A nested reduce in a conditional contributes substitutions
            // only. Demand its arithmetic when the outer guard is known.
            let values = bindings
                .into_iter()
                .map(|(name, v)| (name, Expr::constant(v)))
                .collect();
            let e = input
                .replace(&values)
                .map_err(|e| self.math_error(env, node, e))?;
            return Ok(Value::from_expr(e));
        }
        let r = input
            .reduce(bindings)
            .map_err(|e| self.math_error(env, node, e))?;
        Ok(self.record(env, node, r))
    }

    fn solve_call(&mut self, env: &Env, node: &Node, args: &Args, first: bool) -> Result<Value> {
        if self.suspended > 0 {
            return Err(self.error(
                env,
                node,
                "K003",
                "select a branch before requesting a solver observation",
            ));
        }
        let limit = self.budget(env, args)?;
        let n = &args.positional[0];
        let value = self.demand(env, n, Demand::Goal)?;
        let goal = match &value {
            Value::Solution(old) => old.goal.clone(),
            v => self.expression_value(env, n, v)?,
        };
        let mut s = goal
            .solve(limit, first)
            .map_err(|e| self.math_error(env, node, e))?;
        s.site = self.site(env, node);
        if let Some(obstacle) = s.obstruction() {
            self.unmet(self.math_error(env, node, obstacle))?
        }
        Ok(Value::Solution(Rc::new(s)))
    }
    fn require(&mut self, env: &Env, args: &Args) -> Result<Value> {
        use crate::capability::{Decision, Status};
        let guard = &args.positional[0];
        let message = match args.named.get("message") {
            None => "precondition failed".to_string(),
            Some(n) => ebo_modules::string(n).ok_or_else(|| {
                self.error(
                    env,
                    n,
                    "T001",
                    "require expects a literal diagnostic message",
                )
            })?,
        };
        // A guard may observe a value. Never run its continuation or
        // acquire another observation until the condition is established.
        let why = Decision::ask("guarded expression");
        let observation = self.demand(env, guard, super::Demand::Value)?;
        let decision = match observation {
            Value::Bool(true) => return self.eval(env, &args.positional[1]),
            Value::Bool(false) => why.stop(Status::Refuted, message),
            Value::Residual(_) | Value::Traversal(_) => {
                why.stop(Status::Unresolved, "require needs an established Boolean")
            }
            _ => why.stop(Status::Refuted, "require expects a Boolean condition"),
        };
        Err(self.error(env, guard, "T001", decision.reason()))
    }
    pub(super) fn conditional(&mut self, env: &Env, n: &Node, args: &[Node]) -> Result<Value> {
        let value = self.eval(env, &args[0])?;
        self.conditional_value(env, n, args, value)
    }
    pub(super) fn conditional_value(
        &mut self,
        env: &Env,
        n: &Node,
        args: &[Node],
        value: Value,
    ) -> Result<Value> {
        match value {
            Value::Bool(b) => self.eval(env, &args[if b { 1 } else { 2 }]),
            g @ Value::Residual(_) => {
                let saved = std::mem::replace(&mut self.demand, Demand::Trace);
                let branches = self
                    .branch(env, &args[1])
                    .and_then(|a| self.branch(env, &args[2]).map(|b| (a, b)));
                self.demand = saved;
                let (a, b) = branches?;
                self.math_op(env, n, Op::If, &[g, a, b])
            }
            _ => Err(self.error(env, &args[0], "K001", "a condition must be a Boolean")),
        }
    }

    fn quantify(&mut self, env: &Env, n: &Node, args: &[Node]) -> Result<Value> {
        if args[1].kind() != Kind::Lambda {
            return Err(self.error(
                env,
                &args[1],
                "K001",
                "forall expects a single-argument lambda",
            ));
        }
        let x = args[1].first_token().unwrap().text().to_owned();
        let body = args[1].first_child().unwrap();
        let mut frame = env.clone();
        match self.domain_arg(env, &args[0])? {
            Value::Exact(atom) if let Atom::Domain(d) = *atom => {
                frame.locals.insert(
                    x.clone(),
                    Value::Residual(Expr::variable(&x, self.site(env, &args[1]))),
                );
                self.suspended += 1;
                let value = self.demand(&frame, &body, Demand::Law);
                self.suspended -= 1;
                let value = value?;
                let goal = self.expression_value(env, &body, &value)?;
                Ok(Value::Claim(Rc::new(Claim::check(
                    d,
                    x,
                    goal,
                    self.site(env, n),
                ))))
            }
            Value::List(values) => {
                for v in values {
                    frame.locals.insert(x.clone(), v);
                    match self.eval(&frame, &body)? {
                        Value::Bool(true) => (),
                        Value::Bool(false) => return Ok(Value::Bool(false)),
                        _ => {
                            return Err(self.error(
                                env,
                                &body,
                                "K001",
                                "a finite predicate must return Bool",
                            ));
                        }
                    }
                }
                Ok(Value::Bool(true))
            }
            _ => Err(self.error(
                env,
                n,
                "K001",
                "forall requires an arithmetic domain or list",
            )),
        }
    }

    pub(super) fn computation(
        &mut self,
        env: &Env,
        node: &Node,
        name: &str,
        args: &Args,
    ) -> Result<Value> {
        let pos = &args.positional;
        let program = self.program;
        let owner = self.module_of(env.instance);
        let err = |msg: &str| program.error(owner, node, "K001", msg);
        match name {
            "require" => self.require(env, args),
            "refine" | "checkRefinement" => {
                let Value::Iri(law) = self.eval(env, &pos[0])? else {
                    return Err(err("expected a refinement IRI"));
                };
                let predicate = self.eval(env, &pos[1])?;
                let mut value = self.eval(env, &pos[2])?;
                if name == "checkRefinement" {
                    let Value::Record(mut proof) = value else {
                        return Err(err("expected refinement evidence"));
                    };
                    if !matches!(proof.get("law"),Some(Value::Iri(i)) if i==&law) {
                        return Err(err("wrong refinement identity"));
                    }
                    value = proof
                        .remove("value")
                        .ok_or_else(|| err("missing refinement subject"))?;
                }
                let site = Args {
                    positional: vec![node.clone()],
                    named: BTreeMap::new(),
                };
                match self.invoke(env, node, predicate, &site, Some(vec![value.clone()]))? {
                    Value::Bool(true) if name == "refine" => Ok(Value::Record(
                        BTreeMap::from([("law".into(), Value::Iri(law)), ("value".into(), value)])
                            .into(),
                    )),
                    Value::Bool(true) => Ok(value),
                    Value::Bool(false) => Err(err("refinement refuted")),
                    _ => Err(err("refinement requires Boolean evidence")),
                }
            }
            "variant" | "caseOf" => {
                let Value::Record(schema) = self.eval(env, &pos[0])? else {
                    return Err(err("expected a record of variant types"));
                };
                let constructing = name == "variant";
                let (tag, mut payload) = if constructing {
                    let Value::String(tag) = self.eval(env, &pos[1])? else {
                        return Err(err("expected a string tag"));
                    };
                    (tag, self.eval(env, &pos[2])?)
                } else {
                    let Value::Record(mut v) = self.eval(env, &pos[1])? else {
                        return Err(err("expected a tagged record"));
                    };
                    let Some(Value::String(tag)) = v.remove("tag") else {
                        return Err(err("expected a string tag"));
                    };
                    (
                        tag,
                        v.remove("value").ok_or_else(|| err("expected payload"))?,
                    )
                };
                let ty = schema.get(&tag).ok_or_else(|| err("unknown variant"))?;
                self.sum_payload(env, node, &schema, ty, &mut payload, 0)?;
                if constructing {
                    return Ok(Value::Record(
                        BTreeMap::from([
                            ("tag".into(), Value::String(tag)),
                            ("value".into(), payload),
                        ])
                        .into(),
                    ));
                }
                let Value::Record(mut handlers) = self.eval(env, &pos[2])? else {
                    return Err(err("expected handler record"));
                };
                if !schema.keys().eq(handlers.keys()) {
                    return Err(err("caseOf requires exactly one handler per variant"));
                }
                let site = Args {
                    positional: vec![node.clone()],
                    named: BTreeMap::new(),
                };
                self.invoke(
                    env,
                    node,
                    handlers.remove(&tag).unwrap(),
                    &site,
                    Some(vec![payload]),
                )
            }
            "if" => self.conditional(env, node, pos),
            "exists" | "encode" | "decode" => self.exchange(env, node, name, args),
            "reduce" => self.reduce_call(env, node, args),
            "substitute" => self.substitution(env, node, args),
            "solve" | "witness" => self.solve_call(env, node, args, name == "witness"),
            "forall" => self.quantify(env, node, pos),
            "fixpoint" | "successors" | "singleton" | "objects" | "count" => {
                self.set_operation(env, node, name, args)
            }
            "prove" => {
                let Value::Claim(claim) = self.eval(env, &pos[0])? else {
                    return Err(self.error(
                        env,
                        &pos[0],
                        "K005",
                        "only a checked universal claim can supply proof",
                    ));
                };
                claim
                    .prove()
                    .map(Value::Proof)
                    .map_err(|e| self.math_error(env, node, e))
            }
            "orient" => {
                let Value::Proof(proof) = self.eval(env, &pos[0])? else {
                    return Err(self.error(
                        env,
                        &pos[0],
                        "K005",
                        "orient requires proof from prove(law)",
                    ));
                };
                let reverse = match (pos[1].kind(), pos[1].first_token().unwrap().text()) {
                    (Kind::Reference, "forward") => false,
                    (Kind::Reference, "backward") => true,
                    _ => return Err(err("direction must be forward or backward")),
                };
                proof
                    .orient(reverse)
                    .map(Value::Rule)
                    .map_err(|e| self.math_error(env, node, e))
            }
            "simplify" => {
                let Value::Rule(rule) = self.eval(env, &pos[1])? else {
                    return Err(self.error(
                        env,
                        &pos[1],
                        "K005",
                        "simplify requires an oriented, proven equality",
                    ));
                };
                let v = self.demand(env, &pos[0], Demand::Trace)?;
                let input = self.expression_value(env, &pos[0], &v)?;
                let result = rule
                    .apply(&input)
                    .map_err(|e| self.math_error(env, node, e))?;
                let claim = rule.proof().claim();
                let step = exact::Step {
                    id: 0,
                    operation: format!(
                        "rewrite by {} over {} at {}",
                        claim.body, claim.domain, claim.site
                    ),
                    site: self.site(env, node),
                    inputs: vec![],
                    value: result.to_string(),
                    reused: 0,
                    also_at: vec![],
                };
                Ok(self.record(
                    env,
                    node,
                    Reduction {
                        input,
                        result,
                        steps: vec![step],
                        bindings: BTreeMap::new(),
                        site: String::new(),
                        root: 0,
                    },
                ))
            }
            "matrix" => {
                let value = self.atom_arg(env, &pos[0])?;
                let Atom::List(rows) = value else {
                    return Err(err("matrix expects a list of rows"));
                };
                exact::matrix(&rows)
                    .map(Value::from_atom)
                    .map_err(|e| self.math_error(env, node, e))
            }
            "dropRows" => {
                let Atom::Matrix(m) = self.atom_arg(env, &pos[0])? else {
                    return Err(err("dropRows expects a matrix"));
                };
                let n = self
                    .atom_arg(env, &pos[1])?
                    .index()
                    .map_err(|e| self.math_error(env, node, e))?;
                let out = m.drop_rows(n).map_err(|e| self.math_error(env, node, e))?;
                Ok(Value::Exact(Box::new(Atom::Matrix(Rc::new(out)))))
            }
            "GF" => {
                let a = self.atom_arg(env, &pos[0])?;
                let d = a
                    .number()
                    .and_then(Domain::finite)
                    .map_err(|e| self.math_error(env, node, e))?;
                Ok(Value::Exact(Box::new(Atom::Domain(d))))
            }
            _ => {
                let op = match name {
                    "signbit" => Op::Sign,
                    "vec" => Op::Vector,
                    "union" => Op::Union,
                    "max" => Op::Max,
                    "min" => Op::Min,
                    "at" => Op::At,
                    _ => unreachable!(),
                };
                let values = pos
                    .iter()
                    .map(|x| self.eval(env, x))
                    .collect::<Result<Vec<_>>>()?;
                if name == "at"
                    && matches!(
                        values.first(),
                        Some(
                            Value::Tracked(_)
                                | Value::Dense(_)
                                | Value::Labeled(_)
                                | Value::Bytes(_)
                                | Value::Rows(_)
                                | Value::Graph(_)
                                | Value::Axis(_)
                        )
                    )
                {
                    return super::binary::index(&values[0], &values[1])
                        .map_err(|e| self.error(env, node, "B001", e));
                }
                // An element of a list is that value, as `xs[i]` gives it, and
                // not the exact term that arithmetic would make of it.
                if name == "at"
                    && values.len() == 2
                    && matches!(values[0], Value::List(_) | Value::Tuple(_))
                    // Keep a symbolic list index in the expression until
                    // reduction supplies its value. Tuples are concrete.
                    && !matches!((&values[0], &values[1]), (Value::List(_), Value::Residual(_)))
                {
                    return super::binary::index(&values[0], &values[1])
                        .map_err(|e| self.error(env, node, "K001", e));
                }
                self.math_op(env, node, op, &values)
            }
        }
    }
}

impl Engine<'_> {
    fn sum_payload(
        &mut self,
        env: &Env,
        node: &Node,
        schema: &super::Fields,
        desc: &Value,
        payload: &mut Value,
        depth: usize,
    ) -> Result<()> {
        let fail = |msg: &str| self.error(env, node, "T004", msg);
        if depth > 64 {
            return Err(fail("recursive sum exceeds depth limit"));
        }
        match desc {
            Value::String(name) if name == "Self" => {
                let Value::Record(fields) = payload else {
                    return Err(fail("expected nested variant"));
                };
                let Some(Value::String(tag)) = fields.get("tag") else {
                    return Err(fail("missing nested tag"));
                };
                let child = schema
                    .get(tag)
                    .ok_or_else(|| fail("unknown nested variant"))?;
                let v = fields
                    .get_mut("value")
                    .ok_or_else(|| fail("missing nested value"))?;
                self.sum_payload(env, node, schema, child, v, depth + 1)
            }
            Value::Record(types) => {
                let Value::Record(fields) = payload else {
                    return Err(fail("expected product payload"));
                };
                for (k, t) in types {
                    let v = fields.get_mut(k).ok_or_else(|| {
                        self.error(env, node, "T004", format!("missing field {k}"))
                    })?;
                    self.sum_payload(env, node, schema, t, v, depth + 1)?
                }
                Ok(())
            }
            _ => {
                let ty = self.as_type(env, node, desc.clone())?;
                self.enforce_value(env, node, None, payload, &ty, "variant payload")
            }
        }
    }
}
