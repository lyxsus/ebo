use super::{Result, numeric};
use crate::tensor::Precision;

/// Each operation rounds to the requested dtype. Refuse nonfinite execution
/// instead of silently producing a NaN in JSON, a proof or a later message.
#[derive(Clone, Copy)]
pub(super) struct Math(pub Precision);
impl Math {
    pub(super) fn cast(self, x: f64) -> Result<f64> {
        let y = self.0.round(x);
        if y.is_finite() {
            Ok(y)
        } else {
            Err(numeric("nonfinite neural operation"))
        }
    }
    pub(super) fn add(self, x: f64, y: f64) -> Result<f64> {
        self.cast(x + y)
    }
    pub(super) fn sub(self, x: f64, y: f64) -> Result<f64> {
        self.cast(x - y)
    }
    pub(super) fn mul(self, x: f64, y: f64) -> Result<f64> {
        self.cast(x * y)
    }
    pub(super) fn div(self, x: f64, y: f64) -> Result<f64> {
        self.cast(match self.0 {
            Precision::Float32 => f64::from((x as f32) / (y as f32)),
            Precision::Float64 => x / y,
        })
    }
    pub(super) fn exp(self, x: f64) -> Result<f64> {
        self.cast(match self.0 {
            Precision::Float32 => f64::from((x as f32).exp()),
            Precision::Float64 => x.exp(),
        })
    }
    pub(super) fn log(self, x: f64) -> Result<f64> {
        self.cast(match self.0 {
            Precision::Float32 => f64::from((x as f32).ln()),
            Precision::Float64 => x.ln(),
        })
    }
    pub(super) fn tanh(self, x: f64) -> Result<f64> {
        self.cast(match self.0 {
            Precision::Float32 => f64::from((x as f32).tanh()),
            Precision::Float64 => x.tanh(),
        })
    }
}

#[derive(Clone, Copy, Debug, serde::Serialize)]
pub struct Tolerance {
    pub absolute: f64,
    pub relative: f64,
}
impl Tolerance {
    pub fn for_dtype(p: Precision) -> Self {
        let bound = match p {
            Precision::Float32 => 1e-5,
            Precision::Float64 => 1e-12,
        };
        Self {
            absolute: bound,
            relative: bound,
        }
    }
    pub fn check(self, candidate: &[f64], reference: &[f64]) -> Result<f64> {
        if candidate.len() != reference.len() {
            return Err(numeric("comparison shape mismatch"));
        }
        if ![self.absolute, self.relative]
            .iter()
            .all(|x| x.is_finite() && *x >= 0.0)
        {
            return Err(numeric("invalid numerical tolerance"));
        }
        let mut max = 0_f64;
        for (index, (&x, &y)) in candidate.iter().zip(reference).enumerate() {
            let error = (x - y).abs();
            let bound = self.absolute + self.relative * y.abs();
            if !error.is_finite() || !bound.is_finite() || error > bound {
                return Err(numeric(format!(
                    "entry {index} differs by {error}, outside tolerance {bound}"
                )));
            }
            max = max.max(error);
        }
        Ok(max)
    }
}
