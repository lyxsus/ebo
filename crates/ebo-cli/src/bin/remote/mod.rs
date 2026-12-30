use ebo_runtime::program::execution::{
    Kind, MAX_TASKS, Phase, RunIdentity,
    stream::{Frame, Key, Producer},
};
use protocol::*;
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use std::path::Path;

mod child;
mod config;
mod controller;
#[path = "../../observe.rs"]
mod observe;
mod protocol;
mod trace;
mod transport;
mod worker;

type Result<T> = std::result::Result<T, String>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Observer {
    tls: config::Tls,
    worker: config::Endpoint,
}

pub fn run() -> Result<()> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let args = args.iter().map(String::as_str).collect::<Vec<_>>();
    match args.as_slice() {
        ["serve",path]=>worker::serve(config::load(Path::new(path))?),
        ["evaluate-stdio"]=>child::run(),
        ["run",path,input,dir]=>{
            ebo_runtime::memory::configure(None)?;
            let config=config::load(Path::new(path))?;
            let args=config::load(Path::new(input))?;
            let answer=controller::run(config,args,Path::new(dir))?;
            println!("{answer}");
            Ok(())
        }
        ["events",path,ticket,cursor]=>{
            let config:Observer=config::load(Path::new(path))?;
            let ticket=config::load(Path::new(ticket))?;
            let after=cursor.parse().map_err(|_|"invalid cursor")?;
            let channel=transport::Connection::new(config.tls.client()?,&config.worker)?;
            let response=channel.request(&Request::Events{ticket,after})?;
            if !matches!(&response,Response::Page{ticket:echo,..} if *echo==ticket) {
                return Err("events unavailable".into());
            }
            println!("{}",serde_json::to_string(&response).map_err(|_|"events unavailable")?);
            Ok(())
        }
        ["snapshot",path,ticket]=>{
            let config:Observer=config::load(Path::new(path))?;
            let ticket=config::load(Path::new(ticket))?;
            let channel=transport::Connection::new(config.tls.client()?,&config.worker)?;
            let response=channel.request(&Request::Snapshot{ticket})?;
            if !matches!(&response,Response::Snapshot{ticket:echo,..} if *echo==ticket) {
                return Err("snapshot unavailable".into());
            }
            println!("{}",serde_json::to_string(&response).map_err(|_|"snapshot unavailable")?);
            Ok(())
        }
        ["canonical",trace]=>trace::canonical(Path::new(trace)),
        ["replay",trace]=>{
            println!("{}",trace::replay(Path::new(trace))?);
            Ok(())
        }
        _=>Err("usage: ebo-remote serve SERVER.json | run CLIENT.json ARGS.json NEW_DIR | events OBSERVER.json TICKET.json CURSOR | snapshot OBSERVER.json TICKET.json | replay EVENTS.ndjson | canonical EVENTS.ndjson".into()),
    }
}

#[cfg(test)]
mod tests;
