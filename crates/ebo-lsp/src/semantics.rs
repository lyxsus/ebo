//! One set of observations per open revision. Only an explicitly opted-in
//! session may evaluate, and the reader has no filesystem or network fallback.
use super::{Session, answer, navigation::resolve, range};
use ebo_analysis::Analysis;
use ebo_modules::{Program, Source};
use ebo_runtime::{
    algebra::{Group, Reason, Step, listed},
    exact::{Family, Reduction},
    logic,
    program::{Engine, Value as Output},
    reason::{Basis, Trace},
    static_check,
    types::{Check, Status},
};
use ebo_syntax::{Kind, TextSize};
use lsp_server::{ErrorCode, Request, Response};
use lsp_types::{Position, Range, Uri};
use serde_json::{Value, from_value, json};

/// What `editor.ebo` words: a kind, texts, then other values.
macro_rules! note {
    ($kind:literal $(, $text:expr)* $(; $value:expr)*) => {
        Value::Array(vec![$kind.into() $(, $text.to_string().into())* $(, json!($value))*])
    };
}

#[derive(PartialEq)]
struct Link {
    uri: Uri,
    version: i32,
    span: Option<Range>,
    triple: [String; 3],
    /// The events that made a triple of a Turtle file.
    events: String,
}

#[derive(PartialEq)]
pub(super) struct Insight {
    span: Range,
    notes: Vec<Value>,
    code: Option<&'static str>,
    links: Vec<Link>,
}

impl Insight {
    fn new(span: Range, note: Value, code: Option<&'static str>) -> Self {
        Self {
            span,
            notes: vec![note],
            code,
            links: vec![],
        }
    }

    pub fn problem(&self) -> bool {
        self.code.is_some()
    }

    pub fn json(&self) -> Value {
        let links = self.links.iter().map(|l| {
            json!({"uri":l.uri,"version":l.version,"range":l.span,
                "triple":l.triple,"events":l.events})
        });
        json!({"range":self.span,"notes":self.notes,"code":self.code,
            "links":links.collect::<Vec<_>>()})
    }

    /// Link a bounded sample of the explanation. A large group should
    /// never turn an editor hover into an expansion of every witness.
    fn witnesses<'p>(
        mut self,
        session: &Session,
        proofs: impl Iterator<Item = &'p [Step]>,
        remaining: &mut usize,
    ) -> Self {
        for step in proofs.flatten() {
            if *remaining == 0 {
                break;
            }
            *remaining -= 1;
            match step {
                Step::Body { matches, row } => {
                    for t in matches.at(*row).derivations().iter().take(8) {
                        self = self.proof(session, t);
                    }
                }
                Step::Group(group) => {
                    let Group {
                        column,
                        required,
                        groups,
                    } = group.as_ref();
                    self.notes
                        .push(note!("distinct", groups.len(), column, required));
                    for (term, nested) in groups.iter().take(8) {
                        if *remaining == 0 {
                            break;
                        }
                        self.notes.push(note!("member", column, term.text()));
                        self = self.witnesses(session, listed(nested), remaining);
                    }
                }
                Step::Absent(absent) => self.notes.push(note!("absent", absent.pattern)),
            }
        }
        self
    }

    fn proof(mut self, session: &Session, t: &Trace) -> Self {
        for (_, fact) in t.steps().into_iter().take(32) {
            match fact.basis() {
                Basis::Derived { rule, .. } => {
                    let [s, _, o] = fact.triple;
                    self.notes.push(note!("derived", rule, s.text(), o.text()));
                }
                Basis::Asserted(a) => {
                    // Conclusions of a rule program link to the facts it used.
                    let lineage = if logic::is_derived(a) {
                        logic::lineage(a)
                    } else {
                        Vec::new()
                    };
                    for fact in lineage.iter().filter(|f| !f.supports.is_empty()).take(32) {
                        let [s, p, o] = fact.triple.each_ref().map(|t| t.text());
                        let rule = fact.supports[0].rule;
                        self.notes.push(note!("lineage", rule, s, p, o));
                    }
                    let stated = a.origins.iter().map(|o| (&a.triple, o.as_ref()));
                    let earlier = lineage
                        .iter()
                        .flat_map(|f| f.sources.iter().map(move |o| (&f.triple, *o)));
                    for (triple, origin) in stated.chain(earlier).take(64) {
                        let Some((uri, doc)) = session.open.iter().find(|(uri, _)| {
                            origin
                                .source
                                .strip_prefix(uri.as_str())
                                .is_some_and(|suffix| suffix.starts_with(['@', ':']))
                        }) else {
                            continue;
                        };
                        let file = doc.analysis(uri);
                        let mut add = |span: Option<Range>, events: String| {
                            let link = Link {
                                uri: uri.clone(),
                                version: doc.version,
                                span,
                                triple: triple.each_ref().map(|t| t.text().to_string()),
                                events,
                            };
                            if self.links.len() < 32 && !self.links.contains(&link) {
                                self.links.push(link)
                            }
                        };
                        for r in &origin.ranges {
                            if file.position(r.start()).is_some()
                                && file.position(r.end()).is_some()
                            {
                                add(Some(range(file, *r)), String::new());
                            }
                        }
                        if !origin.events.is_empty() {
                            add(None, format!("{:?}", origin.events))
                        }
                    }
                }
            }
        }
        self
    }
}

fn at(file: &Analysis, uri: &Uri, site: &str) -> Option<Range> {
    let (line, col) = site
        .strip_prefix(uri.as_str())?
        .strip_prefix(':')?
        .split_once(':')?;
    let start = usize::from(file.offset(line.parse::<usize>().ok()?.checked_sub(1)?, 0)?);
    let skip = col.parse::<usize>().ok()?.checked_sub(1)?;
    let prefix = file.source()[start..]
        .chars()
        .take(skip)
        .map(char::len_utf8)
        .sum::<usize>();
    let pos = TextSize::try_from(start + prefix).ok()?;
    let token = file.parse.root().token_at_offset(pos).right_biased()?;
    Some(range(file, token.text_range()))
}

impl Session {
    pub(super) fn refresh(&mut self, changed: &Uri) {
        let mut docs: Vec<_> = self.open.keys().cloned().collect();
        docs.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        for uri in docs {
            if uri.as_str().ends_with(".ttl") {
                continue;
            }
            let hints = self.insights(&uri);
            let doc = self.open.get_mut(&uri).unwrap();
            let edited = doc
                .insights
                .iter()
                .filter(|i| i.problem())
                .ne(hints.iter().filter(|i| i.problem()));
            doc.insights = hints;
            if &uri != changed && edited {
                self.refreshes.push(doc.diagnostics(&uri))
            }
        }
    }

    fn insights(&self, uri: &Uri) -> Vec<Insight> {
        let file = self.open[uri].analysis(uri);
        if !file.parse.diagnostics.is_empty() {
            return vec![];
        }
        let program = match self.linked(
            Source::new(uri.as_str(), file.source()).with_tree(file.parse.clone()),
            false,
        ) {
            Ok(p) => p,
            Err(problem) => {
                let Some(span) = at(file, uri, &problem.site) else {
                    return vec![];
                };
                // An unopened dependency can be described on hover. It is
                // not a diagnostic against the contents of this buffer.
                let diagnostic = (problem.code != "M001").then_some(problem.code);
                return vec![Insight::new(span, note!("text", problem), diagnostic)];
            }
        };
        let info = static_check::analyze_types(&program);
        let mut items = Vec::new();
        if program.module(0).explicit() {
            let ids = program
                .bindings()
                .filter(|(_, b)| b.statement.kind() != Kind::Open)
                .map(|(id, _)| (program.declaration(id), id))
                .collect::<std::collections::HashMap<_, _>>();
            for usage in program
                .usages()
                .into_iter()
                .filter(|u| u.site.module == 0 && !u.declaration)
            {
                let [definition] = usage.definitions.as_slice() else {
                    continue;
                };
                let mut parts = if let Some(&id) = ids.get(definition) {
                    vec![program.signature(id), program.documentation(id)]
                } else if let Some(detail) = program.detail(*definition) {
                    vec![detail]
                } else {
                    continue;
                };
                if definition.module != 0 {
                    parts.push(
                        program
                            .module(definition.module)
                            .source
                            .location
                            .to_string(),
                    )
                }
                let note = note!("usage"; parts);
                items.push(Insight::new(range(file, usage.site.range), note, None))
            }
        }
        for (span, doc) in program.standard_uses(0) {
            items.push(Insight::new(
                range(file, span),
                note!("text", doc.text()),
                None,
            ))
        }
        for call in &info.host_calls {
            if program.root_module(call.site.module) == 0 {
                items.push(Insight::new(
                    range(file, call.site.range),
                    note!("call", call.operation, call.requirement()),
                    None,
                ));
            }
        }
        for (id, kind) in info.bindings {
            let binding = program.binding(id);
            if program.root_module(binding.owner) == 0 && binding.statement.kind() != Kind::Open {
                let kind = info
                    .schemes
                    .get(&id)
                    .and_then(|s| s.as_deref().ok())
                    .unwrap_or(kind);
                let span = range(file, binding.name.text_range());
                items.push(Insight::new(
                    span,
                    note!("binding", program.signature(id), kind),
                    None,
                ));
            }
        }
        for (site, diag) in info.diagnostics {
            if program.root_module(site.module) == 0 {
                items.push(Insight::new(
                    range(file, site.range),
                    note!("text", diag.message),
                    Some(diag.code),
                ))
            }
        }
        if !self.graphs || items.iter().any(|i| i.code.is_some()) {
            for (s, message) in info.deferred {
                if program.root_module(s.module) == 0 {
                    items.push(Insight::new(
                        range(file, s.range),
                        note!("deferred", message),
                        None,
                    ))
                }
            }
            return items;
        }
        let mut reader = |from: &str, path: &str| {
            let location = resolve(from, path).ok_or("invalid graph URI")?;
            let uri = location
                .parse::<Uri>()
                .map_err(|_| "invalid document URI")?;
            if !location.starts_with("file:")
                || !(location.ends_with(".ebo") || location.ends_with(".ttl"))
            {
                return Err("only open local .ebo or .ttl graph buffers are available".into());
            }
            let doc = self
                .open
                .get(&uri)
                .ok_or_else(|| format!("open {location} to inspect graph evidence"))?;
            Ok(Source::new(uri.as_str(), doc.analysis(&uri).source())
                .with_tree(doc.analysis(&uri).parse.clone()))
        };
        match Engine::new(&program, &mut reader)
            .limit_loops(100_000)
            .run(None)
        {
            // Host grants are intentionally absent in this process. A
            // missing scorer is an execution requirement, not a type error.
            Err(problem)
                if matches!(problem.code, "N004" | "S002") && !info.host_calls.is_empty() => {}
            Err(problem) => {
                if let Some(span) = at(file, uri, &problem.site) {
                    let mut hint =
                        Insight::new(span, note!("text", problem.message), Some(problem.code));
                    for note in problem.notes.iter().take(12) {
                        hint.notes.push(note!("text", note))
                    }
                    items.push(hint);
                }
            }
            Ok(report) => {
                let mut editor = Editor {
                    session: self,
                    file,
                    uri,
                    items: &mut items,
                };
                editor.report(&program, &report);
            }
        }
        items
    }

    pub(super) fn meaning(&self, req: Request) -> Response {
        let params = &req.params;
        let target = || {
            let uri: Uri = from_value(params["textDocument"]["uri"].clone()).ok()?;
            Some((
                uri,
                if req.method == "textDocument/hover" {
                    (
                        "hover",
                        json!(from_value::<Position>(params["position"].clone()).ok()?),
                    )
                } else {
                    (
                        "actions",
                        json!(from_value::<Range>(params["range"].clone()).ok()?),
                    )
                },
            ))
        };
        let Some((uri, (function, place))) = target() else {
            return Response::new_err(
                req.id,
                ErrorCode::InvalidParams as i32,
                "invalid evidence request".into(),
            );
        };
        let Some(doc) = self.open.get(&uri) else {
            return Response::new_ok(req.id, Value::Null);
        };
        let insights = doc.insights.iter().map(Insight::json).collect();
        answer(req.id, function, vec![place, insights])
    }
}

fn member(name: impl ToString, value: impl ToString) -> [String; 2] {
    [name.to_string(), value.to_string()]
}

fn texts(items: &[impl ToString]) -> Vec<String> {
    items.iter().map(ToString::to_string).collect()
}

struct Editor<'a> {
    file: &'a Analysis,
    session: &'a Session,
    uri: &'a Uri,
    items: &'a mut Vec<Insight>,
}

impl Editor<'_> {
    fn report(&mut self, program: &Program, report: &ebo_runtime::program::Report) {
        for (name, v) in &report.values {
            let Some(id) = program.module(0).locals.get(name) else {
                continue;
            };
            let b = program.binding(*id);
            self.value(v, range(self.file, b.statement.text_range()));
        }
        let queries = program
            .module(0)
            .statements
            .iter()
            .filter(|n| !matches!(n.kind(), Kind::Fact | Kind::NamedGraph));
        for (n, v) in queries.zip(&report.observations) {
            self.value(v, range(self.file, n.text_range()));
        }
        for r in report.reductions.iter().take(128) {
            if let Some(span) = at(self.file, self.uri, &r.site) {
                self.reduction(r, span);
            }
        }
        for c in &report.checks {
            if let Some(span) = at(self.file, self.uri, &c.site) {
                self.check(c, span, &[])
            }
        }
    }
    fn check(&mut self, c: &Check, fallback: Range, candidate: &[Trace]) {
        let span = at(self.file, self.uri, &c.site).unwrap_or(fallback);
        let mut insight = Insight::new(
            span,
            note!(
                "check",
                c.variable,
                c.value,
                c.status.name(),
                c.expected,
                c.reason
            ),
            (c.status != Status::Established).then_some("E004"),
        );
        if let Some(trace) = &c.evidence {
            insight = insight.proof(self.session, trace)
        }
        // Even an unknown type has a positive witness for the candidate.
        for trace in candidate.iter().take(8) {
            insight = insight.proof(self.session, trace);
        }
        if !self
            .items
            .iter()
            .any(|i| i.span == insight.span && i.notes == insight.notes)
        {
            self.items.push(insight)
        }
    }
    fn reduction(&mut self, r: &Reduction, span: Range) {
        let mut hint = Insight::new(span, note!("reduction", r.input, r.result), None);
        for step in r.steps.iter().take(16) {
            let inputs = format!("{:?}", step.inputs);
            hint.notes.push(note!(
                "step",
                step.id,
                step.operation,
                inputs,
                step.value,
                step.reused
            ));
        }
        self.items.push(hint);
    }
    fn note(&mut self, span: Range, note: Value) {
        self.items.push(Insight::new(span, note, None))
    }
    fn value(&mut self, v: &Output, span: Range) {
        match v {
            Output::LookupTable(t) => {
                let info = &t.report()["layout"];
                let note = note!("lookup", info["cases"], info["recordBytes"], info["widths"]);
                self.note(span, note);
            }
            Output::Traversal(path) => {
                let note = note!(
                    "path",
                    path.label,
                    path.keys.len(),
                    path.witness_count(),
                    path.status(),
                    path.view.identity()
                );
                let mut hint = Insight::new(span, note, None);
                let mut remaining = 64;
                for proofs in path.keys.values().take(8) {
                    hint = hint.witnesses(self.session, listed(proofs), &mut remaining)
                }
                for trace in path.existential.iter().take(8) {
                    hint = hint.proof(self.session, trace)
                }
                self.items.push(hint)
            }
            Output::Cells(c) => {
                let mut counts = std::collections::BTreeMap::new();
                for (status, _, _) in c.entries() {
                    *counts.entry(status).or_insert(0) += 1
                }
                let (shape, counts) = (format!("{:?}", c.shape()), format!("{counts:?}"));
                self.note(span, note!("cells", shape, counts, c.snapshot()))
            }
            Output::Labeled(t) => {
                let shape = format!("{:?}", t.shape());
                let mut hint = Insight::new(span, note!("labeled", t.dtype(), shape), None);
                for (i, axis) in t.axes().iter().enumerate() {
                    if let Some(axis) = axis {
                        let keys: Vec<_> = axis.keys().iter().take(4).map(|k| k.text()).collect();
                        let n = axis.keys().len();
                        hint.notes.push(note!("axis", i, n, axis.snapshot(); keys));
                    }
                }
                self.items.push(hint)
            }
            Output::Dense(t) => {
                let shape = format!("{:?}", t.shape());
                let preview = &t.preview(12)["preview"];
                self.note(
                    span,
                    note!("dense", t.dtype(), shape, t.byte_len(), preview),
                )
            }
            Output::Bytes(b) => self.note(span, note!("bytes", b.len(), b.preview(24)["hex"])),
            Output::Residual(e) => {
                let free: Vec<_> = e.variables().into_iter().collect();
                let mut hint = Insight::new(span, note!("residual", e; free), None);
                for need in e.obligations().iter().take(16) {
                    hint.notes.push(note!("requires", need));
                }
                self.items.push(hint);
            }
            Output::Solution(s) => {
                let note = note!("solution", s.status.name(), s.method, s.goal);
                let mut hint = Insight::new(span, note, None);
                for answer in s.answers.iter().take(8) {
                    let values: Vec<_> = answer.iter().map(|(k, v)| member(k, v)).collect();
                    hint.notes.push(note!("members"; values));
                }
                if let Some(family) = &s.family {
                    for (name, v) in &s.fixed {
                        hint.notes.push(note!("member", name, v));
                    }
                    hint.notes.push(match family {
                        Family::Interval { variable, interval } => {
                            note!("interval", interval.describe(variable), interval.domain)
                        }
                        Family::Linear(f) => note!("linear", f; f.integral),
                    });
                }
                for step in s.steps.iter().rev().take(12).rev() {
                    hint.notes.push(note!("text", step));
                }
                self.items.push(hint);
            }
            Output::Claim(c) => {
                let note = note!("claim", c.verdict.name(), c.domain, c.body; texts(&c.steps));
                self.note(span, note)
            }
            Output::Proof(p) => {
                let claim = p.claim();
                self.note(span, note!("proof", claim.body; texts(&claim.steps)))
            }
            Output::Rule(r) => self.note(span, note!("law", r.proof().claim().body; r.reverse())),
            Output::Fixed(f) => {
                let note = note!("fixed", f.values.len(), f.rounds.len());
                let mut hint = Insight::new(span, note, None);
                for (i, round) in f.rounds.iter().take(16).enumerate() {
                    let terms: Vec<_> = round.added.iter().take(8).map(|x| x.text()).collect();
                    hint.notes.push(note!("round", i + 1; terms));
                }
                for trace in f
                    .rounds
                    .iter()
                    .flat_map(|r| r.supports.values())
                    .flatten()
                    .flat_map(|support| &support.evidence)
                    .take(12)
                {
                    hint = hint.proof(self.session, trace);
                }
                self.items.push(hint);
            }
            Output::Calculation {
                subject,
                reductions,
            } => {
                self.value(subject, span);
                for trace in reductions.iter().take(8) {
                    self.reduction(trace, span);
                }
            }
            Output::Snapshot(view) => {
                for (f, t) in view
                    .inferred()
                    .filter(|(f, _)| {
                        f.triple[1].text() == "http://www.w3.org/1999/02/22-rdf-syntax-ns#type"
                    })
                    .take(32)
                {
                    let note = note!("inferred", f.triple[0].text(), f.triple[2].text());
                    let hint = Insight::new(span, note, None).proof(self.session, &t);
                    self.items.push(hint);
                }
            }
            Output::Check(c) => self.check(c, span, &[]),
            Output::RuleProof(p) => {
                self.note(span, note!("rule", p.status(), p.claim().report()["head"]))
            }
            Output::RuleDiscovery(d) => {
                let r = d.report();
                let note = note!("discovery", r["proved"], r["proposed"], r["status"]);
                self.note(span, note)
            }
            Output::RulePlan(p) => {
                let n = p.report()["shortcuts"].as_array().map_or(0, Vec::len);
                self.note(span, note!("shortcuts", n))
            }
            Output::VerifiedCode(code) => {
                let r = code.receipt();
                let result = r["resultType"].as_str().unwrap_or("?");
                self.note(span, note!("code", r["instructions"], r["steps"], result))
            }
            Output::Syntax(tree) => {
                let (nodes, bindings) = (tree.nodes().len(), tree.bindings().len());
                self.note(span, note!("syntax", nodes, bindings))
            }
            Output::Clause(c) => {
                self.note(span, note!("clause", c.body().len(), c.report()["head"]))
            }
            Output::Theory(t) => self.note(span, note!("theory", t.rules().len())),
            Output::Derivation(d) => {
                let r = d.report();
                self.note(span, note!("closure", r["facts"], r["rounds"]))
            }
            Output::Evidence(e) => {
                let r = e.report();
                self.note(span, note!("evidence", r["status"], r["goal"], r["proof"]))
            }
            Output::Representation(plan) => {
                let r = plan.report();
                let strategy = r["strategy"].as_str().unwrap_or("representation");
                let (initial, width) = (&r["initialStates"], &r["width"]);
                self.note(
                    span,
                    note!("representation", strategy, initial, plan.states(), width),
                )
            }
            Output::Index(index) => {
                let mut text = index.observe().to_string();
                // The text of the note has at most 800 characters.
                let room = 791 - index.revision().to_string().chars().count();
                if text.chars().count() > room {
                    text = text.chars().take(room).collect();
                    text.push('…');
                }
                self.note(span, note!("index", index.revision(), text))
            }
            Output::Deployment(plan) => {
                let r = plan.report();
                let assignments = format!("{:?}", plan.assignments());
                let sites = plan.sites().len();
                self.note(
                    span,
                    note!("placement", sites, r["tested"], r["optimal"], assignments),
                )
            }
            Output::Preview(p) => {
                let (result, cost) = (&p.report()["result"], &p.report()["cost"]);
                let status = result["status"].as_str().unwrap_or("unresolved");
                self.note(span, note!("preview", status, cost, result["answer"]))
            }
            Output::Training(step) => {
                let revision = &step.model.expected.revision;
                self.note(span, note!("training", step.before, step.after, revision))
            }
            Output::QueryPlan(p) => {
                let report = p.report();
                let status = report["status"].as_str().unwrap_or("unknown");
                let kind = format!("{:?}", p.observation());
                let note = note!("plan", kind, status, p.table().len(), p.classes().len());
                let mut hint = Insight::new(span, note, None);
                let policy = &report["policy"];
                if let Some(reads) = policy["expectedReads"].as_str() {
                    hint.notes.push(note!("expected", reads, policy["worst"]));
                } else if let Some(pair) = policy.get("indistinguishable") {
                    hint.notes.push(note!("indistinguishable", pair));
                }
                self.items.push(hint);
            }
            Output::Execution(e) => {
                let note = note!("execution", e.status(), e.reads(), e.receipts().len());
                let mut hint = Insight::new(span, note, None);
                if let Some(a) = e.answer() {
                    hint.notes.push(note!("text", format!("{a:?}")));
                }
                if let Some(reason) = e.reason() {
                    hint.notes.push(note!("text", reason));
                }
                self.items.push(hint);
            }
            Output::Watch(w) => {
                let d = w.changes();
                let note = note!("watch", w.strategy(), w.keys().len(), w.witness_count());
                let mut hint = Insight::new(span, note, None);
                if !w.partition().is_empty() {
                    let columns = texts(w.partition());
                    let (updated, reused) = (d.partitions_evaluated, d.partitions_reused);
                    hint.notes.push(note!("grouped", updated, reused; columns));
                }
                if let Some(reason) = w.fallback() {
                    hint.notes.push(note!("fresh", reason));
                }
                hint.notes.push(note!(
                    "changes",
                    d.added.len(),
                    d.removed.len(),
                    d.evidence.len(),
                    d.reason_changed.len()
                ));
                if w.incomplete() {
                    hint.notes.push(note!("incomplete"));
                }
                if w.unproven() {
                    self.value(&Output::Rows(w.current()), span);
                }
                self.items.push(hint);
            }
            Output::Cards(c) => {
                let render = c.render();
                let note = note!("cards", render.items.len(), render.ranking);
                let mut hint = Insight::new(span, note, None);
                if let Some((scored, reused)) = c.rank_work() {
                    hint.notes.push(note!("ranked", scored, reused));
                }
                self.items.push(hint);
            }
            Output::Rows(r) => {
                let mut shown = std::collections::HashSet::new();
                let mut established = 0usize;
                let mut issues = 0usize;
                r.visit_checked(|body| {
                    for c in body.checks() {
                        let positive = c.status == Status::Established;
                        if (positive && established >= 32)
                            || (!positive && issues >= 128)
                            || !shown.insert((
                                &c.site,
                                &c.value,
                                &c.expected,
                                &c.snapshot,
                                c.status.name(),
                            ))
                        {
                            continue;
                        }
                        if positive {
                            established += 1;
                            self.check(c, span, &[]);
                        } else {
                            issues += 1;
                            self.check(c, span, &body.derivations());
                        }
                    }
                });
            }
            Output::Validation(r) => {
                self.note(span, note!("shacl", r.targets.len(), r.results.len()));
                for issue in r.results.iter().take(128) {
                    let path = issue.path_text.as_deref().unwrap_or("");
                    let (focus, component) = (issue.focus.text(), &issue.component);
                    let note = note!("violation", focus, path, component, issue.message);
                    self.items.push(
                        Insight::new(span, note, Some("V004"))
                            .proof(self.session, &issue.source)
                            .proof(self.session, &issue.evidence),
                    );
                }
            }
            Output::Explanation { rows, key, .. } => {
                let mut budget = 32;
                if let Some(proofs) = rows.keys.get(key) {
                    let hint = Insight::new(span, note!("supporting"; json!([])), None).witnesses(
                        self.session,
                        proofs.iter(),
                        &mut budget,
                    );
                    self.items.push(hint);
                } else if let Some(reason) = rows.reason(key) {
                    let mut hint = Insight::new(
                        span,
                        note!("text", ebo_runtime::interactive::reason(reason)),
                        None,
                    );
                    match reason {
                        Reason::Excluded { witnesses, .. } => {
                            hint = hint.witnesses(self.session, listed(witnesses), &mut budget)
                        }
                        Reason::Count { groups, column, .. } => {
                            for (term, proofs) in groups.iter().take(8) {
                                hint.notes.push(note!("member", column, term.text()));
                                hint = hint.witnesses(self.session, listed(proofs), &mut budget);
                            }
                        }
                        Reason::Incomplete { missing, .. } => {
                            for pred in missing.iter().take(8) {
                                hint.notes.push(note!("text", pred.as_str()));
                            }
                        }
                        Reason::Missing => (),
                    }
                    self.items.push(hint);
                }
            }
            Output::Explanations { rows, selection } => {
                let mut budget = 32;
                for (key, proofs) in rows.matching(selection) {
                    if budget == 0 {
                        break;
                    }
                    let row = rows.columns.iter().zip(key);
                    let row: Vec<_> = row.map(|(name, term)| member(name, term.text())).collect();
                    let hint = Insight::new(span, note!("supporting"; [row]), None).witnesses(
                        self.session,
                        proofs.iter(),
                        &mut budget,
                    );
                    self.items.push(hint);
                }
            }
            Output::List(values) => {
                for item in values.iter().take(32) {
                    self.value(item, span)
                }
            }
            _ => (),
        }
    }
}
