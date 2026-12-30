//! Coordinator for an immutable read tree. The event log is sufficient to
//! reproduce a partial batch. Recovery replays it under a new host grant.
use crate::program::execution::{Detail, Execution, Kind, Phase, Task, Work, WorkUnit};
use super::{Command, Deployment, Fragment, Json, Result, Shard, digest, json};
use crate::{
    execution::{Access, Answer, Reply, Request, Session, Step, revision},
    view::View,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Supplied by the host. A placement describes desired access only.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Grant {
    pub grants: BTreeMap<String, usize>,
    #[serde(default)]
    pub allow_reference: bool,
    #[serde(default)]
    pub offline: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Event {
    Received { reply: Fragment },
    Lost { request: Command },
}

impl Event {
    fn command(&self) -> &Command {
        match self {
            Self::Received { reply } => &reply.command,
            Self::Lost { request } => request,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Checkpoint {
    format: String,
    deployment: String,
    revision: String,
    initial_down: usize,
    events: Vec<Event>,
}

impl Checkpoint {
    pub fn events(&self) -> &[Event] {
        &self.events
    }
    pub fn revision(&self) -> &str {
        &self.revision
    }
    pub fn extends(&self, previous: &Self) -> bool {
        self.format == previous.format
            && self.deployment == previous.deployment
            && self.revision == previous.revision
            && self.initial_down == previous.initial_down
            && self.events.len() == previous.events.len() + 1
            && self.events.starts_with(&previous.events)
    }
    pub fn stamp(&self) -> String {
        digest(self)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Dispatch {
    Send(Vec<Command>),
    Done(Json),
}

/// A pure placement result. Preserve the typed observation independently
/// of its serialized explanation, including an unknown or absent answer.
#[derive(Debug)]
pub struct Preview {
    report: Json,
    answer: Option<Answer>,
}

impl Preview {
    pub fn report(&self) -> &Json {
        &self.report
    }
    pub fn answer(&self) -> Option<&Answer> {
        self.answer.as_ref()
    }
}

/// Only the coordinator observes the exchange. Waiting begins at dispatch,
/// and completion requires a verified local receipt. No worker clocks or
/// projected values enter the journal.
struct Observation {
    // Drop outstanding waits before closing the root, including on unwind.
    waiting: BTreeMap<usize, Task>,
    root: Task,
    // The most recent loss for each of the protocol's eight possible reads.
    lost: [Option<usize>; 8],
    replaying: bool,
}

impl Observation {
    fn open(journal: &Execution) -> Option<Box<Self>> {
        let mut root = journal.task(Kind::Distributed, None, None, vec![], Work::Unknown)?;
        root.start(None);
        Some(Box::new(Self {
            waiting: BTreeMap::new(),
            root,
            lost: [None; 8],
            replaying: false,
        }))
    }

    fn dispatch(&mut self, command: &Command, batch: usize, answered: usize) {
        let mut retry_of = Vec::new();
        for (bit, lost) in self.lost.iter().enumerate() {
            if command.mask & (1 << bit) != 0
                && let Some(id) = lost
                && !retry_of.contains(id)
            {
                retry_of.push(*id);
            }
        }
        let detail = Detail::Shard {
            round: command.round,
            site: command.site,
            attempt: command.attempt,
            reads: super::bits(batch)
                .enumerate()
                .filter_map(|(i, bit)| (command.mask & bit != 0).then_some(i + 1))
                .collect(),
            retry_of,
            replayed: self.replaying,
        };
        if let Some(mut task) = self.root.child(Kind::ShardRequest, detail, round_work(batch, answered)) {
            task.wait_for_reply();
            self.waiting.insert(command.site, task);
        }
    }

    fn record(&mut self, command: &Command, lost: bool, work: Work) {
        let Some(task) = self.waiting.remove(&command.site) else { return };
        let phase = if lost {
            for (bit, prior) in self.lost.iter_mut().enumerate() {
                if command.mask & (1 << bit) != 0 {
                    *prior = Some(task.id());
                }
            }
            Phase::Lost
        } else if self.replaying {
            Phase::Replayed
        } else {
            Phase::Accepted
        };
        task.finish(phase, None, work);
    }

    fn close(mut self, phase: Phase) {
        self.waiting.clear();
        self.root.finish(phase, None, Work::Unknown);
    }
}

fn round_work(batch: usize, answered: usize) -> Work {
    Work::Exact {
        unit: WorkUnit::RoundReads,
        accepted: answered.count_ones() as usize,
        total: batch.count_ones() as usize,
    }
}

pub struct Coordinator<'a> {
    observation: Option<Box<Observation>>,
    plan: &'a Deployment,
    view: &'a View,
    session: Session<'a>,
    allow_reference: bool,
    checkpoint: Checkpoint,
    down: usize,
    pending: Vec<Command>,
    current: Option<Request>,
    answered: usize,
    values: usize,
    cost: u64,
    done: Option<(Json, Option<Answer>)>,
}

impl Deployment {
    pub fn start<'a>(&'a self, view: &'a View, grant: &Grant) -> Result<Coordinator<'a>> {
        for site in grant.grants.keys() {
            self.site(site)?;
        }
        for (i, site) in self.sites.iter().enumerate() {
            let mask = grant.grants.get(&site.name).copied().unwrap_or(0);
            if mask > 255 || self.copies[i] & !mask != 0 {
                return Err(format!("denied projection for {}", site.name));
            }
        }
        let mut down = 0;
        for name in &grant.offline {
            down |= 1 << self.site(name)?;
        }
        let checkpoint = Checkpoint {
            format: "ebo/checkpoint/1".into(),
            deployment: self.id.clone(),
            revision: revision(view),
            initial_down: down,
            events: vec![],
        };
        let session = self.query.start(
            view,
            Access {
                reference: grant.allow_reference,
                ..Access::local()
            },
        )?;
        Ok(Coordinator {
            observation: None,
            plan: self,
            view,
            session,
            allow_reference: grant.allow_reference,
            checkpoint,
            down,
            pending: vec![],
            current: None,
            answered: 0,
            values: 0,
            cost: 0,
            done: None,
        })
    }

    /// A fresh journal belongs to one coordinator lifetime.
    pub fn start_observed<'a>(
        &'a self,
        view: &'a View,
        grant: &Grant,
        journal: &Execution,
    ) -> Result<Coordinator<'a>> {
        let observation = Observation::open(journal);
        match self.start(view, grant) {
            Ok(mut job) => {
                job.observation = observation;
                Ok(job)
            }
            Err(error) => {
                if let Some(observer) = observation {
                    observer.close(Phase::Failed);
                }
                Err(error)
            }
        }
    }

    /// Revalidate each checkpoint entry under the new grant. Replayed
    /// receipts count toward the restored round, never as new worker runs.
    pub fn resume_observed<'a>(
        &'a self,
        view: &'a View,
        grant: &Grant,
        checkpoint: &Checkpoint,
        journal: &Execution,
    ) -> Result<Coordinator<'a>> {
        let mut job = self.start_observed(view, grant, journal)?;
        if let Some(observer) = &mut job.observation {
            observer.replaying = true;
        }
        if let Err(error) = self.restore(&mut job, checkpoint) {
            job.close_observation(Phase::Failed);
            return Err(error);
        }
        if let Some(observer) = &mut job.observation {
            observer.replaying = false;
            // A partial checkpoint has real outstanding work. Only its
            // verified prefix belongs to the historical replay.
            if let Some(batch) = &job.current {
                for command in &job.pending {
                    observer.dispatch(command, batch.batch, job.answered);
                }
            }
        }
        Ok(job)
    }

    pub fn resume<'a>(
        &'a self,
        view: &'a View,
        grant: &Grant,
        checkpoint: &Checkpoint,
    ) -> Result<Coordinator<'a>> {
        let mut next = self.start(view, grant)?;
        self.restore(&mut next, checkpoint)?;
        Ok(next)
    }

    fn restore(&self, next: &mut Coordinator<'_>, checkpoint: &Checkpoint) -> Result<()> {
        let current = next.checkpoint();
        if current.format != checkpoint.format
            || current.deployment != checkpoint.deployment
            || current.revision != checkpoint.revision
            || current.initial_down != checkpoint.initial_down
            || checkpoint.events.len() > 12
        {
            return Err("checkpoint has a different contract, revision or initial outage".into());
        }
        for event in &checkpoint.events {
            if !next.record(event.clone())? {
                return Err("duplicate event in checkpoint".into());
            }
        }
        Ok(())
    }

    /// Pure in-process preview. No transport or grants escape this call.
    pub fn preview(&self, view: &View, offline: Vec<String>) -> Result<Json> {
        Ok(self.simulate(view, offline)?.report)
    }

    pub fn simulate(&self, view: &View, offline: Vec<String>) -> Result<Preview> {
        let host = Grant {
            grants: self
                .sites
                .iter()
                .map(|site| (site.name.clone(), site.allowed))
                .collect(),
            offline,
            allow_reference: false,
        };
        let mut job = self.start(view, &host)?;
        loop {
            match job.dispatch()? {
                Dispatch::Done(result) => {
                    return Ok(Preview {
                        report: json!({"domain":"preview","result":result,"progress":job.checkpoint(),"cost":job.cost()}),
                        answer: job.answer().cloned(),
                    });
                }
                Dispatch::Send(requests) => {
                    for req in requests {
                        let reply = job.shard(req.site)?.respond(&req)?;
                        job.record(Event::Received { reply })?;
                    }
                }
            }
        }
    }
}

impl Coordinator<'_> {
    pub fn answer(&self) -> Option<&Answer> {
        self.done.as_ref()?.1.as_ref()
    }
    pub fn checkpoint(&self) -> &Checkpoint {
        &self.checkpoint
    }
    pub fn cost(&self) -> u64 {
        self.cost
    }

    pub fn shard(&self, site: usize) -> Result<Shard> {
        if !self.pending.iter().any(|p| p.site == site) {
            return Err("worker is not requested on this branch".into());
        }
        let mask = self.plan.copies[site];
        Ok(Shard {
            deployment: self.plan.id.clone(),
            revision: self.checkpoint.revision.clone(),
            site,
            mask,
            values: self.plan.query.project(self.view, mask),
        })
    }

    /// End this observation interval at a durable checkpoint. Retire
    /// outstanding waits without labelling them as confirmed cancellations.
    /// The caller is responsible for ending the worker processes.
    pub fn pause_observation(&mut self) {
        if let Some(mut observer) = self.observation.take() {
            let progress = self.current.as_ref()
                .map_or(Work::Unknown, |batch| round_work(batch.batch, self.answered));
            for task in std::mem::take(&mut observer.waiting).into_values() {
                task.finish(Phase::Paused, None, progress);
            }
            observer.close(Phase::Paused);
        }
    }

    /// Cancel at the coordinator boundary. Outstanding replies lose their
    /// authority. A retained checkpoint may be resumed in a separate run.
    pub fn cancel(&mut self) {
        if self.done.is_none() {
            self.pending.clear();
            self.current = None;
            self.session.cancel();
            self.close_observation(Phase::Cancelled);
        }
    }

    fn close_observation(&mut self, phase: Phase) {
        if let Some(observer) = self.observation.take() {
            observer.close(phase);
        }
    }

    pub fn dispatch(&mut self) -> Result<Dispatch> {
        let result = self.dispatch_inner();
        if self.observation.as_ref().is_some_and(|observer| !observer.replaying) {
            match &result {
                Ok(Dispatch::Done(report)) => {
                    self.close_observation(match report["status"].as_str() {
                        Some("executed") => Phase::Completed,
                        Some("fallback") => Phase::Fallback,
                        Some("residual") => Phase::Residual,
                        Some("cancelled") => Phase::Cancelled,
                        _ => Phase::Failed,
                    });
                }
                Err(_) => self.close_observation(Phase::Failed),
                Ok(Dispatch::Send(_)) => {}
            }
        }
        result
    }

    fn dispatch_inner(&mut self) -> Result<Dispatch> {
        if let Some((done, _)) = &self.done {
            return Ok(Dispatch::Done(done.clone()));
        }
        if !self.pending.is_empty() {
            return Ok(Dispatch::Send(self.pending.clone()));
        }
        if self.current.is_none() {
            match self.session.poll()? {
                Step::Done(exec) => {
                    let report = exec.report();
                    self.done = Some((report.clone(), exec.answer().cloned()));
                    return Ok(Dispatch::Done(report));
                }
                Step::Read(req) => self.current = Some(req),
            }
        }
        let req = self.current.as_ref().expect("active request");
        let remaining = req.batch & !self.answered;
        let route = match self.plan.route(remaining, self.down) {
            Ok(route) => route,
            Err(reason) => {
                let reference = if self.allow_reference {
                    Some(self.plan.query.reference(self.view)?)
                } else {
                    None
                };
                let report = json!({"status":if reference.is_some(){"fallback"}else{"residual"},
                    "plan":req.plan,"revision":req.revision,"reason":reason,"unavailable":remaining,"answer":reference});
                self.done = Some((report.clone(), reference));
                return Ok(Dispatch::Done(report));
            }
        };
        // The command contains only this worker's projection of the batch.
        let attempt = 1 + (self.down & !self.checkpoint.initial_down).count_ones() as usize;
        for (site, mask) in route.parts.into_iter().enumerate() {
            if mask != 0 {
                self.pending.push(Command {
                    deployment: self.plan.id.clone(),
                    revision: req.revision.clone(),
                    site,
                    round: req.round,
                    attempt,
                    mask,
                });
            }
        }
        if let Some(observer) = &mut self.observation
            && !observer.replaying
        {
            for command in &self.pending {
                observer.dispatch(command, req.batch, self.answered);
            }
        }
        Ok(Dispatch::Send(self.pending.clone()))
    }

    /// Exact repeats are inert. A conflicting duplicate, unsolicited bit
    /// or mixed revision must leave the last valid prefix unchanged.
    pub fn record(&mut self, event: Event) -> Result<bool> {
        if self.checkpoint.events.contains(&event) {
            return Ok(false);
        }
        let req = event.command();
        if self.pending.is_empty() {
            self.dispatch()?;
        }
        let pos = self
            .pending
            .iter()
            .position(|x| x == req)
            .ok_or("stale or unsolicited worker reply")?;
        let site = &self.plan.sites[req.site];
        if let Event::Received { reply } = &event {
            if &self.shard(req.site)?.respond(req)? != reply {
                return Err("worker fragment disagrees with installed projection".into());
            }
        }
        if let Some(observer) = &mut self.observation
            && observer.replaying
            && let Some(batch) = &self.current
        {
            observer.dispatch(req, batch.batch, self.answered);
        }
        if let Event::Received { reply } = &event {
            self.answered |= req.mask;
            self.values |= reply.values;
        } else {
            self.down |= 1 << req.site;
        }
        self.cost += site.start + site.read * u64::from(req.mask.count_ones());
        let command = self.pending.remove(pos);
        let work = self.observation.as_ref().and_then(|_| self.current.as_ref())
            .map(|batch| round_work(batch.batch, self.answered));
        if let Some(batch) = &self.current
            && self.answered == batch.batch
        {
            self.session.receive(Reply {
                request: batch.clone(),
                values: self.values,
            })?;
            self.current = None;
            self.answered = 0;
            self.values = 0;
        }
        if let (Some(observer), Some(work)) = (&mut self.observation, work) {
            observer.record(&command, matches!(event, Event::Lost { .. }), work);
        }
        self.checkpoint.events.push(event);
        Ok(true)
    }
}
