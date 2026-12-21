//! Portable gather controllers. Archive validation, binding and the reference
//! transition interpreter are independent of the Ebo evaluator.
mod bank;
mod layout;
mod package;
mod plan;
pub use layout::{Block, CheckedLayout};
pub use plan::{CheckedPlan, Dispatch, Plan};
mod spec;
pub use bank::{Bank, Bound, Contract, Key, Operation};
pub use package::{Package, pack, validate_path};
pub use spec::{Domain, Input, Origin, Resource, Spec, Step, Table};
type Result<T> = std::result::Result<T, String>;

fn json<T: serde::de::DeserializeOwned>(data: &[u8]) -> Result<T> {
    serde_json::from_slice(data).map_err(|e| format!("invalid skill JSON ({e})"))
}
fn hash(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|c| c.is_ascii_digit() || matches!(c, b'a'..=b'f'))
}

/// Explicit host read. The verifier itself only consumes bounded bytes.
pub fn read(path: impl AsRef<std::path::Path>) -> Result<ebo_binary::Bytes> {
    use std::io::Read;
    let file = std::fs::File::open(path.as_ref()).map_err(|e| e.to_string())?;
    let meta = file.metadata().map_err(|e| e.to_string())?;
    if !meta.is_file() || meta.len() > package::LIMIT as u64 {
        return Err("expected a regular file within skill byte budget".into());
    }
    let mut bytes = Vec::new();
    file.take((package::LIMIT + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|e| e.to_string())?;
    if bytes.len() > package::LIMIT {
        return Err("file exceeds skill byte budget".into());
    }
    Ok(bytes.into())
}
