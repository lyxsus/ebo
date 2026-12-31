//! A provider-independent call stack for model-directed scoped execution.
//! The host owns model transport. Only this stack can switch the active context.
use super::*;
use std::collections::BTreeSet;

#[path = "revision.rs"]
mod revision;
#[path = "watch.rs"]
mod watch;

pub(super) fn catalog(program: &Program) -> Result<Value> {
    use ebo_modules::{
        library,
        standard::{self, Native},
    };
    let mut modules = vec![];
    for (owner, module) in program.modules().iter().enumerate() {
        if module.parent.is_some() {
            continue;
        }
        let mut functions = vec![];
        // The linker models expression blocks as extra modules in the same file.
        // List each file once and resolve public re-exports to their definitions.
        let mut names = BTreeSet::new();
        for name in module.exports() {
            for id in module.declarations(name) {
                if let Ok(ebo_modules::Target::Declaration(target)) = program.declaration_target(id)
                {
                    names.insert((name, target, true));
                }
            }
        }
        for (id, b) in program.bindings() {
            if program.root_module(b.owner) == owner
                && b.kind == KindOfBinding::Function
                && !names.contains(&(b.key(), id, true))
            {
                names.insert((b.key(), id, false));
            }
        }
        for (name, id, exported) in names {
            let b = program.binding(id);
            if b.kind == KindOfBinding::Function {
                functions.push(json!({"name": name, "signature": program.signature(id),
                    "exported":exported, "definedIn":program.module(b.owner).source.location,
                    "detail": b.statement.text().to_string()}));
            }
        }
        modules.push(json!({"name":module.source.location,"functions":functions}));
    }
    for group in standard::members("std").into_iter().flat_map(|m| m.keys()) {
        let path = format!("std::{group}");
        let mut functions = vec![];
        for (name, member) in standard::members(&path).into_iter().flatten() {
            let Native::Declaration(native) = member else {
                continue;
            };
            let doc = library::member(&path, name);
            functions.push(json!({"name":name, "signature":doc.and_then(|d|d.signature.as_deref()).unwrap_or(name),
                "allowed": allowed(native) || matches!(name.as_str(),"emitValue"|"resourcePage"|"resourceRead"|"matchesRegex"), "detail":doc.map(|d|&d.comment)}));
        }
        modules.push(json!({"name":path,"functions":functions}));
    }
    data_json::parse(&json!(modules).to_string())
}

struct Researcher {
    revision: Option<revision::Revision>,
    id: usize,
    left: usize,
    context: ExecutionContext,
    grants: Vec<usize>,
    history: Option<Vec<Value>>,
}

impl Researcher {
    // A cell sees a snapshot ending *before* its own attempt. History belongs
    // to this stack frame, not to scratch, the shared app or the page host.
    fn publish_history(&mut self) {
        if let Some(rows) = &self.history {
            let graph = record([
                ("revision", Value::Integer(self.context.step as _)),
                ("cursor", Value::Integer(rows.len() as _)),
                ("attempts", Value::List(rows.clone().into())),
            ]);
            self.context.bindings.insert("execution".into(), graph);
        }
    }
}

// Check the listener interface before activation.
fn validate_exports(context: &ExecutionContext, required: &[(String, usize)]) -> Result<()> {
    if required.is_empty() {
        return Ok(());
    }
    let frame = context.prefix.as_ref().ok_or("missing submission frame")?;
    let program = Program::link(Source::new(&frame.file, &frame.source), |from, path| {
        context.resolve(from, path)
    })
    .map_err(problem)?;
    let root = program.module(0);
    for (name, arity) in required {
        let found = root.declarations(name).any(|id| {
            let Ok(ebo_modules::Target::Declaration(target)) = program.declaration_target(id)
            else {
                return false;
            };
            let b = program.binding(target);
            b.kind == KindOfBinding::Function && b.parameters().len() == *arity
        });
        if !found {
            return Err(format!("Submission rejected. The final cell must export pub {name} with {arity} parameters. Send executable module source and submit its result from pub run(ctx).").into());
        }
    }
    Ok(())
}

pub(super) struct Research {
    feedback: Option<Vec<Value>>,
    generation: Option<usize>,
    watches: Option<watch::Watches>,
    stack: Vec<Researcher>,
    depth: usize,
    issued: usize,
    paged: bool,
}

fn list(v: &Value) -> Result<&[Value]> {
    let Value::List(xs) = v else {
        return Err("expected a resource list".into());
    };
    Ok(xs)
}
fn bindings(resources: Value, paged: bool) -> Value {
    record([
        ("resources", resources),
        ("paged", Value::Bool(paged)),
        ("knowledge", Value::List(Vec::new().into())),
        ("artifacts", Value::List(Vec::new().into())),
    ])
}

impl Research {
    pub(super) fn open(req: &Fields) -> Result<Self> {
        known(
            req,
            &[
                "op",
                "app",
                "modules",
                "resources",
                "paged",
                "history",
                "live",
                "subscriptionBytes",
                "feedback",
                "guarded",
                "revisioned",
                "turns",
                "depth",
                "fuel",
            ],
        )?;
        let left = integer(field(req, "turns")?)?;
        let depth = integer(field(req, "depth")?)?;
        if !(1..=64).contains(&left) || depth > 8 {
            return Err("invalid research limits".into());
        }
        let resources = field(req, "resources")?;
        let history = match req.get("history") {
            Some(Value::Bool(true)) => Some(Vec::new()),
            None | Some(Value::Bool(false)) => None,
            _ => return Err("invalid research history flag".into()),
        };
        let mut watches = match req.get("live") {
            None | Some(Value::Bool(false)) => None,
            Some(Value::Bool(true)) if history.is_some() => Some(watch::Watches::default()),
            _ => return Err("live observation requires history".into()),
        };
        if let Some(bytes) = req.get("subscriptionBytes") {
            watches
                .as_mut()
                .ok_or("subscriptions require live observation")?
                .grant_subscriptions(integer(bytes)?)?;
        }
        let feedback = match req.get("feedback") {
            None | Some(Value::Bool(false)) => None,
            Some(Value::Bool(true)) if req.contains_key("subscriptionBytes") => Some(Vec::new()),
            _ => return Err("feedback requires a subscription grant".into()),
        };
        let paged = match req.get("paged") {
            Some(Value::Bool(b)) => *b,
            None => false,
            _ => return Err("invalid paged flag".into()),
        };
        let generation = match req.get("guarded") {
            None | Some(Value::Bool(false)) => None,
            Some(Value::Bool(true)) if watches.is_some() => Some(0),
            _ => return Err("guarded updates require live observation".into()),
        };
        let entries = list(resources)?;
        if paged {
            for count in entries {
                integer(count)?;
            }
        }
        let context = ExecutionContext::open(
            read_app(req)?,
            Some(&bindings(resources.clone(), paged)),
            req.get("fuel"),
            None,
        )?;
        let mut root = Researcher {
            revision: None,
            id: 0,
            grants: (0..entries.len()).collect(),
            left,
            context,
            history,
        };
        root.revision = match req.get("revisioned") {
            None => None,
            Some(spec) if generation.is_some() => {
                Some(revision::Revision::open(spec, &mut root.context)?)
            }
            _ => return Err("revision contract requires guarded execution".into()),
        };
        root.publish_history();
        Ok(Self {
            feedback,
            generation,
            watches,
            stack: vec![root],
            depth,
            issued: 1,
            paged,
        })
    }

    pub(super) fn status(&self) -> Json {
        let Some(top) = self.stack.last() else {
            return Json::Null;
        };
        let mut status = json!({"id":top.id,"turns":top.left,"cells":16-top.context.step,
            "depth":self.stack.len()-1,"canSpawn":self.stack.len()<=self.depth && top.left>=3 && top.context.step<15});
        if top.revision.is_some() {
            status["review"] = json!(true);
        }
        if let Some(generation) = self.generation {
            status["generation"] = json!(generation);
        }
        status
    }

    fn spawn(&mut self, next: ExecutionContext, args: &Fields) -> Result<Json> {
        known(args, &["goal", "resources", "turns"])?;
        let goal = text(field(args, "goal")?)?;
        let left = integer(field(args, "turns")?)?;
        if self.stack.len() > self.depth
            || next.step >= 16
            || left == 0
            || left >= self.stack.last().unwrap().left
        {
            return Err("delegation exceeds depth or turns, reserve a parent turn".into());
        }
        if goal.trim().is_empty() || goal.len() > 1200 {
            return Err("invalid research goal".into());
        }
        let resources = list(field(&next.bindings, "resources")?)?;
        let mut seen = BTreeSet::new();
        let mut selected = vec![];
        let mut indices = vec![];
        for value in list(field(args, "resources")?)? {
            let i = integer(value)?;
            if !seen.insert(i) {
                return Err("duplicate grant".into());
            }
            selected.push(resources.get(i).ok_or("resource outside grant")?.clone());
            indices.push(i);
        }
        // Share the frozen application only. No parent frames, artifacts or scratch.
        let child = ExecutionContext {
            scope: next.scope.clone(),
            bindings: Fields::default(),
            prefix: None,
            state: Value::Null,
            step: 0,
            remaining: TransferBudget::new(),
        };
        let Value::Record(grant) = bindings(Value::List(selected.into()), self.paged) else {
            unreachable!()
        };
        let context = child.branch(&grant)?;
        self.stack.last_mut().unwrap().context = next;
        let grants = indices
            .iter()
            .map(|&i| self.stack.last().unwrap().grants[i])
            .collect();
        let mut child = Researcher {
            revision: None,
            grants,
            id: self.issued,
            left,
            context,
            history: self
                .stack
                .last()
                .unwrap()
                .history
                .as_ref()
                .map(|_| Vec::new()),
        };
        child.publish_history();
        self.stack.push(child);
        self.issued += 1;
        Ok(json!({"goal":goal,"resources":indices}))
    }

    fn evaluate(
        &mut self,
        code: &Value,
        pages: &PageReader<'_>,
        journal: Option<&Journal>,
    ) -> Result<Json> {
        let frame = self.stack.last().unwrap();
        let counts = list(field(&frame.context.bindings, "resources")?)?;
        let bytes = std::cell::Cell::new(0usize);
        let read = |file: usize, page: usize| {
            let id = *frame.grants.get(file).ok_or("resource outside grant")?;
            if page == 0 || page > integer(&counts[file])? {
                return Err("page outside grant".into());
            }
            let text = pages(id, page)?;
            let used = bytes.get().saturating_add(text.len());
            bytes.set(used);
            if used > 64 << 20 {
                return Err("page read allowance exceeded".into());
            }
            Ok(text)
        };
        let reader = self.paged.then_some(&read as &PageReader<'_>);
        let (next, out) = frame
            .context
            .advance_with_pages(code, None, reader, journal)?;
        let value = field(&out, "value")?;
        let Value::Record(info) = field(&out, "info")? else {
            unreachable!()
        };
        let action = info
            .get("control")
            .map(text)
            .transpose()?
            .unwrap_or("observe");
        // Host-side dispatch evidence, independent of the cell's own claims.
        let mut reply = json!({
            "fuel": integer(field(&out,"fuel")?)?,
            "step": next.step,
            "qualifiedCalls": preview(field(&out, "qualifiedCalls")?, 0)?
        });
        if reply.to_string().len() > 16_384 {
            reply["qualifiedCalls"] = Json::Null;
        }
        match action {
            "derive" => {
                let mut next = next;
                let receipts = self
                    .stack
                    .last_mut()
                    .unwrap()
                    .revision
                    .as_mut()
                    .ok_or("no revision contract")?
                    .derive(value, &mut next)?;
                reply["dispatches"] = receipts.clone();
                reply["value"] = receipts;
                self.stack.last_mut().unwrap().context = next;
            }
            "propose" => {
                reply["verification"] = self
                    .stack
                    .last_mut()
                    .unwrap()
                    .revision
                    .as_mut()
                    .ok_or("proposals not enabled")?
                    .propose(value)?;
                reply["value"] = reply["verification"].clone();
                self.stack.last_mut().unwrap().context = next;
            }
            "cancelRun" => {
                if frame.id != 0 {
                    return Err("cancellation requires the root".into());
                }
                let Value::Record(args) = value else {
                    return Err("expected cancellation record".into());
                };
                known(args, &["name", "cursor"])?;
                let ack = self
                    .watches
                    .as_mut()
                    .ok_or("live observation not granted")?
                    .cancel_run(
                        text(field(args, "name")?)?,
                        integer(field(args, "cursor")?)?,
                    )?;
                reply["value"] = ack.clone();
                reply["cancellation"] = ack;
                self.stack.last_mut().unwrap().context = next;
            }
            "subscribe" | "unsubscribe" => {
                if frame.id != 0 || frame.left == 0 || next.step >= 16 {
                    return Err("subscription requires an active root with turns remaining".into());
                }
                let watches = self.watches.as_mut().ok_or("subscriptions not granted")?;
                if action == "subscribe" {
                    validate_exports(&next, &[("monitor".into(), 1)])?;
                    watches.install(&next)?;
                    reply["subscription"] = json!(next.step);
                } else {
                    watches.remove()?;
                    reply["subscription"] = Json::Null;
                }
                reply["value"] = Json::Null;
                self.stack.last_mut().unwrap().context = next;
            }
            "spawn" => {
                let Value::Record(args) = value else {
                    return Err("expected delegation record".into());
                };
                reply["spawn"] = self.spawn(next, args)?;
            }
            "submit" | "observe" => {
                if action == "submit"
                    && let Some(revision) = &frame.revision
                {
                    reply["verification"] = revision.verify(value, true)?;
                }
                reply["value"] = preview(value, 0)?;
                if reply.to_string().len() > 500_000 {
                    return Err("oversized research result".into());
                }
                if action == "submit" {
                    let summary = info.get("summary").map(text).transpose()?.unwrap_or("");
                    if summary.len() > 1000 {
                        return Err("summary exceeds 1000 bytes".into());
                    }
                    // Compose by reference. Only direct, successful child reports can
                    // be selected. No child data is serialized back into model history.
                    let available = list(field(&frame.context.bindings, "knowledge")?)?;
                    let choices = match info.get("include") {
                        Some(ids) => list(ids)?.iter().map(integer).collect::<Result<Vec<_>>>()?,
                        None => (0..available.len()).collect(),
                    };
                    let mut seen = BTreeSet::new();
                    let mut selected = vec![];
                    let mut links = vec![];
                    for index in choices {
                        if !seen.insert(index) {
                            return Err("duplicate contribution".into());
                        }
                        let item = available.get(index).ok_or("unknown contribution")?;
                        let Value::Record(fields) = item else {
                            unreachable!()
                        };
                        links.push(integer(field(fields, "researcher")?)?);
                        selected.push(item.clone());
                    }
                    reply["links"] = json!(links);
                    if self.stack.len() > 1 {
                        let entry = record([
                            ("researcher", Value::Integer(frame.id as _)),
                            ("summary", Value::String(summary.into())),
                            (
                                "resources",
                                Value::List(
                                    frame
                                        .grants
                                        .iter()
                                        .map(|&n| Value::Integer(n as _))
                                        .collect(),
                                ),
                            ),
                            ("value", value.clone()),
                            ("knowledge", Value::List(selected.into())),
                        ]);
                        let i = self.stack.len() - 2;
                        let parent = &mut self.stack[i].context;
                        let mut artifacts = list(field(&parent.bindings, "artifacts")?)?.to_vec();
                        let index = artifacts.len();
                        artifacts.push(value.clone());
                        let mut knowledge = list(field(&parent.bindings, "knowledge")?)?.to_vec();
                        knowledge.push(entry);
                        // Values were already checked by the child transfer boundary.
                        // Recharging the growing list on every join is quadratic.
                        parent
                            .bindings
                            .insert("knowledge".into(), Value::List(knowledge.into()));
                        parent
                            .bindings
                            .insert("artifacts".into(), Value::List(artifacts.into()));
                        reply["join"] = json!({"artifact":index,"summary":summary});
                    }
                    self.stack.pop();
                    reply["submitted"] = json!(true);
                } else {
                    self.stack.last_mut().unwrap().context = next;
                }
            }
            _ => return Err("unknown research control".into()),
        }
        Ok(reply)
    }

    pub(super) fn request(
        &mut self,
        op: &str,
        req: &Fields,
        pages: &PageReader<'_>,
        journal: Option<&Journal>,
    ) -> Result<Json> {
        if op == "feedback" {
            // Only the embedding host can append outcomes. Zero identifies a
            // fresh observer without an installed policy. Reject stale labels
            // after replacement and duplicates at the same feedback cursor.
            known(req, &["op", "id", "revision", "cursor", "evidence"])?;
            if self.stack.len() != 1 || integer(field(req, "id")?)? != 0 {
                return Err("feedback requires active root".into());
            }
            let entries = self.feedback.as_mut().ok_or("feedback not granted")?;
            let revision = self
                .watches
                .as_ref()
                .ok_or("live observation not granted")?
                .active_revision();
            if integer(field(req, "revision")?)? != revision
                || integer(field(req, "cursor")?)? != entries.len()
            {
                return Err("stale feedback".into());
            }
            let evidence = field(req, "evidence")?;
            if entries.len() >= 16 || preview(evidence, 0)?.to_string().len() > 4096 {
                return Err("feedback allowance exceeded".into());
            }
            let cursor = entries.len() + 1;
            entries.push(record([
                ("cursor", Value::Integer(cursor as _)),
                ("revision", Value::Integer(revision as _)),
                ("evidence", evidence.clone()),
            ]));
            if let Some(generation) = self.generation.as_mut() {
                *generation += 1;
            }
            return Ok(json!({"feedback":cursor,"revision":revision,"next":self.status()}));
        }
        if op == "assignReview" {
            known(req, &["op", "path", "generation", "contract"])?;
            let generation = self.generation.as_mut().ok_or("not guarded")?;
            let path = list(field(req, "path")?)?
                .iter()
                .map(integer)
                .collect::<Result<Vec<_>>>()?;
            if path.iter().copied().ne(self.stack.iter().map(|f| f.id))
                || integer(field(req, "generation")?)? != *generation
            {
                return Err("inactive route or stale assignment".into());
            }
            let frame = self.stack.last_mut().ok_or("research finished")?;
            if frame.context.step != 0 || frame.revision.is_some() {
                return Err("review assignment requires a fresh frame".into());
            }
            let mut isolated = frame.context.clone();
            frame.revision = Some(revision::Revision::open(
                field(req, "contract")?,
                &mut isolated,
            )?);
            frame.context = isolated;
            *generation += 1;
            return Ok(json!({"assigned":path,"next":self.status()}));
        }
        if op == "correct" {
            let frame = self.stack.last_mut().ok_or("research finished")?;
            if integer(field(req, "id")?)? != frame.id {
                return Err("inactive correction target".into());
            }
            let revision = frame.revision.as_mut().ok_or("no revision contract")?;
            let mut reply = revision.correct(
                req,
                frame.id,
                &mut frame.context,
                self.generation.as_mut().ok_or("not guarded")?,
            )?;
            reply["next"] = self.status();
            return Ok(reply);
        }
        if op == "publishRun" {
            known(req, &["op", "id", "name", "generation", "bytes"])?;
            if self.stack.len() != 1 || integer(field(req, "id")?)? != 0 {
                return Err("publication requires active root".into());
            }
            let generation = self
                .generation
                .as_mut()
                .ok_or("guarded updates not granted")?;
            let mut reply = self
                .watches
                .as_mut()
                .ok_or("live observation not granted")?
                .publish(
                    text(field(req, "name")?)?,
                    integer(field(req, "generation")?)?,
                    generation,
                    integer(field(req, "bytes")?)?,
                )?;
            reply["next"] = self.status();
            return Ok(reply);
        }
        if op == "poll" {
            known(req, &["op", "id", "revision", "bytes"])?;
            if self.stack.len() != 1 || integer(field(req, "id")?)? != 0 {
                return Err("subscription requires active root".into());
            }
            let watches = self.watches.as_mut().ok_or("subscriptions not granted")?;
            let mut reply = watches
                .poll(
                    &mut self.stack[0],
                    integer(field(req, "revision")?)?,
                    integer(field(req, "bytes")?)?,
                )
                .unwrap_or_else(|e| json!({"error":e.chars().take(300).collect::<String>()}));
            reply["next"] = self.status();
            return Ok(reply);
        }
        if matches!(op, "watch" | "waitRun" | "supplyRun") {
            if self.stack.len() > 1 {
                return Err("observer suspended".into());
            }
            return self
                .watches
                .as_mut()
                .ok_or("live observation not granted")?
                .request(op, req, self.stack.first_mut());
        }
        known(req, &["op", "id", "source", "generation"])?;
        let top = self.stack.last().ok_or("research finished")?;
        if integer(field(req, "id")?)? != top.id {
            return Err("inactive researcher".into());
        }
        if op == "turn"
            && let Some(generation) = self.generation.as_mut()
        {
            let base = integer(field(req, "generation")?)?;
            if base != *generation {
                return Ok(json!({"superseded":true,"base":base,"next":self.status()}));
            }
            *generation += 1;
        }
        let mut reply = match op {
            "turn" => {
                let code = field(req, "source")?;
                let branch = self.stack.len() - 1;
                let base = top.context.step;
                let attempt = top.history.as_ref().map(|rows| rows.len() + 1);
                let local = (attempt.is_some() && journal.is_none())
                    .then(|| Journal::with_lowered_calls(None));
                let journal = journal.or(local.as_ref());
                if branch == 0
                    && let Some(watches) = &mut self.watches
                {
                    let runs = watches.snapshot()?;
                    let Some(Value::Record(graph)) =
                        self.stack[0].context.bindings.get_mut("execution")
                    else {
                        return Err("missing execution view".into());
                    };
                    graph.insert("runs".into(), runs);
                    if let Some(entries) = &self.feedback {
                        graph.insert("feedback".into(), Value::List(entries.clone().into()));
                    }
                }
                // Charge every ancestor for actual work, including rejected cells.
                for frame in &mut self.stack {
                    frame.left -= 1;
                }
                let mut reply = self
                    .evaluate(code, pages, journal)
                    .unwrap_or_else(|e| json!({"error":e.chars().take(400).collect::<String>()}));
                if let (Some(attempt), Some(journal)) = (attempt, journal) {
                    // A successful evaluation can still fail validation of its
                    // control (e.g. an invalid grant). Only acceptance moves the head.
                    let accepted = reply.get("error").is_none();
                    let receipt = json!({
                        "attempt":attempt, "base":base, "revision":base + usize::from(accepted),
                        "outcome":if accepted { "accepted" } else { "rejected" },
                        "graph":journal.cell_summary(),
                    });
                    // A spawn pushes a new frame. A submit pops the original
                    // frame. Neither may record this receipt in the other branch.
                    if let Some(owner) = self.stack.get_mut(branch) {
                        owner
                            .history
                            .as_mut()
                            .unwrap()
                            .push(data_json::parse(&receipt.to_string())?);
                        owner.publish_history();
                    }
                    reply["receipt"] = receipt;
                }
                if self
                    .stack
                    .last()
                    .is_some_and(|f| f.left == 0 || f.context.step >= 16)
                {
                    self.stack.pop();
                    reply["exhausted"] = json!(true);
                }
                reply
            }
            "cancel" => {
                self.stack.pop();
                json!({"cancelled":true})
            }
            _ => return Err("expected turn or cancel".into()),
        };
        reply["next"] = self.status();
        Ok(reply)
    }
}
