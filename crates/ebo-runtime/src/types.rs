//! Finite contracts over native values or one selected graph. Type checks
//! produce evidence. Neither a hint nor a failure changes graph membership.
use crate::{
    Ground, datatype,
    reason::{Fault, Regime, Trace},
    view::View,
};
use ebo_core::Iri;
use oxrdf::vocab::{rdf, xsd};
use std::{fmt, rc::Rc};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Status {
    Established,
    Refuted,
    Unknown,
}
impl Status {
    pub fn name(self) -> &'static str {
        match self {
            Self::Established => "established",
            Self::Refuted => "refuted",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Clone, Debug)]
pub struct Check {
    pub site: String,
    pub variable: String,
    pub value: String,
    pub expected: String,
    pub snapshot: Option<String>,
    pub status: Status,
    pub reason: String,
    pub evidence: Option<Trace>,
}

#[derive(Clone, Debug)]
pub(crate) struct Contract {
    pub slot: usize,
    pub site: String,
    pub ty: Type,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Field {
    pub(crate) predicate: Iri,
    pub(crate) expected: Type,
    pub(crate) required: bool,
    pub(crate) many: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Type {
    Primitive(&'static str),
    Class(Iri),
    Datatype(Iri),
    Record(Rc<[Field]>),
    Tuple(Rc<[Type]>),
    Product(Rc<std::collections::BTreeMap<String, Type>>),
    Both(Rc<Type>, Rc<Type>),
    Either(Rc<Type>, Rc<Type>),
    Arrow(Rc<Type>, Rc<Type>),
}

impl fmt::Display for Type {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Primitive(name) => f.write_str(name),
            Self::Class(i) | Self::Datatype(i) => f.write_str(i.as_str()),
            Self::Both(a, b) => write!(f, "({a} & {b})"),
            Self::Either(a, b) => write!(f, "({a} | {b})"),
            Self::Arrow(a, b) => write!(f, "({a} -> {b})"),
            Self::Tuple(types) => {
                f.write_str("(")?;
                for (i, item) in types.iter().enumerate() {
                    if i != 0 {
                        f.write_str(", ")?
                    }
                    write!(f, "{item}")?;
                }
                if types.len() == 1 {
                    f.write_str(",")?
                }
                f.write_str(")")
            }
            Self::Product(fields) => {
                f.write_str("(")?;
                for (i, (name, ty)) in fields.iter().enumerate() {
                    if i != 0 {
                        f.write_str(", ")?
                    }
                    write!(f, "{name}: {ty}")?;
                }
                f.write_str(")")
            }
            Self::Record(fields) => {
                f.write_str("{ ")?;
                for (i, field) in fields.iter().enumerate() {
                    if i > 0 {
                        f.write_str("; ")?
                    }
                    let q = match (field.required, field.many) {
                        (true, false) => "",
                        (false, false) => "?",
                        (true, true) => "+",
                        (false, true) => "*",
                    };
                    write!(f, "{}: {}{q}", field.predicate, field.expected)?;
                }
                f.write_str(" }")
            }
        }
    }
}

impl Type {
    /// A tuple immediately before an arrow describes an argument bundle.
    /// Keep a single tuple parameter nested to distinguish it from two inputs.
    pub(crate) fn arguments(mut types: Vec<Self>) -> Self {
        if types.len() == 1 && !matches!(types[0], Self::Tuple(_)) {
            types.pop().unwrap()
        } else {
            Self::Tuple(types.into())
        }
    }
    pub fn primitive(name: &str) -> Option<Self> {
        Some(Self::Primitive(match name {
            "Int" => "Int",
            "Rational" => "Rational",
            "Bool" => "Bool",
            "String" => "String",
            "IRI" | "Iri" => "IRI",
            "Term" => "Term",
            "Graph" => "Graph",
            "Snapshot" => "Snapshot",
            "Pattern" => "Pattern",
            "RuleProof" => "RuleProof",
            "RuleDiscovery" => "RuleDiscovery",
            "RulePlan" => "RulePlan",
            "VerifiedCode" => "VerifiedCode",
            "ExecutionContext" => "ExecutionContext",
            "Syntax" => "Syntax",
            "Clause" => "Clause",
            "Theory" => "Theory",
            "Derivation" => "Derivation",
            "Evidence" => "Evidence",
            "Rows" => "Rows",
            "List" => "List",
            "Bytes" | "Buffer" => "Bytes",
            "Tensor" => "Tensor",
            "Optimizer" => "Optimizer",
            "Path" => "Path",
            "FeatureCells" => "FeatureCells",
            "LookupTable" => "LookupTable",
            "Validation" => "Validation",
            "Type" => "Type",
            _ => return None,
        }))
    }

    /// An expanded annotation IRI is either a supported datatype or a class.
    /// Unknown XSD names are diagnosed instead of becoming class hints.
    pub fn named(i: Iri) -> Result<Self, Fault> {
        if datatype::supported(i.as_str()) {
            Ok(Self::Datatype(i))
        } else if i.as_str().starts_with("http://www.w3.org/2001/XMLSchema#") {
            Err(Fault::new(
                "T003",
                format!("unsupported XML Schema datatype {i}"),
            ))
        } else {
            Ok(Self::Class(i))
        }
    }

    // Bound work even for a small source that doubles the same type repeatedly.
    pub(crate) fn bounded(self) -> Result<Self, Fault> {
        let mut todo = vec![(&self, 0)];
        let mut size = 0;
        while let Some((t, d)) = todo.pop() {
            size += 1;
            if size > 4096 || d >= 48 {
                return Err(Fault::new("T003", "type exceeds 4096 nodes or 48 levels"));
            }
            match t {
                Self::Both(a, b) | Self::Either(a, b) | Self::Arrow(a, b) => {
                    todo.push((a, d + 1));
                    todo.push((b, d + 1));
                }
                Self::Tuple(types) => todo.extend(types.iter().map(|t| (t, d + 1))),
                Self::Product(fields) => todo.extend(fields.values().map(|ty| (ty, d + 1))),
                Self::Record(fs) => todo.extend(fs.iter().map(|f| (&f.expected, d + 1))),
                _ => (),
            }
        }
        Ok(self)
    }

    /// Structural guarantee check. Nominal class relations need a graph.
    /// No subclass or equivalence assertion is added by this operation.
    pub fn subtype(&self, target: &Self) -> Result<bool, Fault> {
        use Type::*;
        if self == target {
            return Ok(true);
        }
        match (self, target) {
            (Arrow(a, b), Arrow(c, d)) => Ok(c.subtype(a)? && b.subtype(d)?),
            (Tuple(a), Tuple(b)) => {
                if a.len() != b.len() {
                    return Ok(false);
                }
                for (x, y) in a.iter().zip(b.iter()) {
                    if !x.subtype(y)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            (Tuple(_), _) | (_, Tuple(_)) => Ok(false),
            (Product(a), Product(b)) => {
                for (key, required) in b.iter() {
                    let Some(field) = a.get(key) else {
                        return Ok(false);
                    };
                    if !field.subtype(required)? {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            (Record(a), Record(b)) => {
                for y in b.iter() {
                    let Some(x) = a.iter().find(|f| f.predicate == y.predicate) else {
                        return Ok(false);
                    };
                    if (y.required && !x.required)
                        || (!y.many && x.many)
                        || !x.expected.subtype(&y.expected)?
                    {
                        return Ok(false);
                    }
                }
                Ok(true)
            }
            (
                Primitive("Int" | "Bool" | "String" | "IRI") | Class(_) | Datatype(_) | Record(_),
                Primitive("Term"),
            ) => Ok(true),
            (Primitive("Int"), Primitive("Rational")) => Ok(true),
            (Primitive(_), Primitive(_)) => Ok(false),
            _ => Err(Fault::new(
                "T003",
                "subtyping here needs a nominal or compound proof. Check membership in an explicit view",
            )),
        }
    }

    pub(crate) fn check(
        &self,
        view: Option<&View>,
        value: Option<&Ground>,
        kind: &str,
        variable: &str,
        site: String,
    ) -> Result<Check, Fault> {
        let mut roots = Vec::new();
        let (status, reason) = self.test(view, value, kind, &mut roots, &mut (1 << 20))?;
        Ok(Check {
            site,
            variable: variable.to_owned(),
            value: value.map_or_else(|| kind.to_owned(), |v| v.text().to_owned()),
            expected: self.to_string(),
            snapshot: view.map(|v| v.identity().to_owned()),
            status,
            reason,
            evidence: view.map(|v| v.trace(roots)),
        })
    }

    fn test(
        &self,
        view: Option<&View>,
        value: Option<&Ground>,
        kind: &str,
        roots: &mut Vec<usize>,
        fuel: &mut usize,
    ) -> Result<(Status, String), Fault> {
        use Status::*;
        *fuel = fuel
            .checked_sub(1)
            .ok_or_else(|| Fault::new("T003", "type check exceeds the evidence budget"))?;
        let asserted = |ok: bool| {
            if ok {
                (Established, "value satisfies the declared type".into())
            } else {
                (Refuted, format!("{kind} does not satisfy {self}"))
            }
        };
        let is = |t: &str| value.is_some_and(|v| datatype::accepts(v, t));
        match self {
            Self::Primitive(name) => {
                return Ok(asserted(match *name {
                    "IRI" => matches!(value, Some(Ground::Iri(_))),
                    "Term" => value.is_some(),
                    "Int" => is(xsd::INTEGER.as_str()),
                    "Rational" => kind == "rational" || is(xsd::INTEGER.as_str()),
                    "Bool" => is(xsd::BOOLEAN.as_str()),
                    "String" => is(xsd::STRING.as_str()),
                    "Tensor" => matches!(kind, "tensor" | "keyed tensor"),
                    "FeatureCells" => kind == "feature cells",
                    "Validation" => kind == "validation report",
                    _ => name.eq_ignore_ascii_case(kind),
                }));
            }
            Self::Datatype(dt) => return Ok(asserted(is(dt.as_str()))),
            Self::Both(a, b) | Self::Either(a, b) => {
                let both = matches!(self, Self::Both(..));
                let stop = if both { Refuted } else { Established };
                let mark = roots.len();
                let left = a.test(view, value, kind, roots, fuel)?;
                if left.0 == stop {
                    return Ok(left);
                }
                let mut other = Vec::new();
                let right = b.test(view, value, kind, &mut other, fuel)?;
                if right.0 == stop {
                    roots.truncate(mark);
                }
                roots.extend(other);
                if right.0 == stop {
                    return Ok(right);
                }
                let status = if left.0 == Unknown || right.0 == Unknown {
                    Unknown
                } else {
                    left.0
                };
                return Ok((status, format!("{} · {}", left.1, right.1)));
            }
            Self::Tuple(..) | Self::Product(..) => return Ok(asserted(false)),
            Self::Arrow(..) => {
                return Err(Fault::new(
                    "T003",
                    "function contracts support structural comparison only",
                ));
            }
            _ => (),
        }
        let Some(v) = value.filter(|v| matches!(v, Ground::Iri(_)) || v.text().starts_with("_:"))
        else {
            return Ok(asserted(false));
        };
        let Some(view) = view else {
            return Ok((
                Unknown,
                "no graph selected. Use at(ctx, T) for a graph-scoped annotation".into(),
            ));
        };
        if let Self::Class(class) = self {
            let class = Ground::Iri(class.clone());
            if let Some((id, _)) = view.edges(Some(v), rdf::TYPE.as_str(), Some(&class)).next() {
                roots.push(id);
                return Ok((
                    Established,
                    format!("membership in {} is supported", class.text()),
                ));
            }
            if view.profile == Regime::OwlRl {
                for (id, f) in view.edges(Some(v), rdf::TYPE.as_str(), None) {
                    let other = f.triple[2];
                    for pred in [
                        "http://www.w3.org/2002/07/owl#disjointWith",
                        "http://www.w3.org/2002/07/owl#complementOf",
                    ] {
                        for (a, b) in [(other, &class), (&class, other)] {
                            if let Some((axiom, _)) = view.edges(Some(a), pred, Some(b)).next() {
                                roots.extend([id, axiom]);
                                return Ok((
                                    Refuted,
                                    format!("{} is disjoint with {}", other.text(), class.text()),
                                ));
                            }
                        }
                    }
                }
            }
            return Ok((
                Unknown,
                format!(
                    "no evidence for {} as {} in this view",
                    v.text(),
                    class.text()
                ),
            ));
        }
        let Self::Record(fields) = self else {
            unreachable!()
        };
        let mut unknown = None;
        for field in fields.iter() {
            let p = field.predicate.as_str();
            let values: Vec<_> = view.edges(Some(v), p, None).collect();
            roots.extend(values.iter().map(|(id, _)| *id));
            if (field.required && values.is_empty()) || (!field.many && values.len() > 1) {
                return Ok((
                    Refuted,
                    format!(
                        "{p} has {} distinct values in the selected view",
                        values.len()
                    ),
                ));
            }
            for (_, fact) in values {
                let (status, reason) = field.expected.test(
                    Some(view),
                    Some(fact.triple[2]),
                    "RDF term",
                    roots,
                    fuel,
                )?;
                match status {
                    Refuted => return Ok((status, format!("{p} · {reason}"))),
                    Unknown => unknown = Some(format!("{p} · {reason}")),
                    Established => (),
                }
            }
        }
        Ok(if let Some(reason) = unknown {
            (Unknown, reason)
        } else {
            (
                Established,
                "all field counts and value types hold in this view".into(),
            )
        })
    }
}
