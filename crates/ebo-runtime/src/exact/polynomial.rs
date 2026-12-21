//! Bounded univariate polynomial normalization. Fraction cross-products
//! preserve the domain of every division, including cancelled factors.
use super::{
    Atom, Domain, Expr, Number, One, Op, Result, Zero, checked, exhausted, integer, unsupported,
};
use num_traits::Signed;

#[derive(Debug, Clone)]
pub(super) struct Poly(Vec<Number>);

impl Poly {
    fn new(mut terms: Vec<Number>) -> Self {
        while terms.len() > 1 && terms.last().is_some_and(Zero::is_zero) {
            terms.pop();
        }
        Self(terms)
    }
    fn one() -> Self {
        Self(vec![Number::one()])
    }
    pub fn zero(&self) -> bool {
        self.0.len() == 1 && self.0[0].is_zero()
    }
    pub fn constant(&self) -> bool {
        self.0.len() == 1
    }
    fn mul(&self, other: &Self) -> Result<Self> {
        if self.0.len() + other.0.len() > 34 {
            return Err(exhausted("polynomial degree exceeds 32"));
        }
        let mut p = vec![Number::zero(); self.0.len() + other.0.len() - 1];
        for (i, a) in self.0.iter().enumerate() {
            for (j, b) in other.0.iter().enumerate() {
                p[i + j] = checked(&p[i + j] + a * b)?
            }
        }
        Ok(Self::new(p))
    }
    fn plus(&self, other: &Self, add: bool) -> Result<Self> {
        let mut v = self.0.clone();
        v.resize(v.len().max(other.0.len()), Number::zero());
        for (a, b) in v.iter_mut().zip(&other.0) {
            *a = checked(if add { &*a + b } else { &*a - b })?
        }
        Ok(Self::new(v))
    }

    /// All roots in the named domain when the answer is finitely expressible.
    /// A positive nonsquare has no rational roots, but unsupported real roots.
    pub fn roots(&self, d: Domain) -> Result<Vec<Atom>> {
        let mut values = match self.0.as_slice() {
            [_] if self.zero() => {
                return Err(unsupported("the zero polynomial vanishes everywhere"));
            }
            [_] => vec![],
            [c, b] => vec![checked(-c / b)?],
            [c, b, a] => {
                let det = checked(b * b - integer(4) * a * c)?;
                if det.is_negative() && d != Domain::Complex {
                    return Ok(vec![]);
                }
                let delta = det.abs();
                let root = Number::new(delta.numer().sqrt(), delta.denom().sqrt());
                if &root * &root != delta {
                    if matches!(d, Domain::Int | Domain::Rational) {
                        return Ok(vec![]);
                    }
                    return Err(unsupported(
                        "irrational roots require an algebraic-number representation",
                    ));
                }
                let den = a * integer(2);
                if det.is_negative() {
                    if !b.is_zero() {
                        return Err(unsupported(
                            "nonreal roots with a real part are outside this fragment",
                        ));
                    }
                    let size = checked(root / den.abs())?;
                    return Ok(vec![Atom::Imaginary(-&size), Atom::Imaginary(size)]);
                }
                vec![checked((-b - &root) / &den)?, checked((-b + root) / den)?]
            }
            _ => {
                return Err(unsupported(
                    "unbounded polynomial search supports degree at most two",
                ));
            }
        };
        values.sort();
        values.dedup();
        Ok(values
            .into_iter()
            .map(Atom::Num)
            .filter(|v| d.contains(v))
            .collect())
    }
}

pub(super) struct Difference {
    pub polynomial: Poly,
    pub nonzero: Vec<(Expr, Poly)>,
}
impl Difference {
    pub fn between(left: &Expr, right: &Expr, var: &str) -> Result<Self> {
        let mut nonzero = vec![];
        let (a, b) = fraction(left, var, &mut nonzero)?;
        let (c, d) = fraction(right, var, &mut nonzero)?;
        let polynomial = a.mul(&d)?.plus(&c.mul(&b)?, false)?;
        Ok(Self {
            polynomial,
            nonzero,
        })
    }
}

fn fraction(e: &Expr, var: &str, nonzero: &mut Vec<(Expr, Poly)>) -> Result<(Poly, Poly)> {
    let a = e.args();
    match e.op() {
        Op::Value(Atom::Num(n)) => Ok((Poly(vec![n.clone()]), Poly::one())),
        Op::Var(s) if s == var => Ok((Poly(vec![Number::zero(), Number::one()]), Poly::one())),
        Op::Neg | Op::Pos => {
            let (mut p, d) = fraction(&a[0], var, nonzero)?;
            if e.op() == &Op::Neg {
                for c in &mut p.0 {
                    *c = -&*c
                }
            }
            Ok((p, d))
        }
        Op::Pow => {
            let n = a[1]
                .value()
                .and_then(|x| x.index().ok())
                .filter(|x| *x > 0 && *x <= 32)
                .ok_or_else(|| unsupported("polynomial exponents must be in 1..32"))?;
            let (p, q) = fraction(&a[0], var, nonzero)?;
            let mut x = Poly::one();
            let mut y = Poly::one();
            for _ in 0..n {
                x = x.mul(&p)?;
                y = y.mul(&q)?
            }
            Ok((x, y))
        }
        Op::Add | Op::Sub | Op::Mul | Op::Div => {
            let (x, y) = fraction(&a[0], var, nonzero)?;
            let (u, v) = fraction(&a[1], var, nonzero)?;
            match e.op() {
                Op::Add | Op::Sub => Ok((
                    x.mul(&v)?.plus(&u.mul(&y)?, e.op() == &Op::Add)?,
                    y.mul(&v)?,
                )),
                Op::Mul => Ok((x.mul(&u)?, y.mul(&v)?)),
                _ => {
                    let result = (x.mul(&v)?, y.mul(&u)?);
                    nonzero.push((a[1].clone(), u));
                    Ok(result)
                }
            }
        }
        _ => Err(unsupported(
            "expected a univariate exact arithmetic expression",
        )),
    }
}
