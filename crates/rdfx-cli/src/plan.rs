//! Local debugger for finite plans. A script contains events only. Access
//! comes from the launcher. A script can cancel, never increase authority.
use crate::{USAGE, host, write_stdout};
use rdfx_runtime::{
    execution::{Access, QueryPlan, Step},
    program::Value,
    view::View,
};
use serde_json::{Value as Json, json};
use std::fs;

fn audit(plan: &QueryPlan, input: &View) -> Result<Json, String> {
    let mut rows = vec![];
    for mask in 0..plan.table().len() {
        let view = plan.counterfactual(input, mask)?;
        let result = plan.execute(&view, Access::local())?;
        let reference = plan.reference(&view)?;
        if result.answer() != Some(&reference) || plan.classes()[plan.table()[mask]] != reference {
            return Err(format!(
                "audit mismatch or blocked execution at mask {mask}"
            ));
        }
        rows.push(json!({"world":mask,"answer":reference,"status":result.status(),
            "reads":result.reads(),"batches":result.receipts().iter().map(|r|r.request.batch).collect::<Vec<_>>()}));
    }
    Ok(json!({"contract":plan.report(),"rows":rows}))
}

fn replay(
    plan: &QueryPlan,
    view: &View,
    events: Vec<String>,
    access: Access,
) -> Result<Json, String> {
    if events.len() > 128 {
        return Err("at most 128 events".into());
    }
    let mut session = plan.start(view, access)?;
    let mut pending = None;
    let mut previous = None;
    let mut trace = vec![];
    let mut attempts = 0;
    for event in events {
        let value = match event.as_str() {
            "request" | "retry" => {
                let Step::Read(req) = session.poll()? else {
                    return Err("no pending batch".into());
                };
                if (event == "retry") != pending.is_some() {
                    return Err("expected retry of a pending request or a fresh request".into());
                }
                pending = Some(req.clone());
                attempts += 1;
                json!({"attempt":attempts,"request":req})
            }
            "timeout" => {
                if pending.is_none() {
                    return Err("no delivery in flight".into());
                }
                json!("unknown delivery")
            }
            "respond" => {
                let reply = session.read(&pending.take().ok_or("missing request")?)?;
                if !session.receive(reply.clone())? {
                    return Err("duplicate response".into());
                }
                previous = Some(reply.clone());
                json!(reply)
            }
            "stale" | "wrong" | "wide" => {
                let mut reply = session.read(pending.as_ref().ok_or("missing request")?)?;
                if event == "stale" {
                    reply.request.revision.push('!');
                } else if event == "wide" {
                    reply.values |= 256;
                } else {
                    reply.values ^= reply.request.batch;
                }
                let Err(message) = session.receive(reply) else {
                    return Err("invalid reply accepted".into());
                };
                json!({"rejected":message})
            }
            "duplicate" => {
                if session.receive(previous.clone().ok_or("no reply to duplicate")?)? {
                    return Err("duplicate advanced state".into());
                }
                json!("ignored")
            }
            "cancel" => {
                session.cancel();
                json!("cancelled")
            }
            "finish" => session.finish()?.report(),
            _ => return Err(format!("unknown delivery event {event}")),
        };
        trace.push(json!({"event":event,"result":value}));
    }
    let status = match session.poll()? {
        Step::Read(req) => json!({"status":"waiting","next":req}),
        Step::Done(e) => e.report(),
    };
    Ok(json!({"trace":trace,"result":status,"attempts":attempts}))
}

pub fn run(args: Vec<String>) -> Result<bool, String> {
    let [command, file, plan, view, rest @ ..] = args.as_slice() else {
        return Err(USAGE.into());
    };
    let Value::QueryPlan(plan) = host::selected(file, plan)? else {
        return Err("expected a compiled query".into());
    };
    let Value::Snapshot(view) = host::selected(file, view)? else {
        return Err("expected a snapshot".into());
    };
    let value = match (command.as_str(), rest) {
        ("audit", []) => audit(&plan, &view)?,
        ("replay", [file, options @ ..]) => {
            let mut access = Access {
                reference: false,
                ..Access::local()
            };
            let mut opts = options.iter();
            while let Some(arg) = opts.next() {
                match arg.as_str() {
                    "--allow-reference" if !access.reference => access.reference = true,
                    "--readable" if access.readable == usize::MAX => {
                        access.readable = opts
                            .next()
                            .and_then(|n| n.parse::<u8>().ok())
                            .ok_or(USAGE)? as usize;
                    }
                    _ => return Err(USAGE.into()),
                }
            }
            let bytes = fs::read(file).map_err(|e| e.to_string())?;
            if bytes.len() > 8192 {
                return Err("delivery script exceeds 8 KiB".into());
            }
            replay(
                &plan,
                &view,
                serde_json::from_slice(&bytes).map_err(|e| e.to_string())?,
                access,
            )?
        }
        _ => return Err(USAGE.into()),
    };
    write_stdout(&format!("{value}\n"))
}
