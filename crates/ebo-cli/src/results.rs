//! Render named observations alongside explicit why/whyNot requests.
//! Keys remain small. Expand complete proof assignments only on demand.
mod discovery;
mod exact;
mod print;
mod tensor;
use crate::write_stdout;
use ebo_modules::Program;
use ebo_runtime::{
    Ground,
    algebra::{Absent, Assertion, Group, Proof, Reason, Step, listed},
    logic,
    program::{CHECKS_PER_SITE, Omitted, Report, Value},
    reason::{Basis, Trace},
    types::{Check, Status},
};
use serde_json::{Value as Json, json};
use std::{
    collections::{BTreeMap, HashSet},
    fmt::Write,
};

fn key<'a>(row: impl IntoIterator<Item = &'a Ground>) -> Vec<&'a str> {
    row.into_iter().map(Ground::text).collect()
}

fn grouped(items: &BTreeMap<Ground, Vec<Proof>>) -> Vec<Json> {
    items
        .iter()
        .map(|(term, proofs)| json!({"value":term.text(),"witnesses":evidence(listed(proofs))}))
        .collect()
}

fn trace(t: &Trace) -> Json {
    let steps:Vec<_>=t.steps().into_iter().map(|(id,f)|{
        let triple=key(f.triple);
        match f.basis() {
            // A rule program put this fact into the graph that was queried.
            Basis::Asserted(a) if logic::is_derived(a) => json!({"id":id,"triple":triple,"rule":"derived",
                "lineage":logic::lineage_report(a)}),
            Basis::Asserted(a)=>json!({"id":id,"triple":triple,"rule":"asserted",
                "origins":a.origins.iter().map(|o|json!({"source":o.source.as_ref(),"events":o.events,
                    "ranges":o.ranges.iter().map(|r|[u32::from(r.start()),u32::from(r.end())]).collect::<Vec<_>>()
                })).collect::<Vec<_>>()}),
            Basis::Derived{rule,premises}=>json!({"id":id,"triple":triple,"rule":rule,"premises":premises}),
        }
    }).collect();
    json!({"roots":t.roots(),"steps":steps})
}

fn type_check(c: &Check) -> Json {
    json!({"kind":"typeCheck","column":c.variable,"value":c.value,"expected":c.expected,"site":c.site,
    "snapshot":c.snapshot,"status":c.status.name(),"reason":c.reason,"evidence":c.evidence.as_ref().map(trace)})
}

fn obligation(o: &ebo_runtime::algebra::Obligation) -> Json {
    json!({"column":o.variable,"value":o.value.text(),"class":o.class,"status":o.status.name(),"reason":o.reason,"site":o.site})
}

pub(crate) fn evidence<'a>(proofs: impl IntoIterator<Item = &'a [Step]>) -> Vec<Vec<Json>> {
    proofs.into_iter().map(|proof| proof.iter().map(|step| match step {
        Step::Body{matches,row} => { let body = matches.at(*row); let paths = body.paths(); json!({
            "kind":"body","site":body.site(),"snapshot":body.snapshot().as_ref(),
            "bindings":body.terms().into_iter().map(|(var,v)|(var,v.text())).collect::<BTreeMap<_,_>>(),
            "derivations":body.derivations().iter().map(trace).collect::<Vec<_>>(),
            "paths":paths.iter().map(|path|path.iter().map(|a|key(&a.triple)).collect::<Vec<_>>()).collect::<Vec<_>>(),
            "origins":paths.iter().map(|path|path.iter().map(|a|json!({
                "events":a.events,
                "ranges":a.ranges.iter().map(|r|[u32::from(r.start()),u32::from(r.end())]).collect::<Vec<_>>()
            })).collect::<Vec<_>>()).collect::<Vec<_>>(),
            "checks":body.checks().iter().map(type_check).collect::<Vec<_>>(),
            "unproven":body.unproven().iter().map(obligation).collect::<Vec<_>>()
        }) },
        Step::Group(g) => json!({"kind":"atLeast","column":g.column,
            "required":g.required,"count":g.groups.len(),"groups":grouped(&g.groups)}),
        Step::Absent(a) => json!({"kind":"absent","pattern":a.pattern,
            "complete":a.complete.iter().map(|p|p.as_str()).collect::<Vec<_>>()})
    }).collect()).collect()
}

pub(crate) fn reason(r: &Reason) -> Json {
    match r {
        Reason::Missing => json!({"kind":"missing_positive_evidence"}),
        Reason::Count {
            column,
            required,
            groups,
        } => json!({"kind":"insufficient_count",
            "column":column,"required":required,"count":groups.len(),"groups":grouped(groups)}),
        Reason::Excluded { pattern, witnesses } => {
            json!({"kind":"excluded","pattern":pattern,"witnesses":evidence(listed(witnesses))})
        }
        Reason::Incomplete { pattern, missing } => json!({"kind":"incomplete","pattern":pattern,
            "missing":missing.iter().map(|i|i.as_str()).collect::<Vec<_>>()}),
    }
}

pub(crate) fn maintenance(w: &ebo_runtime::incremental::Watch) -> Json {
    let d = w.changes();
    json!({"strategy": w.strategy(),"partition":w.partition(), "inputs":w.input_count(),
        "evaluated":d.partitions_evaluated, "reused":d.partitions_reused,
        "completenessChanged":d.completeness_changed,"reusedDelta":d.reused_delta,"fallback":w.fallback()})
}

pub(crate) fn watch(w: &ebo_runtime::incremental::Watch) -> Json {
    let delta = w.changes();
    let keys = |s: &std::collections::BTreeSet<Vec<Ground>>| {
        s.iter()
            .map(|k| key(k).into_iter().map(String::from).collect::<Vec<_>>())
            .collect::<Vec<_>>()
    };
    let rejected: Vec<_> = w
        .rejections()
        .into_iter()
        .map(|(k, r)| json!({"key":key(k),"reason":r}))
        .collect();
    json!({"kind":"watch","columns":w.columns(),"maintenance":maintenance(w),
        "rejected":rejected, "incomplete":w.incomplete(), "unproven":w.unproven(),
        "reasonChanged":keys(&delta.reason_changed),"keys":w.keys().map(key).collect::<Vec<_>>(),
        "witnesses":w.witness_count(),"counts":w.counts().iter().map(|(k,n)|json!({"by":key(k),"count":n})).collect::<Vec<_>>(),
        "added":keys(&delta.added),"removed":keys(&delta.removed),"evidenceChanged":keys(&delta.evidence),
        "insertedWitnesses":delta.inserted_witnesses,"deletedWitnesses":delta.deleted_witnesses,
        "reusedFacts":w.view().reused_facts(),"directSupports":w.view().supports().unwrap().len()})
}

fn path_report(path: &ebo_runtime::program::traversal::Traversal) -> Json {
    let mut report = json!({
        "kind":if path.explain{"pathEvidence"}else if path.operation.is_some(){"obligation"}else if path.projection.is_some(){"projection"}else{"path"},
        "label":path.label,"snapshot":path.view.identity(),"graph":path.view.name.to_string(),"infer":path.view.profile.name(),
        "min":path.bounds.min,"max":path.bounds.max,"status":path.status(),"complete":path.complete(),
        "exists":path.exists(),"valid":path.valid(),"operation":path.operation,
        "keys":path.keys.keys().map(Ground::text).collect::<Vec<_>>(),
        "values":path.known().iter().map(json_value).collect::<Vec<_>>(),
        "witness_count":path.witness_count(),
        "obligations":path.obligations.iter().map(|(k,reasons)|(k.name(),reasons)).collect::<BTreeMap<_,_>>(),
    });
    if path.explain {
        report["coverage"] = path.view.coverage();
        report["witnesses"] = Json::Array(
            path.keys
                .values()
                .map(|p| json!(evidence(listed(p))))
                .collect(),
        );
        report["existence_evidence"] = Json::Array(path.existential.iter().map(trace).collect());
        report["checks"] = Json::Array(path.checks.iter().map(type_check).collect());
    }
    report
}

pub(crate) fn json_value(value: &Value) -> Json {
    match value {
        Value::Iri(i) => json!(i.as_str()),
        Value::Term(t) => json!(t.text()),
        Value::Vocabulary(i) => json!({"kind":"vocabulary","base":i.as_str()}),
        Value::String(s) => json!(**s),
        Value::Stream(s) => json!({"kind":"stream","profile":"ebo-stream/1","id":s.id()}),
        Value::Mapped(a, values) => {
            json!({"kind":"keyedMap","axis":tensor::axis(a),"values":values.iter().map(json_value).collect::<Vec<_>>()})
        }
        Value::Cells(c) => {
            let cells=c.entries().take(64).map(|(status,x,reason)|json!({"status":status,"value":x.map(json_value),"reason":reason})).collect::<Vec<_>>();
            json!({"kind":"cells","axes":json_value(&c.axis_values()),"snapshot":c.snapshot(),
                "dtype":c.dtype().map(|d|d.to_string()),"shape":c.shape(),"cells":cells,
                "truncated":c.shape().iter().product::<usize>()>64})
        }
        Value::Labeled(t) => {
            let mut view = t.positional().expect("validated axes").preview(16);
            view["axes"] = json_value(&t.axis_values());
            view
        }
        Value::Dense(t) => t.preview(16),
        Value::Quantized(q) => q.describe(),
        Value::Optimizer(s) => s.describe(),
        Value::Bytes(b) => b.preview(32),
        Value::Null => serde_json::Value::Null,
        Value::Bool(b) => json!(b),
        Value::Integer(n) => json!(n),
        Value::Frame(f) => {
            json!({"kind":"frame","header":f.header(),"rows":f.rows().collect::<Vec<_>>()})
        }
        Value::Backward(g) => {
            json!({"kind":"pullback","features":g.features.header(),"parameters":g.parameters.header(),"pooled":g.pooled})
        }
        Value::Float(x) => json!(x.value()),
        Value::Tracked(x) => json_value(&x.primal().expect("validated array")),
        Value::Dual(d) => json!({"primal":d.primal(),"derivative":d.derivative()}),
        Value::Unary(op) => json!({"kind":"function","native":format!("{op:?}")}),
        Value::Lambda(_) | Value::Compiled(_) => json!({"kind":"lambda"}),
        Value::Remembered(_) => json!({"kind":"remembered"}),
        Value::Gradient(_) | Value::Jacobian(_) => {
            let mut derivative = value;
            let mut order = 0;
            while let Value::Gradient(f) | Value::Jacobian(f) = derivative {
                order += 1;
                derivative = f.as_ref();
            }
            json!({"kind":"derivative","order":order})
        }
        Value::Distribution(xs) => {
            json!({"kind":"uniform","outcomes":xs.iter().map(json_value).collect::<Vec<_>>()})
        }
        Value::Shard(vs) => {
            json!({"kind":"shard","pairs":vs.iter().map(|(x,y)|[exact::number(x),exact::number(y)]).collect::<Vec<_>>()})
        }
        Value::Training(step) => step.report(),
        Value::TrainingCheck(report) => json!(report.as_ref()),
        Value::Linear(dtype, op) => json!({"kind":"linear","dtype":dtype,"operation":op.name()}),
        Value::DotCheck(d) => json!({"kind":"dotCheck","dtype":d.precision,"candidate":d.candidate,
            "reference":exact::number(&d.reference),"absoluteError":exact::number(&d.error),
            "bound":exact::number(&d.bound),"withinTolerance":d.within_tolerance(),"accepted":d.accepted()}),
        Value::Tensor(t) => tensor::relation(t),
        Value::Keyed(v) => {
            json!({"kind":"keyed","axis":tensor::axis(v.axis()),"values":v.values().iter().map(exact::number).collect::<Vec<_>>()})
        }
        Value::Axis(a) => tensor::axis(a),
        Value::Placement(p) => {
            json!({"kind":"placement","directWork":p.direct_work,"cachedWork":p.cached_work,"cached":p.cached,"refused":p.refused,"outputs":p.outputs.iter().map(tensor::relation).collect::<Vec<_>>()})
        }
        Value::Description(d) => {
            json!({"kind":"description","form":format!("{:?}",d.form()),"expression":d.expression_text(),"free":d.free(),
            "parameters":d.parameters().iter().map(|p|json!({"label":p.label,"domain":p.domain.map(|d|d.to_string())})).collect::<Vec<_>>(),
            "captures":d.captures().iter().map(|(k,v)|(k,v.to_string())).collect::<std::collections::BTreeMap<_,_>>(),
            "dependencies":d.dependencies(),"requires":d.requirements()})
        }
        Value::Exact(_)
        | Value::Residual(_)
        | Value::Solution(_)
        | Value::Fixed(_)
        | Value::Proof(_)
        | Value::Claim(_)
        | Value::Partial(_)
        | Value::Rule(_)
        | Value::Calculation { .. } => exact::json_exact(value),
        Value::List(v) => Json::Array(v.iter().map(json_value).collect()),
        Value::Tuple(v) => {
            json!({"kind":"tuple","items":v.iter().map(json_value).collect::<Vec<_>>()})
        }
        Value::Map(m) => Json::Array(
            m.values()
                .map(|(k, v)| json!({"key":json_value(k),"value":json_value(v)}))
                .collect(),
        ),
        Value::Record(v) => {
            Json::Object(v.iter().map(|(k, x)| (k.clone(), json_value(x))).collect())
        }
        Value::Native(ebo_modules::standard::Native::Declaration(n)) => {
            json!({"kind":value.kind(),"name":n})
        }
        Value::Native(ebo_modules::standard::Native::Namespace(n)) | Value::ResourceRoot(_, n) => {
            json!({"kind":"namespace","name":n})
        }
        Value::Projection(_, keys) => json!({"kind":"projection","members":keys}),
        Value::Function(i, id) => json!({"kind":"function","instance":i,"binding":id}),
        Value::Module(i) => json!({"kind":"module","instance":i}),
        Value::Namespace(v) => json!({"kind":"namespace","sources":v.len()}),
        Value::Single { name, origin, .. } => {
            json!({"kind":"namespace","name":name,"origin":origin})
        }
        Value::Candidates(c) => Json::Array(
            c.iter()
                .map(|x| json!({"value":json_value(&x.value),"origins":x.origins}))
                .collect(),
        ),
        Value::Watch(w) => watch(w),
        Value::Cards(c) => json!(c.render()),
        Value::Selection(c, k) => c.select(k).expect("validated selection"),
        Value::Preview(v) => v.report().clone(),
        // Only ebo proof builds questions, and it never prints one.
        Value::Question(_) => json!({"kind":value.kind()}),
        Value::Interaction(v) | Value::Discovery(v) => json!(v.as_ref()),
        Value::RuleProof(d) => d.report(),
        Value::RuleDiscovery(d) => d.report(),
        Value::RulePlan(d) => d.report(),
        Value::VerifiedCode(c) => c.receipt(),
        Value::Syntax(s) => s.report(),
        Value::ResourceSyntax(s) => s.report(),
        Value::Clause(c) => c.report(),
        Value::Theory(t) => t.report(),
        Value::Derivation(d) => d.report(),
        Value::Evidence(e) => e.report(),
        Value::PoolPlan(p) => p.report().clone(),
        Value::PoolRun(e) => e.report().clone(),
        Value::Representation(p) => p.report().clone(),
        Value::Index(e) => e.report(),
        Value::LookupTable(t) => t.report().clone(),
        Value::Deployment(p) => p.report().clone(),
        Value::QueryPlan(p) => p.report().clone(),
        Value::Execution(e) => e.report(),
        Value::CountPlan(p) => p.report(),
        Value::Graph(g) => {
            json!({"kind":"graph","source":g.source,"triples":g.dataset.triple_count(),"blank_nodes":g.dataset.blank_count()})
        }
        Value::Snapshot(v) => {
            json!({"kind":"snapshot","source":v.data.source,"graph":v.name.to_string(),
            "infer":v.profile.name(),"canonical":v.is_canonical(),"triples":v.facts().len(),"coverage":v.coverage(),"complete":v.complete.iter().map(|i|i.as_str()).collect::<Vec<_>>()})
        }
        Value::Shape(s) => {
            json!({"kind":"shape","fields":s.fields().map(|(name,iri,b)|json!({"name":name,"predicate":iri.as_str(),"min":b.min,"max":b.max})).collect::<Vec<_>>()})
        }
        Value::Relationship(rel) => {
            json!({"kind":"relationship","label":rel.label,"axes":rel.axes.each_ref().map(|a|a.as_ref().map(ToString::to_string)),
            "predicates":rel.predicates.iter().map(|p|p.as_str()).collect::<Vec<_>>()})
        }
        Value::Traversal(path) => path_report(path),
        Value::Pattern(plan) => json!({"kind":"pattern","columns":plan.columns}),
        Value::Type(t) => json!({"kind":"type","expression":t.to_string()}),
        Value::Check(c) => type_check(c),
        Value::Validation(r) => json!({
            "kind":"validation","conforms":r.conforms(),"view":r.view,"shapes":r.shapes,
            "targets":r.targets.iter().map(|t|json!({
                "shape":t.shape.text(),"focus":t.focus.text(),"conforms":t.conforms,
                "selection":trace(&t.selection),"evidence":trace(&t.evidence)
            })).collect::<Vec<_>>(),
            "results":r.results.iter().map(|v|json!({
                "code":"V004","focus":v.focus.text(),"sourceShape":v.shape.text(),
                "path":v.path.as_ref().map(Ground::text),"pathText":v.path_text,
                "component":v.component,"severity":v.severity.text(),"message":v.message,"messages":key(&v.messages),
                "value":v.value.as_ref().map(Ground::text),"values":key(&v.values),
                "parameter":v.parameter.text(),"count":v.count,"source":trace(&v.source),
                "evidence":trace(&v.evidence),
                "branches":v.branches.iter().map(|b|json!({
                    "shape":b.shape.text(),"value":b.value.text(),"conforms":b.conforms,
                    "evidence":trace(&b.evidence),"problems":b.problems
                })).collect::<Vec<_>>(),
            })).collect::<Vec<_>>()
        }),
        Value::Rows(rows) => json!({
            "kind":"rows","columns":rows.columns,
            "keys":rows.keys.keys().map(key).collect::<Vec<_>>(),
            "witness_count":rows.witness_count(),
            "unproven":rows.unproven().into_iter().map(obligation).collect::<Vec<_>>(),
            "rejected":rows.rejected.iter().map(|(k,r)|json!({"key":key(k),"reason":reason(r)})).collect::<Vec<_>>()
        }),
        Value::Explanation {
            negative,
            rows,
            key: k,
        } => json!({
            "kind":if *negative {"whyNot"} else {"why"},"columns":rows.columns,"selected":key(&**k),
            "present":rows.keys.contains_key(k),
            "witnesses":rows.keys.get(k).map_or_else(Vec::new, |v|evidence(v.iter())),
            "reason":rows.reason(k).map(reason)
        }),
        Value::Explanations { rows, selection } => json!({
            "kind":"why","columns":rows.columns,
            "selected":selection.iter().map(|t|t.as_ref().map(Ground::text)).collect::<Vec<_>>(),
            "rows":rows.matching(selection).map(|(k,v)|json!({"key":key(k),"witnesses":evidence(v.iter())})).collect::<Vec<_>>()
        }),
    }
}

struct Render<'a> {
    program: &'a Program,
    /// The default vocabulary of the first import that has one, when the
    /// entry file declares none.
    shared: Option<&'a str>,
}

impl<'a> Render<'a> {
    fn new(program: &'a Program) -> Self {
        let own = program.module(0).vocabulary("").is_some();
        let shared = program
            .modules()
            .iter()
            .find_map(|m| m.vocabulary(""))
            .filter(|_| !own)
            .map(|i| i.as_str());
        Self { program, shared }
    }
}

const STANDARD: [(&str, &str); 5] = [
    ("rdf", "http://www.w3.org/1999/02/22-rdf-syntax-ns#"),
    ("rdfs", "http://www.w3.org/2000/01/rdf-schema#"),
    ("owl", "http://www.w3.org/2002/07/owl#"),
    ("sh", "http://www.w3.org/ns/shacl#"),
    ("xsd", "http://www.w3.org/2001/XMLSchema#"),
];

/// A name the source could use without quotes.
fn plain(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with(|c: char| c.is_ascii_digit())
        && s.chars().all(|c| c.is_alphanumeric() || c == '_')
}

fn absolute(s: &str) -> bool {
    s.split_once(':').is_some_and(|(scheme, _)| {
        scheme.starts_with(|c: char| c.is_ascii_alphabetic())
            && scheme
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c))
    }) && !s.contains(|c: char| c.is_whitespace() || "<>\"{}|^`".contains(c))
}

impl Render<'_> {
    /// Vocabularies the entry file declares, then well-known ones whose
    /// prefix it leaves free.
    fn vocabularies(&self) -> impl Iterator<Item = (&str, &str)> {
        let own = &self.program.module(0).vocabularies;
        own.iter()
            .map(|(p, i)| (p, i.as_str()))
            .chain(
                STANDARD
                    .into_iter()
                    .filter(move |(p, _)| own.get(p).is_none()),
            )
            .chain(self.shared.map(|ns| ("", ns)))
    }

    /// A term as facts and headings write it: `bo`.
    fn short(&self, name: &str) -> String {
        let text = self.written(name);
        match text.strip_prefix("::") {
            Some(bare) => bare.to_owned(),
            None => text,
        }
    }

    /// A term as an expression writes it: `::bo`.
    fn written(&self, name: &str) -> String {
        for (prefix, ns) in self.vocabularies() {
            if let Some(local) = name.strip_prefix(ns).filter(|s| plain(s)) {
                return format!("{prefix}::{local}");
            }
        }
        if name.starts_with('"') {
            return self.literal(name);
        }
        if absolute(name) {
            return format!("<{name}>");
        }
        name.to_owned()
    }

    fn literal(&self, text: &str) -> String {
        let Some((value, datatype)) = text.strip_suffix('>').and_then(|t| t.rsplit_once("\"^^<"))
        else {
            return text.to_owned();
        };
        let bare = &value[1..];
        match datatype.strip_prefix(STANDARD[4].1) {
            Some("integer") if bare.parse::<i128>().is_ok_and(|n| n.to_string() == bare) => {
                bare.to_owned()
            }
            Some("boolean") if matches!(bare, "true" | "false") => bare.to_owned(),
            _ => format!("{value}\"^^{}", self.short(datatype)),
        }
    }

    /// Shorten the IRIs inside a label or message.
    fn names(&self, text: &str) -> String {
        self.shorten(text, |s| self.short(s))
    }

    /// Write a relationship's label as the expression that makes it.
    fn relationship(&self, label: &str) -> String {
        self.shorten(label, |s| format!("edge({})", self.written(s)))
    }

    /// A lone IRI is written by `alone`. A step of a path is always short.
    fn shorten(&self, text: &str, alone: impl Fn(&str) -> String) -> String {
        let end = |c: char| c.is_whitespace() || "<>(),|\"".contains(c);
        let mut out = String::new();
        let mut rest = text;
        while !rest.is_empty() {
            let n = rest.find(end).unwrap_or(rest.len());
            let (word, tail) = rest.split_at(n);
            // A path label joins its steps with the same separator as names.
            if absolute(word) && !word.contains("::") {
                out.push_str(&alone(word));
            } else {
                let steps: Vec<_> = word
                    .split("::")
                    .map(|s| if absolute(s) { self.short(s) } else { s.into() })
                    .collect();
                out.push_str(&steps.join("::"));
            }
            let mut chars = tail.chars();
            out.extend(chars.next());
            rest = chars.as_str();
        }
        out
    }

    /// Show a source position without its directory.
    fn place<'s>(&self, site: &'s str) -> &'s str {
        site.rsplit(['/', '\\']).next().unwrap_or(site)
    }

    fn term(&self, g: &Ground) -> String {
        self.short(g.text())
    }

    fn value_term(&self, g: &Ground) -> String {
        self.written(g.text())
    }

    fn bindings<'g>(&self, columns: &[String], k: impl IntoIterator<Item = &'g Ground>) -> String {
        columns
            .iter()
            .zip(k)
            .map(|(n, v)| format!("{n} = {}", self.value_term(v)))
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn derivation(&self, text: &mut String, t: &Trace, indent: &str) {
        self.derivations(text, [t], indent);
    }

    // Fact numbers are local to one body evaluation in one snapshot.
    fn derivations<'t>(
        &self,
        text: &mut String,
        traces: impl IntoIterator<Item = &'t Trace>,
        indent: &str,
    ) {
        let mut seen = HashSet::new();
        for (id, f) in traces.into_iter().flat_map(Trace::steps) {
            if !seen.insert(id) {
                continue;
            }
            let [s, p, o] = f.triple;
            write!(
                text,
                "{indent}#{id} {} {} {}.",
                self.term(s),
                self.term(p),
                self.term(o)
            )
            .unwrap();
            match f.basis() {
                Basis::Asserted(a) if logic::is_derived(a) => {
                    text.push_str(" derived by rules\n");
                    self.lineage(text, a, &format!("{indent}  "));
                }
                Basis::Asserted(_) => text.push_str(" asserted\n"),
                Basis::Derived { rule, premises } => {
                    writeln!(text, " {rule} from {premises:?}").unwrap()
                }
            }
        }
    }

    /// Follow a conclusion back to stated facts. Numbers are local to it.
    fn lineage(&self, text: &mut String, a: &std::rc::Rc<Assertion>, indent: &str) {
        let atom = |t: &logic::Template| t.each_ref().map(|p| self.short(p.text())).join(" ");
        for (id, fact) in logic::lineage(a).iter().enumerate() {
            let triple = fact.triple.each_ref().map(|g| self.term(g)).join(" ");
            write!(text, "{indent}{id} {triple}.").unwrap();
            if !fact.sources.is_empty() {
                text.push_str(" asserted");
            }
            text.push('\n');
            for s in &fact.supports {
                let clause = s.clause();
                let body = clause
                    .body()
                    .iter()
                    .map(atom)
                    .collect::<Vec<_>>()
                    .join(", ");
                writeln!(
                    text,
                    "{indent}  from {:?} by rule {} · {body} → {}",
                    s.inputs,
                    s.rule,
                    atom(clause.head())
                )
                .unwrap();
            }
        }
    }

    fn proofs<'p>(
        &self,
        text: &mut String,
        proofs: impl ExactSizeIterator<Item = &'p [Step]>,
        indent: &str,
    ) {
        let count = proofs.len();
        for (index, proof) in proofs.enumerate() {
            if count > 1 {
                writeln!(text, "{indent}witness {}", index + 1).unwrap();
            }
            for step in proof {
                match step {
                    Step::Body { matches, row } => {
                        let body = matches.at(*row);
                        let (derivations, checks) = (body.derivations(), body.checks());
                        let terms = body
                            .terms()
                            .into_iter()
                            .map(|(name, v)| format!("{name} = {}", self.value_term(v)))
                            .collect::<Vec<_>>()
                            .join(", ");
                        writeln!(text, "{indent}  {terms}").unwrap();
                        let nested = format!("{indent}    ");
                        self.derivations(
                            text,
                            derivations
                                .iter()
                                .chain(checks.iter().filter_map(|c| c.evidence.as_ref())),
                            &nested,
                        );
                        for check in checks {
                            self.decision(text, check, &nested);
                        }
                    }
                    Step::Group(group) => {
                        let Group {
                            column,
                            required,
                            groups,
                        } = group.as_ref();
                        writeln!(
                            text,
                            "{indent}  {} distinct {column}, need {required}",
                            groups.len()
                        )
                        .unwrap();
                        for (v, w) in groups {
                            writeln!(text, "{indent}    {column} = {}", self.value_term(v))
                                .unwrap();
                            self.proofs(text, listed(w), &format!("{indent}      "));
                        }
                    }
                    Step::Absent(absent) => {
                        let Absent { pattern, complete } = absent.as_ref();
                        let predicates = complete
                            .iter()
                            .map(|i| i.as_str())
                            .collect::<Vec<_>>()
                            .join(", ");
                        writeln!(
                            text,
                            "{indent}  no {pattern} match under complete predicates {predicates}"
                        )
                        .unwrap();
                    }
                }
            }
        }
    }

    fn decision(&self, text: &mut String, c: &Check, indent: &str) {
        write!(
            text,
            "{indent}{} = {} · {} as {}",
            self.names(&c.variable),
            self.written(&c.value),
            c.status.name(),
            self.names(&c.expected),
        )
        .unwrap();
        if c.status != Status::Established {
            write!(text, " · {}", c.reason).unwrap();
        }
        if let Some(t) = &c.evidence
            && !t.roots().is_empty()
        {
            write!(text, " from {:?}", t.roots()).unwrap();
        }
        text.push('\n');
    }

    fn check(&self, text: &mut String, c: &Check, indent: &str) {
        self.decision(text, c, indent);
        if let Some(e) = &c.evidence {
            self.derivation(text, e, &format!("{indent}  "));
        }
    }

    fn describe(&self, text: &mut String, name: &str, value: &Value) {
        match value {
            Value::Training(step) => writeln!(
                text,
                "{name} · loss {} → {} · learning rate {} · {}",
                step.before, step.after, step.rate, step.model.expected.revision
            )
            .unwrap(),
            Value::Watch(w) => {
                let delta = w.changes();
                write!(text, "{name} · {} watch · {} keys · {} witnesses · +{} −{} · proof changes {} · rejection changes {}",
                    w.strategy(), w.keys().len(), w.witness_count(), delta.added.len(), delta.removed.len(),
                    delta.evidence.len(), delta.reason_changed.len()).unwrap();
                if w.strategy() == "partitioned" {
                    write!(
                        text,
                        " · groups updated {} · reused {}",
                        delta.partitions_evaluated, delta.partitions_reused
                    )
                    .unwrap();
                }
                if let Some(cause) = w.fallback() {
                    write!(text, " · {cause}").unwrap();
                }
                if w.incomplete() {
                    text.push_str(" · incomplete exclusion");
                }
                if w.unproven() {
                    text.push_str(" · unmet signature");
                }
                text.push('\n');
            }
            Value::Cards(c) => {
                let render = c.render();
                write!(
                    text,
                    "{name} · {} eligible · {}",
                    render.items.len(),
                    render.ranking
                )
                .unwrap();
                if let Some((evaluated, reused)) = c.rank_work() {
                    write!(text, " · scored {evaluated} · reused {reused}").unwrap();
                }
                text.push('\n');
                for item in &render.items {
                    let key = item
                        .key
                        .iter()
                        .map(|s| self.short(s))
                        .collect::<Vec<_>>()
                        .join(" / ");
                    write!(text, "  {}. {key}", item.rank).unwrap();
                    if let Some(score) = item.score {
                        write!(text, " · score {score}").unwrap();
                    }
                    text.push('\n');
                }
            }
            Value::Exact(_)
            | Value::Residual(_)
            | Value::Solution(_)
            | Value::Fixed(_)
            | Value::Proof(_)
            | Value::Claim(_)
            | Value::Partial(_)
            | Value::Rule(_)
            | Value::Calculation { .. } => self.calculation(text, name, value),
            Value::Check(c) => self.check(text, c, ""),
            Value::Validation(report) => {
                writeln!(
                    text,
                    "{name} · {} · {} target{} · {} violation{}",
                    if report.conforms() {
                        "conforms"
                    } else {
                        "does not conform"
                    },
                    report.targets.len(),
                    if report.targets.len() == 1 { "" } else { "s" },
                    report.results.len(),
                    if report.results.len() == 1 { "" } else { "s" }
                )
                .unwrap();
                for t in &report.targets {
                    writeln!(
                        text,
                        "  {} · {} · {}",
                        self.term(&t.focus),
                        self.term(&t.shape),
                        if t.conforms { "pass" } else { "fail" }
                    )
                    .unwrap();
                    // Policy and data traces can use the same fact numbers.
                    text.push_str("    selected by policy\n");
                    self.derivation(text, &t.selection, "      ");
                    if !t.evidence.roots().is_empty() {
                        text.push_str("    data evidence\n");
                        self.derivation(text, &t.evidence, "      ");
                    }
                }
                for v in &report.results {
                    let component = v.component.rsplit('#').next().unwrap();
                    let path = match &v.path {
                        Some(Ground::Iri(i)) => format!(" {}", self.short(i.as_str())),
                        Some(_) => format!(" {}", v.path_text.as_deref().unwrap_or("")),
                        None => String::new(),
                    };
                    writeln!(
                        text,
                        "  [V004] {}{path} · {component} · {} · {}",
                        self.term(&v.focus),
                        self.term(&v.severity),
                        v.message
                    )
                    .unwrap();
                    if let Some(value) = &v.value {
                        writeln!(text, "    affected value · {}", self.term(value)).unwrap();
                    }
                    if !v.values.is_empty() && (v.value.is_none() || v.values.len() > 1) {
                        writeln!(
                            text,
                            "    values · {}",
                            v.values
                                .iter()
                                .map(|n| self.term(n))
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                        .unwrap();
                    }
                    writeln!(text, "    shape · {}", self.term(&v.shape)).unwrap();
                    self.derivation(text, &v.source, "      ");
                    for b in &v.branches {
                        writeln!(
                            text,
                            "    {} · {} · {}",
                            self.term(&b.value),
                            self.term(&b.shape),
                            if b.conforms {
                                "pass".to_owned()
                            } else {
                                b.problems.join(", ")
                            }
                        )
                        .unwrap();
                        self.derivation(text, &b.evidence, "      ");
                    }
                }
            }
            Value::Rows(rows) => {
                writeln!(
                    text,
                    "{name} · {} {} · {} {}",
                    rows.keys.len(),
                    if rows.keys.len() == 1 { "row" } else { "rows" },
                    rows.witness_count(),
                    if rows.witness_count() == 1 {
                        "witness"
                    } else {
                        "witnesses"
                    }
                )
                .unwrap();
                for k in rows.keys.keys() {
                    writeln!(text, "  {}", self.bindings(&rows.columns, k)).unwrap();
                }
                for o in rows.unproven() {
                    writeln!(
                        text,
                        "  {} = {} · {} · {}",
                        o.variable,
                        self.value_term(&o.value),
                        o.status.name(),
                        o.reason
                    )
                    .unwrap();
                }
                for (k, r) in &rows.rejected {
                    if let Reason::Incomplete { pattern, missing } = r {
                        writeln!(
                            text,
                            "  unresolved {} · {pattern} needs {}",
                            self.bindings(&rows.columns, k),
                            missing
                                .iter()
                                .map(|p| p.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                        .unwrap();
                    }
                }
            }
            Value::Explanation {
                negative,
                rows,
                key,
            } => {
                let op = if *negative { "whyNot" } else { "why" };
                writeln!(text, "{op}({})", self.bindings(&rows.columns, &**key)).unwrap();
                match rows.reason(key) {
                    None => self.proofs(text, rows.keys.get(key).unwrap().iter(), "  "),
                    Some(Reason::Missing) => writeln!(text, "  missing positive evidence").unwrap(),
                    Some(Reason::Count {
                        column,
                        required,
                        groups,
                    }) => {
                        writeln!(
                            text,
                            "  {} distinct {column}, need {required}",
                            groups.len()
                        )
                        .unwrap();
                        for (term, proofs) in groups {
                            writeln!(
                                text,
                                "    {column} = {} ({} witnesses)",
                                self.value_term(term),
                                proofs.len()
                            )
                            .unwrap();
                        }
                    }
                    Some(Reason::Excluded { pattern, witnesses }) => {
                        writeln!(text, "  excluded by {pattern}").unwrap();
                        self.proofs(text, listed(witnesses), "  ");
                    }
                    Some(Reason::Incomplete { pattern, missing }) => {
                        writeln!(
                            text,
                            "  unresolved {pattern} · need completeness of {}",
                            missing
                                .iter()
                                .map(|p| p.as_str())
                                .collect::<Vec<_>>()
                                .join(", ")
                        )
                        .unwrap();
                    }
                }
            }
            Value::Explanations { rows, selection } => {
                let (columns, terms): (Vec<_>, Vec<_>) = rows
                    .columns
                    .iter()
                    .zip(selection.iter())
                    .filter_map(|(c, t)| Some((c.clone(), t.clone()?)))
                    .unzip();
                let count = rows.matching(selection).count();
                writeln!(
                    text,
                    "why({}) · {count} row{}",
                    self.bindings(&columns, &terms),
                    if count == 1 { "" } else { "s" }
                )
                .unwrap();
                for (key, proofs) in rows.matching(selection) {
                    writeln!(text, "  {}", self.bindings(&rows.columns, key)).unwrap();
                    self.proofs(text, proofs.iter(), "    ");
                }
            }
            Value::PoolPlan(p) => self.discovery(text, name, p.report()),
            Value::PoolRun(e) => self.discovery(text, name, e.report()),
            Value::Representation(p) => self.discovery(text, name, p.report()),
            Value::LookupTable(t) => {
                let info = &t.report()["layout"];
                writeln!(
                    text,
                    "{name} · finite lookup · cases {} · blocks {} · {} B",
                    info["cases"],
                    info["records"].as_array().unwrap().len(),
                    info["recordBytes"]
                )
                .unwrap()
            }
            Value::Index(e) => self.discovery(text, name, &e.report()),
            Value::Deployment(p) => self.discovery(text, name, p.report()),
            Value::QueryPlan(p) => self.discovery(text, name, p.report()),
            Value::Execution(e) => self.discovery(text, name, &e.report()),
            Value::CountPlan(p) => self.discovery(text, name, &p.summary()),
            Value::Discovery(r) => self.discovery(text, name, r),
            Value::Preview(p) => self.discovery(text, name, p.report()),
            Value::Tensor(t) => self.relation(text, name, t),
            _ => self.block(text, name, value),
        }
    }
}

fn incomplete(value: &Value) -> bool {
    match value {
        Value::Watch(w) => w.incomplete(),
        Value::Rows(r) => r.rejected.values().any(Reason::incomplete),
        Value::Explanation { rows, key, .. } => rows.reason(key).is_some_and(Reason::incomplete),
        Value::Explanations { rows, selection } => rows.open(selection),
        Value::Record(fields) => fields.values().any(incomplete),
        Value::List(v) | Value::Tuple(v) => v.iter().any(incomplete),
        _ => false,
    }
}

fn unproven(v: &Value) -> bool {
    match v {
        Value::Check(c) => c.status != Status::Established,
        Value::Watch(w) => w.unproven(),
        Value::Rows(r) => !r.unproven().is_empty(),
        Value::Explanation { rows, .. } | Value::Explanations { rows, .. } => {
            !rows.unproven().is_empty()
        }
        Value::Record(fields) => fields.values().any(unproven),
        Value::List(vs) | Value::Tuple(vs) => vs.iter().any(unproven),
        _ => false,
    }
}

pub fn emit(
    program: &Program,
    report: &Report,
    json: bool,
    receipts: Option<&[Json]>,
) -> Result<bool, String> {
    let text = if json {
        let values: BTreeMap<_, _> = report
            .values
            .iter()
            .map(|(name, v)| (name, json_value(v)))
            .collect();
        let observations: Vec<_> = report.observations.iter().map(json_value).collect();
        let mut doc = json!({"values":values,"observations":observations});
        if let Some(receipts) = receipts {
            doc["device"] = json!(receipts);
        }
        if !report.reductions.is_empty() {
            doc["reductions"] = exact::reductions(&report.reductions)
        }
        if !report.checks.is_empty() {
            doc["checks"] = Json::Array(report.checks.iter().map(type_check).collect())
        }
        if !report.omitted.is_empty() {
            let more = |o: &Omitted| json!({"site":o.site,"column":o.variable});
            doc["checksOmitted"] = Json::Array(report.omitted.iter().map(more).collect())
        }
        format!("{doc}\n")
    } else {
        let mut text = String::new();
        let render = Render::new(program);
        for (name, v) in &report.values {
            render.describe(&mut text, name, v);
        }
        if let Some(receipts) = receipts {
            for r in receipts {
                if r["kind"] == "tensorKernels" {
                    writeln!(text,"  AD and adapter products · CPU {} · Metal {} · packed {} · peak tape cells {} · chunks {}",
                        r["cpuProducts"],r["metalProducts"],r["packedProducts"],r["peakTapeCells"], r["chunks"]).unwrap();
                    if let Some(bytes) = r["peakMetalScratchBytes"].as_u64().filter(|n| *n > 0) {
                        writeln!(text, "    peak temporary Metal buffers · {bytes} bytes").unwrap();
                    }
                    if let Some(reason) = r["fallback"].as_str() {
                        writeln!(text, "    fallback · {reason}").unwrap();
                    }
                    continue;
                }
                writeln!(
                    text,
                    "  {} · {} · {} · max error {}",
                    r["actual"].as_str().unwrap_or("?"),
                    r["device"].as_str().unwrap_or("?"),
                    r["passes"],
                    r["maxAbsError"]
                )
                .unwrap();
                if let Some(reason) = r["fallback"].as_str() {
                    writeln!(text, "    fallback · {reason}").unwrap();
                }
            }
        }
        // The explicit why block will render its traces in context.
        let explained: HashSet<_> = report
            .values
            .iter()
            .map(|(_, v)| v)
            .chain(&report.observations)
            .filter_map(|v| {
                if let Value::Calculation { reductions, .. } = v {
                    Some(reductions)
                } else {
                    None
                }
            })
            .flatten()
            .map(std::rc::Rc::as_ptr)
            .collect();
        for r in &report.reductions {
            if !explained.contains(&std::rc::Rc::as_ptr(r)) {
                exact::steps(&mut text, r)
            }
        }
        for check in &report.checks {
            render.check(&mut text, check, "");
        }
        for o in &report.omitted {
            writeln!(
                text,
                "  {} · more checks succeeded at {}. Showing the first {CHECKS_PER_SITE}",
                o.variable, o.site
            )
            .unwrap();
        }
        for v in &report.observations {
            render.describe(&mut text, "result", v);
        }
        text
    };
    write_stdout(&text)?;
    let mut checked = true;
    if report.values.iter().any(|(_, v)| unproven(v)) || report.observations.iter().any(unproven) {
        eprintln!(
            "[E004] type promises remain unknown or refuted in this snapshot. Check the selected view and supporting facts."
        );
        checked = false;
    }
    if report.values.iter().any(|(_, v)| incomplete(v))
        || report.observations.iter().any(incomplete)
    {
        eprintln!(
            "[P004] incomplete anti-join input. Inspect unresolved keys and declare only known complete predicates."
        );
        return Ok(false);
    }
    Ok(checked)
}
