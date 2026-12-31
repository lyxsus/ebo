//! Reactive declarations are immutable Ebo values. Only a host that opens a
//! process supplies events. Each owner keeps one checked evaluator and watch.
use super::execution::{Detail, Execution, Kind as Activity, Phase, Task, Work, WorkUnit};
use super::{Engine, Env, Fields, Reader, Value, calls::Args, decode, encode};
use crate::{
    algebra::Key,
    exact::Atom,
    incremental::Watch,
    reactive::{Batch, Error, Feed, Publication, Receipt, Subscription},
    view::{Data, View},
};
use ebo_modules::Program;
use ebo_syntax::{Kind, Node};
use serde_json::Value as Json;
use std::{collections::BTreeMap, rc::Rc, sync::Arc};

const DEFAULT_BYTES: usize = 1 << 20;

#[derive(Clone)]
pub struct Source {
    maps: Vec<Value>,
    watch: Rc<Watch>,
    initial: bool,
    max_bytes: usize,
}

impl Source {
    pub(super) fn reach(&self, out: &mut Vec<super::Instance>) -> super::values::Reach {
        self.maps.iter().try_for_each(|f| f.reach(out))
    }
}

pub struct Definition {
    pub(super) source: Rc<Source>,
    pub(super) handler: Value,
    state: Json,
    max_state_bytes: usize,
    max_events: usize,
}

fn limit(options: &Fields, name: &str, default: usize) -> Result<usize, String> {
    match options.get(name) {
        None => Ok(default),
        Some(Value::Integer(n)) if *n > 0 => {
            usize::try_from(*n).map_err(|_| format!("{name} exceeds the platform limit"))
        }
        _ => Err(format!("{name} must be a positive integer")),
    }
}

fn options(value: Value, names: &[&str]) -> Result<Fields, String> {
    let Value::Record(fields) = value else {
        return Err("expected a live configuration record".into());
    };
    if let Some(key) = fields.keys().find(|k| !names.contains(&k.as_str())) {
        return Err(format!("unknown live option {key}"));
    }
    Ok(fields)
}

fn checked_watch(watch: &Watch) -> Result<(), String> {
    if watch.unproven() || watch.incomplete() {
        return Err("unresolved subscription obligations".into());
    }
    Ok(())
}

// A shared list such as [s, s] can double its JSON size without doubling
// the space it occupies in Ebo. Reject a lower bound before expanding it.
fn bounded(value: Value, limit: usize, overflow: &str) -> Result<Json, String> {
    fn visit(v: &Value, remaining: &mut usize, depth: usize, overflow: &str) -> Result<(), String> {
        let depth = depth
            .checked_sub(1)
            .ok_or("live value is nested too deeply")?;
        let charge = |n: &mut usize, amount| -> Result<(), String> {
            *n = n.checked_sub(amount).ok_or(overflow)?;
            Ok(())
        };
        charge(remaining, 1)?;
        match v {
            Value::String(text) => charge(remaining, text.as_str().len())?,
            Value::List(items) => {
                for item in items.iter() {
                    visit(item, remaining, depth, overflow)?;
                }
            }
            Value::Record(fields) => {
                for (key, field) in fields.iter() {
                    charge(remaining, key.len())?;
                    visit(field, remaining, depth, overflow)?;
                }
            }
            _ => {}
        }
        Ok(())
    }
    let mut remaining = limit;
    visit(&value, &mut remaining, 128, overflow)?;
    let json = encode(value)?;
    // Quotes, escaping, separators and number spellings count too.
    if serde_json::to_vec(&json).map_err(|e| e.to_string())?.len() > limit {
        return Err(overflow.into());
    }
    Ok(json)
}

fn state(value: Value, bytes: usize) -> Result<Json, String> {
    let json = bounded(value, bytes, "live state exceeds maxStateBytes")?;
    // The next invocation must be able to read every accepted state.
    decode(json.clone())?;
    Ok(json)
}

impl Engine<'_> {
    pub(super) fn live_builtin(
        &mut self,
        env: &Env,
        node: &Node,
        name: &str,
        args: &Args,
    ) -> ebo_modules::Result<Value> {
        let pos = &args.positional;
        let a = self.eval(env, &pos[0])?;
        let b = self.eval(env, &pos[1])?;
        let result = match name {
            "live::map" => map(self.program, a, b),
            "subscribe" => subscribe(a, b, self.eval(env, &pos[2])?),
            "start" => {
                let limits = self.eval(env, &pos[2])?;
                start(self.program, a, b, limits)
            }
            _ => unreachable!(),
        };
        result.map_err(|e| self.error(env, node, "J001", e))
    }

    fn live_call(&mut self, f: &Value, values: Vec<Value>) -> Result<Value, String> {
        self.prune_closed_view_cache();
        self.evidence = Default::default();
        self.warnings.clear();
        self.mapping_remaining.set(super::neural::LIMIT);
        let site = self.program.module(0).parse.root();
        let args = Args {
            positional: vec![site.clone(); values.len()],
            named: BTreeMap::new(),
        };
        super::collections::local_terms(|| {
            self.invoke(&Env::default(), &site, f.clone(), &args, Some(values))
        })
        .map_err(|e| {
            if let Some(context) = &mut self.execution {
                context.cancelled = super::execution::cancelled(&e);
            }
            e.to_string()
        })
    }

    fn transform(&mut self, source: &Source, index: usize, input: Value) -> Result<Value, String> {
        let f = &source.maps[index];
        let result = self.live_call(f, vec![input]).and_then(|output| {
            let mut remaining = source.max_bytes;
            stage_size(&output, &mut remaining, 128)?;
            Ok(output)
        });
        result.map_err(|reason| {
            format!(
                "live::map stage {} ({}): {reason}",
                index + 1,
                stage_name(self.program, f)
            )
        })
    }

    fn handle(
        &mut self,
        definition: &Definition,
        current: &Record,
        revision: u64,
        input: Value,
    ) -> Result<Record, String> {
        let result = self.live_call(
            &definition.handler,
            vec![decode(current.state.clone())?, input],
        )?;
        let mut fields = options(result, &["state", "output"])?;
        let next = fields.remove("state").ok_or("handler must return state")?;
        let output = bounded(
            fields
                .remove("output")
                .ok_or("handler must return output")?,
            definition.source.max_bytes,
            "live output exceeds maxBytes",
        )?;
        Ok(Record {
            state: state(next, definition.max_state_bytes)?,
            delivered_at: Some(revision),
            output,
        })
    }
}

fn subscribe(a: Value, b: Value, config: Value) -> Result<Value, String> {
    let (Value::Snapshot(snapshot), Value::Pattern(plan)) = (a, b) else {
        return Err("subscribe expects a tracked snapshot and pattern".into());
    };
    let options = options(config, &["by", "initial", "maxBytes"])?;
    let initial = match options.get("initial") {
        None => false,
        Some(Value::Bool(b)) => *b,
        _ => return Err("initial must be a boolean".into()),
    };
    let by = match options.get("by") {
        None => Vec::new(),
        Some(Value::List(xs)) => xs
            .iter()
            .map(|v| match v {
                Value::String(s) => Ok(s.to_string()),
                _ => Err("expected a grouping column name"),
            })
            .collect::<Result<_, _>>()?,
        _ => return Err("by must be a list of column names".into()),
    };
    let max_bytes = limit(&options, "maxBytes", DEFAULT_BYTES)?;
    let watch = Watch::new(snapshot, *plan, &by).map_err(|e| e.to_string())?;
    checked_watch(&watch)?;
    Ok(Value::LiveSubscription(Rc::new(Source {
        watch: Rc::new(watch),
        maps: Vec::new(),
        initial,
        max_bytes,
    })))
}

fn callback(program: &Program, f: &Value, arity: usize) -> bool {
    let Value::Function(_, id) = f else {
        return false;
    };
    let mut groups = program
        .binding(*id)
        .statement
        .children()
        .filter(|n| n.kind() == Kind::Parameters);
    groups
        .next()
        .is_some_and(|params| params.children().count() == arity)
        && groups.next().is_none()
}

// Stage payloads stay in Ebo. Charge native value slots plus lexical bytes,
// counting repeated references each time. RDF keys keep their term identity.
fn stage_size(value: &Value, remaining: &mut usize, depth: usize) -> Result<(), String> {
    let depth = depth
        .checked_sub(1)
        .ok_or("live value is nested too deeply")?;
    fn charge(left: &mut usize, n: usize) -> Result<(), String> {
        *left = left.checked_sub(n).ok_or("live stage exceeds maxBytes")?;
        Ok(())
    }
    charge(remaining, size_of::<Value>())?;
    match value {
        Value::Null | Value::Integer(_) | Value::Bool(_) | Value::Float(_) => {}
        Value::String(s) => charge(remaining, s.as_str().len())?,
        Value::Iri(i) => charge(remaining, i.as_str().len())?,
        Value::Term(t) => charge(remaining, t.text().len())?,
        Value::Exact(_) => charge(remaining, encode(value.clone())?.to_string().len())?,
        Value::List(items) => {
            for item in items.iter() {
                stage_size(item, remaining, depth)?;
            }
        }
        Value::Record(fields) => {
            for (key, field) in fields.iter() {
                charge(remaining, key.len())?;
                stage_size(field, remaining, depth)?;
            }
        }
        _ => return Err(format!("unsupported live stage value {}", value.kind())),
    }
    Ok(())
}

fn stage_name<'a>(program: &'a Program, f: &Value) -> &'a str {
    let Value::Function(_, id) = f else {
        unreachable!()
    };
    program.binding(*id).key()
}

fn map(program: &Program, f: Value, changes: Value) -> Result<Value, String> {
    let Value::LiveSubscription(mut source) = changes else {
        return Err("live::map expects a live subscription".into());
    };
    if !callback(program, &f, 1) {
        return Err("live::map expects a unary Ebo function".into());
    }
    Rc::make_mut(&mut source).maps.push(f);
    Ok(Value::LiveSubscription(source))
}

fn start(
    program: &Program,
    handler: Value,
    changes: Value,
    config: Value,
) -> Result<Value, String> {
    let Value::LiveSubscription(source) = changes else {
        return Err("start expects a live subscription".into());
    };
    if !callback(program, &handler, 2) {
        return Err("start expects handler(state, event)".into());
    }
    let mut limits = options(config, &["state", "maxEvents", "maxStateBytes"])?;
    let max_state_bytes = limit(&limits, "maxStateBytes", DEFAULT_BYTES)?;
    let max_events = limit(&limits, "maxEvents", usize::MAX)?;
    let state = state(
        limits.remove("state").ok_or("start requires state")?,
        max_state_bytes,
    )?;
    Ok(Value::LiveProcess(Rc::new(Definition {
        source,
        handler,
        state,
        max_state_bytes,
        max_events,
    })))
}

fn event(batch: &Batch) -> Result<Value, String> {
    fn keys(group: &[Key]) -> Result<Value, String> {
        let mut rows = Vec::with_capacity(group.len());
        for key in group {
            let mut row = Vec::with_capacity(key.len());
            for term in key {
                super::ordered::stable(term)?;
                row.push(Value::from_atom(Atom::Term(term.clone())));
            }
            rows.push(Value::List(row.into()));
        }
        Ok(Value::List(rows.into()))
    }
    let integer = |n: u64| {
        i64::try_from(n)
            .map(Value::Integer)
            .map_err(|_| "live counter overflow")
    };
    Ok(Value::Record(Fields::few([
        ("initial", Value::Bool(batch.previous.is_none())),
        ("revision", integer(batch.revision)?),
        (
            "previous",
            batch
                .previous
                .map(integer)
                .transpose()?
                .unwrap_or(Value::Null),
        ),
        ("added", keys(&batch.added)?),
        ("removed", keys(&batch.removed)?),
        ("evidence", keys(&batch.evidence)?),
        ("reasons", keys(&batch.reason_changed)?),
        (
            "completenessChanged",
            Value::Bool(batch.completeness_changed),
        ),
        (
            "insertedWitnesses",
            integer(batch.inserted_witnesses as u64)?,
        ),
        ("deletedWitnesses", integer(batch.deleted_witnesses as u64)?),
    ])))
}

#[derive(Clone, PartialEq, Eq)]
struct Record {
    state: Json,
    delivered_at: Option<u64>,
    output: Json,
}

/// Local proof of which process opening and which source revision produced
/// an output. Holding an ID keeps neither the process nor its payload alive.
#[derive(Clone, Debug)]
pub struct DeliveryId {
    generation: Arc<()>,
    revision: u64,
}

impl DeliveryId {
    pub fn revision(&self) -> u64 {
        self.revision
    }
}

impl PartialEq for DeliveryId {
    fn eq(&self, other: &Self) -> bool {
        self.revision == other.revision && Arc::ptr_eq(&self.generation, &other.generation)
    }
}
impl Eq for DeliveryId {}

struct Credit {
    generation: Arc<()>,
    acknowledged: Option<u64>,
}

struct Observation {
    root: Task,
    revision: u64,
    attempt: usize,
}

impl Observation {
    fn edit(&mut self, revision: u64) -> Option<Task> {
        if self.revision != revision {
            self.revision = revision;
            self.attempt = 0;
        }
        self.attempt = self.attempt.saturating_add(1);
        let detail = Detail::Reactive { revision, attempt: self.attempt, stage: None };
        let mut task = self.root.child(Activity::Edit, detail, Work::Unknown)?;
        task.start(None);
        Some(task)
    }
}

pub struct Process<'p> {
    engine: Engine<'p>,
    definition: Rc<Definition>,
    feed: Feed,
    sub: Subscription<Record>,
    remaining: usize,
    credit: Option<Credit>,
    observation: Option<Box<Observation>>,
}

impl<'p> Process<'p> {
    /// Evaluate the declaration once. Initial rows are silent unless requested.
    pub fn open(
        program: &'p Program,
        entry: &str,
        read: &'p mut Reader<'p>,
    ) -> Result<(Self, Option<Json>), String> {
        let process = Self::create(program, entry, read, None)?;
        let output = process.last_delivery().map(|(_, value)| value.clone());
        Ok((process, output))
    }

    /// Open with one delivery of credit. Inspect pending_delivery() even
    /// before the first edit, since an initial batch can consume the slot.
    pub fn open_acknowledged(
        program: &'p Program,
        entry: &str,
        read: &'p mut Reader<'p>,
    ) -> Result<Self, String> {
        Self::create(
            program,
            entry,
            read,
            Some(Credit {
                generation: Arc::new(()),
                acknowledged: None,
            }),
        )
    }

    fn create(
        program: &'p Program,
        entry: &str,
        read: &'p mut Reader<'p>,
        credit: Option<Credit>,
    ) -> Result<Self, String> {
        let mut engine = Engine::new(program, read);
        engine.prepare_skill().map_err(|e| e.to_string())?;
        let Value::LiveProcess(definition) = engine.select(entry).map_err(|e| e.to_string())?
        else {
            return Err("expected a live::start entry".into());
        };
        let source = &definition.source;
        let mut feed = Feed::new(source.watch.view.clone()).map_err(|e| e.to_string())?;
        let record = Record {
            state: definition.state.clone(),
            delivered_at: None,
            output: Json::Null,
        };
        let mut sub = feed
            .attach(source.watch.clone(), source.max_bytes, record)
            .map_err(|e| e.to_string())?;
        let first = sub
            .try_next()
            .map_err(|e| e.to_string())?
            .ok_or("missing initial batch")?;
        let proposed = if source.initial {
            let mut value = event(first.batch())?;
            for i in 0..source.maps.len() {
                value = engine.transform(source, i, value)?;
            }
            engine.handle(&definition, sub.state(), first.batch().revision, value)?
        } else {
            sub.state().clone()
        };
        sub.settle(&first, proposed).map_err(|e| e.to_string())?;
        let remaining = definition.max_events - usize::from(source.initial);
        Ok(Self {
            engine,
            definition,
            feed,
            sub,
            remaining,
            credit,
            observation: None,
        })
    }

    /// Observe subsequent edits, including attempts dropped between callbacks.
    /// An already opened process can have an initial delivery predating this run.
    pub fn observe(&mut self, journal: &Execution) -> bool {
        if self.observation.is_some() || self.sub.watch().is_none() {
            return false;
        }
        let Some(mut root) = journal.task(Activity::Reactive, None, None, vec![], Work::Unknown)
        else { return false };
        root.start(None);
        self.observation = Some(Box::new(Observation {
            root,
            revision: self.revision(),
            attempt: 0,
        }));
        true
    }

    /// Finish just the observation interval. The subscription stays usable.
    pub fn stop_observing(&mut self) {
        if let Some(observation) = self.observation.take() {
            observation.root.end(Phase::Completed);
        }
    }

    pub fn revision(&self) -> u64 {
        self.feed.revision()
    }

    /// Latest accepted handler output and its original source revision.
    /// Silent edits preserve it. A later delivery replaces it. Reading it
    /// neither reruns the handler nor confirms downstream publication.
    pub fn last_delivery(&self) -> Option<(u64, &Json)> {
        let record = self.sub.state();
        Some((record.delivered_at?, &record.output))
    }

    /// Borrow the unacknowledged result. Repeated reads return the same ID.
    pub fn pending_delivery(&self) -> Option<(DeliveryId, &Json)> {
        let credit = self.credit.as_ref()?;
        let (revision, output) = self.last_delivery()?;
        if credit.acknowledged == Some(revision) {
            return None;
        }
        Some((
            DeliveryId {
                generation: credit.generation.clone(),
                revision,
            },
            output,
        ))
    }

    /// Return credit after the host has confirmed consumption. The final
    /// delivery may still be acknowledged after the event budget runs out.
    pub fn acknowledge(&mut self, id: &DeliveryId) -> Result<Receipt, Error> {
        let credit = self.credit.as_mut().ok_or(Error::Closed)?;
        if !Arc::ptr_eq(&id.generation, &credit.generation)
            || self.sub.state().delivered_at != Some(id.revision)
        {
            return Err(Error::StaleAttempt);
        }
        if credit.acknowledged == Some(id.revision) {
            return Ok(Receipt::Duplicate(id.revision));
        }
        credit.acknowledged = Some(id.revision);
        if let Some(observation) = &self.observation {
            let detail = Detail::Reactive {
                revision: id.revision,
                attempt: observation.attempt,
                stage: None,
            };
            if let Some(task) = observation.root.child(Activity::Acknowledgement, detail, Work::Unknown) {
                task.end(Phase::Accepted);
            }
        }
        Ok(Receipt::Accepted(id.revision))
    }

    pub fn exhausted(&self) -> bool {
        self.remaining == 0
    }
    /// Close the subscription. Drop the process to release the evaluator,
    /// the current graph and the last accepted record.
    pub fn cancel(&mut self) {
        self.credit = None;
        self.sub.cancellation().cancel();
        self.observation.take();
    }

    /// One ordered edit. Remove first, then insert. No handler sees a partial edit.
    pub fn apply(&mut self, base: u64, add: &str, remove: &str) -> Result<Option<Json>, String> {
        self.begin(base, add, remove)?.finish()
    }

    /// Callback names in execution order, including the terminal owner.
    pub fn stages(&self) -> impl Iterator<Item = &str> {
        self.definition
            .source
            .maps
            .iter()
            .chain(std::iter::once(&self.definition.handler))
            .map(|f| stage_name(self.engine.program, f))
    }

    /// Reserve one edit. Its exclusive borrow provides backpressure until
    /// the host finishes the edit or drops it to cancel this attempt.
    pub fn begin(&mut self, base: u64, add: &str, remove: &str) -> Result<Edit<'_, 'p>, String> {
        if base != self.revision() {
            return Err(format!(
                "stale feed revision, current is {}",
                self.revision()
            ));
        }
        self.check_credit()?;
        let current = self.feed.current();
        let mut data = current.data.clone();
        for (text, insert) in [(remove, false), (add, true)] {
            if text.trim().is_empty() {
                continue;
            }
            let delta = Data::load("live.ttl", text.as_bytes())?;
            let mut next = if insert {
                data.add(&current.name, &delta)?
            } else {
                data.remove(&current.name, &delta)?
            };
            // Data keeps row origins separately. Bound the composite source name
            // instead of retaining a string describing every edit since startup.
            next.source = format!("live@{}", ebo_modules::content_id(next.source.as_bytes()));
            data = Rc::new(next);
        }
        let next = current.revise(data).map_err(|e| e.to_string())?;
        self.prepare(base, Rc::new(next))
    }

    /// Host adapters may supply an already tracked successor, preserving
    /// native origins and completeness declarations.
    pub fn commit(&mut self, base: u64, next: Rc<View>) -> Result<Option<Json>, String> {
        self.check_credit()?;
        self.prepare(base, next)?.finish()
    }

    fn check_credit(&self) -> Result<(), String> {
        if self
            .credit
            .as_ref()
            .is_some_and(|credit| credit.acknowledged != self.sub.state().delivered_at)
        {
            return Err("live process has an unacknowledged delivery".into());
        }
        if self.exhausted() || self.sub.watch().is_none() {
            return Err("live process is closed".into());
        }
        Ok(())
    }

    fn prepare(&mut self, base: u64, next: Rc<View>) -> Result<Edit<'_, 'p>, String> {
        let publication = self.feed.prepare(base, next).map_err(|e| e.to_string())?;
        let (watch, batch) = publication.input().map_err(|e| e.to_string())?;
        checked_watch(watch)?;
        let value = batch
            .map(|b| event(b).map(|v| (b.revision, v)))
            .transpose()?;
        let observation = self.observation.as_mut().and_then(|owner| {
            let revision = base.saturating_add(1);
            let task = owner.edit(revision)?;
            Some(Box::new(EditObservation { task, revision, attempt: owner.attempt }))
        });
        Ok(Edit {
            observation,
            engine: &mut self.engine,
            definition: &self.definition,
            sub: &mut self.sub,
            remaining: &mut self.remaining,
            publication,
            value,
            index: 0,
        })
    }
}

struct EditObservation {
    task: Task,
    revision: u64,
    attempt: usize,
}

impl EditObservation {
    fn start(&self, kind: Activity, stage: Option<usize>, work: Work) -> Option<Task> {
        let detail = Detail::Reactive {
            revision: self.revision,
            attempt: self.attempt,
            stage,
        };
        let mut task = self.task.child(kind, detail, work)?;
        task.start(None);
        Some(task)
    }
}

/// One unpublished graph edit. Drop it between callbacks to abort the entire
/// attempt. Intermediate values are never visible to another subscriber.
#[must_use]
pub struct Edit<'a, 'p> {
    observation: Option<Box<EditObservation>>,
    engine: &'a mut Engine<'p>,
    definition: &'a Definition,
    sub: &'a mut Subscription<Record>,
    remaining: &'a mut usize,
    publication: Publication<'a>,
    value: Option<(u64, Value)>,
    index: usize,
}

/// A host can interleave independent owners one callback at a time.
pub enum Progress<T> {
    Pending(T),
    Complete(Option<Json>),
}

impl Edit<'_, '_> {
    /// Zero-based index and callback name. Silent edits have no callback.
    pub fn next_stage(&self) -> Option<(usize, &str)> {
        self.value.as_ref()?;
        let f = self
            .definition
            .source
            .maps
            .get(self.index)
            .unwrap_or(&self.definition.handler);
        Some((self.index, stage_name(self.engine.program, f)))
    }

    pub fn step(mut self) -> Result<Progress<Self>, String> {
        let Some((revision, input)) = self.value.take() else {
            let publication = self.observation.as_ref()
                .and_then(|edit| edit.start(Activity::Publication, None, Work::Unknown));
            self.publication.publish();
            if let Some(task) = publication {
                task.end(Phase::Published);
            }
            if let Some(edit) = self.observation {
                edit.task.end(Phase::Completed);
            }
            return Ok(Progress::Complete(None));
        };
        let source = &self.definition.source;
        let work = |accepted| Work::Exact {
            unit: WorkUnit::Stages,
            accepted,
            total: source.maps.len() + 1,
        };
        let stage = self.observation.as_ref()
            .and_then(|edit| edit.start(Activity::Stage, Some(self.index), work(self.index)));
        enum Output {
            Intermediate(Value),
            Final(Record),
        }
        let callback = |engine: &mut Engine<'_>| {
            if self.index < source.maps.len() {
                engine.transform(source, self.index, input).map(Output::Intermediate)
            } else {
                engine.handle(self.definition, self.sub.state(), revision, input).map(Output::Final)
            }
        };
        let (result, cancelled) = match &stage {
            Some(task) => self.engine.with_execution(task, callback),
            None => (callback(self.engine), false),
        };
        let output = match result {
            Ok(output) => output,
            Err(reason) => {
                let phase = if cancelled { Phase::Cancelled } else { Phase::Failed };
                if let Some(stage) = stage {
                    stage.end(phase);
                }
                if let Some(edit) = self.observation {
                    edit.task.end(phase);
                }
                return Err(reason);
            }
        };
        if let Some(stage) = stage {
            stage.finish(Phase::Completed, None, work(self.index + 1));
        }
        let record = match output {
            Output::Intermediate(value) => {
                self.value = Some((revision, value));
                self.index += 1;
                return Ok(Progress::Pending(self));
            }
            Output::Final(record) => record,
        };
        // Publication and the subscription receipt are separate boundaries.
        let publication = self.observation.as_ref()
            .and_then(|edit| edit.start(Activity::Publication, None, Work::Unknown));
        let published = self.publication.publish();
        debug_assert_eq!(revision, published);
        if let Some(task) = publication {
            task.end(Phase::Published);
        }
        let result = settle(self.sub, record, published);
        if let Some(edit) = self.observation {
            edit.task.end(if result.is_ok() { Phase::Accepted } else { Phase::Failed });
        }
        result?;
        *self.remaining -= 1;
        Ok(Progress::Complete(Some(self.sub.state().output.clone())))
    }

    pub fn finish(mut self) -> Result<Option<Json>, String> {
        loop {
            match self.step()? {
                Progress::Pending(next) => self = next,
                Progress::Complete(output) => return Ok(output),
            }
        }
    }
}

fn settle(sub: &mut Subscription<Record>, record: Record, published: u64) -> Result<(), String> {
    let attempt = sub.try_next().map_err(|e| e.to_string())?.ok_or("missing live batch")?;
    let receipt = sub.settle(&attempt, record).map_err(|e| e.to_string())?;
    if receipt != Receipt::Accepted(published) {
        return Err("unexpected live receipt".into());
    }
    Ok(())
}
