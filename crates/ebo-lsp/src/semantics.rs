//! One set of observations per open revision. Only an explicitly opted-in
//! session may evaluate, and the reader has no filesystem or network fallback.
use super::{Session, navigation::resolve, range};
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
use serde_json::{Value, json};
use std::fmt::Write;

#[derive(PartialEq)]
struct Link {
    uri: Uri,
    version: i32,
    span: Option<Range>,
    title: String,
}

pub(super) struct Insight {
    span: Range,
    text: String,
    code: Option<&'static str>,
    links: Vec<Link>,
}

impl Insight {
    fn new(span: Range, text: impl Into<String>, code: Option<&'static str>) -> Self {
        Self {
            span,
            text: text.into(),
            code,
            links: vec![],
        }
    }

    pub fn diagnostic(&self) -> Option<Value> {
        let code = self.code?;
        Some(
            json!({"range":self.span,"severity":1,"source":"ebo","code":code,"message":self.text,
                "relatedInformation":self.links.iter().filter_map(|l|Some(json!({
                    "location":{"uri":l.uri,"range":l.span?},"message":l.title}))).collect::<Vec<_>>()
            }),
        )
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
                    write!(
                        self.text,
                        "\n{} distinct {column} · required {required}",
                        groups.len()
                    )
                    .unwrap();
                    for (term, nested) in groups.iter().take(8) {
                        if *remaining == 0 {
                            break;
                        }
                        write!(self.text, "\n{column} = {}", term.text()).unwrap();
                        self = self.witnesses(session, listed(nested), remaining);
                    }
                }
                Step::Absent(absent) => write!(
                    self.text,
                    "\nNo match for {} on complete inputs",
                    absent.pattern
                )
                .unwrap(),
            }
        }
        self
    }

    fn proof(mut self, session: &Session, t: &Trace) -> Self {
        for (_, fact) in t.steps().into_iter().take(32) {
            match fact.basis() {
                Basis::Derived { rule, .. } => {
                    let [s, _, o] = fact.triple;
                    write!(self.text, "\n{rule} · {} → {}", s.text(), o.text()).unwrap();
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
                        write!(self.text, "\nrule {rule} · {s} {p} {o}").unwrap();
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
                        let title = format!(
                            "{} {} {}",
                            triple[0].text(),
                            triple[1].text(),
                            triple[2].text()
                        );
                        let mut add = |span: Option<Range>, title: String| {
                            let link = Link {
                                uri: uri.clone(),
                                version: doc.version,
                                span,
                                title,
                            };
                            if self.links.len() < 32 && !self.links.contains(&link) {
                                self.links.push(link)
                            }
                        };
                        for r in &origin.ranges {
                            if file.position(r.start()).is_some()
                                && file.position(r.end()).is_some()
                            {
                                add(Some(range(file, *r)), title.clone());
                            }
                        }
                        if !origin.events.is_empty() {
                            add(None, format!("{title} · Turtle events {:?}", origin.events))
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
                .filter_map(Insight::diagnostic)
                .ne(hints.iter().filter_map(Insight::diagnostic));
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
                return vec![Insight::new(span, problem.to_string(), diagnostic)];
            }
        };
        let info = static_check::analyze(&program);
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
                let mut detail = if let Some(&id) = ids.get(definition) {
                    let mut text = program.signature(id);
                    let doc = program.documentation(id);
                    if !doc.is_empty() {
                        write!(text, "\n{doc}").unwrap()
                    }
                    text
                } else if let Some(detail) = program.detail(*definition) {
                    detail
                } else {
                    continue;
                };
                if definition.module != 0 {
                    write!(
                        detail,
                        "\n{}",
                        program.module(definition.module).source.location
                    )
                    .unwrap()
                }
                items.push(Insight::new(range(file, usage.site.range), detail, None))
            }
        }
        for (span, doc) in program.standard_uses(0) {
            items.push(Insight::new(range(file, span), doc.text(), None))
        }
        for call in &info.host_calls {
            if program.root_module(call.site.module) == 0 {
                items.push(Insight::new(
                    range(file, call.site.range),
                    format!(
                        "{} {}\nThe editor never invokes a model.",
                        call.operation,
                        call.requirement()
                    ),
                    None,
                ));
            }
        }
        for (id, kind) in info.bindings {
            let binding = program.binding(id);
            if program.root_module(binding.owner) == 0 && binding.statement.kind() != Kind::Open {
                let span = range(file, binding.name.text_range());
                items.push(Insight::new(
                    span,
                    format!("{} · {kind}", program.signature(id)),
                    None,
                ));
            }
        }
        for (site, diag) in info.diagnostics {
            if program.root_module(site.module) == 0 {
                items.push(Insight::new(
                    range(file, site.range),
                    diag.message,
                    Some(diag.code),
                ))
            }
        }
        if !self.graphs || items.iter().any(|i| i.code.is_some()) {
            for (s, message) in info.deferred {
                if program.root_module(s.module) == 0 {
                    items.push(Insight::new(
                        range(file, s.range),
                        format!("Deferred · {message}"),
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
                    let mut hint = Insight::new(span, problem.message, Some(problem.code));
                    for note in problem.notes.iter().take(12) {
                        write!(hint.text, "\n{note}").unwrap()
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
        let response = || -> Option<Value> {
            let uri: Uri = serde_json::from_value(params["textDocument"]["uri"].clone()).ok()?;
            let Some(doc) = self.open.get(&uri) else {
                return Some(Value::Null);
            };
            if req.method == "textDocument/hover" {
                let p: Position = serde_json::from_value(params["position"].clone()).ok()?;
                let mut text = String::new();
                for hint in doc
                    .insights
                    .iter()
                    .filter(|i| i.span.start <= p && p < i.span.end)
                    .take(32)
                {
                    for line in hint.text.lines() {
                        writeln!(text, "    {line}").unwrap()
                    }
                    for (i, l) in hint.links.iter().enumerate() {
                        if l.uri.as_str().starts_with("file:") {
                            let line = l
                                .span
                                .map_or(String::new(), |s| format!("#L{}", s.start.line + 1));
                            let url = l.uri.as_str().replace('>', "%3E");
                            write!(text, " [Evidence {}](<{url}{line}>)", i + 1).unwrap();
                        }
                    }
                    text.push_str("\n\n");
                }
                return Some(if text.is_empty() {
                    Value::Null
                } else {
                    json!({"contents":{"kind":"markdown","value":text}})
                });
            }
            let r: Range = serde_json::from_value(params["range"].clone()).ok()?;
            let mut out = Vec::new();
            for hint in doc
                .insights
                .iter()
                .filter(|i| i.span.start <= r.end && r.start <= i.span.end)
            {
                for l in &hint.links {
                    let action = json!({"title":format!("Ebo · {}",l.title),"command":"ebo.openEvidence",
                        "arguments":[{"uri":l.uri,"version":l.version,"range":l.span}]});
                    if !out.contains(&action) {
                        out.push(action)
                    }
                    if out.len() == 32 {
                        return Some(Value::Array(out));
                    }
                }
            }
            Some(Value::Array(out))
        };
        match response() {
            Some(result) => Response::new_ok(req.id, result),
            None => Response::new_err(
                req.id,
                ErrorCode::InvalidParams as i32,
                "invalid evidence request".into(),
            ),
        }
    }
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
            format!(
                "{} = {} · {} as {}\n{}",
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
            .any(|i| i.span == insight.span && i.text == insight.text)
        {
            self.items.push(insight)
        }
    }
    fn reduction(&mut self, r: &Reduction, span: Range) {
        let mut text = format!("Reduce {} → {}", r.input, r.result);
        for step in r.steps.iter().take(16) {
            write!(
                text,
                "\n#{} {} {:?} → {}",
                step.id, step.operation, step.inputs, step.value
            )
            .unwrap();
            if step.reused > 0 {
                write!(text, " · reused {}×", step.reused).unwrap();
            }
        }
        self.items.push(Insight::new(span, text, None));
    }
    fn value(&mut self, v: &Output, span: Range) {
        match v {
            Output::LookupTable(t) => {
                let info = &t.report()["layout"];
                self.items.push(Insight::new(
                    span,
                    format!(
                        "Verified finite lookup · cases {} · {} B · field widths {}",
                        info["cases"], info["recordBytes"], info["widths"]
                    ),
                    None,
                ));
            }
            Output::Traversal(path) => {
                let mut hint = Insight::new(
                    span,
                    format!(
                        "{} · {} endpoints · {} witnesses · {}\n{}",
                        path.label,
                        path.keys.len(),
                        path.witness_count(),
                        path.status(),
                        path.view.identity()
                    ),
                    None,
                );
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
                self.items.push(Insight::new(
                    span,
                    format!("Keyed cells {:?} · {counts:?}\n{}", c.shape(), c.snapshot()),
                    None,
                ))
            }
            Output::Labeled(t) => {
                let mut detail = format!("{}{:?} · keyed tensor", t.dtype(), t.shape());
                for (i, axis) in t.axes().iter().enumerate() {
                    if let Some(axis) = axis {
                        write!(
                            detail,
                            "\nAxis {i} · {} keys at {} · {}",
                            axis.keys().len(),
                            axis.snapshot(),
                            axis.keys()
                                .iter()
                                .take(4)
                                .map(|k| k.text())
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                        .unwrap();
                    }
                }
                self.items.push(Insight::new(span, detail, None))
            }
            Output::Dense(t) => {
                let preview = t.preview(12);
                self.items.push(Insight::new(
                    span,
                    format!(
                        "{}{:?} · {} bytes · row-major · {}",
                        t.dtype(),
                        t.shape(),
                        t.byte_len(),
                        preview["preview"]
                    ),
                    None,
                ))
            }
            Output::Bytes(b) => self.items.push(Insight::new(
                span,
                format!("{} bytes · {}", b.len(), b.preview(24)["hex"]),
                None,
            )),
            Output::Residual(e) => {
                let mut text = format!(
                    "Residual · {e}\nFree · {}",
                    e.variables().into_iter().collect::<Vec<_>>().join(", ")
                );
                for need in e.obligations().iter().take(16) {
                    write!(text, "\nRequires {need}").unwrap();
                }
                self.items.push(Insight::new(span, text, None));
            }
            Output::Solution(s) => {
                let mut text = format!("{} · {} · {}", s.status.name(), s.method, s.goal);
                for answer in s.answers.iter().take(8) {
                    let values = answer
                        .iter()
                        .map(|(k, v)| format!("{k} = {v}"))
                        .collect::<Vec<_>>()
                        .join(", ");
                    write!(text, "\n{values}").unwrap();
                }
                if let Some(family) = &s.family {
                    for (name, v) in &s.fixed {
                        write!(text, "\n{name} = {v}").unwrap();
                    }
                    match family {
                        Family::Interval { variable, interval } => write!(
                            text,
                            "\n{} over {}",
                            interval.describe(variable),
                            interval.domain
                        ),
                        Family::Linear(f) => write!(
                            text,
                            "\n{f} over {}",
                            if f.integral { "Int" } else { "Rational" }
                        ),
                    }
                    .unwrap();
                }
                for step in s.steps.iter().rev().take(12).rev() {
                    write!(text, "\n{step}").unwrap();
                }
                self.items.push(Insight::new(span, text, None));
            }
            Output::Claim(c) => {
                self.items.push(Insight::new(
                    span,
                    format!(
                        "{} over {} · {}\n{}",
                        c.verdict.name(),
                        c.domain,
                        c.body,
                        c.steps.join("\n")
                    ),
                    None,
                ));
            }
            Output::Proof(p) => self.items.push(Insight::new(
                span,
                format!(
                    "Certified · {}\n{}",
                    p.claim().body,
                    p.claim().steps.join("\n")
                ),
                None,
            )),
            Output::Rule(r) => self.items.push(Insight::new(
                span,
                format!(
                    "{} · {}",
                    if r.reverse() { "backward" } else { "forward" },
                    r.proof().claim().body
                ),
                None,
            )),
            Output::Fixed(f) => {
                let mut hint = Insight::new(
                    span,
                    format!(
                        "Least fixed point · {} terms in {} growing rounds",
                        f.values.len(),
                        f.rounds.len()
                    ),
                    None,
                );
                for (i, round) in f.rounds.iter().take(16).enumerate() {
                    let terms = round
                        .added
                        .iter()
                        .take(8)
                        .map(|x| x.text())
                        .collect::<Vec<_>>()
                        .join(", ");
                    write!(hint.text, "\nRound {} adds {terms}", i + 1).unwrap();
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
                    self.items.push(
                        Insight::new(
                            span,
                            format!("Inferred {} as {}", f.triple[0].text(), f.triple[2].text()),
                            None,
                        )
                        .proof(self.session, &t),
                    );
                }
            }
            Output::Check(c) => self.check(c, span, &[]),
            Output::RuleProof(p) => self.items.push(Insight::new(
                span,
                format!("Rule · {} · {}", p.status(), p.claim().report()["head"]),
                None,
            )),
            Output::RuleDiscovery(d) => {
                let r = d.report();
                self.items.push(Insight::new(
                    span,
                    format!(
                        "Discovery · {} of {} proposed rules proved · {}",
                        r["proved"], r["proposed"], r["status"]
                    ),
                    None,
                ));
            }
            Output::RulePlan(p) => self.items.push(Insight::new(
                span,
                format!(
                    "Membership plan · {} checked shortcuts",
                    p.report()["shortcuts"].as_array().map_or(0, Vec::len)
                ),
                None,
            )),
            Output::VerifiedCode(code) => {
                let r = code.receipt();
                self.items.push(Insight::new(
                    span,
                    format!(
                        "Verified code · {} instructions · {} proof steps · {}",
                        r["instructions"],
                        r["steps"],
                        r["resultType"].as_str().unwrap_or("?")
                    ),
                    None,
                ));
            }
            Output::Syntax(tree) => self.items.push(Insight::new(
                span,
                format!(
                    "Inert syntax · {} nodes · {} bindings",
                    tree.nodes().len(),
                    tree.bindings().len()
                ),
                None,
            )),
            Output::Clause(c) => self.items.push(Insight::new(
                span,
                format!(
                    "Rule · {} premises → {}",
                    c.body().len(),
                    c.report()["head"]
                ),
                None,
            )),
            Output::Theory(t) => self.items.push(Insight::new(
                span,
                format!("Theory · {} explicit rules", t.rules().len()),
                None,
            )),
            Output::Derivation(d) => self.items.push(Insight::new(
                span,
                format!(
                    "Checked closure · {} facts in {} rounds",
                    d.report()["facts"],
                    d.report()["rounds"]
                ),
                None,
            )),
            Output::Evidence(e) => {
                let r = e.report();
                self.items.push(Insight::new(
                    span,
                    format!("Evidence · {} · {}\n{}", r["status"], r["goal"], r["proof"]),
                    None,
                ));
            }
            Output::Representation(plan) => {
                let r = plan.report();
                self.items.push(Insight::new(
                    span,
                    format!(
                        "{} · {} observations → {} states · {} bits at most",
                        r["strategy"].as_str().unwrap_or("representation"),
                        r["initialStates"],
                        plan.states(),
                        r["width"]
                    ),
                    None,
                ));
            }
            Output::Index(index) => {
                let mut text = format!("Index · {}\n{}", index.revision(), index.observe());
                if text.chars().count() > 800 {
                    text = text.chars().take(800).collect();
                    text.push('…');
                }
                self.items.push(Insight::new(span, text, None));
            }
            Output::Deployment(plan) => {
                self.items.push(Insight::new(
                    span,
                    format!(
                        "Placement · {} sites · {} candidates · optimal {}\nAssignments {:?} · host permission required",
                        plan.sites().len(), plan.report()["tested"], plan.report()["optimal"], plan.assignments()
                    ),None
                ));
            }
            Output::Preview(p) => {
                let result = &p.report()["result"];
                self.items.push(Insight::new(
                    span,
                    format!(
                        "Local preview · {} · cost {}\n{}",
                        result["status"].as_str().unwrap_or("unresolved"),
                        p.report()["cost"],
                        result["answer"]
                    ),
                    None,
                ));
            }
            Output::Training(step) => self.items.push(Insight::new(
                span,
                format!(
                    "Local training step · loss {} → {}\nRevision {}",
                    step.before, step.after, step.model.expected.revision
                ),
                None,
            )),
            Output::QueryPlan(p) => {
                let report = p.report();
                let status = report["status"].as_str().unwrap_or("unknown");
                let mut text = format!(
                    "{:?} plan · {status} · {} worlds · {} answers",
                    p.observation(),
                    p.table().len(),
                    p.classes().len()
                );
                let policy = &report["policy"];
                if let Some(reads) = policy["expectedReads"].as_str() {
                    write!(text, "\nExpected reads {reads} · worst {}", policy["worst"]).unwrap();
                } else if let Some(pair) = policy.get("indistinguishable") {
                    write!(text, "\nIndistinguishable worlds {pair}").unwrap();
                }
                self.items.push(Insight::new(span, text, None));
            }
            Output::Execution(e) => {
                let mut text = format!(
                    "{} · {} reads · {} batches",
                    e.status(),
                    e.reads(),
                    e.receipts().len()
                );
                if let Some(a) = e.answer() {
                    write!(text, "\n{a:?}").unwrap();
                }
                if let Some(reason) = e.reason() {
                    write!(text, "\n{reason}").unwrap();
                }
                self.items.push(Insight::new(span, text, None));
            }
            Output::Watch(w) => {
                let d = w.changes();
                let mut text = format!(
                    "{} watch · {} keys · {} witnesses",
                    w.strategy(),
                    w.keys().len(),
                    w.witness_count()
                );
                if !w.partition().is_empty() {
                    write!(
                        text,
                        "\nGrouped by {} · {} updated · {} reused",
                        w.partition().join(", "),
                        d.partitions_evaluated,
                        d.partitions_reused
                    )
                    .unwrap();
                }
                if let Some(reason) = w.fallback() {
                    write!(text, "\nFresh evaluation · {reason}").unwrap();
                }
                write!(
                    text,
                    "\n{} added · {} removed · {} proof changes · {} rejection changes",
                    d.added.len(),
                    d.removed.len(),
                    d.evidence.len(),
                    d.reason_changed.len()
                )
                .unwrap();
                if w.incomplete() {
                    text.push_str("\nIncomplete exclusion · roster withheld");
                }
                if w.unproven() {
                    self.value(&Output::Rows(w.current()), span);
                }
                self.items.push(Insight::new(span, text, None));
            }
            Output::Cards(c) => {
                let render = c.render();
                let mut text = format!("{} eligible · {}", render.items.len(), render.ranking);
                if let Some((scored, reused)) = c.rank_work() {
                    write!(text, "\n{scored} scored · {reused} reused").unwrap();
                }
                self.items.push(Insight::new(span, text, None));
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
                self.items.push(Insight::new(
                    span,
                    format!(
                        "SHACL · {} targets · {} violations",
                        r.targets.len(),
                        r.results.len()
                    ),
                    None,
                ));
                for issue in r.results.iter().take(128) {
                    let path = issue.path_text.as_deref().unwrap_or("");
                    let msg = format!(
                        "{} {} · {} · {}",
                        issue.focus.text(),
                        path,
                        issue.component,
                        issue.message
                    );
                    self.items.push(
                        Insight::new(span, msg, Some("V004"))
                            .proof(self.session, &issue.source)
                            .proof(self.session, &issue.evidence),
                    );
                }
            }
            Output::Explanation { rows, key, .. } => {
                let mut budget = 32;
                if let Some(proofs) = rows.keys.get(key) {
                    let hint = Insight::new(span, "Supporting assertions", None).witnesses(
                        self.session,
                        proofs.iter(),
                        &mut budget,
                    );
                    self.items.push(hint);
                } else if let Some(reason) = rows.reason(key) {
                    let mut hint =
                        Insight::new(span, ebo_runtime::interactive::reason(reason), None);
                    match reason {
                        Reason::Excluded { witnesses, .. } => {
                            hint = hint.witnesses(self.session, listed(witnesses), &mut budget)
                        }
                        Reason::Count { groups, column, .. } => {
                            for (term, proofs) in groups.iter().take(8) {
                                write!(hint.text, "\n{column} = {}", term.text()).unwrap();
                                hint = hint.witnesses(self.session, listed(proofs), &mut budget);
                            }
                        }
                        Reason::Incomplete { missing, .. } => {
                            for pred in missing.iter().take(8) {
                                write!(hint.text, "\n{}", pred.as_str()).unwrap();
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
                    let row = rows
                        .columns
                        .iter()
                        .zip(key)
                        .map(|(name, term)| format!("{name} = {}", term.text()))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let hint = Insight::new(span, format!("Supporting assertions · {row}"), None)
                        .witnesses(self.session, proofs.iter(), &mut budget);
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
