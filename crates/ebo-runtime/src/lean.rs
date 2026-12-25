//! Any linked program as a Lean file. `lean/translate.ebo` does the work from
//! the program's graph.
use crate::{
    program::{Value, code, offline_call},
    self_host::library,
};
use ebo_data::{Format, RdfVersion};
use ebo_modules::Program;
use std::rc::Rc;

const TRANSLATE: &str = include_str!("../../../lean/translate.ebo");

pub fn to_lean(program: &Program) -> Result<String, String> {
    let graph = Value::Graph(Rc::new(code(program, &program.files())));
    let translate = library("translate.ebo", TRANSLATE)?;
    match offline_call(&translate, "toLean", vec![graph]).map_err(|e| e.to_string())? {
        Value::String(text) => Ok(crate::lean_inputs::with_inputs(program, text.to_string())),
        _ => Err("the translation is not text".into()),
    }
}

/// The program's graph as N-Triples. A checker compares it with the tree that
/// the Lean file carries, without going through `translate.ebo`.
pub fn graph(program: &Program) -> Result<String, String> {
    code(program, &program.files())
        .dataset
        .export(Format::NTriples(RdfVersion::V12))
        .map_err(|e| e.to_string())
}
