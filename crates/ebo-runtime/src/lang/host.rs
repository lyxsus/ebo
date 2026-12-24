//! Programs of the command line that are written in Ebo. Each step of one
//! names a primitive for the host, such as reading a file, and the functions
//! that continue with the answer or with the failure.
use super::boot::link;
use crate::program::{Value, fast::Shipped, portable};

type Result<T> = std::result::Result<T, String>;

const ACTORS: &str = include_str!("actors.ebo");
const STATE: &str = include_str!("state.ebo");

/// The host's side: what the primitives do.
pub trait Host {
    fn perform(&mut self, primitive: &str, value: Value) -> Result<Value>;
}

pub struct Tool(Shipped);

impl Tool {
    pub fn actors() -> Self {
        Self(Shipped::saved(include_bytes!("boot/actors.code"), || {
            link("actors.ebo", ACTORS)
        }))
    }

    pub fn state() -> Self {
        Self(Shipped::saved(include_bytes!("boot/state.code"), || {
            link("state.ebo", STATE)
        }))
    }

    /// Run a function of the program and every step that follows from it.
    pub fn run(
        &self,
        start: &'static str,
        arguments: Vec<Value>,
        host: &mut impl Host,
    ) -> Result<Value> {
        let mut step = self.call(start, arguments)?;
        loop {
            let Value::Record(fields) = &step else {
                return Err("expected a step".into());
            };
            let (Some(Value::String(name)), Some(value)) =
                (fields.get("does"), fields.get("value"))
            else {
                return Err("a step has no primitive".into());
            };
            let (ok, answer) = match (name.as_str(), value) {
                ("return", _) => return Ok(value.clone()),
                ("fail", Value::String(message)) => return Err(message.to_string()),
                ("parse", Value::String(text)) => {
                    outcome(portable::apply("parseJson", &[Value::String(text.clone())]))
                }
                (name, value) => outcome(host.perform(name, value.clone())),
            };
            step = self.call("resume", vec![step, Value::Bool(ok), answer])?;
        }
    }

    fn call(&self, function: &'static str, arguments: Vec<Value>) -> Result<Value> {
        self.0.call(function, arguments).map_err(|e| e.to_string())
    }
}

fn outcome(answer: Result<Value>) -> (bool, Value) {
    match answer {
        Ok(value) => (true, value),
        Err(message) => (false, Value::String(message.into())),
    }
}
