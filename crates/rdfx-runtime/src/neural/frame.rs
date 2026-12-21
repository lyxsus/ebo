use super::{Result, invalid, mismatch, numeric};
use crate::tensor::Precision;
use oxrdf::NamedNodeRef;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const VERSION: u16 = 1;
pub(super) const ELEMENTS: usize = 1 << 20;
pub(super) const AXIS: usize = 1 << 16;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Dtype {
    Int32,
    Float32,
    Float64,
}
impl Dtype {
    pub fn width(self) -> usize {
        match self {
            Self::Float64 => 8,
            _ => 4,
        }
    }
    pub fn cast(self, x: f64) -> Result<f64> {
        let y = match self {
            Self::Int32 if f64::from(x as i32) == x => f64::from(x as i32),
            Self::Int32 => return Err(numeric("expected an integral Int32 payload")),
            Self::Float32 => f64::from(x as f32),
            Self::Float64 => x,
        };
        if !y.is_finite() {
            return Err(numeric("nonfinite tensor entry"));
        }
        Ok(y)
    }
}
impl From<Precision> for Dtype {
    fn from(p: Precision) -> Self {
        match p {
            Precision::Float32 => Self::Float32,
            Precision::Float64 => Self::Float64,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Role {
    Features,
    Scores,
    Cotangents,
    FeatureGradients,
    ParameterGradients,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Route {
    pub id: String,
    pub forward_frame: String,
    pub space: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Header {
    pub version: u16,
    pub role: Role,
    pub id: String,
    pub snapshot: String,
    pub query: String,
    pub model: String,
    pub revision: String,
    pub space: String,
    pub draw: String,
    pub axes: [Vec<String>; 2],
    pub dimensions: [usize; 2],
    pub dtype: Dtype,
    pub mask: Vec<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub return_path: Option<Route>,
    /// Binds a reply to the actual input, including the chosen model contract.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
}
pub(super) fn iri(s: &str) -> Result<()> {
    if s.len() > 4096 || NamedNodeRef::new(s).is_err() {
        return Err(invalid("expected an absolute IRI of at most 4096 bytes"));
    }
    Ok(())
}

impl Header {
    pub fn validate(&self) -> Result<()> {
        if self.version != VERSION {
            return Err(invalid("unsupported neural frame version"));
        }
        for name in [
            &self.id,
            &self.snapshot,
            &self.query,
            &self.model,
            &self.revision,
            &self.space,
            &self.draw,
        ] {
            iri(name)?;
        }
        let [m, n] = self.dimensions;
        if m == 0 || n == 0 || m > AXIS || n > AXIS || m.saturating_mul(n) > ELEMENTS {
            return Err(invalid("frame exceeds bounds or has an empty axis"));
        }
        for (keys, len) in self.axes.iter().zip(self.dimensions) {
            if keys.len() != len {
                return Err(invalid("missing key or wrong axis length"));
            }
            let mut seen = HashSet::with_capacity(len);
            for key in keys {
                iri(key)?;
                if !seen.insert(key) {
                    return Err(invalid("duplicate frame key"));
                }
            }
        }
        if self.mask.len() != m {
            return Err(invalid("expected a mask bit for every row"));
        }
        if self.role == Role::Features {
            if self.parent.is_some() {
                return Err(invalid("unexpected parent for a feature frame"));
            }
            if let Some(route) = &self.return_path {
                iri(&route.id)?;
                if route.forward_frame != self.id
                    || route.space != self.space
                    || route.id == self.id
                {
                    return Err(mismatch(
                        "gradient route does not identify this frame and space",
                    ));
                }
            }
        } else {
            if self.return_path.is_some() || self.dtype == Dtype::Int32 {
                return Err(invalid(
                    "replies require a floating dtype and no new return path",
                ));
            }
            let value = self
                .parent
                .as_deref()
                .ok_or_else(|| invalid("reply is missing its parent"))?;
            if value.len() != 64 || !value.bytes().all(|b| matches!(b,b'0'..=b'9'|b'a'..=b'f')) {
                return Err(invalid("expected a lowercase 256-bit parent identifier"));
            }
        }
        Ok(())
    }

    pub fn require(&self, expected: &Self) -> Result<()> {
        self.validate()?;
        expected.validate()?;
        if self == expected {
            return Ok(());
        }
        let reason = if self.snapshot != expected.snapshot {
            "stale snapshot"
        } else if self.model != expected.model || self.revision != expected.revision {
            "incompatible model or revision"
        } else if self.space != expected.space {
            "wrong feature space"
        } else if self.query != expected.query || self.draw != expected.draw {
            "query or stochastic draw mismatch"
        } else if self.dimensions != expected.dimensions || self.axes != expected.axes {
            "missing key, different dimensions or wrong key order"
        } else if self.dtype != expected.dtype {
            "unexpected dtype"
        } else if self.mask != expected.mask {
            "mask mismatch"
        } else if self.return_path != expected.return_path {
            "unexpected return path"
        } else if self.parent != expected.parent {
            "reply belongs to another request"
        } else {
            "wrong frame identity or role"
        };
        Err(mismatch(reason))
    }

    pub fn payload_bytes(&self) -> Result<usize> {
        self.validate()?;
        Ok(self.dimensions[0] * self.dimensions[1] * self.dtype.width())
    }
}

/// CPU storage widens Float32 and Int32 losslessly. Encoding always emits
/// the declared dtype. There is no unsafe reinterpretation of wire bytes.
#[derive(Clone, Debug, PartialEq)]
pub struct Frame {
    header: Header,
    values: Vec<f64>,
}
impl Frame {
    pub fn new(header: Header, mut values: Vec<f64>) -> Result<Self> {
        header.validate()?;
        let [m, n] = header.dimensions;
        if values.len() != m * n {
            return Err(invalid("frame payload length does not match dimensions"));
        }
        for v in &mut values {
            *v = header.dtype.cast(*v)?;
        }
        Ok(Self { header, values })
    }
    pub fn header(&self) -> &Header {
        &self.header
    }
    pub fn values(&self) -> &[f64] {
        &self.values
    }
    pub fn rows(&self) -> std::slice::ChunksExact<'_, f64> {
        self.values.chunks_exact(self.header.dimensions[1])
    }
    pub fn buffer_bytes(&self) -> usize {
        self.values.capacity() * size_of::<f64>()
    }
}
