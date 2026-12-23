//! Bind finite representation operations to ordinary Ebo values.
use super::{Options, Result, Value, iri, list, size, text};
use crate::representation::{Edit, Options as Config, Policy, Representation, SetSpec, Strategy};
use std::rc::Rc;

pub(super) fn signature(name: &str) -> Option<(usize, &'static [&'static str])> {
    Some(match name {
        "discoverTable" => (3, &[]),
        "lookup" | "verifyTable" | "discoverGather" => (2, &[]),
        "tableBytes" => (1, &[]),
        "represent" => (
            1,
            &[
                "edits", "observe", "contains", "complete", "strategy", "copies", "maxBits",
            ],
        ),
        "buildIndex" | "verifyIndex" | "packIndex" | "contains" => (2, &[]),
        "updateIndex" => (2, &["base"]),
        "size" | "enumerate" | "indexRevision" => (1, &[]),
        _ => return None,
    })
}

fn keys(vals: &[Value]) -> Result<Vec<String>> {
    vals.iter().map(|x| iri(x).map(str::to_owned)).collect()
}

fn build(source: &Value, opts: &Options) -> Result<Value> {
    let config = Config {
        copies: opts.get("copies").map_or(Ok(1), size)?,
        max_bits: opts.get("maxBits").map(size).transpose()?,
        strategy: match opts
            .get("strategy")
            .map(text)
            .transpose()?
            .unwrap_or("auto")
        {
            "auto" => Strategy::Auto,
            "bitmap" => Strategy::Bitmap,
            "index" => Strategy::Index,
            "quotient" => Strategy::Quotient,
            "residual" => Strategy::Residual,
            "predictor" => Strategy::Predictor,
            _ => return Err("unknown representation strategy".into()),
        },
    };
    if !matches!(source, Value::List(_))
        && ["observe", "contains", "complete"]
            .iter()
            .any(|k| opts.contains_key(*k))
    {
        return Err("the source plan already fixes its observation".into());
    }
    if let Value::CountPlan(plan) = source {
        if opts.contains_key("edits") {
            return Err("count plan already declares its edits".into());
        }
        return Ok(Value::Representation(Representation::count(
            plan.clone(),
            config,
        )?));
    }
    let policy = match opts.get("edits").map(text).transpose()? {
        Some("snapshot") => Policy::Snapshot,
        Some("insert") => Policy::Insert,
        Some("remove") => Policy::Remove,
        Some("mutable") => Policy::Mutable,
        _ => return Err("declare edits as snapshot, insert, remove or mutable".into()),
    };
    let plan = match source {
        Value::QueryPlan(plan) => Representation::query(plan.clone(), policy, config)?,
        Value::List(domain) => {
            let domain = keys(domain)?;
            let Some(Value::Bool(complete)) = opts.get("complete") else {
                return Err("declare set completeness".into());
            };
            let mut spec = SetSpec {
                complete: *complete,
                ..SetSpec::default()
            };
            let observations = list(opts.get("observe").ok_or("declare the set observations")?)?;
            for op in observations {
                match text(op)? {
                    "enumerate" if !spec.enumerate => spec.enumerate = true,
                    "size" if !spec.size => spec.size = true,
                    "contains" if spec.contains.is_empty() => {
                        spec.contains = match opts.get("contains") {
                            Some(v) => keys(list(v)?)?,
                            None => domain.clone(),
                        };
                        if spec.contains.is_empty() {
                            return Err("contains needs at least one key".into());
                        }
                    }
                    _ => {
                        return Err(
                            "expected distinct set observations from contains, size, enumerate"
                                .into(),
                        );
                    }
                }
            }
            if opts.contains_key("contains") && spec.contains.is_empty() {
                return Err("contains keys need a contains observation".into());
            }
            Representation::set(domain, spec, policy, config)?
        }
        _ => return Err("represent needs a key list, count plan or compiled query".into()),
    };
    Ok(Value::Representation(plan))
}

fn mask(plan: &Representation, input: &Value) -> Result<usize> {
    match input {
        Value::Snapshot(view) => plan.query_plan().ok_or("expected set input")?.world(view),
        Value::List(xs) => plan.mask(keys(xs)?.iter().map(|k| k.as_str())),
        _ => Err("expected a key list or query snapshot".into()),
    }
}

fn changes(plan: &Representation, edits: &[Value]) -> Result<Vec<Edit>> {
    let mut out = vec![];
    for op in edits {
        let [name, key] = list(op)? else {
            return Err("expected edit pairs".into());
        };
        let present = match text(name)? {
            "add" => true,
            "remove" => false,
            _ => return Err("expected add or remove".into()),
        };
        if let Some(query) = plan.query_plan() {
            let Value::Graph(graph) = key else {
                return Err("query edits need an assertion graph".into());
            };
            let rows = graph.dataset.default_graph();
            if graph.dataset.named_graphs().len() != 0 || rows.triples().len() == 0 {
                return Err("query edit needs a nonempty default graph".into());
            }
            for t in rows.triples() {
                let bit = query
                    .axes()
                    .iter()
                    .position(|a| a.as_ref() == t)
                    .ok_or("edit outside variable assertion domain")?;
                out.push(Edit { bit, present });
            }
        } else {
            out.push(Edit {
                bit: plan.key(iri(key)?)?,
                present,
            });
        }
    }
    Ok(out)
}

pub(super) fn apply(name: &str, args: &[Value], opts: &Options) -> Result<Value> {
    match (name, args) {
        ("discoverTable", [source, inputs, outputs]) => {
            crate::representation::lookup::LookupTable::discover(source, inputs, outputs)
                .map(|t| Value::LookupTable(t.into()))
        }
        ("lookup", [Value::LookupTable(t), key]) => t.lookup(key),
        ("verifyTable", [Value::LookupTable(t), source]) => t.verify(source).map(Value::Bool),
        ("tableBytes", [Value::LookupTable(t)]) => Ok(Value::Bytes(t.bytes())),
        ("discoverGather", [bank, actions]) => {
            crate::representation::lookup::compose(bank, actions)
        }
        ("represent", [src]) => build(src, opts),
        ("buildIndex", [Value::Representation(plan), input]) => {
            let index = if let Value::Snapshot(view) = input {
                plan.from_view(view)?
            } else {
                plan.index(mask(plan, input)?)?
            };
            Ok(Value::Index(Rc::new(index)))
        }
        ("verifyIndex", [Value::Index(index), input]) => {
            Ok(Value::Bool(if let Value::Snapshot(view) = input {
                index.matches_view(view)?
            } else {
                index.matches(mask(index.plan(), input)?)?
            }))
        }
        ("updateIndex", [Value::Index(index), Value::List(ops)]) => {
            let base = opts
                .get("base")
                .map(text)
                .transpose()?
                .unwrap_or(index.revision());
            Ok(Value::Index(Rc::new(
                index.update(base, &changes(index.plan(), ops)?)?,
            )))
        }
        ("indexRevision", [Value::Index(index)]) => Ok(Value::String(index.revision().to_owned())),
        ("contains", [Value::Index(index), key]) => {
            let v = index
                .observe()
                .get("contains")
                .and_then(|xs| xs.get(iri(key).ok()?))
                .ok_or("undeclared contains observation")?;
            Ok(Value::Bool(
                v.as_bool()
                    .ok_or("absence is unknown on an incomplete set")?,
            ))
        }
        ("size", [Value::Index(index)]) => {
            Ok(Value::Integer(index.observe()["size"].as_i64().ok_or(
                "exact size requires a declared, complete size observation",
            )?))
        }
        ("enumerate", [Value::Index(index)]) => {
            let result = index.observe();
            if result["complete"] != true {
                return Err("enumeration requires a complete set".into());
            }
            let xs = result["enumerate"]
                .as_array()
                .ok_or("undeclared enumeration")?;
            Ok(Value::List(
                xs.iter()
                    .map(|k| {
                        Value::Iri(
                            oxrdf::NamedNode::new(k.as_str().expect("IRI"))
                                .expect("validated key")
                                .into(),
                        )
                    })
                    .collect(),
            ))
        }
        ("answer", [Value::Index(index)]) => {
            let a = index.observe();
            if let Some(v) = a.as_bool() {
                Ok(Value::Bool(v))
            } else if let Some(v) = a.as_i64() {
                Ok(Value::Integer(v))
            } else if let Some(v) = a.as_str() {
                Ok(Value::String(v.to_owned()))
            } else {
                Err("expected a resolved scalar observation".into())
            }
        }
        ("packIndex", [Value::Representation(plan), Value::List(inputs)]) => {
            if inputs.len() > 4096 {
                return Err("packIndex expects at most 4096 records".into());
            }
            let worlds = inputs
                .iter()
                .map(|v| mask(plan, v))
                .collect::<Result<Vec<_>>>()?;
            Ok(Value::Discovery(plan.packed_report(&worlds)?.into()))
        }
        ("distinguish", [Value::Representation(plan), a, b]) => Ok(Value::Discovery(
            plan.distinguish(mask(plan, a)?, mask(plan, b)?)?.into(),
        )),
        _ => Err(format!("invalid arguments for {name}")),
    }
}
