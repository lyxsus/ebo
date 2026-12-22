use super::Result;
use half::{bf16, f16};
use std::{fmt, str::FromStr};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scalar {
    Bool(bool),
    Int(i128),
    Float(f64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Format {
    Bool,
    Bit,
    UInt(u8),
    Int(u8),
    F16,
    BF16,
    F32,
    F64,
}
use Format::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DType(Format);

impl FromStr for DType {
    type Err = String;
    fn from_str(name: &str) -> Result<Self> {
        let width = |s: &str| {
            s.parse::<u8>()
                .ok()
                .filter(|n| (1..=64).contains(n) && s == n.to_string())
                .ok_or_else(|| format!("expected an integer width from 1 to 64 in {name}"))
        };
        Ok(Self(match name {
            "Bool" => Bool,
            "Bit" => Bit,
            "Float16" => F16,
            "BFloat16" => BF16,
            "Float32" => F32,
            "Float64" => F64,
            _ if name.starts_with("UInt") => UInt(width(&name[4..])?),
            _ if name.starts_with("Int") => Int(width(&name[3..])?),
            _ => return Err(format!("unsupported binary dtype {name}")),
        }))
    }
}
impl fmt::Display for DType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.0 {
            UInt(n) => write!(f, "UInt{n}"),
            Int(n) => write!(f, "Int{n}"),
            Bool => f.write_str("Bool"),
            Bit => f.write_str("Bit"),
            F16 => f.write_str("Float16"),
            BF16 => f.write_str("BFloat16"),
            F32 => f.write_str("Float32"),
            F64 => f.write_str("Float64"),
        }
    }
}

impl DType {
    pub fn bits(self) -> usize {
        match self.0 {
            Bit => 1,
            Bool => 8,
            UInt(n) | Int(n) => n.into(),
            F16 | BF16 => 16,
            F32 => 32,
            F64 => 64,
        }
    }
    pub fn byte_len(self, n: usize) -> Result<usize> {
        n.checked_mul(self.bits())
            .map(|bits| bits.div_ceil(8))
            .ok_or_else(|| "tensor bit length overflow".to_string())
    }
    pub fn integer(self) -> bool {
        matches!(self.0, UInt(_) | Int(_))
    }
    pub fn float(self) -> bool {
        matches!(self.0, F16 | BF16 | F32 | F64)
    }
    pub(crate) fn is_bool_byte(self) -> bool {
        self.0 == Bool
    }
    pub(crate) fn safe(self) -> Option<String> {
        Some(match self.0 {
            Bool => "BOOL".into(),
            F16 => "F16".into(),
            BF16 => "BF16".into(),
            F32 => "F32".into(),
            F64 => "F64".into(),
            UInt(n @ (8 | 16 | 32 | 64)) => format!("U{n}"),
            Int(n @ (8 | 16 | 32 | 64)) => format!("I{n}"),
            _ => return None,
        })
    }
    pub(crate) fn from_safe(s: &str) -> Result<Self> {
        let name = match s {
            "BOOL" => "Bool".into(),
            "F16" => "Float16".into(),
            "BF16" => "BFloat16".into(),
            "F32" => "Float32".into(),
            "F64" => "Float64".into(),
            _ if s.starts_with('U') => format!("UInt{}", &s[1..]),
            _ if s.starts_with('I') => format!("Int{}", &s[1..]),
            _ => return Err(format!("unsupported SafeTensors dtype {s}")),
        };
        let dtype: Self = name.parse()?;
        if dtype.safe().as_deref() != Some(s) {
            return Err(format!("unsupported SafeTensors dtype {s}"));
        }
        Ok(dtype)
    }
    pub fn encode(self, x: Scalar) -> Result<u64> {
        let range = || format!("{x:?} is outside {self}");
        match (self.0, x) {
            (Bool | Bit, Scalar::Bool(b)) => Ok(b.into()),
            (UInt(n), Scalar::Int(v)) if (0..(1_i128 << n)).contains(&v) => Ok(v as u64),
            (Int(n), Scalar::Int(v))
                if (-(1_i128 << (n - 1))..(1_i128 << (n - 1))).contains(&v) =>
            {
                Ok((v & ((1_i128 << n) - 1)) as u64)
            }
            (_, Scalar::Int(n)) if self.float() => self.encode(Scalar::Float(n as f64)),
            (_, Scalar::Float(v)) if self.float() => {
                let bits = match self.0 {
                    F16 => u64::from(f16::from_f64(v).to_bits()),
                    BF16 => u64::from(bf16::from_f64(v).to_bits()),
                    F32 => u64::from((v as f32).to_bits()),
                    F64 => v.to_bits(),
                    _ => unreachable!(),
                };
                if !v.is_finite() || matches!(self.decode(bits),Scalar::Float(y) if !y.is_finite())
                {
                    Err(range())
                } else {
                    Ok(bits)
                }
            }
            _ => Err(range()),
        }
    }
    /// Check a scalar at the target precision without allocating a tensor.
    pub fn round_scalar(self, value: Scalar) -> Result<Scalar> {
        self.encode(value).map(|bits| self.decode(bits))
    }
    pub(crate) fn decode(self, bits: u64) -> Scalar {
        match self.0 {
            Bool | Bit => Scalar::Bool(bits != 0),
            UInt(_) => Scalar::Int(bits.into()),
            Int(n) => Scalar::Int(((bits << (64 - n)) as i64 >> (64 - n)).into()),
            F16 => Scalar::Float(f16::from_bits(bits as u16).to_f64()),
            BF16 => Scalar::Float(bf16::from_bits(bits as u16).to_f64()),
            F32 => Scalar::Float(f32::from_bits(bits as u32) as f64),
            F64 => Scalar::Float(f64::from_bits(bits)),
        }
    }
}
