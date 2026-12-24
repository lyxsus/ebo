//! A bounded byte transport for the embedded Ebo connection machine.
#[path = "../contract.rs"]
mod contract;
#[path = "ebo-http/jobs.rs"]
mod jobs;
#[path = "ebo-http/reactor.rs"]
mod reactor;
use ebo_binary::Bytes;
use ebo_modules::{Program, Source};
use ebo_runtime::program::{Value, offline_call};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::time::{Duration, Instant};

#[global_allocator]
static MEMORY: ebo_runtime::memory::Counted = ebo_runtime::memory::Counted;

const PROGRAM: &str = include_str!("../../../../integration/http/server.ebo");
const USAGE: &str = "usage: ebo-http [--async [--metal | --tunes [--metal] [--workers 1..=8]]] PORT [CONNECTIONS] (port 0 for auto, 1..=64 total, --async up to 16 active)";
const READ_TIME: Duration = Duration::from_secs(3);
const IDLE_TIME: Duration = Duration::from_secs(30);
const WRITE_TIME: Duration = Duration::from_secs(1);

enum Action {
    Read(Value),
    WriteAndClose(Bytes),
    Compute(String, Value),
    Pending(jobs::Pending),
    Close,
}

fn evaluate(program: &Program, entry: &str, args: Vec<Value>) -> io::Result<Action> {
    let result = offline_call(program, entry, args).map_err(|e| io::Error::other(e.to_string()))?;
    if let Value::Record(mut record) = result
        && let Some(Value::String(op)) = record.remove("op")
    {
        match (op.as_str(), record.remove("value")) {
            ("read", Some(state)) => return Ok(Action::Read(state)),
            ("write_close", Some(Value::Bytes(bytes))) if bytes.len() <= 8192 => {
                return Ok(Action::WriteAndClose((*bytes).clone()));
            }
            ("compute", Some(Value::String(input))) if input.len() <= 64 => {
                return Ok(Action::Compute(
                    input.to_string(),
                    record
                        .remove("state")
                        .ok_or_else(|| io::Error::other("missing continuation"))?,
                ));
            }
            ("close", _) => return Ok(Action::Close),
            _ => {}
        }
    }
    Err(io::Error::other("invalid Ebo transport action"))
}

fn read_event(stream: &mut TcpStream, deadline: Instant) -> io::Result<(&'static str, Bytes)> {
    let mut buf = [0; 4096];
    loop {
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        stream.set_read_timeout(Some(left))?;
        match stream.read(&mut buf) {
            Ok(0) => return Ok(("eof", vec![].into())),
            Ok(n) => return Ok(("bytes", buf[..n].to_vec().into())),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
                ) =>
            {
                break;
            }
            Err(e) => return Err(e),
        }
    }
    Ok(("timeout", vec![].into()))
}

fn exchange(program: &Program, mut stream: TcpStream) -> io::Result<()> {
    stream.set_nonblocking(false)?;
    let deadline = Instant::now() + READ_TIME;
    let mut action = evaluate(program, "start", vec![])?;
    let mut budget = 8192;
    while let Action::Read(state) = action {
        let (event, bytes) = read_event(&mut stream, deadline)?;
        if bytes.len() > budget {
            return Err(io::Error::other("transport read budget exhausted"));
        }
        budget -= bytes.len();
        action = evaluate(
            program,
            "step",
            vec![state, Value::String(event.into()), Value::Bytes(bytes.into())],
        )?;
        if event != "bytes" && matches!(action, Action::Read(_)) {
            return Err(io::Error::other("read after terminal event"));
        }
    }
    if let Action::WriteAndClose(bytes) = action {
        stream.set_write_timeout(Some(WRITE_TIME))?;
        stream.write_all(bytes.as_slice())?;
        finish(&mut stream)?;
    }
    Ok(())
}

fn finish(stream: &mut TcpStream) -> io::Result<()> {
    // Closing with unread input can reset the connection before the
    // peer sees EOF. Discard at most 64 KiB already queued, never wait.
    stream.shutdown(Shutdown::Write)?;
    stream.set_nonblocking(true)?;
    let mut discard = [0; 4096];
    for _ in 0..16 {
        match stream.read(&mut discard) {
            Ok(0) => break,
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
            Err(e) => return Err(e),
        }
    }
    Ok(()) // Dropping the owned stream closes it on every path.
}

fn accept(listener: &TcpListener) -> io::Result<TcpStream> {
    let deadline = Instant::now() + IDLE_TIME;
    while Instant::now() < deadline {
        match listener.accept() {
            Ok((stream, _)) => return Ok(stream),
            Err(e) if e.kind() == io::ErrorKind::ConnectionAborted => continue,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(io::ErrorKind::TimedOut, "listener idle"))
}

fn main() -> io::Result<()> {
    ebo_runtime::memory::configure(None).map_err(io::Error::other)?;
    let usage = || io::Error::new(io::ErrorKind::InvalidInput, USAGE);
    let mut args = std::env::args().skip(1).peekable();
    let asynchronous = args.next_if(|a| a == "--async").is_some();
    let tunes = asynchronous && args.next_if(|a| a == "--tunes").is_some();
    let metal = asynchronous && args.next_if(|a| a == "--metal").is_some();
    let workers = if tunes && args.next_if(|a| a == "--workers").is_some() {
        args.next()
            .and_then(|s| s.parse::<usize>().ok())
            .filter(|n| (1..=8).contains(n))
            .ok_or_else(usage)?
    } else {
        4
    };
    let port = args
        .next()
        .and_then(|s| s.parse::<u16>().ok())
        .ok_or_else(usage)?;
    let count = args
        .next()
        .as_deref()
        .unwrap_or("1")
        .parse::<usize>()
        .map_err(|_| usage())?;
    if !(1..=64).contains(&count) || args.next().is_some() {
        return Err(usage());
    }
    let device = if metal {
        jobs::Device::Metal
    } else {
        jobs::Device::Cpu
    };
    // The depot refuses overlapping work. Tune requests wait for a worker.
    let app = if tunes {
        Some((jobs::TUNES, workers, reactor::ACTIVE))
    } else if metal {
        Some((jobs::DEPOT, 1, 1))
    } else {
        None
    };
    let (program, pool) = if let Some((app, workers, limit)) = app {
        let hooks = (0..workers)
            .map(|_| Box::new(|| {}) as jobs::Hook)
            .collect();
        let pool = jobs::Pool::start(app, device, limit, hooks)?;
        (app.link()?, Some(pool))
    } else {
        let program = Program::link(Source::new("server.ebo", PROGRAM), |_, _| {
            Err("external resources disabled".into())
        })
        .map_err(|e| io::Error::other(e.to_string()))?;
        (program, None)
    };
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, port))?;
    listener.set_nonblocking(true)?;
    println!("{}", listener.local_addr()?);
    io::stdout().flush()?;
    if asynchronous {
        return reactor::run(&program, listener, count, pool.as_ref());
    }
    for _ in 0..count {
        let stream = accept(&listener)?;
        if let Err(e) = exchange(&program, stream) {
            eprintln!("connection closed: {e}");
        }
    }
    Ok(())
}
