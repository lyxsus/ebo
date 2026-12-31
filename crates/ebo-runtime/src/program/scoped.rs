//! Native scoped execution. The Ebo and host entry points share the same linker,
//! child evaluator, permission checks and native value transfer.
use super::super::{Fields, json as data_json, session};
use super::*;
use serde_json::{Value as Json, json};

impl Engine<'_> {
    pub(in crate::program) fn count_scope_call(&mut self, id: ebo_modules::BindingId) {
        if let Some(calls) = &mut self.scope_calls {
            let b = self.program.binding(id);
            if self.program.module(b.owner).source.location == "app.ebo" {
                *calls.entry(b.key().to_owned()).or_default() += 1;
            }
        }
    }
}

fn problem(p: ebo_modules::Problem) -> String {
    format!("{} [{}] {}", p.site, p.code, p.message)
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

// Host-authorized source strings only. The resolver never opens a path, even
// when an import is requested as inert data. Keep application names disjoint
// from the cell chain and the work module.
fn dependency(modules: &BTreeMap<String, String>, path: &str) -> Result<Source> {
    modules
        .get(path)
        .map(|s| Source::new(path, s))
        .ok_or_else(|| "app imports outside scope".into())
}

fn describe(app: &str, modules: &BTreeMap<String, String>) -> Result<(Value, Json)> {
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
    let p = Program::link(Source::new("app.ebo", app), |_, path| {
        dependency(modules, path)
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
    if !modules.is_empty() {
        use sha2::{Digest, Sha256};
        let dependencies: BTreeMap<_, _> = modules
            .iter()
            .map(|(k, v)| (k, Source::new(k, v).digest()))
            .collect();
        let binding = json!([module.digest, dependencies]);
        meta["revision"] = json!(format!(
            "{:x}",
            Sha256::digest(binding.to_string().as_bytes())
        ));
        meta["dependencies"] = json!(dependencies);
    }
    let Value::Record(mut fields) = data_json::parse(&meta.to_string())? else {
        unreachable!()
    };
    fields.insert("code".into(), Value::Graph(Rc::new(code)));
    if !modules.is_empty() {
        let texts = serde_json::to_string(modules).map_err(|e| e.to_string())?;
        fields.insert("modules".into(), data_json::parse(&texts)?);
    }
    Ok((Value::Record(fields), meta))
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

/// Run a host-authorized request. Inputs and results are Ebo values, including
/// graphs and tensors. A child can never request a new grant or run a child.
pub fn invoke_scoped(req: &Fields) -> Result<Value> {
    known(
        req,
        &["app", "modules", "context", "cells", "fuel", "offset"],
    )?;
    let fuel_limit = req
        .get("fuel")
        .map(integer)
        .transpose()?
        .unwrap_or(MAX_FUEL);
    let Value::List(cells) = field(req, "cells")? else {
        return Err("expected a list of cells".into());
    };
    if fuel_limit == 0 || fuel_limit > MAX_FUEL || cells.len() > 16 {
        return Err("invalid execution budget".into());
    }
    let mut deps = BTreeMap::new();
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
            deps.insert(name.clone(), src);
        }
    }
    let root = match req.get("app") {
        None | Some(Value::Null) => None,
        Some(v) => Some(source(v, MAX_BYTES)?),
    };
    let (app, meta) = if let Some(src) = &root {
        describe(src, &deps)?
    } else {
        if !deps.is_empty() {
            return Err("application dependencies require an app grant".into());
        }
        (Value::Null, Json::Null)
    };
    if cells.is_empty() {
        return data_json::parse(&json!({"app":meta}).to_string());
    }
    let mut budget = TransferBudget::new();
    let mut base = match req.get("context") {
        None => Fields::default(),
        Some(v) => match transfer(v, &mut budget, 0)? {
            Value::Record(fields) => fields,
            _ => return Err("record context required".into()),
        },
    };
    base.insert("app".into(), app);
    let mut scratch = Value::Null;
    let mut modules = BTreeMap::<String, String>::new();
    let mut replay_fuel = 0;
    let has_app = root.is_some();
    if let Some(src) = root {
        modules.insert("app.ebo".into(), src);
    }
    modules.insert("work.ebo".into(), include_str!("work.ebo").to_owned());
    let _cells = TensorLimit::enter();
    for (i, cell) in cells.iter().enumerate() {
        let Value::Record(cell) = cell else {
            return Err("expected a cell record".into());
        };
        known(cell, &["source", "input"])?;
        let code = source(field(cell, "source")?, 16_384)?;
        let src = code.trim();
        let input = transfer(cell.get("input").unwrap_or(&Value::Null), &mut budget, 0)?;
        let mut source = String::from("work = src::\"work.ebo\".\n");
        if has_app {
            source.push_str("app = src::\"app.ebo\".\n")
        }
        if i > 0 {
            source.push_str(&format!("prev = src::\"cell{}.ebo\".\n", i - 1))
        }
        let expr = src.strip_suffix('.').unwrap_or(src);
        if ResourceSyntax::expression(expr).is_ok() {
            source.push_str(&format!("...std::prelude.\npub run(ctx) =\n{expr}\n."));
        } else {
            source.push_str(src);
        }
        // A canonical full CST is the exact code linked and executed.
        let graph = ResourceSyntax::program(&source)?.reflect();
        let tree = ResourceSyntax::from_program_graph(&graph)?;
        let file = format!("cell{i}.ebo");
        let program = Program::link(Source::new(&file, tree.text()), |from, path| {
            // No cwd, URL resolver, package loader, or user-named files.
            if from == "app.ebo" || deps.contains_key(from) {
                return dependency(&deps, path);
            }
            if from == "work.ebo" {
                return Err("application imports denied".into());
            }
            modules
                .get(path)
                .map(|s| Source::new(path, s))
                .ok_or_else(|| "resource outside the current scope".to_string())
        })
        .map_err(problem)?;
        let entry = program.module(0);
        let id = entry
            .locals
            .get("run")
            .ok_or("Expected an expression or pub run(ctx) = expression.")?;
        if !entry.declarations("run").any(|x| x == *id)
            || program.binding(*id).kind != KindOfBinding::Function
            || program.binding(*id).parameters().len() != 1
        {
            return Err("Expected pub run(ctx) with one parameter".into());
        }
        let mut fields = base.clone();
        fields.insert("scratch".into(), scratch.clone());
        fields.insert("input".into(), input);
        fields.insert("step".into(), Value::Integer(i as _));
        let mut deny = |_: &str, _: &str| Err("runtime reads denied".into());
        let mut child = Engine::new(&program, &mut deny);
        child.strict = true;
        child.fusion = false;
        child.graph_fuel = Some(fuel_limit);
        child.loop_limit = fuel_limit;
        let env = Env::default();
        child.scope_calls = Some(Box::default());
        child.preflight(&env).map_err(problem)?;
        let target = child.select("run").map_err(problem)?;
        let site = entry.parse.root();
        let args = Args {
            positional: vec![site.clone()],
            named: BTreeMap::new(),
        };
        let v = child
            .invoke(
                &env,
                &site,
                target,
                &args,
                Some(vec![Value::Record(fields)]),
            )
            .map_err(problem)?;
        let fuel = fuel_limit - child.graph_fuel.unwrap_or(0);
        let result = transfer(&v, &mut TransferBudget::new(), 0)?;
        let mut control = "finish";
        let mut value = &result;
        let mut title = None;
        if let Value::Record(r) = &result
            && r.contains_key("control")
        {
            control = text(field(r, "control")?)?;
            value = field(r, "value")?;
            match control {
                "keep" => {
                    scratch = field(r, "scratch")?.clone();
                }
                "panel" => {
                    title = Some(text(field(r, "title")?)?);
                }
                "show" | "finish" | "propose" | "ask" | "abstain" | "patch" => (),
                _ => return Err("unsupported work operation".into()),
            }
        }

        if i + 1 == cells.len() {
            let metadata = json!({"control":control, "type":value.kind(),"title":title,
                "fuel":fuel,"replayFuel":replay_fuel,"calls":child.scope_calls,
                "syntax":{"id":tree.id().as_str(),"triples":graph.dataset.triple_count()},
                "scratch":scratch.kind()});
            let Value::Record(mut out) = data_json::parse(&metadata.to_string())? else {
                unreachable!()
            };
            out.insert("value".into(), value.clone());
            return Ok(Value::Record(out));
        }
        replay_fuel += fuel;
        modules.insert(file, source);
    }
    Err("missing cell".into())
}

/// JSON host adapter. Native graphs remain intact until this preview boundary.
pub fn scope_json(body: &str) -> Result<Json> {
    if body.len() > TRANSFER_BYTES {
        return Err("scope input exceeds 1 MiB".into());
    }
    let Value::Record(request) = data_json::parse(body)? else {
        return Err("expected a scoped request record".into());
    };
    let offset = request.get("offset").map(integer).transpose()?.unwrap_or(0);
    preview(&invoke_scoped(&request)?, offset)
}
