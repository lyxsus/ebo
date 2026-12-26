//! The checker and editor use the same binding-specific inference as this command.
use crate::app::{Result, link};

pub fn run(args: Vec<String>) -> Result<bool> {
    let [path, name] = args.as_slice() else {
        return Err(crate::USAGE.into());
    };
    let p = link(path)?;
    let id = *p.module(0).locals.get(name).ok_or("unknown name")?;
    let signature = ebo_runtime::static_check::infer(&p, id)?;
    println!("{name}: {signature}");
    Ok(true)
}
