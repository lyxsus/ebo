use ebo_modules::Program;

use crate::system::{
    System,
    values::{list, text},
};
use ebo_runtime::lang::Tool;
use serde_json::Value as Json;
use std::fs;
pub type Result<T> = std::result::Result<T, String>;
pub fn link(path: &str) -> Result<Program> {
    let (host, source) = crate::host::Host::open(
        path,
        &fs::read_to_string(path).map_err(|e| e.to_string())?,
        false,
    )?;
    Program::link(source, |f, p| host.import(f, p)).map_err(|e| e.to_string())
}
pub use ebo_runtime::program::{decode, encode};
pub fn call(p: &Program, f: &str, args: Vec<Json>) -> Result<Json> {
    encode(
        ebo_runtime::program::offline_call(
            p,
            f,
            args.into_iter().map(decode).collect::<Result<_>>()?,
        )
        .map_err(|e| e.to_string())?,
    )
}
/// `ebo apply` runs in `lang/apply.ebo`.
pub fn apply(args: Vec<String>) -> Result<bool> {
    let args = list(args.iter().map(|a| text(a.as_str())));
    Tool::named("apply").run("start", vec![args], &mut System::default())?;
    Ok(true)
}

/// One isolated host request. Keep the process boundary separate from the
/// language primitive, which can also operate directly on native Ebo values.
pub fn scope(session: bool) -> Result<bool> {
    use ebo_runtime::memory;
    use std::io::{self, Read};
    let inherited = memory::inherited();
    if inherited == "none" || memory::size(&inherited)? > 192 * 1024 * 1024 {
        memory::configure(Some("192M"))?;
    }
    #[cfg(unix)]
    for (resource, ceiling) in [(libc::RLIMIT_CPU, 4), (libc::RLIMIT_CORE, 0)] {
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // SAFETY: both calls use the initialized, properly aligned rlimit.
        unsafe {
            if libc::getrlimit(resource, &mut limit) != 0 {
                return Err(io::Error::last_os_error().to_string());
            }
            limit.rlim_max = limit.rlim_max.min(ceiling);
            limit.rlim_cur = limit.rlim_cur.min(limit.rlim_max);
            if libc::setrlimit(resource, &limit) != 0 {
                return Err(io::Error::last_os_error().to_string());
            }
        }
    }
    if session {
        return std::thread::Builder::new()
            .stack_size(16 * 1024 * 1024)
            .spawn(scope_session)
            .map_err(|e| e.to_string())?
            .join()
            .map_err(|_| "scope session aborted")?;
    }
    let mut body = String::new();
    io::stdin()
        .lock()
        .take(1_048_577)
        .read_to_string(&mut body)
        .map_err(|e| e.to_string())?;
    let result = std::thread::Builder::new()
        .stack_size(16 * 1024 * 1024)
        .spawn(move || ebo_runtime::program::scope_json(&body))
        .map_err(|e| e.to_string())?
        .join()
        .map_err(|_| "scoped evaluation aborted")?;
    report_scope(result)
}

fn report_scope(result: Result<Json>) -> Result<bool> {
    let answer = result
        .unwrap_or_else(|e| serde_json::json!({"error":e.chars().take(1200).collect::<String>()}));
    let out = answer.to_string();
    if out.len() > 524288 {
        return crate::write_stdout(
            "{\"error\":\"scope output limit, request a smaller slice\"}\n",
        );
    }
    crate::write_stdout(&(out + "\n"))
}

fn scope_session() -> Result<bool> {
    use std::io::{self, BufRead, Read, Write};
    let mut session = ebo_runtime::program::ScopeSession::default();
    let mut stdin = io::stdin().lock();
    loop {
        let mut body = String::new();
        let count = stdin
            .by_ref()
            .take(1_048_578)
            .read_line(&mut body)
            .map_err(|e| e.to_string())?;
        if count == 0 {
            return Ok(true);
        }
        if count > 1_048_577 {
            return Err("scope frame exceeds 1 MiB".into());
        }
        report_scope(session.request(body.strip_suffix('\n').unwrap_or(&body)))?;
        io::stdout().flush().map_err(|e| e.to_string())?;
    }
}
