//! Decide small identities between dimensions, including products used by
//! reshape. A monomial contains *binder IDs*, never source names. Unsupported
//! operations, overflow and budget exhaustion leave a queryable obligation.
use super::{BTreeMap, Dim, Extent, Id, Kind, Result, Shape, Shapes, Signature};

use crate::exact::{Number, integer};
use num_traits::{ToPrimitive, Zero};

#[derive(Clone, PartialEq)]
pub(super) enum Check {
    Natural(Dim),
    Equal(Dim, Dim),
    Cells(Shape, Shape),
    Bound(Dim, Dim),
    AtMost(Dim, Dim),
    Broadcast(Dim, Dim),
    Keys(Dim, Dim),
}

impl Check {
    fn parts(&self) -> (&'static str, &'static str, &[Dim], &[Dim]) {
        use std::slice::from_ref as one;
        match self {
            Self::Natural(d) => ("NaturalExtent", "natural extent", one(d), &[]),
            Self::Equal(a, b) => ("EqualDimensions", "tensor dimension", one(a), one(b)),
            Self::Cells(a, b) => ("EqualCellCount", "reshape element count", a, b),
            Self::Bound(a, b) => ("IndexInBounds", "tensor index bound", one(a), one(b)),
            Self::AtMost(a, b) => ("AtMost", "dimension inequality", one(a), one(b)),
            Self::Broadcast(a, b) => ("Broadcastable", "broadcast dimensions", one(a), one(b)),
            Self::Keys(a, b) => ("CompatibleKeys", "keyed axis alignment", one(a), one(b)),
        }
    }
}

#[derive(Default)]
struct Polynomial(BTreeMap<Vec<Id>, i128>);

impl Polynomial {
    fn term(ids: Vec<Id>, coefficient: i128) -> Self {
        let mut result = Self::default();
        if coefficient != 0 {
            result.0.insert(ids, coefficient);
        }
        result
    }
    fn constant(&self) -> Option<i128> {
        match self.0.len() {
            0 => Some(0),
            1 => self.0.get(&[][..]).copied(),
            _ => None,
        }
    }
    fn add(&mut self, ids: Vec<Id>, c: i128) -> Option<()> {
        let v = self.0.get(&ids).copied().unwrap_or(0).checked_add(c)?;
        if v == 0 {
            self.0.remove(&ids);
        } else {
            self.0.insert(ids, v);
        }
        (self.0.len() <= 32).then_some(())
    }
    fn combine(mut self, op: Kind, other: Self) -> Option<Self> {
        match op {
            Kind::Plus | Kind::Minus => {
                for (ids, c) in other.0 {
                    self.add(
                        ids,
                        if op == Kind::Plus {
                            c
                        } else {
                            c.checked_neg()?
                        },
                    )?;
                }
            }
            Kind::Star => {
                let mut product = Self::default();
                for (a, x) in &self.0 {
                    for (b, y) in &other.0 {
                        if a.len() + b.len() > 8 {
                            return None;
                        }
                        let mut ids = [a.as_slice(), b.as_slice()].concat();
                        ids.sort_unstable();
                        product.add(ids, x.checked_mul(*y)?)?;
                    }
                }
                return Some(product);
            }
            Kind::Slash => {
                let by = other.constant()?;
                if by == 0 {
                    return None;
                }
                for c in self.0.values_mut() {
                    if c.checked_rem(by)? != 0 {
                        return None;
                    }
                    *c = c.checked_div(by)?;
                }
            }
            _ => return None,
        }
        Some(self)
    }
}

pub(in crate::static_check) struct Obligation {
    pub relation: &'static str,
    pub resolved: bool,
    pub left: Vec<Extent>,
    pub right: Vec<Extent>,
}

impl Shapes {
    // Integer polynomials alone cannot distinguish an unsupported
    // expression from a statically non-integral extent. Evaluate closed
    // arithmetic over the same exact rationals as Ebo. The visit budget
    // also bounds the number of machine-sized factors in an intermediate.
    fn constant_value(&self, dim: &Dim, budget: &mut usize) -> Result<Option<Number>> {
        if *budget == 0 {
            return Ok(None);
        }
        *budget -= 1;
        match dim {
            Dim::Known(n) => Ok(Some(integer(*n))),
            Dim::Parameter(id, _) if self.substitutions.contains_key(id) => {
                self.constant_value(&self.substitutions[id], budget)
            }
            Dim::Arithmetic(op, _, pair) => {
                let x = self.constant_value(&pair.0, budget)?;
                let y = self.constant_value(&pair.1, budget)?;
                if *op == Kind::Slash && y.as_ref().is_some_and(Zero::is_zero) {
                    return Err("division by zero in tensor extent".into());
                }
                let (Some(a), Some(b)) = (x, y) else {
                    return Ok(None);
                };
                Ok(match op {
                    Kind::Plus => Some(a + b),
                    Kind::Minus => Some(a - b),
                    Kind::Star => Some(a * b),
                    Kind::Slash => Some(a / b),
                    _ => None,
                })
            }
            _ => Ok(None),
        }
    }

    pub(super) fn closed_size(&self, dim: &Dim) -> Option<usize> {
        self.constant_value(dim, &mut 128)
            .ok()
            .flatten()
            .filter(Number::is_integer)?
            .numer()
            .to_usize()
    }

    fn polynomial(&self, dim: &Dim, budget: &mut usize) -> Option<Polynomial> {
        *budget = budget.checked_sub(1)?;
        match dim {
            Dim::Known(v) | Dim::Keys(_, Some(v)) => Some(Polynomial::term(vec![], *v as i128)),
            Dim::Parameter(id, _) => match self.substitutions.get(id) {
                Some(v) => self.polynomial(v, budget),
                None => Some(Polynomial::term(vec![*id], 1)),
            },
            Dim::Arithmetic(op, _, pair) => {
                let a = self.polynomial(&pair.0, budget);
                let b = self.polynomial(&pair.1, budget);
                a.zip(b).and_then(|(a, b)| a.combine(*op, b)).or_else(|| {
                    self.closed_size(dim)
                        .map(|v| Polynomial::term(vec![], v as i128))
                })
            }
            _ => None,
        }
    }
    fn product(&self, dims: &[Dim]) -> Option<Polynomial> {
        let mut budget = 128;
        dims.iter().try_fold(Polynomial::term(vec![], 1), |p, d| {
            p.combine(Kind::Star, self.polynomial(d, &mut budget)?)
        })
    }
    fn difference(&self, a: &[Dim], b: &[Dim]) -> Option<i128> {
        self.product(a)?
            .combine(Kind::Minus, self.product(b)?)?
            .constant()
    }
    pub(super) fn extent(&self, term: &Dim) -> Extent {
        let mut extent = self.resolve(term, &mut 128);
        if extent.partial
            && let Some(size) = self.closed_size(term)
        {
            extent.size = Some(size);
            extent.partial = false;
        }
        if extent.size.is_none() && !extent.partial {
            extent.size = self
                .polynomial(term, &mut 128)
                .and_then(|v| v.constant())
                .and_then(|n| usize::try_from(n).ok());
        }
        extent
    }
    pub(super) fn equivalent(&self, x: &Dim, y: &Dim) -> bool {
        self.difference(std::slice::from_ref(x), std::slice::from_ref(y)) == Some(0)
    }
    pub(super) fn same(&mut self, a: &[Dim], b: &[Dim]) -> Result<()> {
        if a.len() != b.len() {
            return Err(format!(
                "tensor ranks disagree: {} and {}",
                a.len(),
                b.len()
            ));
        }
        for (x, y) in a.iter().zip(b) {
            if !matches!((x,y), (Dim::Known(i), Dim::Known(j)) if i==j) {
                self.checks.push(Check::Equal(x.clone(), y.clone()));
            }
        }
        Ok(())
    }
    pub(super) fn align_keys(&mut self, a: &Dim, b: &Dim) -> Result<()> {
        match (a, b) {
            (Dim::Keys(x, _), Dim::Keys(y, _)) if x != y => {
                self.checks.push(Check::Keys(a.clone(), b.clone()));
            }
            (Dim::Keys(..), Dim::Known(_)) | (Dim::Known(_), Dim::Keys(..)) => {
                return Err("cannot align keyed and positional axes".into());
            }
            (Dim::Keys(..), Dim::Keys(..)) => (),
            (Dim::Keys(..), _) | (_, Dim::Keys(..)) => {
                self.checks.push(Check::Keys(a.clone(), b.clone()))
            }
            _ => (),
        }
        Ok(())
    }
    pub(in crate::static_check::schemes) fn validate(&mut self) -> Result<()> {
        // Sizes and indices must be natural even if an equality cancels
        // the offending expression (for example a negative size times zero).
        let mut domains = vec![];
        let mut check_domain = |d: &Dim| -> Result<()> {
            if matches!(d, Dim::Keys(..) | Dim::Unknown | Dim::Opaque(_)) {
                return Ok(());
            }
            let polynomial = self.polynomial(d, &mut 128);
            if polynomial.is_none() {
                if let Some(n) = self.constant_value(d, &mut 128)? {
                    if !n.is_integer() || n.numer().to_usize().is_none() {
                        return Err(format!("invalid tensor extent or index: {n}"));
                    }
                } else {
                    domains.push(Check::Natural(d.clone()));
                }
            } else if let Some(n) = polynomial.and_then(|v| v.constant()) {
                if usize::try_from(n).is_err() {
                    return Err(format!("invalid tensor extent or index: {n}"));
                }
            } else if self.size(d).is_none() {
                domains.push(Check::AtMost(Dim::Known(0), d.clone()));
            }
            Ok(())
        };
        for d in self.by_type.values().flatten() {
            check_domain(d)?;
        }
        for check in &self.checks {
            let (_, _, a, b) = check.parts();
            for d in a.iter().chain(b) {
                check_domain(d)?;
            }
        }
        domains.dedup();
        self.checks.extend(domains);
        self.checks.dedup();
        for c in &self.checks {
            let (_, what, a, b) = c.parts();
            let diff = self.difference(a, b);
            let answer = match c {
                Check::Bound(..) => diff.map(|d| d < 0),
                Check::AtMost(..) => diff.map(|d| d <= 0),
                Check::Keys(..) | Check::Natural(_) => None,
                Check::Broadcast(x, y) => match (self.size(x), self.size(y)) {
                    (Some(1), _) | (_, Some(1)) => Some(true),
                    (Some(a), Some(b)) => Some(a == b),
                    _ => (diff == Some(0)).then_some(true),
                },
                _ => diff.map(|d| d == 0),
            };
            match answer {
                Some(false) => {
                    return Err(format!(
                        "incompatible {what}: {}",
                        match (
                            self.product(a).and_then(|v| v.constant()),
                            self.product(b).and_then(|v| v.constant())
                        ) {
                            (Some(x), Some(y)) => format!("{x} and {y}"),
                            _ if let Some(d) = diff => format!("symbolic difference {d}"),
                            _ => "conflicting sizes".into(),
                        }
                    ));
                }
                Some(true) => (),
                None => {
                    self.residuals.insert(format!("unresolved {what}"));
                }
            }
            self.resolved.push(answer.is_some());
        }
        Ok(())
    }
}

impl Signature {
    pub(in crate::static_check) fn obligations(&self) -> impl Iterator<Item = Obligation> + '_ {
        let shapes = &self.types.shapes;
        let dims = |v: &[Dim]| v.iter().map(|d| shapes.extent(d)).collect();
        shapes
            .checks
            .iter()
            .zip(&shapes.resolved)
            .map(move |(check, &resolved)| {
                let (relation, _, left, right) = check.parts();
                Obligation {
                    relation,
                    resolved,
                    left: dims(left),
                    right: dims(right),
                }
            })
    }
}
