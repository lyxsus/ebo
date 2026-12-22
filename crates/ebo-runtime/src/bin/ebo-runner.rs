//! Same stdin artifact and JSON ABI on the native host and WASI Preview 1.
use ebo_runtime::program::{decode, encode, offline_call};
fn main() -> Result<(), String> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [entry, json] = args.as_slice() else {
        return Err("ebo-runner ENTRY JSON_ARRAY < release.json".into());
    };
    let p = ebo_runtime::artifact::load(std::io::stdin().lock())?;
    let args: Vec<serde_json::Value> = serde_json::from_str(json).map_err(|e| e.to_string())?;
    let result = offline_call(
        &p,
        entry,
        args.into_iter().map(decode).collect::<Result<_, _>>()?,
    )
    .map_err(|e| e.to_string())?;
    println!("{}", encode(result)?);
    Ok(())
}
