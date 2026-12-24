//! What `ebo proof plan` needs from the host: the plan and its session. The
//! program is `lang/plan.ebo`.
use crate::{
    host,
    system::{
        System,
        values::{field, list, record, size, text, word},
    },
};
use ebo_runtime::{
    execution::{Access, QueryPlan, Reply, Request, Session, Step},
    lang::{Host, Tool},
    program::Value,
    view::View,
};
use serde_json::json;
use std::fs;

type Result<T> = std::result::Result<T, String>;

#[derive(Default)]
struct Plans {
    // Leaked: a command reads one of each, and its session borrows them.
    plan: Option<&'static QueryPlan>,
    view: Option<&'static View>,
    session: Option<Session<'static>>,
    pending: Option<Request>,
    previous: Option<Reply>,
    system: System,
}

impl Plans {
    fn opened(&self) -> Result<(&'static QueryPlan, &'static View)> {
        Ok((self.plan.ok_or("no plan")?, self.view.ok_or("no view")?))
    }

    fn session(&mut self) -> Result<&mut Session<'static>> {
        self.session.as_mut().ok_or_else(|| "no session".into())
    }

    fn reply(&mut self) -> Result<Reply> {
        let pending = self.pending.clone().ok_or("missing request")?;
        Ok(self.session()?.read(&pending)?)
    }

    fn perform_plan(&mut self, primitive: &str, value: &Value) -> Result<Option<Value>> {
        Ok(Some(match primitive {
            // The answer is the number of possible inputs.
            "openPlan" => {
                let file = word(field(value, "file")?)?;
                let plan = host::selected(file, word(field(value, "plan")?)?)?;
                let Value::QueryPlan(plan) = plan else {
                    return Err("expected a compiled query".into());
                };
                let view = host::selected(file, word(field(value, "view")?)?)?;
                let Value::Snapshot(view) = view else {
                    return Err("expected a snapshot".into());
                };
                self.plan = Some(Box::leak(Box::new(plan)));
                self.view = Some(Box::leak(Box::new(view)));
                Value::Integer(self.opened()?.0.table().len() as i64)
            }
            // One input, run and checked against the reference.
            "world" => {
                let (plan, input) = self.opened()?;
                let mask = size(value)?;
                let view = plan.counterfactual(input, mask)?;
                let result = plan.execute(&view, Access::local())?;
                let reference = plan.reference(&view)?;
                if result.answer() != Some(&reference)
                    || plan.classes()[plan.table()[mask]] != reference
                {
                    return Err(format!(
                        "audit mismatch or blocked execution at mask {mask}"
                    ));
                }
                let batches = result.receipts().iter().map(|r| r.request.batch);
                text(
                    json!({"world":mask,"answer":reference,"status":result.status(),
                        "reads":result.reads(),"batches":batches.collect::<Vec<_>>()})
                    .to_string(),
                )
            }
            "contract" => text(json!(self.opened()?.0.report()).to_string()),
            "byte" => word(value)?
                .parse::<u8>()
                .map_or(Value::Null, |n| Value::Integer(n.into())),
            // The answer is the script's events.
            "startReplay" => {
                let mut access = Access {
                    reference: matches!(field(value, "reference")?, Value::Bool(true)),
                    ..Access::local()
                };
                if let n @ Value::Integer(_) = field(value, "readable")? {
                    access.readable = size(n)?;
                }
                let bytes = fs::read(word(field(value, "file")?)?).map_err(|e| e.to_string())?;
                if bytes.len() > 8192 {
                    return Err("delivery script exceeds 8 KiB".into());
                }
                let events: Vec<String> =
                    serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
                if events.len() > 128 {
                    return Err("at most 128 events".into());
                }
                let (plan, view) = self.opened()?;
                self.session = Some(plan.start(view, access)?);
                list(events.into_iter().map(text))
            }
            "poll" => {
                let step = self.session()?.poll()?;
                let (request, report) = match step {
                    Step::Read(request) => {
                        let shown = json!(request).to_string();
                        (text(shown), Value::Null)
                    }
                    Step::Done(e) => (Value::Null, text(e.report().to_string())),
                };
                record([("request", request), ("report", report)])
            }
            "keep" => {
                let Step::Read(request) = self.session()?.poll()? else {
                    return Err("no pending batch".into());
                };
                let shown = json!(request).to_string();
                self.pending = Some(request);
                text(shown)
            }
            "respond" => {
                let reply = self.reply()?;
                self.pending = None;
                if !self.session()?.receive(reply.clone())? {
                    return Err("duplicate response".into());
                }
                let shown = json!(reply).to_string();
                self.previous = Some(reply);
                text(shown)
            }
            // A reply that must be refused. The answer says why it was.
            "forge" => {
                let mut reply = self.reply()?;
                match word(value)? {
                    "stale" => reply.request.revision.push('!'),
                    "wide" => reply.values |= 256,
                    _ => reply.values ^= reply.request.batch,
                }
                let Err(message) = self.session()?.receive(reply) else {
                    return Err("invalid reply accepted".into());
                };
                text(message.to_string())
            }
            "duplicate" => {
                let reply = self.previous.clone().ok_or("no reply to duplicate")?;
                if self.session()?.receive(reply)? {
                    return Err("duplicate advanced state".into());
                }
                Value::Null
            }
            "cancel" => {
                self.session()?.cancel();
                Value::Null
            }
            "finish" => text(self.session()?.finish()?.report().to_string()),
            _ => return Ok(None),
        }))
    }
}

impl Host for Plans {
    fn perform(&mut self, primitive: &str, value: Value) -> Result<Value> {
        match self.perform_plan(primitive, &value)? {
            Some(answer) => Ok(answer),
            None => self.system.perform(primitive, value),
        }
    }
}

pub fn run(args: Vec<String>) -> Result<bool> {
    let args = list(args.iter().map(|a| text(a.as_str())));
    Tool::named("plan").run("start", vec![args], &mut Plans::default())?;
    Ok(true)
}
