//! What the operating system does for `ebo-http`, whose program is
//! `lang/http.ebo` in ebo-runtime: sockets, workers and the programs that
//! speak HTTP. It decides nothing.
#[path = "../contract.rs"]
mod contract;
#[path = "ebo-http/jobs.rs"]
mod jobs;
#[path = "ebo-http/sockets.rs"]
mod sockets;
#[path = "../system/values.rs"]
mod values;

use ebo_modules::{Program, Source};
use ebo_runtime::{
    lang::{Host, Tool},
    program::{Value, offline_call},
};
use sockets::Sockets;
use std::{
    io::Write,
    net::{Ipv4Addr, TcpListener},
    process::ExitCode,
    time::Duration,
};
use values::{err, field, items, list, record, size, text, word};

#[global_allocator]
static MEMORY: ebo_runtime::memory::Counted = ebo_runtime::memory::Counted;

type Result<T> = std::result::Result<T, String>;

macro_rules! files {
    ($($name:literal),*) => {
        [$(($name, include_str!(concat!("../../../../integration/http/", $name)))),*]
    };
}
/// The programs that connections and workers may use.
const FILES: [(&str, &str); 5] = files![
    "server.ebo",
    "depot-server.ebo",
    "depot.ebo",
    "tunes-server.ebo",
    "tunes.ebo"
];

/// Link one of the programs, which may import only these others.
fn open(main: &str, imports: &[&str]) -> Result<Program> {
    let find = |name: &str| {
        let file = FILES.iter().find(|(known, _)| *known == name);
        let (name, text) = file.ok_or_else(|| format!("no program {name}"))?;
        Ok(Source::new(*name, *text))
    };
    Program::link(find(main)?, |_, path| {
        let name = path.strip_prefix("./").unwrap_or(path);
        match imports.contains(&name) {
            true => find(name),
            false => Err(format!("ungranted import {path}")),
        }
    })
    .map_err(err)
}

#[derive(Default)]
struct Server {
    program: Option<Program>,
    pool: Option<jobs::Pool>,
    sockets: Option<Sockets>,
}

impl Server {
    /// What a function of the program wants next.
    fn evaluate(&self, value: &Value) -> Result<Value> {
        let program = self.program.as_ref().ok_or("no program is open")?;
        let arguments = items(field(value, "arguments")?)?.to_vec();
        let wants = offline_call(program, word(field(value, "entry")?)?, arguments);
        let Value::Record(mut wants) = wants.map_err(err)? else {
            return Err("invalid Ebo transport action".into());
        };
        let mut part = |name: &str| wants.remove(name).unwrap_or(Value::Null);
        Ok(record(
            ["op", "value", "state"].map(|name| (name, part(name))),
        ))
    }

    fn sockets(&mut self) -> Result<&mut Sockets> {
        self.sockets
            .as_mut()
            .ok_or_else(|| "nothing listens".into())
    }
}

impl Host for Server {
    fn perform(&mut self, primitive: &str, value: Value) -> Result<Value> {
        let time = |value: &Value| Ok::<_, String>(Duration::from_millis(size(value)? as u64));
        match primitive {
            "openProgram" => {
                let imports = items(field(&value, "imports")?)?;
                let imports = imports.iter().map(word).collect::<Result<Vec<_>>>()?;
                self.program = Some(open(word(field(&value, "main")?)?, &imports)?);
            }
            "openWorkers" => {
                let device = match word(field(&value, "device")?)? {
                    "metal" => jobs::Device::Metal,
                    _ => jobs::Device::Cpu,
                };
                let work = match word(field(&value, "kind")?)? {
                    "keyed" => jobs::KEYED,
                    _ => jobs::DENSE,
                };
                let hooks = 0..size(field(&value, "workers")?)?;
                let hooks = hooks.map(|_| Box::new(|| {}) as jobs::Hook).collect();
                let task = word(field(&value, "task")?)?.to_owned();
                let limit = size(field(&value, "limit")?)?;
                self.pool = Some(jobs::Pool::start(task, work, device, limit, hooks)?);
            }
            "listen" => {
                let port = u16::try_from(size(&value)?).map_err(err)?;
                let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port)).map_err(err)?;
                let address = listener.local_addr().map_err(err)?.to_string();
                self.sockets = Some(Sockets::new(listener)?);
                return Ok(text(address));
            }
            "print" => {
                let mut out = std::io::stdout().lock();
                writeln!(out, "{}", word(&value)?).map_err(err)?;
                out.flush().map_err(err)?;
            }
            "warn" => eprintln!("{}", word(&value)?),
            "evaluate" => return self.evaluate(&value),
            "next" => {
                let accept = matches!(field(&value, "accept")?, Value::Bool(true));
                let idle = time(field(&value, "idle")?)?;
                return self.sockets()?.next(accept, idle);
            }
            "receive" => {
                let most = match field(&value, "milliseconds")? {
                    Value::Null => None,
                    most => Some(time(most)?),
                };
                self.sockets()?.receive(field(&value, "peer")?, most)?;
            }
            "send" => {
                let most = size(field(&value, "most")?)?;
                let bytes = match field(&value, "bytes")? {
                    Value::Bytes(bytes) if bytes.len() <= most => (**bytes).clone(),
                    _ => return Err("invalid Ebo transport action".into()),
                };
                let time = time(field(&value, "milliseconds")?)?;
                self.sockets()?.send(field(&value, "peer")?, bytes, time)?;
            }
            "submit" => {
                let pool = self.pool.as_ref().ok_or("failed")?;
                let answer = pool.submit(word(field(&value, "input")?)?.into())?;
                let time = time(field(&value, "milliseconds")?)?;
                self.sockets()?.wait(field(&value, "peer")?, answer, time)?;
            }
            "drop" => self.sockets()?.drop(&value)?,
            _ => return Err(format!("unknown primitive {primitive}")),
        }
        Ok(Value::Null)
    }
}

fn main() -> ExitCode {
    let arguments = list(std::env::args().skip(1).map(text));
    let run = || {
        ebo_runtime::memory::configure(None)?;
        Tool::named("http").run("start", vec![arguments], &mut Server::default())
    };
    match run() {
        Ok(_) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            ExitCode::FAILURE
        }
    }
}
