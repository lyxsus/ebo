//! Named observations as JSON, and as the text that `report.ebo` writes.
//! Keys remain small. Expand complete proof assignments only on demand.
mod exact;
mod tensor;
mod view;
use crate::write_stdout;
use ebo_modules::Program;
use ebo_runtime::{
    Ground,
    algebra::{Proof, Reason, Step, listed},
    logic,
    program::{CHECKS_PER_SITE, Omitted, Report, Value},
    reason::{Basis, Trace},
    types::{Check, Status},
};
use serde_json::{Value as Json, json};
use std::{
    collections::{BTreeMap, HashSet},
    rc::Rc,
};
use view::{View, list, record, text};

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

/// A name the source could use without quotes.
fn plain(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with(|c: char| c.is_ascii_digit())
        && s.chars().all(|c| c.is_alphanumeric() || c == '_')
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
        Value::Compiled(_) => json!({"kind":"lambda"}),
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
            m.entries()
                .map(|(k, v)| json!({"key":json_value(&k),"value":json_value(v)}))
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
        Value::Single(one) => {
            json!({"kind":"namespace","name":one.name,"origin":one.origin})
        }
        Value::Candidates(c) => Json::Array(
            c.iter()
                .map(|x| json!({"value":json_value(&x.value),"origins":x.origins}))
                .collect(),
        ),
        Value::Watch(w) => watch(w),
        Value::ExecutionContext(_)
        | Value::Emission(_)
        | Value::LiveSubscription(_)
        | Value::LiveProcess(_) => json!({"kind":value.kind()}),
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

/// Longer lists are cut in the printed text, unless `--full` asks for all.
const SHOWN: usize = 100;

/// The page for people.
fn written(
    program: &Program,
    report: &Report,
    receipts: Option<&[Json]>,
    full: bool,
) -> Result<String, String> {
    let shown = if full { usize::MAX } else { SHOWN };
    let view = View { program, shown };
    // The explicit why block will render its traces in context.
    let values = report.values.iter().map(|(_, v)| v);
    let explained: HashSet<_> = values
        .chain(&report.observations)
        .filter_map(|v| match v {
            Value::Calculation { reductions, .. } => Some(reductions.iter()),
            _ => None,
        })
        .flatten()
        .map(Rc::as_ptr)
        .collect();
    let reductions = report.reductions.iter();
    let reductions = reductions.filter(|r| !explained.contains(&Rc::as_ptr(r)));
    // The default vocabulary of the first import that has one serves an entry
    // file that declares none.
    let entry = program.module(0);
    let shared = program.modules().iter().find_map(|m| m.vocabulary(""));
    let shared = shared.filter(|_| entry.vocabulary("").is_none());
    let own = entry.vocabularies.iter();
    let pair = |name: &str, value: Value| list([text(name), value]);
    let page = record([
        (
            "values",
            list(report.values.iter().map(|(n, v)| pair(n, view.describe(v)))),
        ),
        (
            "receipts",
            list(receipts.into_iter().flatten().map(view::data)),
        ),
        ("reductions", view::reductions(reductions)),
        ("checks", view::checks(&report.checks)),
        (
            "omitted",
            list(
                report
                    .omitted
                    .iter()
                    .map(|o| list([text(&*o.variable), text(o.site.to_string())])),
            ),
        ),
        ("limit", text(CHECKS_PER_SITE.to_string())),
        (
            "observations",
            list(report.observations.iter().map(|v| view.describe(v))),
        ),
        ("own", list(own.map(|(p, i)| pair(p, text(i.as_str()))))),
        ("shared", list(shared.map(|i| text(i.as_str())))),
    ]);
    ebo_runtime::lang::write("page", vec![page])
}

pub fn emit(
    program: &Program,
    report: &Report,
    json: bool,
    receipts: Option<&[Json]>,
    full: bool,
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
        written(program, report, receipts, full)?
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
