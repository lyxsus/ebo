use ebo_modules::Program;

use crate::system::{
    System,
    values::{list, text},
};
use ebo_runtime::lang::Tool;
use serde_json::Value as Json;
use std::fs;
pub type Result<T> = std::result::Result<T, String>;
pub fn link(path: &str) -> Result<Program> {
    let (host, source) = crate::host::Host::open(
        path,
        &fs::read_to_string(path).map_err(|e| e.to_string())?,
        false,
    )?;
    Program::link(source, |f, p| host.import(f, p)).map_err(|e| e.to_string())
}
pub use ebo_runtime::program::{decode, encode};
pub fn call(p: &Program, f: &str, args: Vec<Json>) -> Result<Json> {
    encode(
        ebo_runtime::program::offline_call(
            p,
            f,
            args.into_iter().map(decode).collect::<Result<_>>()?,
        )
        .map_err(|e| e.to_string())?,
    )
}
/// `ebo apply` runs in `lang/apply.ebo`.
pub fn apply(args: Vec<String>) -> Result<bool> {
    let args = list(args.iter().map(|a| text(a.as_str())));
    Tool::named("apply").run("start", vec![args], &mut System::default())?;
    Ok(true)
}
