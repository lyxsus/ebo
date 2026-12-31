//! Read-only observation grants for isolated, concurrent Ebo evaluations.
//! Only the host can register work and answer its page requests. The observer
//! receives bounded metadata from the live journal, never a channel or result.
use super::*;
use crate::program::execution::Work;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread::{self, JoinHandle};

const MAX_RUNS: usize = 4;
const MAX_COUNTERS: usize = 32;

// The host grants equality of immutable input versions, never their keys.
// Each watch has a fresh scope with the same app, fuel and initial state.
// The shape of ctx::resources is observable even when a page is never read.
struct Provenance {
    code: String,
    counts: Vec<usize>,
    program: usize,
    inputs: Vec<usize>,
    reads: Vec<Json>,
}

type PageDigests = BTreeMap<(usize, usize), [u8; 32]>;

enum Event {
    Read {
        request: usize,
        file: usize,
        page: usize,
        reply: Sender<String>,
    },
    End(Result<Json>),
    Cancelled {
        base: usize,
        request: usize,
    },
}

struct Run {
    name: String,
    cancellable: bool,
    publish: bool,
    published: Option<usize>,
    provenance: Option<Provenance>,
    journal: Journal,
    updates: Option<Receiver<Event>>,
    current: Option<Event>,
    worker: Option<JoinHandle<()>>,
}

impl Drop for Run {
    fn drop(&mut self) {
        // Disconnect both a pending request and any request still in transit
        // before joining. A dropped observer cannot strand a waiting worker.
        self.current.take();
        self.updates.take();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl Run {
    fn start(name: String, opening: String, source: String) -> Result<Self> {
        let journal = Journal::with_lowered_calls(None);
        let writer = journal.clone();
        let (tx, rx) = mpsc::channel();
        let worker = thread::Builder::new()
            .name("ebo-watched-cell".into())
            .stack_size(16 * 1024 * 1024)
            .spawn(move || {
                // No Rc-backed interpreter value crosses the thread boundary.
                let next = std::cell::Cell::new(0usize);
                let read = |file, page| {
                    let request = next.get() + 1;
                    if request > 256 {
                        return Err("watched read limit".into());
                    }
                    next.set(request);
                    let (reply, answer) = mpsc::channel();
                    tx.send(Event::Read {
                        request,
                        file,
                        page,
                        reply,
                    })
                    .map_err(|_| "observer closed")?;
                    answer.recv().map_err(|_| "observer closed".into())
                };
                let result = (|| {
                    let mut session = ScopeSession::default();
                    session.request(&opening)?;
                    let turn = json!({"op":"turn","id":0,"source":source});
                    session.request_observed(&turn.to_string(), &read, Some(&writer))
                })();
                let _ = tx.send(Event::End(result));
            })
            .map_err(|err| err.to_string())?;
        Ok(Self {
            name,
            cancellable: false,
            publish: false,
            published: None,
            provenance: None,
            journal,
            updates: Some(rx),
            current: None,
            worker: Some(worker),
        })
    }

    fn refresh(&mut self, wait: bool) {
        if self.current.is_some() {
            return;
        }
        let rx = self.updates.as_ref().unwrap();
        let update = if wait {
            rx.recv().ok()
        } else {
            match rx.try_recv() {
                Ok(event) => Some(event),
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => None,
            }
        };
        self.current =
            Some(update.unwrap_or_else(|| Event::End(Err("worker disconnected".into()))));
    }

    fn view(&mut self) -> Json {
        self.refresh(false);
        let mut snapshot = self.journal.snapshot();
        // A pending read cannot advance without a host reply. If a worker
        // reached a boundary during sampling, take its stable snapshot.
        if self.current.is_none() {
            self.refresh(false);
            if self.current.is_some() {
                snapshot = self.journal.snapshot();
            }
        }
        let phase = match &self.current {
            None => "running",
            Some(Event::Read { .. }) => "waiting",
            Some(Event::End(Ok(r))) if r.get("error").is_none() => "completed",
            Some(Event::End(_)) => "failed",
            Some(Event::Cancelled { .. }) => "cancelled",
        };
        let mut counters = vec![];
        let mut truncated = 0;
        for entry in snapshot.tasks.values() {
            if matches!(entry.work, Work::Unknown) {
                continue;
            }
            if counters.len() == MAX_COUNTERS {
                truncated += 1;
                continue;
            }
            counters.push(
                json!({"task":entry.task,"kind":entry.kind,"phase":entry.phase,"work":entry.work}),
            );
        }
        let mut view = json!({"name":self.name,"phase":phase,"cursor":snapshot.sequence,
            "omitted":snapshot.omitted_tasks,"truncated":truncated,"counters":counters});
        if self.cancellable {
            view["cancellable"] = json!(true);
        }
        if let Some(p) = &self.provenance {
            view["provenance"] = json!({"program":p.program, "reads":p.reads,
                "complete":phase == "completed"});
        }
        view
    }

    fn boundary(&mut self) -> Json {
        self.refresh(true);
        let mut output = json!({"run":self.view()});
        match self.current.as_ref().unwrap() {
            Event::Read {
                request,
                file,
                page,
                ..
            } => {
                output["pending"] = json!({"request":request,"file":file,"page":page});
            }
            Event::End(Ok(reply)) => output["result"] = reply.clone(),
            Event::End(Err(err)) => output["failure"] = json!(err),
            Event::Cancelled { base, request } => {
                output["cancelled"] = json!({"base":base,"request":request})
            }
        }
        output
    }

    fn supply(&mut self, request: usize, data: &str, pages: &mut PageDigests) -> Result<Json> {
        self.refresh(false);
        let Some(Event::Read {
            request: id,
            file,
            page,
            reply,
        }) = &self.current
        else {
            return Err("no matching pending read".into());
        };
        if *id != request {
            return Err("no matching pending read".into());
        }
        if let Some(p) = &mut self.provenance {
            let input = p.inputs[*file];
            let key = (input, *page);
            let digest: [u8; 32] = Sha256::digest(data.as_bytes()).into();
            if pages.get(&key).is_some_and(|prior| prior != &digest) {
                return Err("conflicting page for immutable input".into());
            }
            reply
                .send(data.to_owned())
                .map_err(|_| "worker disconnected")?;
            pages.insert(key, digest);
            p.reads.push(json!({"slot":file,"input":input,"page":page}));
        } else {
            reply
                .send(data.to_owned())
                .map_err(|_| "worker disconnected")?;
        };
        self.current.take();
        Ok(json!({"delivered":request}))
    }
}

#[derive(Default)]
pub(super) struct Watches {
    runs: Vec<Run>,
    origins: BTreeMap<String, (usize, usize)>,
    pages: PageDigests,
    allowance: Option<usize>,
    subscription: Option<Subscription>,
}

// Freeze the installing frame and its authorized journal set. A monitor can
// neither observe the observer's own events nor acquire future job grants.
struct Subscription {
    context: ExecutionContext,
    cursors: Vec<usize>,
}

impl Watches {
    pub(super) fn active_revision(&self) -> usize {
        self.subscription.as_ref().map_or(0, |s| s.context.step)
    }

    // Cancellation is cooperative at the page boundary. The waiting worker
    // cannot resume until this owner supplies the page or closes its channel.
    pub(super) fn cancel_run(&mut self, name: &str, cursor: usize) -> Result<Json> {
        let run = self
            .runs
            .iter_mut()
            .find(|r| r.name == name && r.cancellable)
            .ok_or("cancellation not granted")?;
        run.refresh(false);
        let (request, duplicate) = match run.current.as_ref() {
            Some(Event::Cancelled { base, request }) if *base == cursor => (*request, true),
            Some(Event::Read { request, .. }) if run.journal.cell_summary().events == cursor => {
                (*request, false)
            }
            _ => return Err("stale cursor or no cancellable input boundary".into()),
        };
        if !duplicate {
            run.current.take();
            run.updates.take();
            let worker = run.worker.take().ok_or("missing worker")?;
            if worker.join().is_err() {
                run.current = Some(Event::End(Err("worker disconnected".into())));
                return Err("worker terminated without acknowledgement".into());
            }
            run.current = Some(Event::Cancelled {
                base: cursor,
                request,
            });
        }
        Ok(
            json!({"name":name,"phase":"cancelled","base":cursor,"request":request,
            "cursor":run.journal.cell_summary().events,"duplicate":duplicate}),
        )
    }

    // A separate, explicit release grant for one terminal value. A graph
    // observation alone never authorizes access to the worker's result.
    pub(super) fn publish(
        &mut self,
        name: &str,
        base: usize,
        generation: &mut usize,
        bytes: usize,
    ) -> Result<Json> {
        let run = self
            .runs
            .iter_mut()
            .find(|r| r.name == name && r.publish)
            .ok_or("publication not granted")?;
        if let Some(id) = run.published {
            return Ok(json!({"duplicate":id}));
        }
        if base != *generation {
            return Err("stale publication".into());
        }
        let view = run.view();
        let Some(Event::End(Ok(result))) = &run.current else {
            return Err("result unavailable".into());
        };
        if view["phase"] != "completed" || result.get("value").is_none() {
            return Err("result unavailable".into());
        }
        let id = *generation + 1;
        let update =
            json!({"id":id,"base":base,"job":name,"cursor":view["cursor"],"value":result["value"]});
        let size = update.to_string().len();
        if size > bytes.min(1500) {
            return Err("publication exceeds disclosure budget".into());
        }
        *generation = id;
        run.published = Some(id);
        Ok(json!({"update":update,"bytes":size}))
    }
    pub(super) fn grant_subscriptions(&mut self, bytes: usize) -> Result<()> {
        if !(1..=1500).contains(&bytes) {
            return Err("invalid subscription byte allowance".into());
        }
        self.allowance = Some(bytes);
        Ok(())
    }

    pub(super) fn install(&mut self, context: &ExecutionContext) -> Result<()> {
        if self.allowance.is_none() || self.runs.is_empty() {
            return Err("subscription requires a grant and watched jobs".into());
        }
        let cursors = self
            .runs
            .iter()
            .map(|r| r.journal.cell_summary().events)
            .collect();
        self.subscription = Some(Subscription {
            context: context.clone(),
            cursors,
        });
        Ok(())
    }

    pub(super) fn remove(&mut self) -> Result<()> {
        self.subscription.take().ok_or("no active subscription")?;
        Ok(())
    }

    pub(super) fn poll(
        &mut self,
        root: &mut Researcher,
        revision: usize,
        bytes: usize,
    ) -> Result<Json> {
        let sub = self.subscription.as_mut().ok_or("no active subscription")?;
        if revision != sub.context.step {
            return Err("stale subscription revision".into());
        }
        let allowance = self.allowance.as_mut().ok_or("subscriptions not granted")?;
        let mut cursors = sub.cursors.clone();
        let mut events = Vec::new();
        for (run, cursor) in self.runs.iter().zip(&mut cursors) {
            // Check coverage before and after reading. A truncated journal is
            // never treated as proof that a requested change did not occur.
            let batch = run.journal.read(*cursor, std::time::Duration::ZERO);
            if run.journal.cell_summary().omitted != 0 || events.len() + batch.events.len() > 256 {
                return Err("subscription coverage incomplete or batch exceeds 256 events".into());
            }
            for e in batch.events {
                if e.sequence != *cursor + 1 {
                    return Err("subscription sequence gap".into());
                }
                *cursor = e.sequence;
                events.push(json!({"job":run.name,"sequence":e.sequence,"task":e.task,
                    "parent":e.parent,"kind":e.kind,"phase":e.phase,"work":e.work,
                    "dependencies":e.dependencies}));
            }
        }
        if events.is_empty() {
            return Ok(json!({"revision":revision,"events":0,"bytes":0}));
        }
        if root.left < 2 {
            return Err("subscription needs one turn plus a reserved response".into());
        }
        // Charge rejected callbacks too. The isolated invocation has no page
        // reader, observation journal, control dispatch or persistent writes.
        root.left -= 1;
        let input = data_json::parse(&json!(events).to_string())?;
        let code = Value::String("prev::monitor(ctx::input)".into());
        let (_, out) = sub.context.advance(&code, Some(&input))?;
        let Value::Record(info) = field(&out, "info")? else {
            unreachable!()
        };
        if !info.is_empty() {
            return Err("monitor must return a plain list without controls".into());
        }
        let value = field(&out, "value")?;
        let Value::List(items) = value else {
            return Err("monitor must return a list".into());
        };
        let mut receipt = json!({"revision":revision,"events":events.len(),"bytes":0,
            "fuel":integer(field(&out,"fuel")?)?,"from":sub.cursors,"to":cursors});
        if !items.is_empty() {
            let value = preview(value, 0)?;
            let size = value.to_string().len();
            if size > bytes.min(*allowance) {
                return Err("subscription disclosure budget exceeded".into());
            }
            *allowance -= size;
            receipt["bytes"] = json!(size);
            receipt["value"] = value;
        }
        sub.cursors = cursors;
        Ok(receipt)
    }

    pub(super) fn snapshot(&mut self) -> Result<Value> {
        let views = self.runs.iter_mut().map(Run::view).collect::<Vec<_>>();
        data_json::parse(&json!(views).to_string())
    }

    pub(super) fn request(
        &mut self,
        op: &str,
        req: &Fields,
        root: Option<&mut Researcher>,
    ) -> Result<Json> {
        let name = text(field(req, "name")?)?;
        if name.is_empty()
            || name.len() > 64
            || !name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
        {
            return Err("invalid watched name".into());
        }
        if op == "watch" {
            known(
                req,
                &[
                    "op",
                    "name",
                    "source",
                    "pages",
                    "origins",
                    "publish",
                    "cancellable",
                ],
            )?;
            let publish = match req.get("publish") {
                Some(Value::Bool(b)) => *b,
                None => false,
                _ => return Err("invalid publication grant".into()),
            };
            let cancellable = match req.get("cancellable") {
                Some(Value::Bool(b)) => *b,
                None => false,
                _ => return Err("invalid cancellation grant".into()),
            };
            let root = root.ok_or("research finished")?;
            if self.runs.len() >= MAX_RUNS
                || root.left < 2
                || self.runs.iter().any(|r| r.name == name)
            {
                return Err("duplicate or over-budget watch".into());
            }
            let code = source(field(req, "source")?, 16_384)?;
            let counts = list(field(req, "pages")?)?
                .iter()
                .map(integer)
                .collect::<Result<Vec<_>>>()?;
            if counts.len() > ITEMS {
                return Err("watched manifest too large".into());
            }
            let scope = &root.context.scope;
            let opening = json!({"op":"research","app":scope.app.root,"modules":scope.app.modules,
                "fuel":scope.fuel,"resources":counts,"paged":true,"depth":0,"turns":1});
            // Register atomically. An invalid manifest must neither spend a turn
            // nor reserve an input version for subsequent requests.
            let mut run = if let Some(keys) = req.get("origins") {
                let keys = list(keys)?;
                if keys.len() != counts.len() {
                    return Err("expected one origin per watched file".into());
                }
                let mut origins = self.origins.clone();
                let mut inputs = Vec::with_capacity(keys.len());
                for (key, count) in keys.iter().zip(&counts) {
                    let key = text(key)?;
                    if key.is_empty() || key.len() > 128 {
                        return Err("invalid watched origin".into());
                    }
                    let next = origins.len();
                    let &(input, size) = &*origins.entry(key.into()).or_insert((next, *count));
                    if size != *count {
                        return Err("conflicting page count for immutable input".into());
                    }
                    inputs.push(input);
                }
                let program = self
                    .runs
                    .iter()
                    .filter_map(|r| r.provenance.as_ref())
                    .find(|p| p.code == code && p.counts == counts)
                    .map_or(self.runs.len(), |p| p.program);
                let mut run = Run::start(name.into(), opening.to_string(), code.clone())?;
                run.provenance = Some(Provenance {
                    code,
                    counts,
                    program,
                    inputs,
                    reads: vec![],
                });
                self.origins = origins;
                run
            } else {
                Run::start(name.into(), opening.to_string(), code)?
            };
            run.publish = publish;
            run.cancellable = cancellable;
            self.runs.push(run);
            root.left -= 1;
            return Ok(json!({"started":name,"turns":root.left}));
        }
        let run = self
            .runs
            .iter_mut()
            .find(|r| r.name == name)
            .ok_or("unknown watched name")?;
        match op {
            "waitRun" => {
                known(req, &["op", "name"])?;
                Ok(run.boundary())
            }
            "supplyRun" => {
                known(req, &["op", "name", "request", "text"])?;
                run.supply(
                    integer(field(req, "request")?)?,
                    text(field(req, "text")?)?,
                    &mut self.pages,
                )
            }
            _ => Err("unknown watch operation".into()),
        }
    }
}
