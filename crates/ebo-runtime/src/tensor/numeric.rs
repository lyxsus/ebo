//! A floating kernel is an explicit request. The certificate compares
//! the exact value of the returned bits to the rational dot product.
use super::{Keyed, Number, Result, err, limit};
use num_traits::{Signed, ToPrimitive};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Precision {
    Float32,
    Float64,
}

#[derive(Debug)]
pub struct DotCheck {
    pub precision: Precision,
    pub candidate: f64,
    pub reference: Number,
    pub error: Number,
    pub bound: Number,
}
impl DotCheck {
    pub fn within_tolerance(&self) -> bool {
        self.error <= self.bound
    }
    /// No implicit promotion of the unchecked candidate to an exact scalar.
    pub fn accepted(&self) -> Option<f64> {
        self.within_tolerance().then_some(self.candidate)
    }
}

fn convert(n: &Number) -> Result<f64> {
    n.to_f64()
        .filter(|x| x.is_finite())
        .ok_or_else(|| limit("operand is outside finite Float64"))
}

impl Keyed {
    /// Inputs convert through binary64. Accumulate left to right in the
    /// requested dtype, with a separate rounding at each multiply and add.
    pub fn check_dot(
        &self,
        right: &Self,
        precision: Precision,
        absolute: &Number,
        relative: &Number,
    ) -> Result<DotCheck> {
        if absolute.is_negative() || relative.is_negative() {
            return Err(err("tolerances must be nonnegative"));
        }
        let reference = self.dot(right)?;
        let mut acc = 0.0;
        for (a, b) in self.values().iter().zip(right.values()) {
            let (x, y) = (convert(a)?, convert(b)?);
            acc = match precision {
                Precision::Float32 => f64::from(acc as f32 + (x as f32) * (y as f32)),
                Precision::Float64 => acc + x * y,
            };
        }
        let represented = Number::from_float(acc).ok_or_else(|| limit("nonfinite dot product"))?;
        let checked = |x| crate::exact::checked(x).map_err(|e| limit(e.message));
        let bound = checked(absolute + checked(relative * reference.abs())?)?;
        let error = checked((represented - &reference).abs())?;
        Ok(DotCheck {
            precision,
            candidate: acc,
            reference,
            error,
            bound,
        })
    }
}

/// A finite scalar with an explicit rounding policy. Float32 values widen
/// losslessly into storage, retaining their dtype.
#[derive(Clone, Copy, Debug, PartialEq)]
#[repr(C)] // machine code reads both fields
pub struct Float {
    precision: Precision,
    value: f64,
}
impl Float {
    pub fn new(precision: Precision, value: f64) -> Result<Self> {
        let value = precision.round(value);
        if !value.is_finite() {
            return Err(limit("floating operation produced a nonfinite value"));
        }
        Ok(Self { precision, value })
    }
    pub fn from_number(precision: Precision, n: &Number) -> Result<Self> {
        Self::new(precision, convert(n)?)
    }
    pub fn precision(self) -> Precision {
        self.precision
    }
    pub fn value(self) -> f64 {
        self.value
    }
}

impl Precision {
    pub fn round(self, value: f64) -> f64 {
        match self {
            Self::Float32 => f64::from(value as f32),
            Self::Float64 => value,
        }
    }
    pub fn norm(self, values: &[Number]) -> Result<Float> {
        let mut acc = 0.0_f64;
        for x in values {
            let x = convert(x)?;
            acc = match self {
                Self::Float32 => f64::from((acc as f32).hypot(x as f32)),
                Self::Float64 => acc.hypot(x),
            }
        }
        Float::new(self, acc)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LinearOp {
    Norm,
    Add,
}
impl LinearOp {
    pub fn name(self) -> &'static str {
        match self {
            Self::Norm => "norm",
            Self::Add => "add",
        }
    }
    pub fn arity(self) -> usize {
        match self {
            Self::Norm => 1,
            Self::Add => 2,
        }
    }
}
