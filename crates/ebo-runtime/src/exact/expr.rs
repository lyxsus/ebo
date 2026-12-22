use super::{Atom, Domain, Result, exhausted, sets::Relation};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet},
    fmt,
    rc::Rc,
};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Op {
    Value(Atom),
    Var(String),
    /// Host work is outside a pure residual. Demand reports the boundary.
    Blocked {
        failure: super::Failure,
        source: String,
        reason: String,
    },
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Neg,
    Pos,
    Not,
    Sign,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    In,
    Range,
    And,
    Or,
    Implies,
    If,
    At,
    List,
    Vector,
    Max,
    Min,
    Dot,
    Union,
    Next(Rc<Relation>),
    /// Check a source-level contract even when its result would be unused.
    Typed(Domain),
    /// A conditional rewrite cannot discard the condition by returning
    /// a constant. The first operand must hold before the second is read.
    Require,
}

pub(crate) fn binary(token: &str) -> Option<Op> {
    use Op::*;
    Some(match token {
        "+" => Add,
        "-" => Sub,
        "*" => Mul,
        "/" => Div,
        "^" => Pow,
        "@" => Dot,
        "==" => Eq,
        "!=" => Ne,
        "<" => Lt,
        "<=" => Le,
        ">" => Gt,
        ">=" => Ge,
        "in" => In,
        ".." => Range,
        "&" => And,
        "|" => Or,
        "implies" => Implies,
        _ => return None,
    })
}

impl Op {
    pub(crate) fn label(&self) -> &'static str {
        use Op::*;
        match self {
            Value(_) => "value",
            Var(_) => "bind",
            Blocked { .. } => "blocked",
            Add => "+",
            Sub => "-",
            Mul => "*",
            Div => "/",
            Pow => "^",
            Neg => "-",
            Pos => "+",
            Not => "!",
            Sign => "signbit",
            Eq => "==",
            Ne => "!=",
            Lt => "<",
            Le => "<=",
            Gt => ">",
            Ge => ">=",
            In => "in",
            Range => "..",
            And => "&",
            Or => "|",
            Implies => "implies",
            If => "if",
            At => "at",
            List => "list",
            Vector => "vec",
            Max => "max",
            Min => "min",
            Dot => "@",
            Union => "union",
            Next(_) => "successors",
            Typed(_) => "contract",
            Require => "require",
        }
    }
    fn precedence(&self) -> u8 {
        use Op::*;
        match self {
            Implies => 1,
            Or => 2,
            And => 3,
            Eq | Ne | Lt | Le | Gt | Ge | In => 4,
            Range => 5,
            Add | Sub => 6,
            Mul | Div | Dot => 7,
            Neg | Pos | Not => 8,
            Pow => 9,
            _ => 10,
        }
    }
    pub(crate) fn negated(&self) -> Option<Self> {
        use Op::*;
        Some(match self {
            Eq => Ne,
            Ne => Eq,
            Gt => Le,
            Ge => Lt,
            Lt => Ge,
            Le => Gt,
            _ => return None,
        })
    }
    pub(crate) fn reversed(&self) -> Self {
        use Op::*;
        match self {
            Lt => Gt,
            Le => Ge,
            Gt => Lt,
            Ge => Le,
            _ => self.clone(),
        }
    }
}

/// An immutable expression DAG. Clones retain identity. There are no global
/// caches keyed by expression text or by an RDF name.
#[derive(Debug, Clone)]
pub struct Expr(Rc<Node>);

#[derive(Debug)]
struct Node {
    op: Op,
    args: Vec<Expr>,
    site: Rc<str>,
    depth: u8,
    size: usize,
}

impl Expr {
    pub(crate) fn new(op: Op, args: Vec<Self>, site: impl Into<Rc<str>>) -> Result<Self> {
        let depth = 1 + args.iter().map(|a| a.0.depth).max().unwrap_or(0);
        let size = 1 + args.iter().map(|a| a.0.size).sum::<usize>();
        if depth > 80 || size > 32768 {
            return Err(exhausted(
                "residual exceeds 80 levels or 32768 expanded nodes",
            ));
        }
        Ok(Self(Rc::new(Node {
            op,
            args,
            site: site.into(),
            depth,
            size,
        })))
    }
    pub(crate) fn leaf(op: Op, site: impl Into<Rc<str>>) -> Self {
        Self(Rc::new(Node {
            op,
            args: vec![],
            site: site.into(),
            depth: 1,
            size: 1,
        }))
    }
    pub fn constant(v: Atom) -> Self {
        Self::leaf(Op::Value(v), "<constant>")
    }
    pub(crate) fn variable(name: &str, site: impl Into<Rc<str>>) -> Self {
        Self::leaf(Op::Var(name.into()), site)
    }
    pub(crate) fn id(&self) -> usize {
        Rc::as_ptr(&self.0) as usize
    }
    pub(crate) fn op(&self) -> &Op {
        &self.0.op
    }
    pub(crate) fn args(&self) -> &[Self] {
        &self.0.args
    }
    pub fn site(&self) -> &str {
        &self.0.site
    }
    pub(crate) fn rebuild(&self, args: Vec<Expr>) -> Result<Self> {
        if self
            .args()
            .iter()
            .map(Self::id)
            .eq(args.iter().map(Self::id))
        {
            return Ok(self.clone());
        }
        Self::new(self.op().clone(), args, self.0.site.clone())
    }
    pub fn value(&self) -> Option<&Atom> {
        match self.op() {
            Op::Value(v) => Some(v),
            _ => None,
        }
    }
    pub(crate) fn var(&self) -> Option<&str> {
        match self.op() {
            Op::Var(v) => Some(v),
            _ => None,
        }
    }
    pub(crate) fn same(&self, other: &Expr) -> bool {
        self.id() == other.id()
            || (self.op() == other.op()
                && self.args().len() == other.args().len()
                && self.args().iter().zip(other.args()).all(|(a, b)| a.same(b)))
    }
    pub(crate) fn nodes(&self) -> Vec<&Self> {
        let mut stack = vec![self];
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        while let Some(n) = stack.pop() {
            if seen.insert(n.id()) {
                out.push(n);
                stack.extend(n.args().iter().rev());
            }
        }
        out
    }
    pub fn variables(&self) -> BTreeSet<String> {
        self.nodes()
            .into_iter()
            .filter_map(Self::var)
            .map(str::to_owned)
            .collect()
    }
    /// Obligations under a lazy branch are conditional. They must not make
    /// the other branch look undefined, even when the divisor is a literal.
    pub fn obligations(&self) -> Vec<String> {
        fn visit(e: &Expr, path: &str, out: &mut BTreeSet<String>) {
            let args = e.args();
            let need = match e.op() {
                Op::Blocked { reason, .. } => Some(reason.clone()),
                Op::Div if !matches!(args[1].value(),Some(Atom::Num(x)|Atom::Decimal(x,_)) if x!=&super::integer(0)) => {
                    Some(format!("{} != 0", args[1].render(5)))
                }
                Op::Pow if !matches!(args[1].value(),Some(Atom::Num(x)) if x.is_integer() && x>&super::integer(0)) => {
                    if matches!(args[1].value(),Some(Atom::Num(x)) if x.is_integer()) {
                        Some(format!("{} != 0", args[0].render(5)))
                    } else {
                        Some(format!(
                            "{} in Int & ({} > 0 | {} != 0)",
                            args[1].render(5),
                            args[1].render(5),
                            args[0].render(5)
                        ))
                    }
                }
                Op::Typed(d) => Some(format!("{} in {d}", args[0].render(5))),
                Op::Require => Some(args[0].to_string()),
                _ => None,
            };
            if let Some(need) = need {
                out.insert(format!("{path}{need}"));
            }
            for (i, child) in args.iter().enumerate() {
                if i > 0 && matches!(e.op(), Op::If | Op::And | Op::Or | Op::Implies) {
                    let neg = if e.op() == &Op::Or || i == 2 { "!" } else { "" };
                    let guard = format!("{path}{neg}({}) implies ", args[0]);
                    visit(child, &guard, out);
                } else {
                    visit(child, path, out);
                }
            }
        }
        let mut out = BTreeSet::new();
        visit(self, "", &mut out);
        out.into_iter().collect()
    }
    pub(crate) fn always_demands(&self, target: &Expr) -> bool {
        if self.id() == target.id() {
            return true;
        }
        let args = self.args();
        match self.op() {
            Op::If => {
                args[0].always_demands(target)
                    || (args[1].always_demands(target) && args[2].always_demands(target))
            }
            Op::And | Op::Or | Op::Implies | Op::Require => args[0].always_demands(target),
            _ => args.iter().any(|e| e.always_demands(target)),
        }
    }
    pub(crate) fn replace(&self, values: &BTreeMap<String, Expr>) -> Result<Self> {
        fn visit(
            e: &Expr,
            values: &BTreeMap<String, Expr>,
            memo: &mut BTreeMap<usize, Expr>,
        ) -> Result<Expr> {
            if let Some(a) = memo.get(&e.id()) {
                return Ok(a.clone());
            }
            let out = if let Some(x) = e.var().and_then(|v| values.get(v)) {
                x.clone()
            } else {
                e.rebuild(
                    e.args()
                        .iter()
                        .map(|a| visit(a, values, memo))
                        .collect::<Result<_>>()?,
                )?
            };
            memo.insert(e.id(), out.clone());
            Ok(out)
        }
        visit(self, values, &mut BTreeMap::new())
    }
    fn render(&self, parent: u8) -> String {
        use Op::*;
        let op = self.op();
        let a = self.args();
        let prec = op.precedence();
        let text = match op {
            Value(x) => x.to_string(),
            Var(x) => x.clone(),
            Blocked { source, .. } => source.clone(),
            Require => return a[1].render(parent),
            Typed(_) => return a[0].render(parent),
            Neg | Pos | Not => format!("{}{}", op.label(), a[0].render(prec)),
            Next(r) => format!("successors({}, {}, {})", r.source, a[0], r.label),
            List => format!("[{}]", super::atom::joined(a)),
            If | At | Vector | Max | Min | Union | Sign => {
                format!("{}({})", op.label(), super::atom::joined(a))
            }
            _ => {
                let right = matches!(op, Pow | Implies);
                let no_chain = matches!(prec, 4 | 5);
                format!(
                    "{} {} {}",
                    a[0].render(prec + u8::from(right || no_chain)),
                    op.label(),
                    a[1].render(prec + u8::from(!right || no_chain))
                )
            }
        };
        if prec < parent {
            format!("({text})")
        } else {
            text
        }
    }
}
impl fmt::Display for Expr {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.render(0))
    }
}
