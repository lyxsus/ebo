//! What `ebo learn synthesize` needs from the host beyond a linked program:
//! counts on a device. The program is `lang/synthesize.ebo`.
use crate::{
    accelerate::checked_counts,
    app::Result,
    system::{
        System,
        values::{field, items, list, size, text, word},
    },
};
use ebo_runtime::{
    lang::{Host, Tool},
    program::Value,
};

/// The commands on finite machines and relations.
#[derive(Default)]
pub struct Finite {
    system: System,
}

fn small(value: &Value) -> Result<Vec<u32>> {
    let cells = items(value)?.iter();
    cells.map(|x| size(x).map(|n| n as u32)).collect()
}

impl Host for Finite {
    fn perform(&mut self, primitive: &str, value: Value) -> Result<Value> {
        if primitive != "counts" {
            return self.system.perform(primitive, value);
        }
        let counts = checked_counts(
            word(field(&value, "device")?)?,
            &small(field(&value, "left")?)?,
            &small(field(&value, "right")?)?,
            size(field(&value, "k")?)?,
        )?;
        Ok(list(counts.into_iter().map(|n| Value::Integer(n.into()))))
    }
}

pub fn program(name: &str, args: &[String]) -> Result<bool> {
    let args = list(args.iter().map(|a| text(a.as_str())));
    Tool::named(name).run("start", vec![args], &mut Finite::default())?;
    Ok(true)
}

pub fn run(args: Vec<String>) -> Result<bool> {
    program("synthesize", &args)
}
