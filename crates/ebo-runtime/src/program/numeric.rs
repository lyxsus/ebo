//! Closed finite arithmetic and first derivatives are distinct from the
//! exact expression language. No floating identity becomes a solver law.
use super::{Value, tensor::cast};
use crate::{
    exact::Op,
    reason::Fault,
    tensor::{Float, Precision},
};
type Result<T> = std::result::Result<T, Fault>;
fn err(message: &str) -> Fault {
    Fault::new("N003", message)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unary {
    Exp,
    Log,
    StopGradient,
}

impl Unary {
    pub(super) fn named(s: &str) -> Option<Self> {
        Some(match s {
            "exp" => Self::Exp,
            "log" => Self::Log,
            "stopGradient" => Self::StopGradient,
            _ => return None,
        })
    }
    pub(super) fn apply(self, value: &Value) -> Result<Value> {
        if self == Self::StopGradient && !matches!(value, Value::Dual(_)) {
            // Preserve the exact primal and its signed zero.
            if !matches!(value, Value::Float(_) | Value::Integer(_))
                && !matches!(value, Value::Exact(atom)
                if matches!(**atom, crate::exact::Atom::Num(_) | crate::exact::Atom::Decimal(..)))
            {
                return Err(err("stopGradient requires a closed real scalar"));
            }
            return Ok(value.clone());
        }
        let dtype = precision(std::slice::from_ref(value))?;
        let x = read(value, dtype)?;
        let (y, d) = match self {
            Self::StopGradient => (x.value, 0.0),
            Self::Exp => {
                let y = match dtype {
                    Precision::Float32 => f64::from((x.value as f32).exp()),
                    Precision::Float64 => x.value.exp(),
                };
                (y, y * x.tangent)
            }
            Self::Log if x.value > 0.0 => {
                let y = match dtype {
                    Precision::Float32 => f64::from((x.value as f32).ln()),
                    Precision::Float64 => x.value.ln(),
                };
                (y, x.tangent / x.value)
            }
            Self::Log => return Err(err("log requires a positive argument")),
        };
        result(dtype, y, d, matches!(value, Value::Dual(_)))
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Dual {
    value: f64,
    tangent: f64,
}
impl Dual {
    pub(super) fn seed(v: &Value) -> Result<Self> {
        if matches!(v,Value::Float(x) if x.precision()==Precision::Float32) {
            return Err(err("scalar gradient requires Float64 or an exact input"));
        }
        if matches!(v, Value::Dual(_)) {
            return Err(err("nested gradients are outside first-order execution"));
        }
        Ok(Self {
            value: cast(v, Precision::Float64)?.value(),
            tangent: 1.0,
        })
    }
    pub fn primal(self) -> f64 {
        self.value
    }
    pub fn derivative(self) -> f64 {
        self.tangent
    }
}

fn result(dtype: Precision, value: f64, tangent: f64, differentiating: bool) -> Result<Value> {
    let value = Float::new(dtype, value)?;
    if differentiating {
        if !tangent.is_finite() {
            return Err(err("nonfinite derivative"));
        }
        Ok(Value::Dual(Dual {
            value: value.value(),
            tangent,
        }))
    } else {
        Ok(Value::Float(value))
    }
}
fn precision(values: &[Value]) -> Result<Precision> {
    let mut dtype = None;
    for v in values {
        let p = match v {
            Value::Float(x) => x.precision(),
            Value::Dual(_) => Precision::Float64,
            _ => continue,
        };
        if dtype.replace(p).is_some_and(|q| q != p) {
            return Err(err("mixed floating dtypes require an explicit cast"));
        }
    }
    Ok(dtype.unwrap_or(Precision::Float64))
}
fn read(v: &Value, dtype: Precision) -> Result<Dual> {
    match v {
        Value::Dual(x) => Ok(*x),
        _ => Ok(Dual {
            value: cast(v, dtype)?.value(),
            tangent: 0.0,
        }),
    }
}
pub(super) fn floating(v: &Value) -> bool {
    matches!(v, Value::Float(_) | Value::Dual(_) | Value::Tracked(_))
}

pub(super) fn arithmetic(op: &Op, args: &[Value]) -> Result<Value> {
    use Op::{Add, Div, Eq, Ge, Gt, Le, Lt, Max, Min, Mul, Ne, Neg, Pos, Pow, Sign, Sub};
    let dtype = precision(args)?;
    let dual = args.iter().any(|v| matches!(v, Value::Dual(_)));
    let x = read(&args[0], dtype)?;
    let (a, da) = (x.value, x.tangent);
    match op {
        Pos => return Ok(args[0].clone()),
        Neg => return result(dtype, -a, -da, dual),
        Sign if !dual => return Ok(Value::Bool(a.is_sign_negative())),
        _ => (),
    }
    if args.len() != 2 {
        return Err(err("unsupported floating operator"));
    }
    let y = read(&args[1], dtype)?;
    let (b, db) = (y.value, y.tangent);
    let (v, d) = match op {
        Add => (a + b, da + db),
        Sub => (a - b, da - db),
        Mul => (a * b, da * b + a * db),
        Div if b != 0.0 => {
            let v = match dtype {
                Precision::Float32 => f64::from((a as f32) / (b as f32)),
                Precision::Float64 => a / b,
            };
            (v, (da - v * db) / b)
        }
        Div => return Err(err("division by zero")),
        Pow if b.fract() == 0.0 && b.abs() <= 4096. && !matches!(args[1], Value::Dual(_)) => {
            let n = b as i32;
            let v = match dtype {
                Precision::Float32 => f64::from((a as f32).powi(n)),
                Precision::Float64 => a.powi(n),
            };
            (v, if n == 0 { 0. } else { da * b * a.powi(n - 1) })
        }
        Max | Min if dual && a == b && da != db => {
            return Err(err(&format!(
                "{} has different derivatives at a tie",
                op.label()
            )));
        }
        Max | Min => {
            if if matches!(op, Max) { a >= b } else { a <= b } {
                (a, da)
            } else {
                (b, db)
            }
        }
        Eq | Ne | Lt | Le | Gt | Ge if !dual => {
            return Ok(Value::Bool(match op {
                Eq => a == b,
                Ne => a != b,
                Lt => a < b,
                Le => a <= b,
                Gt => a > b,
                _ => a >= b,
            }));
        }
        _ => return Err(err("unsupported floating or derivative operation")),
    };
    result(dtype, v, d, dual)
}
