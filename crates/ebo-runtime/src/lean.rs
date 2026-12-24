//! Any linked program as a Lean file. `lean/translate.ebo` does the work from
//! the program's graph.
use crate::{
    program::{Value, code, offline_call},
    self_host::library,
};
use ebo_modules::Program;
use std::rc::Rc;

const TRANSLATE: &str = include_str!("../../../lean/translate.ebo");

pub fn to_lean(program: &Program) -> Result<String, String> {
    let graph = Value::Graph(Rc::new(code(program, &program.files())));
    let translate = library("translate.ebo", TRANSLATE)?;
    match offline_call(&translate, "toLean", vec![graph]).map_err(|e| e.to_string())? {
        Value::String(text) => Ok(text.to_string()),
        _ => Err("the translation is not text".into()),
    }
}
