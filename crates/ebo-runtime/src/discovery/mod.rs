//! Discovery is an opt-in, bounded observer. Search does not modify
//! evaluation rules, confer authority, or replace the reference program.
mod choice;
mod counts;
pub(crate) mod pool;
pub(crate) mod protocol;
pub(crate) mod query;
mod span;
mod top;

pub use choice::choice;
pub use counts::{CountPlan, Edits, Profile};
pub use pool::pool;
pub use protocol::{check_cut, retry};
pub use query::{QueryOptions, query};
use serde_json::{Value as Json, json};
pub use top::top;

pub type Result<T> = std::result::Result<T, String>;

/// A search limit has a different meaning from a distinguishing input.
pub fn residual(domain: &str, limit: usize, unit: &str) -> Json {
    json!({"status":"residual","domain":domain,"limit":limit,"unit":unit,
        "reason":"search budget exhausted","fallback":"evaluate the original consumer",
        "authority":"none","verified":false,"realization":"reference only"})
}
