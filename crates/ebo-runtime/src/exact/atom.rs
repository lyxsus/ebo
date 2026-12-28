use super::{BigInt, MAX_BITS, One, Result, Zero, checked, exhausted, invalid, unsupported};
use crate::Ground;
use num_traits::{Signed, ToPrimitive};
use std::{collections::BTreeSet, fmt, rc::Rc};

pub type Number = num_rational::BigRational;
pub(crate) fn integer(n: impl Into<BigInt>) -> Number {
    Number::from_integer(n.into())
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Domain {
    Bool,
    Int,
    Rational,
    Real,
    Complex,
    Field(u32),
}
impl Domain {
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "Bool" => Self::Bool,
            "Int" => Self::Int,
            "Rational" => Self::Rational,
            "Real" => Self::Real,
            "Complex" => Self::Complex,
            _ => return None,
        })
    }
    pub(crate) fn finite(n: &Number) -> Result<Self> {
        let Some(p) = n
            .to_integer()
            .to_u32()
            .filter(|p| n.is_integer() && (2..=257).contains(p))
        else {
            return Err(unsupported("GF expects a prime between 2 and 257"));
        };
        if (2..p).take_while(|i| i * i <= p).any(|i| p % i == 0) {
            return Err(invalid("GF requires a prime modulus"));
        }
        Ok(Self::Field(p))
    }
    pub fn contains(self, a: &Atom) -> bool {
        match (self, a) {
            (Self::Bool, Atom::Bool(_)) => true,
            (Self::Int, Atom::Num(n)) => n.is_integer(),
            (Self::Rational | Self::Real | Self::Complex, Atom::Num(_)) => true,
            (Self::Complex, Atom::Imaginary(_) | Atom::Complex(_)) => true,
            (Self::Field(p), Atom::Num(n)) => n.is_integer() && !n.is_negative() && n < &integer(p),
            _ => false,
        }
    }
}
impl fmt::Display for Domain {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if let Self::Field(p) = self {
            write!(f, "GF({p})")
        } else {
            write!(f, "{self:?}")
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Matrix {
    pub rows: Vec<Vec<Number>>,
    pub columns: usize,
    pub row_keys: Vec<Ground>,
    pub column_keys: Vec<Ground>,
}

impl Matrix {
    pub fn new(rows: Vec<Vec<Number>>) -> Result<Self> {
        let columns = rows.first().map_or(0, Vec::len);
        if columns == 0 || rows.iter().any(|r| r.len() != columns) {
            return Err(invalid("matrix requires nonempty rows of equal length"));
        }
        if rows.len().saturating_mul(columns) > 65536 {
            return Err(exhausted("matrix exceeds 65536 entries"));
        }
        Ok(Self {
            rows,
            columns,
            row_keys: vec![],
            column_keys: vec![],
        })
    }
    pub(crate) fn label(&mut self, rows: Vec<Ground>, columns: Vec<Ground>) -> Result<()> {
        for (labels, n, existing) in [
            (&rows, self.rows.len(), &self.row_keys),
            (&columns, self.columns, &self.column_keys),
        ] {
            if labels.len() != n || labels.iter().collect::<BTreeSet<_>>().len() != n {
                return Err(invalid(format!(
                    "matrix axis requires {n} distinct keys, got {}",
                    labels.len()
                )));
            }
            if !existing.is_empty() && existing != labels {
                return Err(invalid("matrix axis order differs from the declared order"));
            }
        }
        self.row_keys = rows;
        self.column_keys = columns;
        Ok(())
    }
    pub(crate) fn drop_rows(&self, count: usize) -> Result<Self> {
        if count > self.rows.len() {
            return Err(invalid("dropRows exceeds the number of rows"));
        }
        let mut out = self.clone();
        out.rows.drain(..count);
        if !out.row_keys.is_empty() {
            out.row_keys.drain(..count);
        }
        Ok(out)
    }
    pub fn multiply(&self, v: &[Number]) -> Result<Vec<Number>> {
        if self.columns != v.len() {
            return Err(invalid(format!(
                "matrix has {} columns, vector has {} entries",
                self.columns,
                v.len()
            )));
        }
        self.rows
            .iter()
            .map(|row| {
                row.iter()
                    .zip(v)
                    .try_fold(Number::zero(), |s, (a, b)| checked(s + a * b))
            })
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Atom {
    Num(Number),
    Bool(bool),
    /// A decimal literal retains an observable sign at zero. Integer
    /// rewrite contracts cannot consume a decimal, even when it equals 0.
    Decimal(Number, bool),
    Imaginary(Number),
    Complex(super::Complex),
    ComplexVector(Vec<super::Complex>),
    ComplexMatrix(Rc<super::ComplexMatrix>),
    Term(Ground),
    Domain(Domain),
    Range(BigInt, BigInt),
    List(Vec<Atom>),
    Vector(Vec<Number>),
    Matrix(Rc<Matrix>),
    Set(BTreeSet<Ground>),
}

pub(crate) fn parse_number(s: &str) -> Result<Atom> {
    if s.len() > 5000 {
        return Err(exhausted("numeric literal exceeds 5000 characters"));
    }
    let bad = || invalid("invalid numeric literal");
    let (base, e) = match s.split_once(['e', 'E']) {
        Some((b, e)) => (
            b,
            e.parse::<i32>()
                .map_err(|_| exhausted("decimal exponent is too large"))?,
        ),
        None => (s, 0),
    };
    let (before, after) = base.split_once('.').unwrap_or((base, ""));
    let digits = format!("{before}{after}")
        .parse::<BigInt>()
        .map_err(|_| bad())?;
    let power = i64::from(e) - after.len() as i64;
    if power.unsigned_abs() > MAX_BITS / 3 {
        return Err(exhausted("decimal exponent is too large"));
    }
    let factor = BigInt::from(10).pow(power.unsigned_abs() as u32);
    let n = checked(if power < 0 {
        Number::new(digits, factor)
    } else {
        integer(digits * factor)
    })?;
    Ok(if s.contains(['.', 'e', 'E']) {
        Atom::Decimal(n, false)
    } else {
        Atom::Num(n)
    })
}

impl Atom {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Num(n) if n.is_integer() => "integer",
            Self::Num(_) => "rational",
            Self::Bool(_) => "boolean",
            Self::Term(_) => "RDF term",
            Self::Decimal(..) => "decimal",
            Self::Imaginary(_) => "imaginary",
            Self::Complex(_) => "complex",
            Self::ComplexVector(_) => "vector",
            Self::ComplexMatrix(_) => "matrix",
            Self::Domain(_) => "domain",
            Self::Range(..) => "interval",
            Self::Vector(_) => "vector",
            Self::Matrix(_) => "matrix",
            Self::Set(_) => "set",
            Self::List(_) => "list",
        }
    }
    pub(crate) fn number(&self) -> Result<&Number> {
        if let Self::Num(n) = self {
            Ok(n)
        } else {
            let kind = self.kind();
            let hint = if matches!(kind, "string" | "RDF term") {
                "; join text with concat(a, b) or format, and read a number from text with parseInt"
            } else {
                ""
            };
            Err(invalid(format!(
                "expected an exact rational, got {kind}{hint}"
            )))
        }
    }
    pub(crate) fn index(&self) -> Result<usize> {
        let n = self.number()?;
        n.is_integer()
            .then(|| n.to_integer().to_usize())
            .flatten()
            .ok_or_else(|| invalid("expected a nonnegative integer index"))
    }
    pub(crate) fn boolean(&self) -> Result<bool> {
        match self {
            Self::Bool(b) => Ok(*b),
            _ => Err(invalid(format!(
                "expected a Boolean condition, got {}",
                self.kind()
            ))),
        }
    }
    pub(crate) fn contains(&self, item: &Atom) -> Result<bool> {
        Ok(match self {
            Self::Domain(d) => d.contains(item),
            Self::Range(a, b) => {
                matches!(item,Self::Num(n) if n.is_integer() && a<=n.numer() && n.numer()<=b)
            }
            Self::List(v) => v.contains(item),
            Self::Set(s) => matches!(item,Self::Term(t) if s.contains(t)),
            _ => {
                return Err(invalid(
                    "membership requires a domain, integer range, set or list",
                ));
            }
        })
    }
}

pub(crate) fn joined<T: fmt::Display>(xs: impl IntoIterator<Item = T>) -> String {
    xs.into_iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>()
        .join(", ")
}
impl fmt::Display for Atom {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Num(n) => write!(f, "{n}"),
            Self::Bool(b) => write!(f, "{b}"),
            Self::Decimal(n, neg) if n.is_zero() => f.write_str(if *neg { "-0.0" } else { "0.0" }),
            Self::Decimal(n, _) => write!(f, "decimal({n})"),
            Self::Imaginary(n) if n.is_one() => f.write_str("i"),
            Self::Imaginary(n) if n == &-Number::one() => f.write_str("-i"),
            Self::Imaginary(n) => write!(f, "{n}i"),
            Self::Complex(z) => z.fmt(f),
            Self::ComplexVector(v) => write!(f, "vec([{}])", joined(v)),
            Self::ComplexMatrix(m) => write!(
                f,
                "matrix([{}])",
                joined(m.entries().iter().map(|r| format!("[{}]", joined(r))))
            ),
            Self::Term(Ground::Iri(i)) => write!(f, "{i}"),
            Self::Term(t) => f.write_str(t.text()),
            Self::Domain(d) => write!(f, "{d}"),
            Self::Range(a, b) => write!(f, "{a}..{b}"),
            Self::List(xs) => write!(f, "[{}]", joined(xs)),
            Self::Vector(xs) => write!(f, "vec([{}])", joined(xs)),
            Self::Matrix(m) => write!(
                f,
                "matrix([{}])",
                joined(m.rows.iter().map(|r| format!("[{}]", joined(r))))
            ),
            Self::Set(s) => write!(f, "{{{}}}", joined(s.iter().map(Ground::text))),
        }
    }
}
