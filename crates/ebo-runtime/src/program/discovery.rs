//! Lower a deliberately small, closed observer from its resolved declaration.
//! Never choose a rule by file name, consumer spelling or example output.
mod index;
use super::{Engine, Env, Value, calls::Args};
use crate::discovery::{self, CountPlan, Edits, Profile, Result};
use crate::execution::{Access, Answer, Observe, Options as CompileOptions, QueryPlan};
use crate::static_check::ungroup;
use ebo_modules::Program;
use ebo_syntax::{Kind, Node};
use oxrdf::{NamedOrBlankNodeRef, TermRef, Triple, TripleRef};
use std::collections::BTreeMap;

fn resolved(answer: &Answer) -> Result<Value> {
    Ok(match answer {
        Answer::Member(v) => Value::Bool(*v),
        Answer::Witnesses(v) => Value::Integer(*v as i64),
        Answer::Decision(v) => Value::String(v.clone().into()),
        Answer::Unknown { missing } => {
            return Err(format!(
                "incomplete observation requires {}",
                missing.join(", ")
            ));
        }
    })
}

pub(super) fn signature(name: &str) -> Option<(usize, &'static [&'static str])> {
    Some(match name {
        "place" => (2, &["replicas", "failures", "budget"]),
        "preview" => (2, &["offline"]),
        "discover" => (2, &["edits", "view", "sameAs", "budget"]),
        "distinguish" | "runPlan" | "expectPlan" => (3, &[]),
        "discoverChoice" => (2, &["budget"]),
        "executeWeights" => (2, &[]),
        "verifyWeights" => (3, &[]),
        "compilePool" | "discoverPool" => (1, &["budget", "depth"]),
        "discoverTop" => (4, &["budget"]),
        "compileQuery" => (3, &["observe", "varying", "rounds", "readable", "budget"]),
        "execute" => (2, &["limit"]),
        "verifyExecution" => (3, &[]),
        "answer" => (1, &[]),
        "discoverQuery" => (3, &["questions", "rounds", "readable", "budget"]),
        "checkCut" => (1, &[]),
        "checkRetry" => (2, &[]),
        _ => return index::signature(name),
    })
}

type Options = BTreeMap<String, Value>;

fn size(v: &Value) -> Result<usize> {
    if let Value::Integer(i) = v
        && let Ok(x) = usize::try_from(*i)
    {
        return Ok(x);
    }
    Err("expected a nonnegative integer".into())
}
fn budget(opts: &Options, default: usize) -> Result<usize> {
    opts.get("budget").map_or(Ok(default), size)
}
fn text(v: &Value) -> Result<&str> {
    match v {
        Value::String(s) => Ok(s),
        _ => Err("expected a string".into()),
    }
}
fn iri(v: &Value) -> Result<&str> {
    match v {
        Value::Iri(i) => Ok(i.as_str()),
        _ => Err("expected an IRI".into()),
    }
}
fn list(v: &Value) -> Result<&[Value]> {
    match v {
        Value::List(items) => Ok(items),
        _ => Err("expected a list".into()),
    }
}
fn tokens(v: &Value) -> Result<Vec<Vec<crate::execution::Token>>> {
    use crate::execution::Token;
    list(v)?
        .iter()
        .map(|pool| {
            list(pool)?
                .iter()
                .map(|t| {
                    let [id, w, x] = list(t)? else {
                        return Err("expected [IRI, positive weight, value]".into());
                    };
                    Ok(Token {
                        id: iri(id)?.to_owned(),
                        weight: super::tensor::number(w).map_err(|e| e.to_string())?,
                        value: super::tensor::number(x).map_err(|e| e.to_string())?,
                    })
                })
                .collect()
        })
        .collect()
}
fn mask(plan: &CountPlan, v: &Value) -> Result<usize> {
    if let Value::Graph(g) = v {
        let [s, p] = plan
            .relation()
            .ok_or("graph input needs an objects consumer")?;
        if g.dataset.named_graphs().len() != 0 {
            return Err("expected a default graph of editable assertions".into());
        }
        let mut mask = 0;
        for t in g.dataset.default_graph().triples() {
            if !matches!(t.subject, NamedOrBlankNodeRef::NamedNode(x) if x.as_str()==s)
                || t.predicate.as_str() != p
            {
                return Err("unexpected relation in assertion input".into());
            }
            let TermRef::NamedNode(x) = t.object else {
                return Err("expected an IRI object".into());
            };
            mask |= 1 << plan.key(x.as_str())?;
        }
        return Ok(mask);
    }
    list(v)?
        .iter()
        .try_fold(0, |m, key| Ok(m | (1 << plan.key(iri(key)?)?)))
}

fn function(
    program: &Program,
    f: &Value,
    arities: &[usize],
    builtins: &[&str],
) -> Result<(Node, Vec<String>)> {
    let Value::Function(_, id) = f else {
        return Err("expected a resolved function".into());
    };
    let binding = program.binding(*id);
    let groups = binding
        .statement
        .children()
        .filter(|n| n.kind() == Kind::Parameters)
        .collect::<Vec<_>>();
    let params: Vec<_> = binding
        .parameters()
        .iter()
        .map(|t| t.text().to_string())
        .collect();
    if !groups
        .iter()
        .map(|g| g.children().count())
        .eq(arities.iter().copied())
        || binding.annotation().is_some()
        || groups
            .iter()
            .any(|g| g.children().any(|p| p.first_child().is_some()))
        || params
            .iter()
            .enumerate()
            .any(|(i, k)| params[..i].contains(k))
        || builtins.iter().any(|name| {
            program.module(binding.owner).locals.contains_key(*name)
                || params.iter().any(|k| k == name)
        })
    {
        return Err("unsupported observer signature, shadowed builtin or annotation".into());
    }
    Ok((
        ungroup(binding.body().ok_or("missing observer body")?),
        params,
    ))
}

fn reference(n: &Node, s: &str) -> bool {
    n.kind() == Kind::Reference
        && n.first_token().is_some_and(|t| {
            t.kind() == Kind::Name && t.text() == s && t.text_range() == n.text_range()
        })
}
fn call(n: &Node, name: &str, arity: usize) -> Result<Vec<Node>> {
    let mut children = n.children();
    if n.kind() != Kind::Call
        || !children.next().is_some_and(|c| reference(&c, name))
        || children.clone().count() != arity
    {
        return Err(format!(
            "unsupported observer, expected {name} with {arity} arguments"
        ));
    }
    Ok(children.map(ungroup).collect())
}

fn uses(program: &Program, f: &Value) -> Result<usize> {
    let (mut n, p) = function(program, f, &[1, 1], &[])?;
    let mut uses = 0;
    while n.kind() == Kind::Call {
        n = call(&n, &p[0], 1)?.remove(0);
        uses += 1;
    }
    if !reference(&n, &p[1]) {
        return Err("expected repeated application to the input".into());
    }
    Ok(uses)
}

// Only lower the exact consumer whose semantics the pool checker proves.
fn pool_target(program: &Program, f: &Value) -> Result<()> {
    let (n, p) = function(program, f, &[2], &["dot", "sum", "map", "exp"])?;
    let args: Vec<_> = n.children().map(ungroup).collect();
    if n.kind() != Kind::Binary
        || args.len() != 2
        || !n
            .children_with_tokens()
            .any(|t| t.as_token().is_some_and(|t| t.text() == "/"))
    {
        return Err("expected a normalized weighted sum".into());
    }
    let dot = call(&args[0], "dot", 2)?;
    let sum = call(&args[1], "sum", 1)?;
    for weights in [&dot[0], &sum[0]] {
        let map = call(weights, "map", 2)?;
        if !reference(&map[0], "exp") || !reference(&map[1], &p[0]) || !reference(&dot[1], &p[1]) {
            return Err("unsupported weighting or axis".into());
        }
    }
    Ok(())
}

impl Engine<'_> {
    fn count_plan(
        &mut self,
        env: &Env,
        node: &Node,
        f: &Value,
        keys: &[Value],
        opts: &Options,
    ) -> Result<Value> {
        let (body, p) = function(self.program, f, &[1], &["count", "objects"])?;
        let args: Vec<_> = body.children().map(ungroup).collect();
        if body.kind() != Kind::Binary
            || args.len() != 2
            || args[1].kind() != Kind::Literal
            || args[1].first_token().unwrap().kind() != Kind::Number
            || !body
                .children_with_tokens()
                .any(|t| t.kind() == Kind::Compare)
        {
            return Err("unsupported consumer, expected a Boolean comparison of count(parameter) with a number".into());
        }
        let operand = call(&args[0], "count", 1)?.remove(0);
        let relation = if reference(&operand, &p[0]) {
            None
        } else {
            let terms = call(&operand, "objects", 3)?;
            if !reference(&terms[0], &p[0])
                || terms[1..]
                    .iter()
                    .any(|t| t.kind() != Kind::Reference || reference(t, &p[0]))
            {
                return Err(
                    "objects needs the input graph and a fixed subject and predicate".into(),
                );
            }
            let Value::Function(instance, _) = f else {
                unreachable!()
            };
            let frame = Env {
                instance: *instance,
                ..Env::default()
            };
            let resolve = |engine: &mut Self, t: &Node| match engine
                .eval(&frame, t)
                .map_err(|e| e.to_string())?
            {
                Value::Iri(i) => Ok(i),
                _ => Err("expected fixed IRIs".to_string()),
            };
            Some([resolve(self, &terms[1])?, resolve(self, &terms[2])?])
        };
        if !(1..=6).contains(&keys.len()) {
            return Err("count domain needs 1..6 IRIs".into());
        }
        let names: Vec<_> = keys
            .iter()
            .map(|x| iri(x).map(str::to_owned))
            .collect::<Result<_>>()?;
        let profile = match opts
            .get("view")
            .map(text)
            .transpose()?
            .unwrap_or("asserted")
        {
            "asserted" => Profile::Asserted,
            "owlSameAs" => Profile::OwlSameAs,
            "alias" => Profile::Alias,
            _ => return Err("unsupported graph view for count discovery".into()),
        };
        let policy = match opts.get("edits").map(text).transpose()? {
            Some("snapshot") => Edits::Snapshot,
            Some("insert") => Edits::Insert,
            Some("mutable") => Edits::Mutable,
            _ => return Err("declare edits as snapshot, insert or mutable".into()),
        };
        let index = |v: &Value| {
            let k = iri(v)?;
            names
                .iter()
                .position(|s| s == k)
                .ok_or_else(|| "sameAs endpoint outside the domain".to_string())
        };
        let mut aliases = vec![];
        if let Some(v) = opts.get("sameAs") {
            for pair in list(v)? {
                let [a, b] = list(pair)? else {
                    return Err("expected sameAs pairs".into());
                };
                aliases.push((index(a)?, index(b)?));
            }
        }
        // The recognized function can observe only count. Evaluate it once
        // per cardinality with the ordinary interpreter, never once per world.
        let mut accepted = vec![];
        for i in 0..=keys.len() {
            let arg = if let Some([s, p]) = &relation {
                let triples = keys[..i].iter().map(|v| {
                    let Value::Iri(o) = v else { unreachable!() };
                    Triple::new(s.as_ref().clone(), p.as_ref().clone(), o.as_ref().clone())
                });
                Value::Graph(
                    crate::view::Data::new(
                        "count probe".into(),
                        ebo_data::Dataset::from_triples(triples),
                    )
                    .into(),
                )
            } else {
                Value::List(keys[..i].to_vec().into())
            };
            let args = Args {
                positional: vec![node.clone()],
                named: BTreeMap::new(),
            };
            let Value::Bool(answer) = self
                .invoke(env, node, f.clone(), &args, Some(vec![arg]))
                .map_err(|e| e.to_string())?
            else {
                return Err("expected Boolean count observation".into());
            };
            accepted.push(answer);
        }
        let limit = budget(opts, 64)?;
        let mut plan = CountPlan::build(names, profile, &aliases, policy, accepted, limit)?;
        if let Some(terms) = relation {
            plan.bind_relation(terms.map(|i| i.as_str().to_owned()));
        }
        Ok(Value::CountPlan(plan.into()))
    }

    pub(super) fn discover(
        &mut self,
        env: &Env,
        node: &Node,
        name: &str,
        args: &Args,
    ) -> ebo_modules::Result<Value> {
        let pos = args
            .positional
            .iter()
            .map(|n| self.eval(env, n))
            .collect::<ebo_modules::Result<Vec<_>>>()?;
        let opts = args
            .named
            .iter()
            .map(|(k, n)| Ok((k.clone(), self.eval(env, n)?)))
            .collect::<ebo_modules::Result<Options>>()?;
        (|| {
            if matches!(name, "enumerate" | "contains")
                && !matches!(pos.first(), Some(Value::Index(_)))
            {
                return super::ordered::apply(name, &pos);
            }
            if index::signature(name).is_some()
                || matches!(
                    (name, pos.first()),
                    ("answer", Some(Value::Index(_)))
                        | ("distinguish", Some(Value::Representation(_)))
                )
            {
                return index::apply(name, &pos, &opts);
            }
            let report = match (name, pos.as_slice()) {
                ("place", [Value::QueryPlan(plan), Value::List(sites)]) => {
                    use crate::distributed::{Deployment, Options, Site};
                    let mut hosts = vec![];
                    for site in sites {
                        let [id, allowed, capacity, start, read] = list(site)? else {
                            return Err(
                                "expected [site IRI, allowed mask, capacity, startup, per bit]"
                                    .into(),
                            );
                        };
                        hosts.push(Site {
                            name: iri(id)?.to_owned(),
                            allowed: size(allowed)?,
                            capacity: size(capacity)?,
                            start: size(start)? as u64,
                            read: size(read)? as u64,
                        });
                    }
                    let options = Options {
                        replicas: opts.get("replicas").map_or(Ok(1), size)?,
                        failures: opts.get("failures").map_or(Ok(0), size)?,
                        budget: budget(&opts, 100_000)?,
                    };
                    return Ok(Value::Deployment(Deployment::place(
                        plan.clone(),
                        hosts,
                        options,
                    )?));
                }
                ("preview", [Value::Deployment(plan), Value::Snapshot(view)]) => {
                    let offline = if let Some(v) = opts.get("offline") {
                        list(v)?
                            .iter()
                            .map(|x| iri(x).map(str::to_owned))
                            .collect::<Result<_>>()?
                    } else {
                        vec![]
                    };
                    return Ok(Value::Preview(plan.simulate(view, offline)?.into()));
                }
                ("answer", [Value::Preview(p)]) => {
                    return resolved(
                        p.answer()
                            .ok_or("placement preview has no complete answer")?,
                    );
                }
                ("discover", [f, Value::List(keys)]) => {
                    return self.count_plan(env, node, f, keys, &opts);
                }
                (
                    "discoverQuery" | "compileQuery",
                    [
                        Value::Snapshot(view),
                        Value::Pattern(plan),
                        Value::List(key),
                    ],
                ) => {
                    let key = key
                        .iter()
                        .map(|x| {
                            x.as_ground()
                                .ok_or_else(|| String::from("expected RDF keys"))
                        })
                        .collect::<Result<_>>()?;
                    if name == "compileQuery" {
                        let observe = match opts
                            .get("observe")
                            .map(text)
                            .transpose()?
                            .unwrap_or("member")
                        {
                            "member" => Observe::Member,
                            "witnesses" => Observe::Witnesses,
                            "decision" => Observe::Decision,
                            _ => return Err("observe expects member, witnesses or decision".into()),
                        };
                        let varying = match opts.get("varying") {
                            None => None,
                            Some(Value::Graph(g)) if g.dataset.named_graphs().len() == 0 => Some(
                                g.dataset
                                    .default_graph()
                                    .triples()
                                    .map(TripleRef::into_owned)
                                    .collect(),
                            ),
                            _ => return Err("varying needs a single default graph".into()),
                        };
                        let options = CompileOptions {
                            observe,
                            varying,
                            rounds: opts.get("rounds").map_or(Ok(2), size)?,
                            budget: budget(&opts, 1_000_000)?,
                            readable: opts.get("readable").map(size).transpose()?,
                        };
                        return Ok(Value::QueryPlan(
                            QueryPlan::compile(view, plan, key, options)?.into(),
                        ));
                    }
                    let rounds = if let Some(r) = opts.get("rounds") {
                        list(r)?.iter().map(size).collect::<Result<_>>()?
                    } else {
                        vec![]
                    };
                    let options = discovery::QueryOptions {
                        rounds,
                        budget: budget(&opts, 1000000)?,
                        questions: opts.get("questions").map_or(Ok(256), size)?,
                        allowed: opts.get("readable").map(size).transpose()?,
                    };
                    discovery::query(view, plan, key, options)?
                }
                ("execute", [Value::QueryPlan(plan), Value::Snapshot(view)]) => {
                    let mut access = Access::local();
                    if let Some(v) = opts.get("limit") {
                        access.limit = size(v)?;
                    }
                    return Ok(Value::Execution(plan.execute(view, access)?.into()));
                }
                (
                    "verifyExecution",
                    [
                        Value::QueryPlan(plan),
                        Value::Snapshot(view),
                        Value::Execution(run),
                    ],
                ) => {
                    return Ok(Value::Bool(plan.verify(view, run)?));
                }
                ("answer", [Value::Execution(run)]) => {
                    return resolved(run.answer().ok_or_else(|| {
                        format!("{}: {}", run.status(), run.reason().unwrap_or("no answer"))
                    })?);
                }
                ("checkCut", [Value::List(rows)]) => {
                    let mut table = vec![];
                    for row in rows {
                        let [x, y, Value::Bool(z)] = list(row)? else {
                            return Err("expected [left,right,answer]".into());
                        };
                        table.push((size(x)?, size(y)?, *z));
                    }
                    discovery::check_cut(&table)?
                }
                ("checkRetry", [Value::Bool(pending), Value::Bool(receipt)]) => {
                    discovery::retry(*pending, *receipt)
                }
                ("discoverTop", [f, Value::Shard(a), Value::Shard(b), Value::Shard(partner)]) => {
                    let (body, p) =
                        function(self.program, f, &[1], &["mean", "values", "topByScore"])?;
                    let mean = call(&body, "mean", 1)?;
                    let vals = call(&mean[0], "values", 1)?;
                    let args = call(&vals[0], "topByScore", 2)?;
                    if !reference(&args[0], &p[0])
                        || args[1].kind() != Kind::Literal
                        || args[1].to_string() != "2"
                    {
                        return Err(
                            "unsupported top consumer, expected stable top two on the input".into(),
                        );
                    }
                    discovery::top(a, b, partner, budget(&opts, 36)?)?
                }
                ("executeWeights", [Value::PoolPlan(plan), pools]) => {
                    return Ok(Value::PoolRun(plan.execute(&tokens(pools)?)?.into()));
                }
                ("verifyWeights", [Value::PoolPlan(plan), pools, Value::PoolRun(run)]) => {
                    return Ok(Value::Bool(plan.verify(&tokens(pools)?, run)?));
                }
                ("answer", [Value::PoolRun(run)]) => {
                    return Ok(Value::from_atom(crate::exact::Atom::Num(
                        run.answer().clone(),
                    )));
                }
                ("compilePool", [f]) => {
                    pool_target(self.program, f)?;
                    let plan = crate::execution::PoolPlan::compile(
                        opts.get("depth").map_or(Ok(3), size)?,
                        budget(&opts, 20000)?,
                    )?;
                    return Ok(Value::PoolPlan(plan.into()));
                }
                ("discoverPool", [f]) => {
                    pool_target(self.program, f)?;
                    discovery::pool(
                        opts.get("depth").map_or(Ok(3), size)?,
                        budget(&opts, 20000)?,
                    )?
                }
                ("discoverChoice", [f, n]) => {
                    discovery::choice(size(n)?, uses(self.program, f)?, budget(&opts, 256)?)?
                }
                ("distinguish", [Value::CountPlan(plan), a, b]) => {
                    plan.distinguish(mask(plan, a)?, mask(plan, b)?)?
                }
                (
                    "runPlan" | "expectPlan",
                    [Value::CountPlan(plan), initial, Value::List(changes)],
                ) => {
                    let mut edits = vec![];
                    for change in changes {
                        let [op, key] = list(change)? else {
                            return Err("expected edit pairs".into());
                        };
                        let present = match text(op)? {
                            "add" => true,
                            "remove" => false,
                            _ => return Err("expected add or remove".into()),
                        };
                        edits.push((present, plan.key(iri(key)?)?));
                    }
                    if name == "expectPlan" {
                        let entries = list(initial)?;
                        if entries.len() > 256 {
                            return Err("at most 256 mixture entries".into());
                        }
                        let mut mixture = vec![];
                        for pair in entries {
                            let [world, weight] = list(pair)? else {
                                return Err("expected [assertions, weight]".into());
                            };
                            let w = super::tensor::number(weight).map_err(|e| e.to_string())?;
                            mixture.push((mask(plan, world)?, w));
                        }
                        let p = plan.expectation(&mixture, &edits)?;
                        return Ok(Value::from_atom(crate::exact::Atom::Num(p)));
                    }
                    return Ok(Value::Bool(plan.run(mask(plan, initial)?, &edits)?));
                }
                _ => {
                    return Err(format!(
                        "unsupported inputs for {name}, a residual cannot be executed"
                    ));
                }
            };
            Ok(Value::Discovery(report.into()))
        })()
        .map_err(|message: String| self.error(env, node, "C001", message))
    }
}
