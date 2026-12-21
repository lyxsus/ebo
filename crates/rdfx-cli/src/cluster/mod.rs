//! Explicit host effects for checked placements. Source evaluation alone
//! never opens a journal or spawns a worker.
mod log;
mod worker;

use crate::{USAGE, host, neural::read, write_stdout};
use log::Log;
use rdfx_runtime::{
    distributed::{Deployment, Dispatch, Event, Grant},
    program::Value,
    view::View,
};
use serde_json::{Value as Json, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
use worker::Worker;

type Result<T> = std::result::Result<T, String>;
fn err(e: impl ToString) -> String {
    e.to_string()
}

#[derive(Default)]
struct Options {
    reverse: bool,
    drop: BTreeSet<usize>,
    pause: Option<usize>,
    verify: bool,
    resume: bool,
}

fn execute(
    plan: &Deployment,
    view: &View,
    grant: Grant,
    dir: &Path,
    mut opts: Options,
) -> Result<Json> {
    if opts.verify && !grant.allow_reference {
        return Err("checking the reference needs a full-view grant".into());
    }
    let log = Log::open(dir)?;
    let prior = log.head()?;
    let mut coordinator = match (prior.as_ref(), opts.resume) {
        (Some(record), true) => plan.resume(view, &grant, record)?,
        (None, false) => {
            let job = plan.start(view, &grant)?;
            log.append(job.checkpoint())?;
            job
        }
        (Some(_), false) => return Err("checkpoint exists, use resume".into()),
        (None, true) => return Err("no checkpoint to resume".into()),
    };
    let resumed = coordinator.checkpoint().events().len();
    let mut workers = BTreeMap::new();
    let mut launches = vec![];
    let mut failures = vec![];
    let mut sent = 0;
    let mut received = 0;
    let mut commands = 0;
    let result = 'job: loop {
        let pending = match coordinator.dispatch()? {
            Dispatch::Done(r) => break r,
            Dispatch::Send(p) => p,
        };
        let pause = |n: usize| opts.pause.is_some_and(|k| n - resumed >= k);
        if pause(coordinator.checkpoint().events().len()) {
            break json!({"status":"paused"});
        }
        let mut waiting = vec![];
        // Deliver the batch before waiting on any one worker.
        for req in pending {
            let site = req.site;
            let attempt = (|| -> Result<()> {
                if let std::collections::btree_map::Entry::Vacant(entry) = workers.entry(site) {
                    let shard = coordinator.shard(site)?;
                    let (worker, bytes) = Worker::start(&shard)?;
                    entry.insert(worker);
                    sent += bytes;
                    launches.push(json!({"site":site,"mask":shard.mask,"bytes":bytes}));
                }
                let worker = workers.get_mut(&site).unwrap();
                sent += worker.send(&req)?;
                commands += 1;
                if opts.drop.remove(&site) {
                    worker.crash()?;
                    return Err("injected worker termination".into());
                }
                Ok(())
            })();
            waiting.push((req, attempt));
        }
        if opts.reverse {
            waiting.reverse();
        }
        for (req, attempt) in waiting {
            let site = req.site;
            let event = match attempt.and_then(|_| workers[&site].receive()) {
                Ok((reply, n)) => {
                    received += n;
                    if reply.command != req {
                        return Err("wrong worker response identity".into());
                    }
                    Event::Received { reply }
                }
                Err(reason) => {
                    failures.push(json!({"site":site,"reason":reason,"round":req.round}));
                    workers.remove(&site);
                    Event::Lost { request: req }
                }
            };
            if coordinator.record(event)? {
                log.append(coordinator.checkpoint())?;
            }
            if pause(coordinator.checkpoint().events().len()) {
                break 'job json!({"status":"paused"});
            }
        }
    };
    let verify = if opts.verify && result["status"] != "paused" {
        if result["answer"] != json!(plan.query().reference(view)?) {
            return Err("worker execution differs from the reference query".into());
        }
        Some(true)
    } else {
        None
    };
    Ok(
        json!({"deployment":plan.id(),"result":result,"referenceVerified":verify,"resumedEvents":resumed,
        "cost":coordinator.cost(),"checkpoint":coordinator.checkpoint().stamp(),"progress":coordinator.checkpoint(),
        "transport":{"kind":"local pipes","launched":launches,"failures":failures,"commands":commands,
            "sentBytes":sent,"receivedBytes":received}}),
    )
}

pub(super) fn run(args: Vec<String>) -> Result<bool> {
    let [op, rest @ ..] = args.as_slice() else {
        return Err(USAGE.into());
    };
    if op == "worker" && rest.is_empty() {
        return worker::serve();
    }
    let [path, name, rest @ ..] = rest else {
        return Err(USAGE.into());
    };
    let Value::Deployment(plan) = host::selected(path, name)? else {
        return Err("expected a deployment".into());
    };
    if op == "audit" && rest.is_empty() {
        return write_stdout(&format!("{}\n", plan.audit()?));
    }
    let [input, host_file, dir, options @ ..] = rest else {
        return Err(USAGE.into());
    };
    if !matches!(op.as_str(), "run" | "resume") {
        return Err(USAGE.into());
    }
    let Value::Snapshot(view) = host::selected(path, input)? else {
        return Err("expected a snapshot".into());
    };
    let grant: Grant = serde_json::from_str(&read(host_file, 65536)?).map_err(err)?;
    let mut opts = Options {
        resume: op == "resume",
        ..Options::default()
    };
    let mut args = options.iter();
    while let Some(key) = args.next() {
        match key.as_str() {
            "--reverse" if !opts.reverse => opts.reverse = true,
            "--verify" if !opts.verify => opts.verify = true,
            "--pause-after" if opts.pause.is_none() => {
                opts.pause = Some(args.next().and_then(|n| n.parse().ok()).ok_or(USAGE)?)
            }
            "--drop" => {
                opts.drop.insert(plan.site(args.next().ok_or(USAGE)?)?);
            }
            _ => return Err(USAGE.into()),
        }
    }
    let report = execute(&plan, &view, grant, Path::new(dir), opts)?;
    write_stdout(&format!("{report}\n"))
}
