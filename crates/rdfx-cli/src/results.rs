//! M3 renders named observations alongside explicit why/whyNot requests.
//! Keys remain small. Expand complete proof assignments only on demand.
use crate::write_stdout;
use rdfx_modules::Program;
use rdfx_runtime::{
    Ground,
    algebra::{Proof, Reason, Step},
    program::{Report, Value},
};
use serde_json::{Value as Json, json};
use std::{collections::BTreeMap, fmt::Write};

fn key(row: &[Ground]) -> Vec<&str> {
    row.iter().map(Ground::text).collect()
}

fn grouped(items: &BTreeMap<Ground, Vec<Proof>>) -> Vec<Json> {
    items
        .iter()
        .map(|(term, proofs)| json!({"value":term.text(),"witnesses":evidence(proofs)}))
        .collect()
}

fn evidence(proofs: &[Proof]) -> Vec<Vec<Json>> {
    proofs.iter().map(|proof| proof.iter().map(|step| match step.as_ref() {
        Step::Body{site,snapshot,terms,paths,unproven} => json!({
            "kind":"body","site":site,"snapshot":snapshot.as_ref(),
            "bindings":terms.iter().map(|(var,v)|(var,v.text())).collect::<BTreeMap<_,_>>(),
            "paths":paths.iter().map(|path|path.iter().map(|a|key(&a.triple)).collect::<Vec<_>>()).collect::<Vec<_>>(),
            "origins":paths.iter().map(|path|path.iter().map(|a|json!({
                "events":a.events,
                "ranges":a.ranges.iter().map(|r|[u32::from(r.start()),u32::from(r.end())]).collect::<Vec<_>>()
            })).collect::<Vec<_>>()).collect::<Vec<_>>(),
            "unproven":unproven.iter().map(|o|json!({"column":o.variable,"value":o.value.text(),"class":o.class.as_str()})).collect::<Vec<_>>()
        }),
        Step::Group{column,required,groups} => json!({"kind":"atLeast","column":column,
            "required":required,"count":groups.len(),"groups":grouped(groups)}),
        Step::Absent{pattern,complete} => json!({"kind":"absent","pattern":pattern,
            "complete":complete.iter().map(|p|p.as_str()).collect::<Vec<_>>()})
    }).collect()).collect()
}

fn reason(r: &Reason) -> Json {
    match r {
        Reason::Missing => json!({"kind":"missing_positive_evidence"}),
        Reason::Count {
            column,
            required,
            groups,
        } => json!({"kind":"insufficient_count",
            "column":column,"required":required,"count":groups.len(),"groups":grouped(groups)}),
        Reason::Excluded { pattern, witnesses } => {
            json!({"kind":"excluded","pattern":pattern,"witnesses":evidence(witnesses)})
        }
        Reason::Incomplete { pattern, missing } => json!({"kind":"incomplete","pattern":pattern,
            "missing":missing.iter().map(|i|i.as_str()).collect::<Vec<_>>()}),
    }
}

fn json_value(value: &Value) -> Json {
    match value {
        Value::Iri(i) => json!(i.as_str()),
        Value::Term(t) => json!(t.text()),
        Value::Vocabulary(i) => json!({"kind":"vocabulary","base":i.as_str()}),
        Value::String(s) => json!(s),
        Value::Bool(b) => json!(b),
        Value::Integer(n) => json!(n),
        Value::List(v) => Json::Array(v.iter().map(json_value).collect()),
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
        Value::Graph(g) => {
            json!({"kind":"graph","source":g.source,"triples":g.dataset.triple_count(),"blank_nodes":g.dataset.blank_count()})
        }
        Value::Snapshot(v) => {
            json!({"kind":"snapshot","source":v.data.source,"graph":v.name.to_string(),
            "infer":format!("{:?}",v.profile).to_lowercase(),"complete":v.complete.iter().map(|i|i.as_str()).collect::<Vec<_>>()})
        }
        Value::Pattern(plan) => json!({"kind":"pattern","columns":plan.columns}),
        Value::Rows(rows) => json!({
            "kind":"rows","columns":rows.columns,
            "keys":rows.keys.keys().map(|k|key(k)).collect::<Vec<_>>(),
            "witness_count":rows.witness_count(),
            "unproven":rows.unproven().into_iter().map(|o|json!({"column":o.variable,"value":o.value.text(),"class":o.class.as_str()})).collect::<Vec<_>>(),
            "rejected":rows.rejected.iter().map(|(k,r)|json!({"key":key(k),"reason":reason(r)})).collect::<Vec<_>>()
        }),
        Value::Explanation {
            negative,
            rows,
            key: k,
        } => json!({
            "kind":if *negative {"whyNot"} else {"why"},"columns":rows.columns,"selected":key(k),
            "present":rows.keys.contains_key(k),
            "witnesses":rows.keys.get(k).map_or_else(Vec::new, |v|evidence(v)),
            "reason":rows.reason(k).map(reason)
        }),
    }
}

struct Render<'a> {
    base: Option<&'a str>,
}

impl Render<'_> {
    fn term<'a>(&self, g: &'a Ground) -> &'a str {
        self.base
            .and_then(|p| g.text().strip_prefix(p))
            .filter(|s| !s.is_empty())
            .unwrap_or(g.text())
    }

    fn bindings(&self, columns: &[String], k: &[Ground]) -> String {
        columns
            .iter()
            .zip(k)
            .map(|(n, v)| format!("{n} = {}", self.term(v)))
            .collect::<Vec<_>>()
            .join(", ")
    }

    fn proofs(&self, text: &mut String, proofs: &[Proof], indent: &str) {
        for (index, proof) in proofs.iter().enumerate() {
            if proofs.len() > 1 {
                writeln!(text, "{indent}witness {}", index + 1).unwrap();
            }
            for step in proof {
                match step.as_ref() {
                    Step::Body {
                        terms,
                        paths,
                        unproven,
                        ..
                    } => {
                        let terms = terms
                            .iter()
                            .map(|(name, v)| format!("{name} = {}", self.term(v)))
                            .collect::<Vec<_>>()
                            .join(", ");
                        writeln!(text, "{indent}  {terms}").unwrap();
                        for assertion in paths.iter().flatten() {
                            let t = &assertion.triple;
                            writeln!(
                                text,
                                "{indent}    {} {} {}.",
                                self.term(&t[0]),
                                self.term(&t[1]),
                                self.term(&t[2])
                            )
                            .unwrap();
                        }
                        for o in unproven {
                            writeln!(
                                text,
                                "{indent}  no evidence for {} as {}",
                                o.variable, o.class
                            )
                            .unwrap();
                        }
                    }
                    Step::Group {
                        column,
                        required,
                        groups,
                    } => {
                        writeln!(
                            text,
                            "{indent}  {} distinct {column}, need {required}",
                            groups.len()
                        )
                        .unwrap();
                        for (v, w) in groups {
                            writeln!(text, "{indent}    {column} = {}", self.term(v)).unwrap();
                            self.proofs(text, w, &format!("{indent}      "));
                        }
                    }
                    Step::Absent { pattern, complete } => {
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

    fn describe(&self, text: &mut String, name: &str, value: &Value) {
        match value {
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
                        "  no evidence for {} = {} as {}",
                        o.variable,
                        self.term(&o.value),
                        o.class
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
                writeln!(text, "{op}({})", self.bindings(&rows.columns, key)).unwrap();
                match rows.reason(key) {
                    None => self.proofs(text, &rows.keys[key], "  "),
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
                                self.term(term),
                                proofs.len()
                            )
                            .unwrap();
                        }
                    }
                    Some(Reason::Excluded { pattern, witnesses }) => {
                        writeln!(text, "  excluded by {pattern}").unwrap();
                        self.proofs(text, witnesses, "  ");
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
            Value::Pattern(p) => {
                writeln!(text, "{name} = pattern({})", p.columns.join(", ")).unwrap()
            }
            Value::Iri(i) => writeln!(text, "{name} = {i}").unwrap(),
            Value::Graph(g) => writeln!(
                text,
                "{name} · {} triples · {} blank nodes",
                g.dataset.triple_count(),
                g.dataset.blank_count()
            )
            .unwrap(),
            Value::Snapshot(v) => writeln!(text, "{name} · {} · {:?}", v.name, v.profile).unwrap(),
            _ => writeln!(text, "{name} = {}", json_value(value)).unwrap(),
        }
    }
}

fn incomplete(value: &Value) -> bool {
    match value {
        Value::Rows(r) => r.rejected.values().any(Reason::incomplete),
        Value::Explanation { rows, key, .. } => rows.reason(key).is_some_and(Reason::incomplete),
        Value::List(v) => v.iter().any(incomplete),
        _ => false,
    }
}

fn unproven(v: &Value) -> bool {
    match v {
        Value::Rows(r) => !r.unproven().is_empty(),
        Value::Explanation { rows, .. } => !rows.unproven().is_empty(),
        Value::List(vs) => vs.iter().any(unproven),
        _ => false,
    }
}

pub fn emit(program: &Program, report: &Report, json: bool) -> Result<bool, String> {
    let text = if json {
        let values: BTreeMap<_, _> = report
            .values
            .iter()
            .map(|(name, v)| (name, json_value(v)))
            .collect();
        let observations: Vec<_> = report.observations.iter().map(json_value).collect();
        format!("{}\n", json!({"values":values,"observations":observations}))
    } else {
        let mut text = String::new();
        let render = Render {
            base: program.module(0).vocabulary("").map(|i| i.as_str()),
        };
        for (name, v) in &report.values {
            render.describe(&mut text, name, v);
        }
        for v in &report.observations {
            render.describe(&mut text, "result", v);
        }
        text
    };
    write_stdout(&text)?;
    let mut checked = true;
    if report.values.iter().any(|(_, v)| unproven(v)) || report.observations.iter().any(unproven) {
        eprintln!("[E004] some output type promises have no evidence in this snapshot");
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
