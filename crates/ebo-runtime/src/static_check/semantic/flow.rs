//! Inclusion constraints for callable values. The worklist is monotone, including
//! when resolving a new target adds argument and return edges to a recursive call.
use super::{HashMap, Index, Kind, NamedNode, Program, Term, Triple, e, edge, label};
use oxrdf::NamedOrBlankNode;
use std::collections::{BTreeSet, VecDeque};

#[derive(Default)]
struct Flow {
    values: Vec<BTreeSet<usize>>,
    edges: Vec<BTreeSet<usize>>,
    queue: VecDeque<(usize, usize)>,
}
impl Flow {
    fn new(n: usize) -> Self {
        Self {
            values: vec![BTreeSet::new(); n],
            edges: vec![BTreeSet::new(); n],
            ..Default::default()
        }
    }
    fn add(&mut self, i: usize, t: usize) {
        if self.values[i].insert(t) {
            self.queue.push_back((i, t))
        }
    }
    fn link(&mut self, a: usize, b: usize) {
        if self.edges[a].insert(b) {
            for t in self.values[a].clone() {
                self.add(b, t)
            }
        }
    }
    fn step(&mut self) -> Option<(usize, usize)> {
        let (i, t) = self.queue.pop_front()?;
        for j in self.edges[i].clone() {
            self.add(j, t)
        }
        Some((i, t))
    }
}

use super::contracts::{self, Contract, Step, contract};

// Compile the two supported Ebo clause forms into the same indexed worklist
// used for callables. Only explicit premise edges enter this closure.
fn propagate(
    size: usize,
    ids: &HashMap<&NamedNode, usize>,
    rows: &[Triple],
    rules: &HashMap<NamedNode, Step>,
) -> Flow {
    let mut flow = Flow::new(size);
    for t in rows {
        let Some(step) = rules.get(&t.predicate) else {
            continue;
        };
        let (NamedOrBlankNode::NamedNode(a), Term::NamedNode(b)) = (&t.subject, &t.object) else {
            continue;
        };
        if let (Some(&consumer), Some(&source)) = (ids.get(a), ids.get(b)) {
            match step {
                Step::Seed => flow.add(consumer, source),
                Step::Propagate => flow.link(source, consumer),
            }
        }
    }
    while flow.step().is_some() {}
    flow
}

pub(super) fn describe(
    p: &Program,
    x: &Index,
    rows: &mut Vec<Triple>,
    callable_values: &HashMap<usize, String>,
    plan: &super::Constraints,
) {
    use Kind::*;
    let size = x.ids.len();
    let mut flow = Flow::new(size * 2); // second range holds the input of each lambda
    let mut seeds = BTreeSet::new();
    let mut target = vec![None; size];
    let mut native = HashMap::<usize, (String, NamedNode)>::new();
    let mut members = vec![false; size];
    let mut proposal = vec![false; size];
    let ids: HashMap<_, _> = (0..size).map(|i| (x.name(i), i)).collect();
    for t in rows.iter() {
        let NamedOrBlankNode::NamedNode(s) = &t.subject else {
            continue;
        };
        let Some(&i) = ids.get(s) else { continue };
        match (t.predicate.as_str(), &t.object) {
            ("urn:ebo:syntax:target", Term::NamedNode(o)) => {
                if let Some(&j) = ids.get(o) {
                    target[i] = Some(j)
                } else if let Some(op) = p.native(x.nodes.occurrences[i].0, x.node(i)) {
                    native.insert(i, (op, o.clone()));
                }
            }
            ("urn:ebo:syntax:member", _) => members[i] = true,
            ("urn:ebo:syntax:iri", _) => proposal[i] = true,
            _ => {}
        }
    }
    for call in &plan.proposals {
        let head = x.ids[&call.first_child().unwrap()];
        native.insert(head, ("propose".into(), contracts::identity("propose")));
        proposal[head] = false;
    }
    let mut functions = HashMap::new();
    // A partial application carries the remaining parameter group. Its body
    // and effects become reachable only at the final invocation.
    let mut next_group = HashMap::new();
    let mut owner = HashMap::new();
    let mut bindings = HashMap::new();
    for (binding, b) in p.bindings() {
        if b.kind != ebo_modules::KindOfBinding::Function {
            continue;
        }
        let Some(&i) = x.ids.get(&b.statement) else {
            continue;
        };
        bindings.insert(i, binding);
        let mut last = i;
        for (pos, g) in x
            .children(i)
            .filter(|&j| x.node(j).kind() == Parameters)
            .enumerate()
        {
            if pos > 0 {
                next_group.insert(last, g);
                last = g;
                owner.insert(g, i);
            }
            functions.insert(last, x.children(g).collect::<Vec<_>>());
        }
    }
    let mut heads = HashMap::new();
    let mut calls = Vec::new();
    let mut callbacks = BTreeSet::new();
    let mut summaries = Vec::new();
    for i in 0..size {
        let n = x.node(i);
        let k = n.kind();
        let name = x.name(i);
        let parts: Vec<_> = x.children(i).collect();
        if matches!(k, Definition | Lambda | Call | Root | Block) {
            summaries.push(i);
        }
        if let Some(parent) = n.parent() {
            let outer = x.ids[&parent];
            if matches!(k, Definition | Lambda) {
                edge(
                    rows,
                    name,
                    "evaluation",
                    e(if k == Lambda || functions.contains_key(&i) {
                        "OnCall"
                    } else {
                        "OnDemand"
                    }),
                );
            } else if !matches!(k, Parameters | Parameter | Annotation) {
                edge(rows, x.name(outer), "evaluates", name.clone());
            }
        }
        if callable_values.contains_key(&i)
            || bindings.contains_key(&i)
            || k == Lambda
            || native.contains_key(&i)
        {
            flow.add(i, i);
        }
        if k == Lambda {
            functions.insert(i, vec![i + size]);
        }
        if let Some(t) = target[i] {
            if x.node(t).kind() == Definition && !functions.contains_key(&t) {
                edge(rows, name, "mayForce", x.name(t).clone());
            }
            if !members[i] && k != Lookup {
                flow.link(
                    if x.node(t).kind() == Lambda {
                        t + size
                    } else {
                        t
                    },
                    i,
                );
            } else if let Some(body) = x.children(t).last().filter(|&b| x.node(b).kind() == Record)
            {
                let key = if k == Lookup {
                    n.first_child().and_then(|c| ebo_modules::string(&c))
                } else {
                    n.first_token()
                        .and_then(|t| t.text().split_once("::").map(|(_, v)| v.to_owned()))
                };
                for field in x.children(body) {
                    if x.node(field).kind() == NamedArgument
                        && key.as_deref().is_none_or(|s| {
                            x.node(field).first_token().is_some_and(|t| t.text() == s)
                        })
                    {
                        flow.link(field, i);
                    }
                }
            }
        }
        let mut branch = None;
        match k {
            Definition if !functions.contains_key(&i) => {
                if let Some(&b) = parts.last() {
                    flow.link(b, i)
                }
            }
            Group | NamedArgument | ResultExpr => {
                if let Some(&b) = parts.first() {
                    flow.link(b, i)
                }
            }
            Block => {
                for &v in &parts {
                    if x.node(v).kind() == ResultExpr {
                        flow.link(v, i)
                    }
                }
            }
            Choice => branch = Some(parts.as_slice()),
            Call => {
                let Some(&head) = parts.first() else { continue };
                heads.insert(head, i);
                calls.push((i, head));
                if let Some((op, _)) = native.get(&head) {
                    if op == "if" {
                        branch = Some(&parts[1..])
                    }
                    if op == "require" && parts.len() >= 3 {
                        edge(rows, x.name(parts[2]), "whenTrue", x.name(parts[1]).clone());
                        flow.link(parts[2], i);
                    }
                }
            }
            Binary
                if matches!(super::super::operator(n).kind(), Amp | Pipe | Implies)
                    && parts.len() == 2 =>
            {
                edge(
                    rows,
                    x.name(parts[1]),
                    if super::super::operator(n).kind() == Pipe {
                        "whenFalse"
                    } else {
                        "whenTrue"
                    },
                    x.name(parts[0]).clone(),
                );
            }
            Record => {
                for field in n.children().filter(|c| {
                    c.kind() == NamedArgument && c.first_token().is_some_and(|t| t.text() == "tag")
                }) {
                    if let Some(tag) = field.first_child().and_then(|c| ebo_modules::string(&c))
                        && contracts::native(&tag).and_then(|c| c.get("requestTag")) == Some("true")
                    {
                        edge(rows, name, "protocolRequest", label(&tag));
                        seeds.insert((i, "directEffect"));
                    }
                }
            }
            _ => {}
        }
        if let Some([guard, yes, no]) = branch {
            edge(rows, x.name(*yes), "whenTrue", x.name(*guard).clone());
            edge(rows, x.name(*no), "whenFalse", x.name(*guard).clone());
            for &arm in [yes, no] {
                flow.link(arm, i);
            }
        }
    }
    let single_argument = |call| {
        let mut args = x.children(call).skip(1);
        args.next().is_some_and(|id| x.node(id).kind() != Spread) && args.next().is_none()
    };
    // A literal distribution consumed by an inline lambda has a finite
    // set of possible inputs. Only close it when every element is a
    // declared function or lambda. Parameters and spreads remain open.
    let mut finite_inputs = BTreeSet::new();
    for &(call, head) in &calls {
        let Some((op, _)) = native.get(&head) else {
            continue;
        };
        let Some(c) = contracts::native(op) else {
            continue;
        };
        let Some(pos) = c.get("drawPosition") else {
            continue;
        };
        let Contract::Callback([callback]) = contract(op, false) else {
            continue;
        };
        let Some(lambda) = x.children(call).nth(callback + 1) else {
            continue;
        };
        if x.node(lambda).kind() != Lambda {
            continue;
        }
        let Some(mut dist) = x.children(call).nth(1 + pos.parse::<usize>().unwrap()) else {
            continue;
        };
        if x.node(dist).kind() == Reference
            && !members[dist]
            && let Some(t) = target[dist]
            && x.node(t).kind() == Definition
            && !functions.contains_key(&t)
            && let Some(body) = x.children(t).last()
        {
            dist = body;
        }
        if x.node(dist).kind() != Call || !single_argument(dist) {
            continue;
        }
        let Some((maker, _)) = x.children(dist).next().and_then(|i| native.get(&i)) else {
            continue;
        };
        let Some(choices) = contracts::native(maker).and_then(|m| m.get("choicesPosition")) else {
            continue;
        };
        let Some(list) = x.children(dist).nth(1 + choices.parse::<usize>().unwrap()) else {
            continue;
        };
        if x.node(list).kind() != List || x.children(list).next().is_none() {
            continue;
        }
        let mut closed = true;
        for item in x.children(list) {
            closed &= x.node(item).kind() == Lambda
                || (x.node(item).kind() == Reference
                    && !members[item]
                    && target[item].is_some_and(|t| bindings.contains_key(&t)));
            flow.link(item, lambda + size);
            edge(rows, x.name(item), "mayBind", x.name(lambda).clone());
        }
        if closed {
            finite_inputs.insert(lambda);
        }
    }

    // A wrapped function is a distinct callable, identified by the
    // constructor occurrence. Its callback is latent until invocation.
    let mut wrappers = HashMap::new();
    while let Some((head, t)) = flow.step() {
        let Some(&call) = heads.get(&head) else {
            continue;
        };
        if let Some((op, _)) = native.get(&t)
            && matches!(contract(op, single_argument(call)), Contract::Deferred)
            && let Some(arg) = x.children(call).nth(1)
        {
            wrappers.insert(call, arg);
            flow.add(call, call);
        }
        let Some(params) = functions.get(&t) else {
            continue;
        };
        let skip = usize::from(bindings.get(&t).is_some_and(|&b| {
            let args = x.children(call).skip(1);
            !x.children(call)
                .skip(1)
                .any(|a| matches!(x.node(a).kind(), Spread | NamedArgument))
                && crate::inferred_parameter(p, p.binding(b), args.count()).is_some()
        }));
        for (pos, a) in x.children(call).skip(1).enumerate() {
            if x.node(a).kind() == Spread {
                break;
            }
            let param = if x.node(a).kind() == NamedArgument {
                params.iter().find(|&&f| {
                    x.node(f % size).first_token().unwrap().text()
                        == x.node(a).first_token().unwrap().text()
                })
            } else {
                params.get(pos + skip)
            };
            if let Some(&f) = param {
                flow.link(a, f);
                edge(rows, x.name(a), "mayBind", x.name(f % size).clone());
            }
        }
        if let Some(&next) = next_group.get(&t) {
            flow.add(call, next);
            edge(rows, x.name(call), "partialGroup", x.name(next).clone());
        } else if let Some(body) = x.children(*owner.get(&t).unwrap_or(&t)).last() {
            flow.link(body, call);
        }
    }

    // Resolve callbacks after propagation, including natives passed through
    // aliases. Spreads can change argument position and remain open.
    for &(call, head) in &calls {
        for t in &flow.values[head] {
            let Some((op, _)) = native.get(t) else {
                continue;
            };
            let policy = contract(op, single_argument(call));
            let positions = match &policy {
                Contract::Callback(positions) => *positions,
                Contract::Handlers(pos) | Contract::Projection(pos) => std::slice::from_ref(pos),
                _ => continue,
            };
            for &pos in positions {
                if let Some(arg) = x.children(call).nth(pos + 1)
                    && !x
                        .children(call)
                        .skip(1)
                        .take(pos + 1)
                        .any(|a| matches!(x.node(a).kind(), Spread | NamedArgument))
                {
                    if matches!(policy, Contract::Handlers(_)) {
                        // A tagged value can select any handler. Include every
                        // explicit branch, and keep spreads or hidden tables open.
                        if x.node(arg).kind() != Record || x.children(arg).next().is_none() {
                            seeds.insert((call, "directUnknown"));
                            continue;
                        }
                        for field in x.children(arg) {
                            if x.node(field).kind() == NamedArgument
                                && let Some(handler) = x.children(field).next()
                            {
                                callbacks.insert((call, handler));
                            } else {
                                seeds.insert((call, "directUnknown"));
                            }
                        }
                    } else if matches!(policy, Contract::Projection(_)) {
                        // Each projected feature is evaluated for a subject.
                        // Unknown projections must remain open.
                        let m = x.nodes.occurrences[arg].0;
                        let site = x.node(arg);
                        let Ok(ebo_modules::Target::Projection(base, names)) =
                            p.resolve_expr(m, site)
                        else {
                            seeds.insert((call, "directUnknown"));
                            continue;
                        };
                        for key in names {
                            if let Ok(ebo_modules::Target::Declaration(id)) =
                                p.member_target(m, site, (*base).clone(), &key)
                                && let Some(&i) = x.ids.get(&p.binding(id).statement)
                                && functions.contains_key(&i)
                            {
                                callbacks.insert((call, i));
                            } else {
                                seeds.insert((call, "directUnknown"));
                            }
                        }
                    } else {
                        callbacks.insert((call, arg));
                    }
                } else {
                    seeds.insert((call, "directUnknown"));
                }
            }
        }
    }
    // Follow nested wrappers and wrappers passed to other callback consumers.
    let mut pending: Vec<_> = calls.iter().chain(&callbacks).copied().collect();
    while let Some((call, head)) = pending.pop() {
        for t in &flow.values[head] {
            if let Some(&arg) = wrappers.get(t)
                && callbacks.insert((call, arg))
            {
                pending.push((call, arg));
            }
        }
    }
    let mut checker = super::super::Checker::new(p);
    for (call, head) in calls.into_iter().chain(callbacks) {
        let name = x.name(call);
        let callback = x.children(call).next() != Some(head);
        // A literal constructor or its direct value binding is a closed
        // target. A parameter that received the same value is still open.
        let closed_wrapper = |id| {
            wrappers.contains_key(&id)
                && x.children(id)
                    .next()
                    .is_some_and(|h| native.contains_key(&h))
        };
        // Only follow immutable aliases and explicit partial applications.
        // A singleton set of observed callers does not close a parameter.
        let closed_stage = |mut id: usize| {
            for _ in 0..size {
                match x.node(id).kind() {
                    Reference if !members[id] => {
                        let Some(t) = target[id] else { return false };
                        if bindings.contains_key(&t) {
                            return true;
                        }
                        if x.node(t).kind() != Definition {
                            return false;
                        }
                        let Some(body) = x.children(t).last() else {
                            return false;
                        };
                        id = body;
                    }
                    Call if flow.values[id].len() == 1
                        && flow.values[id].iter().all(|v| owner.contains_key(v)) =>
                    {
                        let Some(h) = x.children(id).next() else {
                            return false;
                        };
                        id = h;
                    }
                    Call => {
                        let Some(h) = x.children(id).next() else {
                            return false;
                        };
                        if native.get(&h).is_some_and(|(op, _)| op == "require") {
                            let Some(body) = x.children(id).nth(2) else {
                                return false;
                            };
                            id = body;
                        } else if !members[h]
                            && x.node(h).kind() == Reference
                            && let Some(t) = target[h]
                            && bindings.contains_key(&t)
                            && !next_group.contains_key(&t)
                        {
                            let Some(body) = x.children(t).last() else {
                                return false;
                            };
                            id = body;
                        } else {
                            return false;
                        }
                    }
                    Block => {
                        let Some(result) = x.children(id).find(|&i| x.node(i).kind() == ResultExpr)
                        else {
                            return false;
                        };
                        id = result;
                    }
                    Group | ResultExpr => {
                        let Some(child) = x.children(id).next() else {
                            return false;
                        };
                        id = child;
                    }
                    Lambda => return true,
                    _ => return false,
                }
            }
            false
        };
        let direct = closed_stage(head)
            || (callback && functions.contains_key(&head))
            || closed_wrapper(head)
            || (x.node(head).kind() == Reference
                && !members[head]
                && target[head].is_some_and(|t| {
                    x.node(t).kind() == Definition
                        && !functions.contains_key(&t)
                        && x.children(t).last().is_some_and(closed_wrapper)
                }))
            || native.contains_key(&head)
            || x.node(head).kind() == Lambda
            || (target[head].is_some_and(|t| {
                (functions.contains_key(&t) || callable_values.contains_key(&t))
                    && x.node(t).kind() != Lambda
            }) && !members[head]
                && x.node(head).kind() != Lookup);
        let finite = x.node(head).kind() == Reference
            && !members[head]
            && target[head].is_some_and(|t| finite_inputs.contains(&t))
            && !flow.values[head].is_empty();
        if !callback {
            edge(
                rows,
                name,
                "dispatch",
                e(if direct { "Static" } else { "Dynamic" }),
            );
            edge(
                rows,
                name,
                "resolutionTime",
                e(if direct { "LinkTime" } else { "Runtime" }),
            );
            edge(
                rows,
                name,
                "targetStatus",
                e(if direct || finite {
                    "Resolved"
                } else if flow.values[head].is_empty() {
                    "Unknown"
                } else {
                    "OpenSet"
                }),
            );
            if !direct {
                let reason = if finite {
                    "RuntimeValue"
                } else if members[head] || x.node(head).kind() == Lookup {
                    "ComputedMember"
                } else if target[head]
                    .is_some_and(|t| matches!(x.node(t).kind(), Lambda | Parameter | Generator))
                {
                    "CallerSupplied"
                } else {
                    "RuntimeValue"
                };
                edge(rows, name, "dispatchReason", e(reason));
            }
        }
        if (!direct && !finite) || flow.values[head].is_empty() {
            seeds.insert((call, "directUnknown"));
        }
        if proposal[head] {
            edge(rows, name, "operation", label("propose"));
            seeds.insert((call, "directEffect"));
        }
        for &t in &flow.values[head] {
            let to = if let Some((op, iri)) = native.get(&t) {
                let policy = contract(op, single_argument(call));
                if contracts::native(op).is_some() {
                    edge(rows, name, "nativeContract", contracts::identity(op));
                }
                edge(
                    rows,
                    name,
                    "effectContract",
                    label(match policy {
                        Contract::Local => "local",
                        Contract::Deferred => "deferred",
                        Contract::Host => "host",
                        Contract::Callback(_) | Contract::Handlers(_) | Contract::Projection(_) => {
                            "callback"
                        }
                        Contract::Member => "export-dependent",
                        Contract::Match => "source-dependent",
                        Contract::Opaque => "opaque",
                    }),
                );
                match policy {
                    Contract::Host => {
                        edge(rows, name, "operation", label(op));
                        seeds.insert((call, "directEffect"));
                    }
                    Contract::Local => {}
                    Contract::Deferred if !callback => {}
                    Contract::Callback(_) | Contract::Handlers(_) | Contract::Projection(_)
                        if !callback => {}
                    Contract::Member if !callback => {
                        seeds.insert((call, "directUnknown"));
                        edge(rows, name, "effectReason", e("UnknownExport"));
                    }
                    Contract::Match if !callback => {
                        let owner = x.nodes.occurrences[call].0;
                        let arg = x.children(call).nth(1);
                        let sort = arg.map_or(super::super::UNKNOWN, |id| {
                            // The coarse checker has no local environment here.
                            // A shadowed global cannot establish a local graph.
                            if plan.iris.contains_key(x.node(id)) {
                                "IRI"
                            } else if target[id].is_some_and(|t| {
                                matches!(x.node(t).kind(), Lambda | Parameter | Generator)
                            }) {
                                super::super::UNKNOWN
                            } else {
                                checker.kind(owner, x.node(id), &Default::default())
                            }
                        });
                        if !matches!(sort, "Graph" | "Snapshot" | "Module") {
                            edge(rows, name, "operation", label("remoteMatch"));
                            seeds.insert((call, "directEffect"));
                            if sort != "IRI" {
                                seeds.insert((call, "directUnknown"));
                            }
                        }
                    }
                    _ => {
                        seeds.insert((call, "directUnknown"));
                        edge(rows, name, "effectReason", e("OpaqueNative"));
                    }
                }
                iri.clone()
            } else if let Some(kind) = callable_values.get(&t) {
                edge(rows, name, "nativeContract", contracts::identity(kind));
                match contract(kind, false) {
                    Contract::Local => edge(rows, name, "effectContract", label("local")),
                    _ => {
                        seeds.insert((call, "directUnknown"));
                    }
                }
                x.name(t).clone()
            } else if wrappers.contains_key(&t) {
                x.name(t).clone()
            } else {
                let definition = *owner.get(&t).unwrap_or(&t);
                if !next_group.contains_key(&t) {
                    edge(rows, name, "invokes", x.name(definition).clone());
                }
                x.name(definition).clone()
            };
            edge(
                rows,
                name,
                if callback {
                    "mayInvokeCallback"
                } else {
                    "possibleTarget"
                },
                to,
            );
        }
    }
    for (site, predicate) in seeds {
        edge(rows, x.name(site), predicate, x.name(site).clone());
    }
    let rules = contracts::rules();
    let initial = propagate(size, &ids, rows, &rules.unknowns);
    let initial_effects = propagate(size, &ids, rows, &rules.effects);
    let contexts = super::contexts::specialize(
        p,
        x,
        super::contexts::Sources {
            target: &target,
            native: &native,
            functions: &functions,
            bindings: &bindings,
            owner: &owner,
            next_group: &next_group,
            open: &initial.values,
            effects: &initial_effects.values,
            members: &members,
            plan,
        },
        rows,
    );
    let mut ids = ids;
    ids.extend(contexts.iter().enumerate().map(|(i, n)| (n, size + i)));
    let effects = if contexts.is_empty() {
        initial_effects
    } else {
        propagate(ids.len(), &ids, rows, &rules.effects)
    };
    let open = if contexts.is_empty() {
        initial
    } else {
        propagate(ids.len(), &ids, rows, &rules.unknowns)
    };
    for i in summaries.into_iter().chain(size..ids.len()) {
        let name = if i < size {
            x.name(i)
        } else {
            &contexts[i - size]
        };
        for &site in &effects.values[i] {
            edge(rows, name, "mayEffect", x.name(site).clone());
        }
        for &site in &open.values[i] {
            edge(rows, name, "unknownEffectAt", x.name(site).clone());
        }
        edge(
            rows,
            name,
            "effectStatus",
            e(
                match (effects.values[i].is_empty(), open.values[i].is_empty()) {
                    (true, true) => "NoKnownEffect",
                    (false, true) => "Possible",
                    (true, false) => "Unknown",
                    (false, false) => "OpenSet",
                },
            ),
        );
    }
}
