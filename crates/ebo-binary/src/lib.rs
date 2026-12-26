//! Ebo's immutable, row-major numeric values. No evaluator or file resolution.
mod adaptive;
mod blocks;
mod buffer;
mod dtype;
mod safe;
mod tensor;

pub use adaptive::{
    AdaptiveCost, AdaptiveState, BlockAccess, BlockIdentity, BlockObservation,
    BlockObservationWindow, CodecTrial, Proposal, Workload, block_telemetry_is_enabled,
    enable_adaptive_block_cache, enable_block_telemetry, take_block_observations,
    try_enable_block_telemetry,
};
pub use blocks::{BlockBytes, BlockCodec, BlockInfo, BlockPolicy};
pub use buffer::Bytes;
pub use dtype::{DType, Scalar};
pub use safe::Archive;
pub use tensor::{Tensor, elements};
pub type Result<T> = std::result::Result<T, String>;

pub fn digest(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    format!("{:x}", Sha256::digest(bytes))
}

impl Tensor {
    /// Bounded inspection for CLI and editor clients. Raw binary is always
    /// authoritative for nonfinite values, large integers and signed zeros.
    pub fn preview(&self, limit: usize) -> serde_json::Value {
        use serde_json::json;
        let preview = (0..self.len().min(limit))
            .map(|i| match self.get(i).unwrap() {
                Scalar::Bool(b) => json!(b),
                Scalar::Int(n) if n.unsigned_abs() > (1u128 << 53) - 1 => json!(n.to_string()),
                Scalar::Int(n) => json!(n),
                Scalar::Float(v) if v.is_finite() => json!(v),
                Scalar::Float(v) => json!(v.to_string()),
            })
            .collect::<Vec<_>>();
        json!({"kind":"tensor","dtype":self.dtype().to_string(),"shape":self.shape(),"bytes":self.byte_len(),"preview":preview,"truncated":self.len()>limit})
    }
}
impl Bytes {
    pub fn preview(&self, limit: usize) -> serde_json::Value {
        serde_json::json!({"kind":"bytes","bytes":self.len(),"hex":self.slice(0..self.len().min(limit)).unwrap().hex(),"truncated":self.len()>limit})
    }
}
