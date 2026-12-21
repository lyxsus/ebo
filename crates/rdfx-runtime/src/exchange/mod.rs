//! Portable inert descriptions. Binding is by RDF node, never by label.
mod codec;
mod quote;
use crate::exact::{Atom, Domain, Expr, Op, Reduction};
use rdfx_data::Dataset;
use std::{
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

type Result<T> = std::result::Result<T, String>;
pub const VOCABULARY: &str = "urn:rdfx:expr:1:";
pub const EXACT: &str = "urn:rdfx:capability:exact";
pub const KERNEL: &str = "urn:rdfx:kernel:exact";
pub const VERSION: &str = "1";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    Function,
    Exists,
    Expression,
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parameter {
    pub label: String,
    pub domain: Option<Domain>,
}

/// Host inputs. A decoder cannot populate these.
#[derive(Default)]
pub struct Authority {
    pub versions: BTreeMap<String, String>,
    pub grants: BTreeSet<String>,
}
impl Authority {
    pub fn exact() -> Self {
        Self {
            versions: BTreeMap::from([(KERNEL.into(), VERSION.into())]),
            grants: BTreeSet::from([EXACT.into()]),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Description {
    form: Form,
    params: Vec<Parameter>,
    captures: BTreeMap<String, Atom>,
    versions: BTreeMap<String, String>,
    requires: BTreeSet<String>,
    body: Expr,
    // Preserve the public IRIs of an unmodified graph.
    source: Option<Rc<Dataset>>,
}

impl Description {
    fn new(
        form: Form,
        params: Vec<Parameter>,
        captures: BTreeMap<String, Atom>,
        body: Expr,
    ) -> Result<Self> {
        let kernel = Authority::exact();
        let d = Self {
            form,
            params,
            captures,
            body,
            versions: kernel.versions,
            requires: kernel.grants,
            source: None,
        };
        d.validate()?;
        Ok(d)
    }
    pub fn expression(body: Expr) -> Result<Self> {
        Self::new(Form::Expression, vec![], BTreeMap::new(), body)
    }
    fn validate(&self) -> Result<()> {
        if self.params.len() > 128 || self.captures.len() > 128 {
            return Err("too many parameters or captures".into());
        }
        match self.form {
            Form::Expression if !self.params.is_empty() => {
                return Err("expression cannot declare binders".into());
            }
            Form::Exists if self.params.len() != 1 || self.params[0].domain.is_none() => {
                return Err("exists needs one typed binder".into());
            }
            _ => (),
        }
        if !self.requires.contains(EXACT)
            || self.versions.get(KERNEL).map(String::as_str) != Some(VERSION)
        {
            return Err("missing exact capability or unsupported kernel version".into());
        }
        let mut labels = BTreeSet::new();
        let mut bound = BTreeSet::new();
        for (i, p) in self.params.iter().enumerate() {
            if !valid_name(&p.label)
                || !labels.insert(&p.label)
                || !matches!(
                    p.domain,
                    None | Some(Domain::Int | Domain::Bool | Domain::Rational)
                )
            {
                return Err("invalid or duplicate parameter or unsupported domain".into());
            }
            bound.insert(format!("@{i}"));
        }
        let vars = self.body.variables();
        for (key, value) in &self.captures {
            let slot = format!("#{key}");
            if !valid_name(key) || !labels.insert(key) || !vars.contains(&slot) {
                return Err(format!("invalid, duplicate or unused capture {key}"));
            }
            scalar(value)?;
            bound.insert(slot);
        }
        for node in self.body.nodes() {
            match node.op() {
                Op::Value(v) => scalar(v)?,
                Op::Var(name)
                    if bound.contains(name) || name.strip_prefix('?').is_some_and(valid_name) =>
                {
                    continue;
                }
                op if operator(op).is_some_and(|(_, n)| n == node.args().len()) => (),
                op => return Err(format!("nonportable operator or reference {}", op.label())),
            }
        }
        Ok(())
    }
    pub fn form(&self) -> Form {
        self.form
    }
    pub fn parameters(&self) -> &[Parameter] {
        &self.params
    }
    pub fn captures(&self) -> &BTreeMap<String, Atom> {
        &self.captures
    }
    pub fn dependencies(&self) -> &BTreeMap<String, String> {
        &self.versions
    }
    pub fn requirements(&self) -> &BTreeSet<String> {
        &self.requires
    }
    pub fn free(&self) -> BTreeSet<String> {
        self.body
            .variables()
            .into_iter()
            .filter(|n| n.starts_with('?'))
            .collect()
    }
    pub fn expression_text(&self) -> String {
        self.body.to_string()
    }
    pub fn decode(data: &Dataset) -> Result<Self> {
        codec::decode(data)
    }
    pub fn encode(&self) -> Dataset {
        match &self.source {
            Some(g) => g.as_ref().clone(),
            None => codec::encode(self),
        }
    }
    /// Structural equality modulo binder labels. No logical completeness
    /// is claimed. The environment and free variables remain observable.
    pub fn alpha_equivalent(&self, other: &Self) -> bool {
        self.form == other.form
            && self
                .params
                .iter()
                .map(|p| p.domain)
                .eq(other.params.iter().map(|p| p.domain))
            && self.captures == other.captures
            && self.versions == other.versions
            && self.requires == other.requires
            && self.body.same(&other.body)
    }
    pub fn substitute(&self, replacements: &BTreeMap<String, Expr>) -> Result<Self> {
        let free = self.free();
        for (name, expr) in replacements {
            if !free.contains(name) {
                return Err(format!("unused binding {name}"));
            }
            Self::expression(expr.clone())?;
        }
        let mut next = self.clone();
        next.source = None;
        next.body = self.body.replace(replacements).map_err(|e| e.to_string())?;
        next.validate()?;
        Ok(next)
    }
    /// Require every grant and pin, and check even unused arguments.
    pub fn invoke(&self, authority: &Authority, args: &[Atom]) -> Result<Reduction> {
        for request in &self.requires {
            if !authority.grants.contains(request) {
                return Err(format!("authority denied for {request}"));
            }
        }
        for (name, version) in &self.versions {
            if authority.versions.get(name) != Some(version) {
                return Err(format!("unavailable dependency {name} at {version}"));
            }
        }
        if self.form == Form::Exists || !self.free().is_empty() {
            return Err("only closed functions and expressions can be invoked".into());
        }
        if self.params.len() != args.len() {
            return Err(format!("expected {} arguments", self.params.len()));
        }
        let used = self.body.variables();
        let mut bindings = BTreeMap::new();
        for (i, (param, value)) in self.params.iter().zip(args).enumerate() {
            scalar(value)?;
            if param.domain.is_some_and(|d| !d.contains(value)) {
                return Err(format!("argument {} fails its domain", param.label));
            }
            let slot = format!("@{i}");
            if used.contains(&slot) {
                bindings.insert(slot, value.clone());
            }
        }
        for (name, value) in &self.captures {
            bindings.insert(format!("#{name}"), value.clone());
        }
        self.body.reduce(bindings).map_err(|e| e.to_string())
    }
}
fn valid_name(s: &str) -> bool {
    let mut chars = s.chars();
    s.len() <= 256
        && chars.next().is_some_and(|c| c == '_' || c.is_alphabetic())
        && chars.all(|c| c == '_' || c.is_alphanumeric())
}
fn scalar(a: &Atom) -> Result<()> {
    match a {
        Atom::Bool(_) => Ok(()),
        Atom::Num(n) if n.numer().bits().max(n.denom().bits()) <= 16384 => Ok(()),
        _ => Err("portable scalars are exact integers, rationals or booleans".into()),
    }
}
const OPS: &[(Op, &str, usize)] = &[
    (Op::Add, "add", 2),
    (Op::Sub, "subtract", 2),
    (Op::Mul, "multiply", 2),
    (Op::Div, "divide", 2),
    (Op::Pow, "power", 2),
    (Op::Neg, "negate", 1),
    (Op::Pos, "positive", 1),
    (Op::Not, "not", 1),
    (Op::Eq, "equal", 2),
    (Op::Ne, "different", 2),
    (Op::Lt, "less", 2),
    (Op::Le, "atMost", 2),
    (Op::Gt, "greater", 2),
    (Op::Ge, "atLeast", 2),
    (Op::And, "and", 2),
    (Op::Or, "or", 2),
    (Op::Implies, "implies", 2),
    (Op::If, "if", 3),
    (Op::Require, "require", 2),
];
fn operator(op: &Op) -> Option<(&'static str, usize)> {
    OPS.iter()
        .find(|(k, _, _)| k == op)
        .map(|(_, name, n)| (*name, *n))
}
