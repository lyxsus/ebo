//! Commands written in Ebo. Each step of one names a primitive for the host,
//! such as reading a file, and the functions that continue with the answer or
//! with the failure.
use super::boot::link;
use crate::program::{Value, fast::Shipped, portable};

type Result<T> = std::result::Result<T, String>;

/// The host's side: what the primitives do.
pub trait Host {
    fn perform(&mut self, primitive: &str, value: Value) -> Result<Value>;
}

/// The name of a command's program, its code, and how to link it.
type Listed = (&'static str, &'static [u8], fn() -> ebo_modules::Program);

macro_rules! listed {
    ($($name:literal),*) => {
        [$((
            $name,
            include_bytes!(concat!("boot/", $name, ".code")),
            || link(concat!($name, ".ebo"), include_str!(concat!($name, ".ebo"))),
        )),*]
    };
}
const TOOLS: [Listed; 27] = listed![
    "actors",
    "apply",
    "cluster",
    "commands",
    "db",
    "discover",
    "generate",
    "http",
    "inspect",
    "io",
    "limit",
    "maintain",
    "model",
    "neural",
    "packages",
    "parallel",
    "plan",
    "play",
    "process",
    "reflect",
    "session",
    "skill",
    "state",
    "synthesize",
    "stream",
    "tools",
    "trace"
];

pub struct Tool(Shipped);

impl Tool {
    /// The command in the file of this name.
    pub fn named(name: &str) -> Self {
        let tool = TOOLS.iter().find(|(known, ..)| *known == name);
        let (_, code, link) = tool.expect("a command that ships with Ebo");
        Self(Shipped::saved(code, *link))
    }

    /// A command that another program ships as its source. It may import the
    /// standard library and `src::steps`, as the commands of Ebo do. `link`
    /// is [`Tool::link`] on that source, and runs only when `code`, which
    /// [`prepared`](super::prepared) made of it, is empty or out of date.
    pub fn external(code: &'static [u8], link: fn() -> ebo_modules::Program) -> Self {
        Self(Shipped::saved(code, link))
    }

    /// Link the source of an [`external`](Tool::external) command.
    pub fn link(name: &str, text: &str) -> std::result::Result<ebo_modules::Program, String> {
        super::boot::external(name, text)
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
            let answer = match (name.as_str(), value) {
                ("return", _) => return Ok(value.clone()),
                ("fail", Value::String(message)) => return Err(message.to_string()),
                // A failure of the function itself would end the program.
                ("parse", text) => portable::apply("parseJson", std::slice::from_ref(text)),
                (name, value) => host.perform(name, value.clone()),
            };
            let (ok, answer) = match answer {
                Ok(value) => (true, value),
                Err(message) => (false, Value::String(message.into())),
            };
            step = self.call("resume", vec![step, Value::Bool(ok), answer])?;
        }
    }

    fn call(&self, function: &'static str, arguments: Vec<Value>) -> Result<Value> {
        self.0.call(function, arguments).map_err(|e| e.to_string())
    }
}
