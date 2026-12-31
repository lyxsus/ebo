//! Every command, its arguments and its help are in `lang/commands.ebo`. This
//! asks it what the arguments mean.
use crate::modules::{self, Execution};
use ebo_runtime::{
    lang::{Host, Tool},
    program::Value,
};
use ebo_syntax::Entry;
use std::path::Path;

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
    thread_local! {
        static TOOL: Tool = Tool::named("commands");
    }
    TOOL.with(|tool| tool.run(start, arguments, &mut Nothing))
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

/// What a command that reads one source file was asked for.
pub struct Options {
    pub path: String,
    pub entry: Entry,
    pub format: Option<String>,
    pub version: Option<String>,
    pub json: bool,
    pub types: bool,
    pub syntax: bool,
    pub network: bool,
    pub self_hosted: bool,
    pub check: bool,
    pub select: Option<String>,
    pub execution: Execution,
}

pub fn options(command: &str, args: &[String]) -> Result<Options, String> {
    let has_main = Value::Bool(Path::new("main.ebo").is_file());
    let arguments = vec![Value::String(command.into()), texts(args), has_main];
    let answer = ask("options", arguments)?;
    let Value::Record(fields) = &answer else {
        return Err("expected options".into());
    };
    let word = |name| match fields.get(name) {
        Some(Value::String(word)) => Some(word.to_string()),
        _ => None,
    };
    let is = |name| matches!(fields.get(name), Some(Value::Bool(true)));
    Ok(Options {
        path: word("path").ok_or("expected a path")?,
        entry: match word("entry").as_deref() {
            Some("dataset") => Entry::Dataset,
            Some("expression") => Entry::Expression,
            _ => Entry::Program,
        },
        format: word("format"),
        version: word("version"),
        json: is("json"),
        types: is("types"),
        syntax: is("syntax"),
        network: is("network"),
        self_hosted: is("selfHosted"),
        check: {
            if let Some(path) = word("httpGrants") {
                crate::net::install_grants(&path)?;
            } else if is("net") {
                ebo_runtime::program::network::allow(crate::net::send);
            }
            is("check")
        },
        select: word("select"),
        execution: Execution {
            strict: is("strict"),
            reference: is("reference"),
            profile: match word("profile").as_deref() {
                Some("--explicit") => ebo_modules::Profile::Explicit,
                Some("--legacy") => ebo_modules::Profile::Legacy,
                _ => ebo_modules::Profile::Auto,
            },
            locked: is("locked"),
            offline: is("offline"),
            device: word("device").map(|d| modules::device(&d)).transpose()?,
            model: word("model"),
            live: is("live"),
            backward: word("backward"),
            full: is("full"),
        },
    })
}
