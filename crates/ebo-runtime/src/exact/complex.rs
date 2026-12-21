//! Exact linear maps over Gaussian rationals. Complex solves use the
//! existing rational certificate with all real coordinates first.
use super::{
    Atom, Matrix, Number, Op, Result, Zero, checked, exhausted, integer, invalid, undefined,
    unsupported,
};
use crate::Ground;
use std::{fmt, rc::Rc};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Complex {
    pub re: Number,
    pub im: Number,
}

impl Complex {
    fn real(re: Number) -> Self {
        Self { re, im: integer(0) }
    }
    fn zero() -> Self {
        Self::real(integer(0))
    }
    pub(super) fn read(v: &Atom) -> Result<Self> {
        match v {
            Atom::Num(n) => Ok(Self::real(n.clone())),
            Atom::Imaginary(n) => Ok(Self {
                re: integer(0),
                im: n.clone(),
            }),
            Atom::Complex(z) => Ok(z.clone()),
            _ => Err(invalid("expected a Gaussian rational")),
        }
    }
    pub fn atom(&self) -> Atom {
        if self.im.is_zero() {
            Atom::Num(self.re.clone())
        } else if self.re.is_zero() {
            Atom::Imaginary(self.im.clone())
        } else {
            Atom::Complex(self.clone())
        }
    }
    fn conjugate(&self) -> Self {
        Self {
            re: self.re.clone(),
            im: -&self.im,
        }
    }
    fn times(&self, r: &Self) -> Result<Self> {
        Ok(Self {
            re: checked(&self.re * &r.re - &self.im * &r.im)?,
            im: checked(&self.re * &r.im + &self.im * &r.re)?,
        })
    }
    fn plus(&self, r: &Self) -> Result<Self> {
        Ok(Self {
            re: checked(&self.re + &r.re)?,
            im: checked(&self.im + &r.im)?,
        })
    }
    fn neg(&self) -> Self {
        Self {
            re: -&self.re,
            im: -&self.im,
        }
    }
}

impl fmt::Display for Complex {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.re.is_zero() || self.im.is_zero() {
            return self.atom().fmt(f);
        }
        if self.im < integer(0) {
            write!(f, "{}-{}", self.re, Atom::Imaginary(-&self.im))
        } else {
            write!(f, "{}+{}", self.re, Atom::Imaginary(self.im.clone()))
        }
    }
}

pub(super) fn calc(op: &Op, a: &Atom, b: Option<&Atom>) -> Result<Atom> {
    let z = Complex::read(a)?;
    let w = || Complex::read(b.ok_or_else(|| invalid("expected two arguments"))?);
    let result = match op {
        Op::Pos => z,
        Op::Neg => z.neg(),
        Op::Add => z.plus(&w()?)?,
        Op::Sub => z.plus(&w()?.neg())?,
        Op::Mul => z.times(&w()?)?,
        Op::Div => {
            let r = w()?;
            let norm = checked(&r.re * &r.re + &r.im * &r.im)?;
            if norm.is_zero() {
                return Err(undefined("division requires a nonzero denominator"));
            }
            let numerator = z.times(&r.conjugate())?;
            Complex {
                re: checked(numerator.re / &norm)?,
                im: checked(numerator.im / norm)?,
            }
        }
        Op::Pow if b.and_then(|v| v.number().ok()) == Some(&integer(2)) => z.times(&z)?,
        _ => return Err(unsupported("unsupported complex arithmetic")),
    };
    Ok(result.atom())
}

pub(super) fn vector(v: Vec<Complex>) -> Atom {
    if v.iter().all(|z| z.im.is_zero()) {
        Atom::Vector(v.into_iter().map(|z| z.re).collect())
    } else {
        Atom::ComplexVector(v)
    }
}
pub(super) fn as_vector(v: &Atom) -> Result<Vec<Complex>> {
    match v {
        Atom::Vector(v) => Ok(v.iter().cloned().map(Complex::real).collect()),
        Atom::ComplexVector(v) => Ok(v.clone()),
        _ => Err(invalid("expected an exact vector")),
    }
}
pub(super) fn make_vector(values: &[Atom]) -> Result<Atom> {
    values
        .iter()
        .map(Complex::read)
        .collect::<Result<_>>()
        .map(vector)
}
pub fn inner(a: &Atom, b: &Atom) -> Result<Atom> {
    let (x, y) = (as_vector(a)?, as_vector(b)?);
    if x.len() != y.len() {
        return Err(invalid("inner product length mismatch"));
    }
    x.iter()
        .zip(y)
        .try_fold(Complex::zero(), |v, (x, y)| {
            v.plus(&x.conjugate().times(&y)?)
        })
        .map(|z| z.atom())
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ComplexMatrix {
    pub(crate) entries: Vec<Vec<Complex>>,
    row_keys: Vec<Ground>,
    column_keys: Vec<Ground>,
}
impl ComplexMatrix {
    pub fn entries(&self) -> &[Vec<Complex>] {
        &self.entries
    }
    fn dimensions(&self) -> (usize, usize) {
        (
            self.entries.len(),
            self.entries
                .first()
                .map_or(self.column_keys.len(), Vec::len),
        )
    }
    pub(super) fn read(v: &Atom) -> Result<Self> {
        match v {
            Atom::ComplexMatrix(m) => Ok(m.as_ref().clone()),
            Atom::Matrix(m) if !m.rows.is_empty() => Ok(Self {
                entries: m
                    .rows
                    .iter()
                    .map(|r| r.iter().cloned().map(Complex::real).collect())
                    .collect(),
                row_keys: m.row_keys.clone(),
                column_keys: m.column_keys.clone(),
            }),
            _ => Err(invalid("expected a nonempty matrix")),
        }
    }
    fn atom(self) -> Result<Atom> {
        if self.entries.iter().flatten().all(|z| z.im.is_zero()) {
            let mut m = Matrix::new(
                self.entries
                    .into_iter()
                    .map(|row| row.into_iter().map(|z| z.re).collect())
                    .collect(),
            )?;
            m.row_keys = self.row_keys;
            m.column_keys = self.column_keys;
            Ok(Atom::Matrix(Rc::new(m)))
        } else {
            Ok(Atom::ComplexMatrix(Rc::new(self)))
        }
    }
    pub(super) fn block(&self) -> Result<Vec<Vec<Number>>> {
        let (m, n) = self.dimensions();
        if m > 128 || n > 64 {
            return Err(exhausted("complex system exceeds the rational block limit"));
        }
        let mut out = vec![vec![integer(0); 2 * n]; 2 * m];
        for (i, row) in self.entries.iter().enumerate() {
            for (j, z) in row.iter().enumerate() {
                out[i][j] = z.re.clone();
                out[i][j + n] = -z.im.clone();
                out[i + m][j] = z.im.clone();
                out[i + m][j + n] = z.re.clone();
            }
        }
        Ok(out)
    }
    fn transpose(&self, conjugate: bool) -> Self {
        let (_, n) = self.dimensions();
        Self {
            entries: (0..n)
                .map(|j| {
                    self.entries
                        .iter()
                        .map(|row| {
                            if conjugate {
                                row[j].conjugate()
                            } else {
                                row[j].clone()
                            }
                        })
                        .collect()
                })
                .collect(),
            row_keys: self.column_keys.clone(),
            column_keys: self.row_keys.clone(),
        }
    }
    fn apply(&self, v: &[Complex]) -> Result<Vec<Complex>> {
        if self.dimensions().1 != v.len() {
            return Err(invalid("matrix and vector dimensions differ"));
        }
        self.entries
            .iter()
            .map(|row| {
                row.iter()
                    .zip(v)
                    .try_fold(Complex::zero(), |s, (x, y)| s.plus(&x.times(y)?))
            })
            .collect()
    }
    fn product(&self, b: &Self) -> Result<Self> {
        let (m, k) = self.dimensions();
        let (other, n) = b.dimensions();
        if k != other || self.column_keys != b.row_keys {
            return Err(invalid("matrix product axis mismatch"));
        }
        if m * n > 65536 || m * k * n > 1 << 22 {
            return Err(exhausted("matrix product exceeds the exact work limit"));
        }
        let bt = b.transpose(false);
        let entries = bt
            .entries
            .iter()
            .map(|col| self.apply(col))
            .collect::<Result<_>>()?;
        Ok(Self {
            entries,
            row_keys: b.column_keys.clone(),
            column_keys: self.row_keys.clone(),
        }
        .transpose(false))
    }
}

pub(crate) fn matrix(rows: &[Atom]) -> Result<Atom> {
    let width = match rows.first() {
        Some(Atom::List(row)) if !row.is_empty() => row.len(),
        _ => return Err(invalid("matrix requires nonempty rows of equal length")),
    };
    if rows.len().saturating_mul(width) > 65536 {
        return Err(exhausted("matrix exceeds 65536 entries"));
    }
    let entries = rows
        .iter()
        .map(|row| {
            let Atom::List(row) = row else {
                return Err(invalid("expected a list of exact entries"));
            };
            if row.len() != width {
                return Err(invalid("matrix requires nonempty rows of equal length"));
            }
            row.iter().map(Complex::read).collect::<Result<_>>()
        })
        .collect::<Result<_>>()?;
    ComplexMatrix {
        entries,
        row_keys: vec![],
        column_keys: vec![],
    }
    .atom()
}
pub fn transpose(v: &Atom, conjugate: bool) -> Result<Atom> {
    ComplexMatrix::read(v)?.transpose(conjugate).atom()
}
pub(super) fn multiply(a: &Atom, b: &Atom) -> Result<Atom> {
    if let (Atom::Matrix(m), Atom::Vector(v)) = (a, b) {
        return m.multiply(v).map(Atom::Vector);
    }
    let m = ComplexMatrix::read(a)?;
    match b {
        Atom::Vector(_) | Atom::ComplexVector(_) => Ok(vector(m.apply(&as_vector(b)?)?)),
        Atom::Matrix(_) | Atom::ComplexMatrix(_) => m.product(&ComplexMatrix::read(b)?)?.atom(),
        _ => Err(unsupported("@ expects a matrix and a vector or matrix")),
    }
}

/// Pullback for the standard Hermitian metric and a fixed linear map.
/// The input cotangent has the size of the codomain.
pub fn pullback(map: &Atom, cotangent: &Atom) -> Result<Atom> {
    let m = ComplexMatrix::read(map)?;
    let y = as_vector(cotangent)?;
    Ok(vector(m.transpose(true).apply(&y)?))
}

pub fn inverse(v: &Atom) -> Result<Atom> {
    let m = ComplexMatrix::read(v)?;
    let (rows, n) = m.dimensions();
    if rows != n {
        return Err(invalid("inverse needs a square matrix"));
    }
    let entries = if let Atom::Matrix(a) = v {
        super::linear::inverse(&a.rows)?
            .into_iter()
            .map(|row| row.into_iter().map(Complex::real).collect())
            .collect()
    } else {
        let block = super::linear::inverse(&m.block()?)?;
        (0..n)
            .map(|i| {
                (0..n)
                    .map(|j| Complex {
                        re: block[i][j].clone(),
                        im: block[i + n][j].clone(),
                    })
                    .collect()
            })
            .collect()
    };
    let inv = ComplexMatrix {
        entries,
        row_keys: m.column_keys.clone(),
        column_keys: m.row_keys.clone(),
    };
    for checked in [m.product(&inv)?, inv.product(&m)?] {
        for (i, row) in checked.entries.iter().enumerate() {
            for (j, v) in row.iter().enumerate() {
                if *v != Complex::real(integer(i64::from(i == j))) {
                    return Err(invalid("inverse fails the two-sided identity check"));
                }
            }
        }
    }
    inv.atom()
}
