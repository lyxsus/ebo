//! One local source and one selected value. No import resolver or host grants.
use ebo_runtime::program::parallel::{MAX_WORKERS, Plan, Policy, SOURCE_LIMIT};
use serde_json::json;
use std::io::Read;

#[global_allocator]
static MEMORY: ebo_runtime::memory::Counted = ebo_runtime::memory::Counted;

fn run() -> Result<(), String> {
    ebo_runtime::memory::configure(None)?;
    let usage =
        "usage: ebo-parallel FILE DEFINITION [--workers 1..8] [--device auto|cpu|metal] [--plan]";
    let mut args = std::env::args().skip(1);
    let file = args.next().ok_or(usage)?;
    let name = args.next().ok_or(usage)?;
    let (mut workers, mut device, mut only) = (2, Policy::Auto, false);
    while let Some(option) = args.next() {
        match option.as_str() {
            "--workers" => workers = args.next().ok_or(usage)?.parse().map_err(|_| usage)?,
            "--device" => {
                device = match args.next().as_deref() {
                    Some("cpu") => Policy::Cpu,
                    Some("auto") => Policy::Auto,
                    Some("metal") => Policy::Metal,
                    _ => return Err(usage.into()),
                }
            }
            "--plan" => only = true,
            _ => return Err(usage.into()),
        }
    }
    if !(1..=MAX_WORKERS).contains(&workers) {
        return Err(format!("expected 1..{MAX_WORKERS} workers"));
    }
    let mut text = String::new();
    std::fs::File::open(&file)
        .and_then(|f| f.take(SOURCE_LIMIT as u64 + 1).read_to_string(&mut text))
        .map_err(|e| format!("{file}: {e}"))?;
    let plan = Plan::compile(&file, &text, &name)?;
    let result = if only {
        json!({"plan": plan.tasks()})
    } else {
        serde_json::to_value(plan.run(workers, device)?).map_err(|e| e.to_string())?
    };
    println!(
        "{}",
        serde_json::to_string_pretty(&result).map_err(|e| e.to_string())?
    );
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
