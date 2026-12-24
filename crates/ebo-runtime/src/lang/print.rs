//! Printed results, written by `report.ebo`.
use super::boot::link;
use crate::program::{Value, fast::Shipped};

/// Call a function of `report.ebo` that writes a text.
pub fn write(function: &'static str, arguments: Vec<Value>) -> Result<String, String> {
    thread_local! {
        static PROGRAM: Shipped = Shipped::saved(
            include_bytes!("boot/report.code"),
            || link("report.ebo", super::REPORT),
        );
    }
    match PROGRAM.with(|program| program.call(function, arguments)) {
        Ok(Value::String(text)) => Ok(text.to_string()),
        Ok(_) => Err("the printer returned no text".into()),
        Err(e) => Err(e.to_string()),
    }
}
