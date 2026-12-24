//! Frozen weight handles. The layout is logical, independent of the
//! storage format. Only explicit decompression needs a full dense layout.
mod affine;
use super::{
    Value,
    array::{Array, Layout, Result},
    labeled, session,
};
use crate::tensor::Precision;
use affine::Affine;
pub use affine::ModelCache;
pub(super) use affine::Rounding;
use ebo_binary::{DType, Scalar, Tensor};
use serde_json::{Value as Json, json};
use std::rc::Rc;

pub struct Weight {
    codes: Tensor,
    encoding: Encoding,
    layout: Layout,
}
enum Encoding {
    Symmetric(Array),
    Affine(Box<Affine>),
}
fn range(dtype: DType) -> Result<i128> {
    match dtype.to_string().as_str() {
        "Int4" => Ok(7),
        "Int8" => Ok(127),
        _ => Err("quantization requires signed Int4 or Int8".into()),
    }
}
pub(super) fn matrix(l: &Layout) -> Result<(usize, usize)> {
    let &[n, k] = l.shape.as_slice() else {
        return Err("weights must be a matrix [out,in]".into());
    };
    if k == 0 || n == 0 {
        return Err("weight matrix cannot be empty".into());
    }
    Ok((n, k))
}

impl Weight {
    pub(super) fn pack(a: Array, dtype: DType) -> Result<Self> {
        let (n, k) = matrix(&a.layout)?;
        let max = range(dtype)? as f64;
        let p = a.layout.p;
        let min = match p {
            Precision::Float32 => f32::from_bits(1) as f64,
            Precision::Float64 => f64::from_bits(1),
        };
        let mut codes = Vec::with_capacity(a.layout.len());
        let mut scales = Vec::with_capacity(n);
        for row in a.data.wide().chunks_exact(k) {
            let peak = row.iter().map(|x| x.abs()).fold(0., f64::max);
            let scale = if peak == 0. {
                1.
            } else {
                p.round(peak / max).max(min)
            };
            scales.push(scale);
            codes.extend(
                row.iter()
                    .map(|x| Scalar::Int(p.round(x / scale).round().clamp(-max, max) as i128)),
            );
        }
        let scales = Array::new(Layout::plain(vec![n], p)?, scales)?;
        let codes = Tensor::from_values(dtype, a.layout.shape.clone(), &codes)?;
        Self::checked(codes, scales, a.layout)
    }
    fn checked(codes: Tensor, scales: Array, layout: Layout) -> Result<Self> {
        let (n, k) = matrix(&layout)?;
        let max = range(codes.dtype())?;
        if scales.layout.shape != [n]
            || scales.layout.axes[0].is_some()
            || scales.data.iter().any(|s| s <= 0.)
        {
            return Err("expected one positive finite scale per output".into());
        }
        for i in 0..codes.len() {
            let Scalar::Int(q) = codes.get(i)? else {
                unreachable!()
            };
            if q.abs() > max {
                return Err("code outside symmetric range".into());
            }
            if !layout.p.round(q as f64 * scales.data.at(i / k)).is_finite() {
                return Err("nonfinite dequantized weight".into());
            }
        }
        Ok(Self {
            codes,
            encoding: Encoding::Symmetric(scales),
            layout,
        })
    }
    pub(super) fn restore(codes: &Tensor, scales: &Value, axes: Option<&Value>) -> Result<Self> {
        let scales = Array::read(scales, Precision::Float64)?;
        let layout = match axes {
            Some(Value::List(items)) => {
                let (dims, axes) = labeled::dimensions(items)?;
                if dims != codes.shape() {
                    return Err("packed weight axis shape mismatch".into());
                }
                Layout::new(dims, axes, scales.layout.p)?
            }
            None => Layout::plain(codes.shape().to_vec(), scales.layout.p)?,
            _ => return Err("expected a weight axis list".into()),
        };
        Self::checked(codes.clone(), scales, layout)
    }
    pub(super) fn unpack(&self) -> Result<Array> {
        let Encoding::Symmetric(scales) = &self.encoding else {
            return self.expand_affine();
        };
        let k = self.layout.shape[1];
        let mut data = Vec::with_capacity(self.codes.len());
        for i in 0..self.codes.len() {
            let Scalar::Int(q) = self.codes.get(i)? else {
                unreachable!()
            };
            data.push(q as f64 * scales.data.at(i / k));
        }
        Array::new(self.layout.clone(), data)
    }
    pub(super) fn layout(&self) -> Layout {
        self.layout.clone()
    }
    pub(super) fn value(self) -> Value {
        Value::Quantized(Rc::new(self))
    }
    fn axes(&self) -> Value {
        Value::List(
            self.layout
                .axes
                .iter()
                .zip(&self.layout.shape)
                .map(|(a, n)| match a {
                    Some(a) => Value::Axis(a.clone()),
                    None => Value::Integer(*n as i64),
                })
                .collect(),
        )
    }
    pub(super) fn member(&self, name: &str) -> Result<Option<Value>> {
        Ok(Some(match name {
            "codes" => Value::Dense(Box::new(self.codes.clone())),
            "scales" => match &self.encoding {
                Encoding::Symmetric(s) => s.value()?,
                Encoding::Affine(a) => Value::Dense(Box::new(a.scales.clone())),
            },
            "offsets" | "biases" if let Encoding::Affine(a) = &self.encoding => {
                Value::Dense(Box::new(a.offsets.clone()))
            }
            "groupSize" => match &self.encoding {
                Encoding::Affine(a) => Value::Integer(a.group as i64),
                _ => return Ok(None),
            },
            "storageDtype" => Value::String(self.codes.dtype().to_string().into()),
            "dtype" if self.affine() => Value::String("UInt4".into()),
            "axes" => self.axes(),
            "dtype" => Value::String(self.codes.dtype().to_string().into()),
            "pin" => Value::String(session::digest(&self.wire()?)?.into()),
            _ => return Ok(None),
        }))
    }
    pub fn describe(&self) -> Json {
        if let Encoding::Affine(a) = &self.encoding {
            return json!({"kind":"quantized","profile":"mlx-affine/1","dtype":"UInt4","storageDtype":"UInt32",
                "shape":self.layout.shape,"groupSize":a.group,"packedBytes":self.codes.byte_len(),
                "scalePrecision":a.scales.dtype().to_string(),"computePrecision":"Float32",
                "metadataBytes":a.scales.byte_len()+a.offsets.byte_len()});
        }
        json!({"kind":"quantized","profile":"ebo-symmetric/1","dtype":self.codes.dtype().to_string(),
            "shape":self.layout.shape,"packedBytes":self.codes.bytes().len(),"scalePrecision":format!("{:?}",self.layout.p)})
    }
    pub(super) fn wire(&self) -> Result<Json> {
        let Encoding::Symmetric(scales) = &self.encoding else {
            return self.affine_identity();
        };
        Ok(
            json!({"weight":self.describe(),"codes":self.codes.bytes().base64(),
            "scales":session::wire(&scales.value()?)?,"axes":session::wire(&self.axes())?}),
        )
    }
}
