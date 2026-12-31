//! Native scoped execution. The Ebo and host entry points share the same linker,
//! child evaluator, permission checks and native value transfer.
use super::super::{Fields, json as data_json, session};
use super::*;
use serde_json::{Value as Json, json};

#[path = "scoped/research.rs"]
mod research;

impl Engine<'_> {
    pub(in crate::program) fn count_scope_call(&mut self, id: ebo_modules::BindingId) {
        if let Some(calls) = &mut self.scope_calls {
            let b = self.program.binding(id);
            let file = &self.program.module(b.owner).source.location;
            if file != "work.ebo"
                && !file
                    .strip_prefix("cell")
                    .and_then(|s| s.strip_suffix(".ebo"))
                    .is_some_and(|s| s.bytes().all(|c| c.is_ascii_digit()))
            {
                *calls.entry(format!("{file}::{}", b.key())).or_default() += 1;
            }
        }
    }
}

fn native_graph(data: &Data, offset: usize) -> Json {
    let triples = data
        .dataset
        .graphs()
        .flat_map(|(name, g)| {
            g.triples().map(move |t| {
                json!([
                    name.to_string(),
                    t.subject.to_string(),
                    t.predicate.to_string(),
                    t.object.to_string()
                ])
            })
        })
        .skip(offset)
        .take(48)
        .collect::<Vec<_>>();
    json!({"$ebo":"Graph","count":data.dataset.triple_count(),"offset":offset,
        "source":data.source,"triples":triples})
}

// A diagnostic view for clients. Only original native values become scratch.
fn preview(v: &Value, offset: usize) -> Result<Json> {
    Ok(match v {
        Value::Record(fields) => Json::Object(
            fields
                .iter()
                .map(|(k, x)| Ok((k.clone(), preview(x, offset)?)))
                .collect::<Result<_>>()?,
        ),
        Value::List(xs) => Json::Array(
            xs.iter()
                .map(|x| preview(x, offset))
                .collect::<Result<_>>()?,
        ),
        Value::Tuple(xs) => {
            json!({"$ebo":"Tuple","items":xs.iter().map(|x| preview(x,offset)).collect::<Result<Vec<_>>>()?})
        }
        Value::Graph(g) => native_graph(g, offset),
        Value::Term(t) => json!({"$ebo":"Term","text":t.text()}),
        Value::Iri(i) => json!({"$ebo":"Iri","text":i.as_str()}),
        Value::Exact(n) => {
            data_json::portable(v).unwrap_or_else(|_| json!({"$ebo":"Exact","text":n.to_string()}))
        }
        Value::Integer(n) if n.unsigned_abs() > 9_007_199_254_740_991 => {
            json!({"$ebo":"Int","text":n.to_string()})
        }
        _ => data_json::portable(v).or_else(|_| session::wire(v))?,
    })
}

/// Only a linked resource's reachable source edges are copied. Paths are keys
/// in a frozen table, never requests to the parent loader.
#[derive(Default)]
struct Application {
    root: Option<String>,
    modules: BTreeMap<String, String>,
    edges: BTreeMap<(String, String), (String, Option<usize>)>,
    explicit: BTreeMap<String, bool>,
}

impl Application {
    // The outer linker may have inherited an explicit profile from the host.
    // Re-inferring it from text could expose previously private declarations.
    fn source(&self, name: &str, text: &str) -> Source {
        let mut source = Source::new(name, text);
        if let Some(explicit) = self.explicit.get(name) {
            source.profile = if *explicit {
                ebo_modules::Profile::Explicit
            } else {
                ebo_modules::Profile::Legacy
            };
        }
        source
    }
    fn dependency(&self, from: &str, path: &str) -> Result<Source> {
        let key = (from.to_owned(), path.to_owned());
        let (name, components) = if self.edges.is_empty() {
            (path, None)
        } else {
            let (name, n) = self.edges.get(&key).ok_or("app imports outside scope")?;
            (name.as_str(), *n)
        };
        let text = self.modules.get(name).ok_or("app imports outside scope")?;
        let mut source = self.source(name, text);
        source.components = components;
        Ok(source)
    }
    fn capture(program: &Program, id: usize) -> Result<Self> {
        let mut app = Self::default();
        let mut files = BTreeMap::from([(id, String::from("app.ebo"))]);
        let mut pending = vec![id];
        let mut remaining = 256 * 1024usize;
        while let Some(i) = pending.pop() {
            let module = program.module(i);
            if module.parent.is_some()
                || module.source.archive().is_some()
                || module.source.rdf_content().is_some()
            {
                return Err("only linked Ebo files can be captured".into());
            }
            let name = files[&i].clone();
            app.explicit.insert(name.clone(), module.explicit());
            let text = module.source.text();
            if i == id {
                if text.len() > MAX_BYTES {
                    return Err("application source length exceeded".into());
                }
                app.root = Some(text.to_owned());
            } else {
                if text.len() > 128 * 1024 {
                    return Err("application dependency length exceeded".into());
                }
                remaining = remaining
                    .checked_sub(text.len())
                    .ok_or("application dependency budget exceeded")?;
                app.modules.insert(name.clone(), text.to_owned());
            }
            for req in ebo_modules::requests(&module.root).map_err(|_| "invalid captured import")? {
                let target = *module
                    .imports
                    .get(&req.range)
                    .ok_or("unlinked captured dependency")?;
                if target == id {
                    return Err("cyclic import into the captured root".into());
                }
                if !files.contains_key(&target) {
                    if files.len() > 16 {
                        return Err("application dependency budget exceeded".into());
                    }
                    files.insert(target, format!("dep{}.ebo", files.len()));
                    pending.push(target);
                }
                app.edges.insert(
                    (name.clone(), req.path),
                    (
                        files[&target].clone(),
                        program.module(target).source.components,
                    ),
                );
            }
        }
        Ok(app)
    }
}

fn describe(application: &Application) -> Result<(Value, Value)> {
    let modules = &application.modules;
    let Some(app) = application.root.as_ref() else {
        if !modules.is_empty() {
            return Err("application dependencies require an app grant".into());
        }
        return Ok((Value::Null, Value::Null));
    };
    if modules.len() > 16 || modules.values().map(String::len).sum::<usize>() > 256 * 1024 {
        return Err("application dependency budget exceeded".into());
    }
    for (name, text) in modules {
        let stem = name.strip_suffix(".ebo").unwrap_or("");
        let reserved = matches!(stem, "app" | "work")
            || stem
                .strip_prefix("cell")
                .is_some_and(|s| s.bytes().all(|c| c.is_ascii_digit()));
        if reserved
            || name.len() > 96
            || stem.is_empty()
            || !stem
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-')
            || text.trim().is_empty()
            || text.len() > 128 * 1024
        {
            return Err("invalid application dependency".into());
        }
    }
    let p = Program::link(application.source("app.ebo", app), |from, path| {
        application.dependency(from, path)
    })
    .map_err(problem)?;
    if modules
        .keys()
        .any(|key| !p.modules().iter().any(|m| &m.source.location == key))
    {
        return Err("unlinked application dependency".into());
    }
    let module = p.module(0);
    let mut exports = vec![];
    for name in module.exports() {
        for id in module.declarations(name) {
            let b = p.binding(id);
            let range = b.statement.text_range();
            exports.push(json!({"name":name,"kind":format!("{:?}",b.kind),
                "parameters":b.parameters().iter().map(|t|t.text().to_owned()).collect::<Vec<_>>(),
                "start":u32::from(range.start()),"end":u32::from(range.end())}));
        }
    }
    let code = Data::new(
        "app.ebo".into(),
        ebo_data::Dataset::from_triples(crate::static_check::semantic_graph(&p)),
    );
    let mut meta = json!({"source":app,"exports":exports,"revision":module.digest,"triples":code.dataset.triple_count()});
    if !modules.is_empty() || !application.explicit.is_empty() {
        use sha2::{Digest, Sha256};
        let dependencies: BTreeMap<_, _> = modules
            .iter()
            .map(|(k, v)| (k, Source::new(k, v).digest()))
            .collect();
        let binding = if application.explicit.is_empty() {
            json!([module.digest, dependencies])
        } else {
            json!([
                module.digest,
                dependencies,
                application.explicit,
                application.edges.iter().collect::<Vec<_>>()
            ])
        };
        meta["revision"] = json!(format!(
            "{:x}",
            Sha256::digest(binding.to_string().as_bytes())
        ));
        meta["dependencies"] = json!(dependencies);
    }
    let Value::Record(mut fields) = data_json::parse(&meta.to_string())? else {
        unreachable!()
    };
    let summary = Value::Record(fields.clone());
    fields.insert("catalog".into(), research::catalog(&p)?);
    fields.insert("code".into(), Value::Graph(Rc::new(code)));
    if !modules.is_empty() {
        let texts = serde_json::to_string(modules).map_err(|e| e.to_string())?;
        fields.insert("modules".into(), data_json::parse(&texts)?);
    }
    Ok((Value::Record(fields), summary))
}

fn source(value: &Value, limit: usize) -> Result<String> {
    let src = match value {
        Value::String(s) if s.len() <= limit => s.to_string(),
        Value::String(_) => return Err(format!("source length exceeds {limit} bytes")),
        Value::Graph(g) => ResourceSyntax::from_program_graph(g)?.text(),
        _ => return Err("expected source text or a canonical program graph".into()),
    };
    if src.len() > limit || src.trim().is_empty() {
        return Err("invalid source length".into());
    }
    Ok(src)
}

fn known(fields: &Fields, allowed: &[&str]) -> Result<()> {
    if let Some(k) = fields.keys().find(|k| !allowed.contains(&k.as_str())) {
        return Err(format!("unknown scoped field {k}"));
    }
    Ok(())
}

/// Native-only values. Neither can cross the data boundary of a child call.
pub struct Emission {
    pub(super) value: Value,
    pub(super) state: Option<Value>,
    pub(super) info: Value,
}

struct Scope {
    app: Application,
    description: Value,
    summary: Value,
    fuel: usize,
    // Compatibility adapter for the original cell API. Native contexts
    // need no knowledge of the work protocol.
    library: Option<&'static str>,
}
struct Frame {
    parent: Option<Rc<Frame>>,
    file: String,
    source: String,
}

/// Cloning or branching shares all prior source frames and frozen application
/// data. The child engine never receives a context handle.
#[derive(Clone)]
pub struct ExecutionContext {
    scope: Rc<Scope>,
    bindings: Fields,
    prefix: Option<Rc<Frame>>,
    state: Value,
    step: usize,
    remaining: TransferBudget,
}

fn record<const N: usize>(pairs: [(&str, Value); N]) -> Value {
    Value::Record(pairs.into_iter().map(|(k, v)| (k.to_owned(), v)).collect())
}

fn read_app(req: &Fields) -> Result<Application> {
    let mut modules = BTreeMap::new();
    if let Some(m) = req.get("modules") {
        let Value::Record(m) = m else {
            return Err("expected a module dictionary".into());
        };
        if m.len() > 16 {
            return Err("application dependency budget exceeded".into());
        }
        let mut remaining = 256 * 1024usize;
        for (name, v) in m.iter() {
            let src = source(v, 128 * 1024)?;
            remaining = remaining
                .checked_sub(src.len())
                .ok_or("application dependency budget exceeded")?;
            modules.insert(name.clone(), src);
        }
    }
    let root = match req.get("app") {
        None | Some(Value::Null) => None,
        Some(v) => Some(source(v, MAX_BYTES)?),
    };
    Ok(Application {
        root,
        modules,
        ..Default::default()
    })
}

impl ExecutionContext {
    fn open(
        app: Application,
        bindings: Option<&Value>,
        fuel: Option<&Value>,
        library: Option<&'static str>,
    ) -> Result<Self> {
        let fuel = fuel.map(integer).transpose()?.unwrap_or(MAX_FUEL);
        if !(1..=MAX_FUEL).contains(&fuel) {
            return Err("invalid execution budget".into());
        }
        let mut remaining = TransferBudget::new();
        let bindings = match bindings {
            None => Fields::default(),
            Some(v) => match transfer(v, &mut remaining, 0)? {
                Value::Record(fields) => fields,
                _ => return Err("record context required".into()),
            },
        };
        let (description, summary) = describe(&app)?;
        Ok(Self {
            scope: Rc::new(Scope {
                app,
                description,
                summary,
                fuel,
                library,
            }),
            bindings,
            prefix: None,
            state: Value::Null,
            step: 0,
            remaining,
        })
    }

    fn branch(&self, changes: &Fields) -> Result<Self> {
        let mut next = self.clone();
        for (key, value) in changes.iter() {
            next.bindings
                .insert(key.clone(), transfer(value, &mut next.remaining, 0)?);
        }
        Ok(next)
    }

    fn resolve(&self, from: &str, path: &str) -> Result<Source> {
        let app = &self.scope.app;
        if from == "app.ebo" || app.modules.contains_key(from) {
            return app.dependency(from, path);
        }
        if from == "work.ebo" {
            return Err("library imports denied".into());
        }
        if path == "app.ebo"
            && let Some(src) = &app.root
        {
            return Ok(app.source(path, src));
        }
        if path == "work.ebo"
            && let Some(lib) = self.scope.library
        {
            return Ok(Source::new(path, lib));
        }
        let mut frame = self.prefix.as_deref();
        while let Some(prev) = frame {
            if prev.file == path {
                return Ok(Source::new(path, &prev.source));
            }
            frame = prev.parent.as_deref();
        }
        Err("resource outside the current scope".into())
    }

    fn advance(&self, code: &Value, input: Option<&Value>) -> Result<(Self, Fields)> {
        self.advance_with_pages(code, input, None, None)
    }

    fn advance_with_pages(
        &self,
        code: &Value,
        input: Option<&Value>,
        pages: Option<&PageReader<'_>>,
        journal: Option<&Journal>,
    ) -> Result<(Self, Fields)> {
        if self.step >= 16 {
            return Err("invalid execution budget".into());
        }
        let code = source(code, 16_384)?;
        let mut next = self.clone();
        let input = transfer(input.unwrap_or(&Value::Null), &mut next.remaining, 0)?;
        let mut src = String::new();
        if self.scope.library.is_some() {
            src.push_str("work = src::\"work.ebo\".\n")
        }
        if self.scope.app.root.is_some() {
            src.push_str("app = src::\"app.ebo\".\n")
        }
        if let Some(prev) = &self.prefix {
            src.push_str(&format!("prev = src::\"{}\".\n", prev.file))
        }
        let trimmed = code.trim();
        let expr = trimmed.strip_suffix('.').unwrap_or(trimmed);
        if ResourceSyntax::expression(expr).is_ok() {
            src.push_str(&format!("...std::prelude.\npub run(ctx) =\n{expr}\n."));
        } else {
            src.push_str(trimmed)
        }
        let graph = ResourceSyntax::program(&src)?.reflect();
        let tree = ResourceSyntax::from_program_graph(&graph)?;
        let file = format!("cell{}.ebo", self.step);
        let mut fields = self.bindings.clone();
        fields.insert("bindings".into(), Value::Record(self.bindings.clone()));
        fields.insert("app".into(), self.scope.description.clone());
        fields.insert("state".into(), self.state.clone());
        fields.insert("scratch".into(), self.state.clone());
        fields.insert("input".into(), input);
        fields.insert("step".into(), Value::Integer(self.step as _));
        let out = execute(
            &file,
            &tree,
            "run",
            vec![Value::Record(fields)],
            self.scope.fuel,
            true,
            pages,
            journal,
            |from, path| self.resolve(from, path),
        )?;
        next.prefix = Some(Rc::new(Frame {
            parent: self.prefix.clone(),
            file,
            source: src,
        }));
        next.step += 1;
        if let Some(state) = out.state {
            next.state = state
        }
        let mut calls = Fields::default();
        let mut qualified = Fields::default();
        for (name, n) in *out.calls.unwrap_or_default() {
            if let Some(short) = name.strip_prefix("app.ebo::") {
                calls.insert(short.into(), Value::Integer(n as _));
            }
            qualified.insert(name, Value::Integer(n as _));
        }
        let mut result = Fields::default();
        result.insert("value".into(), out.value.clone());
        result.insert("type".into(), Value::String(out.value.kind().into()));
        result.insert("info".into(), Value::Record(out.info));
        result.insert("fuel".into(), Value::Integer(out.fuel as _));
        result.insert("calls".into(), Value::Record(calls));
        result.insert("qualifiedCalls".into(), Value::Record(qualified));
        result.insert(
            "syntax".into(),
            record([
                ("id", Value::String(tree.id().as_str().into())),
                ("triples", Value::Integer(graph.dataset.triple_count() as _)),
            ]),
        );
        Ok((next, result))
    }
}

impl Engine<'_> {
    pub(in crate::program) fn context_operation(
        &self,
        name: &str,
        args: &[Value],
        named: &Fields,
    ) -> Result<Value> {
        match (name, args) {
            ("executionContext", [Value::Record(req)]) => {
                known(req, &["app", "bindings", "modules", "fuel"])?;
                let app = if let Some(Value::Module(instance)) = req.get("app") {
                    if req.contains_key("modules") {
                        return Err("linked applications already supply their dependencies".into());
                    }
                    Application::capture(self.program, self.module_of(*instance))?
                } else {
                    read_app(req)?
                };
                Ok(Value::ExecutionContext(Rc::new(ExecutionContext::open(
                    app,
                    req.get("bindings"),
                    req.get("fuel"),
                    None,
                )?)))
            }
            ("inspectContext", [Value::ExecutionContext(c)]) => Ok(record([
                ("app", c.scope.description.clone()),
                ("bindings", Value::Record(c.bindings.clone())),
                ("state", c.state.clone()),
                ("step", Value::Integer(c.step as _)),
                ("fuel", Value::Integer(c.scope.fuel as _)),
            ])),
            ("branch", [Value::ExecutionContext(c), Value::Record(changes)]) => {
                Ok(Value::ExecutionContext(Rc::new(c.branch(changes)?)))
            }
            ("evaluate", [Value::ExecutionContext(c), src]) => {
                match c.advance(src, named.get("input")) {
                    Ok((next, mut result)) => {
                        result.insert("ok".into(), Value::Bool(true));
                        result.insert("context".into(), Value::ExecutionContext(Rc::new(next)));
                        Ok(Value::Record(result))
                    }
                    Err(error) => Ok(record([
                        ("ok", Value::Bool(false)),
                        (
                            "error",
                            Value::String(error.chars().take(1200).collect::<String>().into()),
                        ),
                        ("context", Value::ExecutionContext(c.clone())),
                    ])),
                }
            }
            ("resourceRead", [file, page, start, length]) => {
                let read = self.page_reader.ok_or("no paged research grant")?;
                let (start, length) = (integer(start)?, integer(length)?);
                if !(1..=200).contains(&length) {
                    return Err("expected 1 to 200 words".into());
                }
                let content = read(integer(file)?, integer(page)?)?;
                let words = content.split_whitespace();
                let size = words.clone().count();
                if start > size {
                    return Err("word offset beyond page".into());
                }
                let slice = words.skip(start).take(length).collect::<Vec<_>>();
                // The offsets are words, but the excerpt is a contiguous
                // substring. Preserve tabs, paragraph breaks and line endings.
                let excerpt = match (slice.first(), slice.last()) {
                    (Some(first), Some(last)) => {
                        let offset = |word: &str| word.as_ptr().addr() - content.as_ptr().addr();
                        &content[offset(first)..offset(last) + last.len()]
                    }
                    _ => "",
                };
                if excerpt.len() > MAX_BYTES {
                    return Err("excerpt exceeds scoped string limit".into());
                }
                Ok(record([
                    ("page", page.clone()),
                    ("words", Value::Integer(size as _)),
                    ("next", Value::Integer((start + slice.len()) as _)),
                    ("text", Value::String(excerpt.into())),
                ]))
            }
            ("resourcePage", [file, page]) => {
                let read = self.page_reader.ok_or("no paged research grant")?;
                let text = read(integer(file)?, integer(page)?)?;
                if text.len() > MAX_BYTES {
                    return Err("large page, use resourceRead for a word range".into());
                }
                Ok(Value::String(text.into()))
            }
            ("emitValue", [value]) => Ok(Value::Emission(Rc::new(Emission {
                value: value.clone(),
                state: named.get("state").cloned(),
                info: named
                    .get("info")
                    .cloned()
                    .unwrap_or_else(|| Value::Record(Fields::default())),
            }))),
            _ => Err(format!("unsupported arguments to {name}")),
        }
    }
}

// Compatibility layer for the original request and reply format. The generic
// evaluator knows only native data and explicit state transitions.
fn open_cells(req: &Fields) -> Result<ExecutionContext> {
    ExecutionContext::open(
        read_app(req)?,
        req.get("context"),
        req.get("fuel"),
        Some(include_str!("../../../../packages/agent/work.ebo")),
    )
}
fn step(c: &ExecutionContext, cell: &Value, replay: usize) -> Result<(ExecutionContext, Fields)> {
    let Value::Record(cell) = cell else {
        return Err("expected a cell record".into());
    };
    known(cell, &["source", "input"])?;
    let (next, mut result) = c.advance(field(cell, "source")?, cell.get("input"))?;
    let Some(Value::Record(info)) = result.remove("info") else {
        unreachable!()
    };
    result.insert(
        "control".into(),
        info.get("control")
            .cloned()
            .unwrap_or_else(|| Value::String("finish".into())),
    );
    result.insert(
        "title".into(),
        info.get("title").cloned().unwrap_or(Value::Null),
    );
    result.insert("replayFuel".into(), Value::Integer(replay as _));
    result.insert("scratch".into(), Value::String(next.state.kind().into()));
    Ok((next, result))
}
pub fn invoke_scoped(req: &Fields) -> Result<Value> {
    known(
        req,
        &["app", "modules", "context", "cells", "fuel", "offset"],
    )?;
    let Value::List(cells) = field(req, "cells")? else {
        return Err("expected a list of cells".into());
    };
    if cells.len() > 16 {
        return Err("invalid execution budget".into());
    }
    let mut c = open_cells(req)?;
    let mut replay = 0;
    for (i, cell) in cells.iter().enumerate() {
        let (next, result) = step(&c, cell, replay)?;
        if i + 1 == cells.len() {
            return Ok(Value::Record(result));
        }
        replay += integer(field(&result, "fuel")?)?;
        c = next;
    }
    Ok(record([("app", c.scope.summary.clone())]))
}

fn packet(body: &str) -> Result<Fields> {
    if body.len() > TRANSFER_BYTES {
        return Err("scope input exceeds 1 MiB".into());
    }
    let Value::Record(req) = data_json::parse(body)? else {
        return Err("expected a scoped request record".into());
    };
    Ok(req)
}
pub fn scope_json(body: &str) -> Result<Json> {
    let request = packet(body)?;
    let offset = request.get("offset").map(integer).transpose()?.unwrap_or(0);
    preview(&invoke_scoped(&request)?, offset)
}

/// One private host connection. IDs never designate another process's data.
/// Each successful step creates one child. No implicit current cursor.
#[derive(Default)]
pub struct ScopeSession {
    snapshots: Vec<ExecutionContext>,
    research: Option<research::Research>,
}
impl ScopeSession {
    pub fn request(&mut self, body: &str) -> Result<Json> {
        self.request_with_pages(body, &|_, _| Err("no page provider".into()))
    }

    /// The host sees only root grant indices validated by the research stack.
    pub fn request_with_pages(
        &mut self,
        body: &str,
        pages: &dyn Fn(usize, usize) -> Result<String>,
    ) -> Result<Json> {
        self.request_observed(body, pages, None)
    }

    /// Pass a fresh journal per research turn. Invalid source can fail before evaluation.
    pub fn request_observed(
        &mut self,
        body: &str,
        pages: &dyn Fn(usize, usize) -> Result<String>,
        journal: Option<&Journal>,
    ) -> Result<Json> {
        let req = packet(body)?;
        let op = text(field(&req, "op")?)?;
        if let Some(tree) = &mut self.research {
            return tree.request(op, &req, pages, journal);
        }
        match op {
            "research" if self.snapshots.is_empty() => {
                let tree = research::Research::open(&req)?;
                let status = tree.status();
                self.research = Some(tree);
                Ok(status)
            }
            "open" => {
                known(&req, &["op", "app", "modules", "context", "fuel"])?;
                if !self.snapshots.is_empty() {
                    return Err("scope already open".into());
                }
                self.snapshots.push(open_cells(&req)?);
                Ok(json!({"snapshot":0,"step":0}))
            }
            "step" => {
                known(&req, &["op", "from", "cell", "offset"])?;
                if self.snapshots.len() >= 65 {
                    return Err("snapshot limit reached".into());
                }
                let id = integer(field(&req, "from")?)?;
                let c = self.snapshots.get(id).ok_or("unknown snapshot")?;
                let offset = req.get("offset").map(integer).transpose()?.unwrap_or(0);
                let (next, result) = step(c, field(&req, "cell")?, 0)?;
                let mut reply = preview(&Value::Record(result), offset)?;
                reply["snapshot"] = json!(self.snapshots.len());
                reply["step"] = json!(next.step);
                if reply.to_string().len() > 524288 {
                    return Err("scope output limit, request a smaller slice".into());
                }
                self.snapshots.push(next);
                Ok(reply)
            }
            _ => Err("unknown session operation".into()),
        }
    }
}
