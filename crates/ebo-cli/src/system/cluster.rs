//! The parts of a placed query for the program of `ebo app cluster`. The plan
//! and its coordinator are in ebo-runtime. Processes that talk in lines are in
//! `peers`.
use super::{Result, encode, err, field, record, size, text, word};
use crate::{app::decode, host};
use ebo_runtime::{
    distributed::{Checkpoint, Command, Coordinator, Deployment, Dispatch, Event, Fragment},
    distributed::{Grant, Shard},
    program::Value,
    view::View,
};
use serde::{Serialize, de::DeserializeOwned};
use std::rc::Rc;

#[derive(Default)]
pub struct Cluster {
    /// What the coordinator reads and how far it is.
    job: Option<(&'static Deployment, &'static View, Coordinator<'static>)>,
    shard: Option<Shard>,
}

fn write(value: &impl Serialize) -> Result<Value> {
    decode(serde_json::to_value(value).map_err(err)?)
}

fn read<T: DeserializeOwned>(value: &Value) -> Result<T> {
    serde_json::from_value(encode(value.clone())?).map_err(err)
}

fn parse<T: DeserializeOwned>(value: &Value) -> Result<T> {
    serde_json::from_str(word(value)?).map_err(err)
}

fn plan(value: &Value) -> Result<&Rc<Deployment>> {
    match value {
        Value::Deployment(plan) => Ok(plan),
        _ => Err("expected a deployment".into()),
    }
}

fn progress(checkpoint: &Checkpoint) -> Result<Value> {
    Ok(record([
        ("checkpoint", write(checkpoint)?),
        ("stamp", text(checkpoint.stamp())),
    ]))
}

/// A value that a program defines, which has to be of this kind.
pub fn selected(value: &Value) -> Result<Value> {
    let kind = word(field(value, "kind")?)?;
    let found = host::selected(word(field(value, "file")?)?, word(field(value, "name")?)?)?;
    match (&found, kind) {
        (Value::Deployment(_), "deployment") | (Value::Snapshot(_), "snapshot") => Ok(found),
        _ => Err(format!("expected a {kind}")),
    }
}

impl Cluster {
    pub fn perform(&mut self, primitive: &str, value: &Value) -> Result<Value> {
        match primitive {
            "clusterAudit" => return decode(plan(value)?.audit()?),
            "clusterSite" => {
                let site = plan(field(value, "plan")?)?.site(word(field(value, "name")?)?)?;
                return Ok(Value::Integer(site as i64));
            }
            "clusterGrant" => return write(&parse::<Grant>(value)?),
            "clusterStamp" => return Ok(text(read::<Checkpoint>(value)?.stamp())),
            "clusterFragment" => return write(&parse::<Fragment>(value)?),
            // The coordinator refers to the plan and the data, so they stay
            // until the process ends.
            "openCluster" => {
                let plan: &'static _ = Box::leak(Box::new(plan(field(value, "plan")?)?.clone()));
                let Value::Snapshot(view) = field(value, "view")? else {
                    return Err("expected a snapshot".into());
                };
                let view: &'static _ = Box::leak(Box::new(view.clone()));
                let grant = read(field(value, "grant")?)?;
                let job = match field(value, "checkpoint")? {
                    Value::Null => plan.start(view, &grant)?,
                    known => plan.resume(view, &grant, &read(known)?)?,
                };
                let now = progress(job.checkpoint())?;
                self.job = Some((plan, view, job));
                return Ok(now);
            }
            "shard" => {
                let shard = parse::<Shard>(value)?;
                shard.validate()?;
                self.shard = Some(shard);
                return Ok(Value::Null);
            }
            "shardAnswer" => {
                let shard = self.shard.as_ref().ok_or("there is no shard")?;
                return write(&shard.respond(&parse::<Command>(value)?)?);
            }
            _ => {}
        }
        let (plan, view, job) = self.job.as_mut().ok_or("no cluster is open")?;
        match primitive {
            "clusterDispatch" => {
                let (done, send) = match job.dispatch()? {
                    Dispatch::Done(result) => (decode(result)?, Value::Null),
                    Dispatch::Send(commands) => (Value::Null, write(&commands)?),
                };
                Ok(record([("done", done), ("send", send)]))
            }
            "clusterShard" => write(&job.shard(size(value)?)?),
            // The answer is null if the event is known already.
            "clusterRecord" => match job.record(read::<Event>(value)?)? {
                true => progress(job.checkpoint()),
                false => Ok(Value::Null),
            },
            "clusterCost" => write(&job.cost()),
            "clusterReference" => write(&plan.query().reference(view)?),
            _ => Err(format!("unknown primitive {primitive}")),
        }
    }
}
