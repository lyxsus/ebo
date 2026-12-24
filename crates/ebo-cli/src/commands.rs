//! Every command, its arguments and its help are in `lang/commands.ebo`. This
//! asks it what the arguments mean.
use ebo_runtime::{
    lang::{Host, Tool},
    program::Value,
};

pub enum Request {
    Help(String),
    /// A command's path and its arguments.
    Run(String, Vec<String>),
}

/// The program only computes.
struct Nothing;
impl Host for Nothing {
    fn perform(&mut self, primitive: &str, _: Value) -> Result<Value, String> {
        Err(format!("unknown primitive {primitive}"))
    }
}

fn texts(args: &[String]) -> Value {
    let args = args.iter().map(|a| Value::String(a.as_str().into()));
    Value::List(args.collect::<Vec<_>>().into())
}

fn ask(start: &'static str, arguments: Vec<Value>) -> Result<Value, String> {
    Tool::named("commands").run(start, arguments, &mut Nothing)
}

/// Split the command from its arguments, or answer a request for help.
pub fn parse(mut args: Vec<String>) -> Result<Request, String> {
    let answer = ask("start", vec![texts(&args)])?;
    let Value::Record(fields) = &answer else {
        return Err("expected a command".into());
    };
    match (fields.get("help"), fields.get("path"), fields.get("at")) {
        (_, Some(Value::String(path)), Some(Value::Integer(at))) if !path.is_empty() => {
            let rest = args.split_off(usize::try_from(*at).map_err(|e| e.to_string())?);
            Ok(Request::Run(path.to_string(), rest))
        }
        (Some(Value::String(help)), _, _) => Ok(Request::Help(help.to_string())),
        _ => Err("expected a command".into()),
    }
}

/// Explain arguments that fit none of a command's forms.
pub fn mistake(path: &str, args: &[String]) -> String {
    let arguments = vec![Value::String(path.into()), texts(args)];
    match ask("mistake", arguments) {
        Ok(Value::String(text)) => text.to_string(),
        Ok(_) => "these arguments don't fit".into(),
        Err(error) => error,
    }
}
