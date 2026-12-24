//! The scorer files that the interface and module commands read.
use ebo_runtime::neural::Model;
use std::{fs::File, io::Read};

type Result<T> = std::result::Result<T, String>;
fn explain(e: impl ToString) -> String {
    e.to_string()
}
pub(super) fn read(path: &str, max: u64) -> Result<String> {
    let mut data = String::new();
    File::open(path)
        .map_err(explain)?
        .take(max + 1)
        .read_to_string(&mut data)
        .map_err(explain)?;
    if data.len() as u64 > max {
        return Err(format!("{path} exceeds input budget"));
    }
    Ok(data)
}
pub(super) fn model(path: &str) -> Result<Model> {
    let m: Model = serde_json::from_str(&read(path, 4 << 20)?).map_err(explain)?;
    m.validate().map_err(explain)?;
    Ok(m)
}
