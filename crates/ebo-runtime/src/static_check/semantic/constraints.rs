//! Turn syntax and linker evidence into solver obligations using Ebo's rule
//! engine. Only analyzer-produced IRI facts enter the policy. No graph, code,
//! data or user-provided rule in the program being inspected is evaluated.
use super::{
    HashMap, Index, Kind, Literal, NamedNode, Node, Program, Term, Triple, child, contracts, e,
    edge, label,
};
use crate::{
    logic::{DEFAULT_BUDGET, Derivation, Policy},
    reason::Regime,
    view::{Data, View},
};
use oxrdf::{GraphName, NamedOrBlankNode};
use std::{
    collections::{BTreeMap, HashSet},
    rc::Rc,
};

#[derive(Default)]
pub(in crate::static_check) struct Constraints {
    pub(in crate::static_check) complete: bool,
    pub(in crate::static_check) captures: HashMap<usize, Vec<(usize, Node)>>,
    pub(in crate::static_check) lexical: HashMap<Node, Vec<Node>>,
    pub(in crate::static_check) inputs: HashMap<Node, String>,
    pub(in crate::static_check) iris: HashMap<Node, NamedNode>,
    pub(in crate::static_check) required_iris: HashMap<Node, NamedNode>,
    pub(in crate::static_check) proposals: HashSet<Node>,
    pub(in crate::static_check) binders: HashMap<Node, (usize, Node)>,
    pub(in crate::static_check) called_only: HashSet<Node>,
    pub(in crate::static_check) booleans: HashSet<Node>,
    pub(in crate::static_check) conditions: HashSet<Node>,
    pub(in crate::static_check) index_keys: HashSet<Node>,
    pub(in crate::static_check) source_constraints: HashMap<Node, String>,
    pub(in crate::static_check) subject_keys: HashSet<Node>,
    pub(in crate::static_check) dynamic_keys: HashSet<Node>,
    pub(in crate::static_check) row_sources: HashMap<Node, Node>,
    pub(in crate::static_check) columns: HashMap<Node, std::collections::BTreeSet<String>>,
    pub(in crate::static_check) views: HashMap<Node, Node>,
    pub(in crate::static_check) nested: HashMap<Node, Node>,
    pub(in crate::static_check) endpoint_kinds: HashMap<Node, String>,
    pub(in crate::static_check) type_binders: HashSet<Node>,
    pub(in crate::static_check) type_uses: HashSet<Node>,
    pub(in crate::static_check) sizes: HashMap<Node, Node>,
    pub(in crate::static_check) fields: HashMap<Node, Vec<String>>,
    pub(in crate::static_check) transfers: HashMap<Node, String>,
    pub(in crate::static_check) masked_scores: HashSet<Node>,
    pub(in crate::static_check) copies: HashSet<Node>,
    pub(in crate::static_check) spreads: HashSet<Node>,
    pub(in crate::static_check) disjoint: HashSet<Node>,
}

fn derive(facts: Vec<Triple>, policy: Rc<Policy>) -> Result<Derivation, String> {
    let data = Data::new(
        "semantic constraints".into(),
        ebo_data::Dataset::from_triples(facts),
    );
    let view = View::new(
        data.into(),
        Regime::None,
        GraphName::DefaultGraph,
        Default::default(),
    )
    .map_err(|p| p.message)?;
    Derivation::run(view.into(), policy, DEFAULT_BUDGET)
}

pub(super) fn infer(p: &Program, x: &Index, rows: &mut Vec<Triple>) -> Rc<Constraints> {
    use Kind::{Colon, Lookup, Projection, Record, Reference, Select, Spread, Tuple};
    let mut plan = Constraints::default();
    let by_name: HashMap<_, _> = x
        .nodes
        .occurrences
        .iter()
        .map(|(m, n, name)| (name, (*m, n)))
        .collect();
    for t in rows
        .iter()
        .filter(|t| t.predicate.as_str() == "urn:ebo:syntax:target")
    {
        if let (NamedOrBlankNode::NamedNode(from), Term::NamedNode(to)) = (&t.subject, &t.object)
            && let Some(&(_, use_site)) = by_name.get(from)
            && let Some(&(owner, binder)) = by_name.get(to)
            && matches!(
                binder.kind(),
                Kind::Lambda | Kind::Parameter | Kind::Generator
            )
        {
            plan.binders
                .insert(use_site.clone(), (owner, binder.clone()));
        }
    }
    let mut facts = vec![];
    binding_inputs(p, x, rows, &mut facts, &mut plan);
    rdf_values(p, x, rows, &mut facts, &mut plan);
    let mut policies = HashSet::new();
    let mut sources = vec![];
    let mut callbacks = HashMap::new();
    let mut keys = HashMap::new();
    let members: HashMap<_, _> = rows
        .iter()
        .filter_map(|t| {
            let (NamedOrBlankNode::NamedNode(site), Term::Literal(path)) = (&t.subject, &t.object)
            else {
                return None;
            };
            (t.predicate.as_str() == "urn:ebo:syntax:member")
                .then(|| (site.clone(), path.value().to_owned()))
        })
        .collect();
    for (module, n, site) in &x.nodes.occurrences {
        if n.kind() == Kind::Shape {
            for field in n.children().filter(|v| v.kind() == Kind::ShapeField) {
                let Some(mut term) = field.children().nth(1) else {
                    continue;
                };
                if term.kind() == Kind::Call
                    && term
                        .first_child()
                        .and_then(|f| p.native(*module, &f))
                        .as_deref()
                        == Some("Cardinality")
                    && let Some(arg) = term.children().nth(1)
                {
                    term = arg;
                }
                let field = x.name(x.ids[&field]);
                let value = x.name(x.ids[&term]);
                edge(&mut facts, site, "shapeMember", field.clone());
                edge(&mut facts, field, "fieldRange", value.clone());
                if let Some(kind) = p.native(*module, &term) {
                    let kind = if kind == "Iri" { "IRI" } else { kind.as_str() };
                    edge(
                        &mut facts,
                        value,
                        "domainConstructor",
                        contracts::identity(kind),
                    );
                } else {
                    sources.push(x.ids[&term]);
                }
            }
        }
        if n.kind() == Kind::Parameter
            && let Some(ann) = n.first_child().and_then(|v| v.first_child())
            && let Some(op) = p.native(*module, &ann)
            && matches!(op.as_str(), "Type" | "Int" | "Bool")
        {
            let term = x.name(x.ids[&ann]);
            edge(&mut facts, site, "parameterDomain", term.clone());
            edge(
                &mut facts,
                term,
                "domainConstructor",
                contracts::identity(&op),
            );
        }
        if matches!(n.kind(), Kind::Reference | Kind::Lookup)
            && let Some((_, binder)) = plan.binders.get(n)
        {
            edge(
                &mut facts,
                site,
                "parameterUse",
                x.name(x.ids[binder]).clone(),
            );
        }
        if n.kind() == Kind::Call {
            let mut used = HashSet::new();
            for operand in n.descendants() {
                if let Some((_, binder)) = plan.binders.get(&operand)
                    && matches!(operand.kind(), Kind::Reference | Kind::Lookup)
                    && !n.text_range().contains_range(binder.text_range())
                    && used.insert(binder.clone())
                {
                    edge(&mut facts, site, "freeUse", x.name(x.ids[&operand]).clone());
                }
            }
        }
        if n.kind() == Kind::Guard {
            filter_equality(x, n, &plan, &mut facts);
        }
        if let Some(guard) = match n.kind() {
            Kind::Choice if n.children().count() == 3 => n.first_child(),
            Kind::Call
                if n.children().count() == 4
                    && n.first_child()
                        .and_then(|head| p.native(*module, &head))
                        .as_deref()
                        == Some("if") =>
            {
                n.children().nth(1)
            }
            _ => None,
        } {
            edge(
                &mut facts,
                site,
                "branchGuard",
                x.name(x.ids[&guard]).clone(),
            );
        }
        if n.kind() == Kind::Call
            && let Some(head) = n.first_child()
            && let Some(op) = p.native(*module, &head)
            && contracts::native(&op).is_some_and(|c| c.get("schemaPosition").is_some())
        {
            sources.push(x.ids[n]);
        }
        if n.kind() == Kind::Call
            && let Some(op) = n.first_child().and_then(|head| p.native(*module, &head))
            && let Some(rule) = contracts::native(&op).and_then(|c| c.get("resultPolicy"))
        {
            if let Some(pos) =
                contracts::native(&op).and_then(|c| c.get("pathPosition")?.parse::<usize>().ok())
                && let Some(arg) = n.children().nth(pos + 1)
                && arg.kind() == Kind::Index
                && arg.children().count() == 2
            {
                edge(
                    &mut facts,
                    site,
                    "pathArgument",
                    x.name(x.ids[&arg]).clone(),
                );
            }
            if let Some(key) = contracts::native(&op).and_then(|c| c.get("sizeOption"))
                && let Some(arg) = n
                    .children()
                    .skip(1)
                    .find(|arg| {
                        arg.kind() == Kind::NamedArgument
                            && arg.first_token().is_some_and(|t| t.text() == key)
                    })
                    .and_then(|arg| arg.first_child())
            {
                edge(
                    &mut facts,
                    site,
                    "sizeArgument",
                    x.name(x.ids[&arg]).clone(),
                );
            }
            if let Some(pos) = contracts::native(&op).and_then(|c| c.callback())
                && let Some(arg) = n.children().nth(pos + 1)
                && plan.binders.contains_key(&arg)
                && !n
                    .children()
                    .any(|v| matches!(v.kind(), Kind::NamedArgument | Kind::Spread))
            {
                edge(
                    &mut facts,
                    site,
                    "callbackArgument",
                    x.name(x.ids[&arg]).clone(),
                );
                callbacks.insert(n.clone(), arg);
            }
            if let Some(c) = contracts::native(&op)
                && let Some(pos) = c
                    .get("sizeVectorPosition")
                    .and_then(|p| p.parse::<usize>().ok())
                && c.get("sizeVectorArity")
                    .and_then(|p| p.parse::<usize>().ok())
                    == Some(n.children().count() - 1)
                && let Some(shape) = n.children().nth(pos + 1).filter(|v| v.kind() == Kind::List)
            {
                // References inside calls and indices need not be the
                // dimension themselves (shapeOf(matrix)[0], for example).
                for item in shape.descendants().filter(|v| {
                    v.kind() == Kind::Reference
                        && v.ancestors()
                            .skip(1)
                            .take_while(|a| a != &shape)
                            .all(|a| matches!(a.kind(), Kind::Group | Kind::Binary | Kind::Unary))
                }) {
                    edge(
                        &mut facts,
                        site,
                        "dimensionTerm",
                        x.name(x.ids[&item]).clone(),
                    );
                }
            }
            let native = contracts::identity(&op);
            edge(&mut facts, site, "primitiveCall", native.clone());
            if n.children().count() == 2
                && let Some(arg) = n.last_child()
                && arg.kind() == Kind::Call
            {
                edge(
                    &mut facts,
                    site,
                    "unaryArgument",
                    x.name(x.ids[&arg]).clone(),
                );
            }
            if policies.insert(op) {
                edge(
                    &mut facts,
                    &native,
                    "policyFor",
                    NamedNode::new(format!("urn:ebo:semantic:v1:transfer:{rule}"))
                        .expect("trusted result policy"),
                );
            }
        }
        if n.kind() == Kind::Index && !n.parent().is_some_and(|v| v.kind() == Kind::Annotation) {
            for key in n.children().skip(1) {
                let id = x.name(x.ids[&key]);
                edge(&mut facts, site, "subscript", id.clone());
                if key.kind() == Kind::Literal && key.to_string().parse::<usize>().is_ok() {
                    edge(&mut facts, id, "literalPosition", site.clone());
                }
            }
        }
        if n.kind() == Kind::Index
            && n.parent().is_some_and(|v| v.kind() == Kind::Annotation)
            && n.first_child()
                .and_then(|h| p.native(*module, &h))
                .is_some_and(|v| v.parse::<ebo_binary::DType>().is_ok())
        {
            for dim in n.children().skip(1) {
                for use_site in dim.descendants().filter(|v| v.kind() == Kind::Reference) {
                    edge(
                        &mut facts,
                        site,
                        "dimensionTerm",
                        x.name(x.ids[&use_site]).clone(),
                    );
                }
            }
        }
        let mut position = 0;
        let mut field = |facts: &mut Vec<Triple>, source: &NamedNode, pred: &str, key: &str| {
            let slot = child(site, "key", position);
            edge(rows, &slot, "type", e("FieldKey"));
            edge(rows, &slot, "fieldName", label(key));
            edge(rows, &slot, "position", Literal::from(position as i64));
            edge(facts, source, pred, slot.clone());
            keys.insert(slot, (position, key.to_owned()));
            position += 1;
        };
        match n.kind() {
            Reference | Lookup | Select => {
                let mut children = n.children();
                let path = if n.kind() == Select {
                    children.next();
                    if children.clone().next().is_none() {
                        n.last_token()
                            .and_then(|t| t.text().strip_prefix("::").map(str::to_owned))
                    } else {
                        None
                    }
                } else {
                    members.get(site).cloned()
                };
                if let Some(path) = path {
                    for name in path.split("::").filter(|v| !v.is_empty()) {
                        field(&mut facts, site, "pathField", name);
                    }
                }
                if let Some(key) = children.next() {
                    let id = x.name(x.ids[&key]);
                    edge(&mut facts, site, "keyExpression", id.clone());
                    if let Some(text) = ebo_modules::string(&key).filter(|s| ebo_syntax::is_name(s))
                    {
                        field(&mut facts, id, "constantField", &text);
                    }
                }
            }
            Projection
                if n.children().skip(1).all(|v| {
                    v.first_child().is_none()
                        && !v.children_with_tokens().any(|k| k.kind() == Colon)
                }) =>
            {
                for key in ebo_syntax::labels(n) {
                    field(&mut facts, site, "projectionField", key.text());
                }
            }
            Record | Tuple | Kind::Call => {
                let mut prior = None;
                for part in n.children().filter(|v| v.kind() == Spread) {
                    let id = x.name(x.ids[&part]);
                    if let Some(previous) = prior.replace(id) {
                        edge(&mut facts, previous, "nextSpread", id.clone());
                    }
                    edge(
                        &mut facts,
                        site,
                        "spreadInput",
                        x.name(x.ids[&part]).clone(),
                    );
                }
            }
            _ => {}
        }
    }

    // Walk only the schema-producing slice. Projected, merged or computed
    // patterns have no transparent edge unless their contract provides one.
    let mut visited = HashSet::new();
    while let Some(i) = sources.pop() {
        if !visited.insert(i) {
            continue;
        }
        let (m, n, site) = &x.nodes.occurrences[i];
        let source = match n.kind() {
            Kind::Pattern => {
                for output in n.children().filter(|v| v.kind() == Kind::Output) {
                    edge(
                        &mut facts,
                        site,
                        "patternOutput",
                        x.name(x.ids[&output]).clone(),
                    );
                }
                None
            }
            Kind::Reference if plan.binders.contains_key(n) => None,
            Kind::Call | Kind::Reference => {
                let call = n.kind() == Kind::Call;
                let head = if call {
                    n.first_child().unwrap()
                } else {
                    n.clone()
                };
                if call && let Some(op) = p.native(*m, &head) {
                    contracts::native(&op)
                        .and_then(|c| c.get("schemaPosition"))
                        .and_then(|pos| n.children().nth(1 + pos.parse::<usize>().ok()?))
                        .filter(|_| {
                            let named_keys = contracts::native(&op)
                                .and_then(|c| c.get("resultPolicy"))
                                == Some("explain");
                            !n.children().any(|v| {
                                v.kind() == Kind::Spread
                                    || (!named_keys && v.kind() == Kind::NamedArgument)
                            })
                        })
                } else if let Ok(ebo_modules::Target::Declaration(id)) = p.resolve_expr(*m, &head) {
                    let b = p.binding(id);
                    if (b.kind == ebo_modules::KindOfBinding::Function) == call {
                        b.body()
                    } else {
                        None
                    }
                } else {
                    None
                }
            }
            Kind::Block => n
                .children()
                .find(|v| v.kind() == Kind::ResultExpr)
                .and_then(|v| v.first_child()),
            Kind::Group => n.first_child(),
            _ => None,
        };
        if let Some(target) = source.and_then(|v| x.ids.get(&v).copied()) {
            edge(&mut facts, site, "schemaSource", x.name(target).clone());
            sources.push(target);
        }
    }
    if facts.is_empty() {
        return Rc::new(plan);
    }
    // Reuse existing callee edges without duplicating them in the snapshot.
    let callee = e("callee");
    let mut heads: Vec<_> = rows
        .iter()
        .filter(|t| t.predicate == callee && matches!(&t.object,Term::NamedNode(id) if by_name.get(id).is_some_and(|(_,n)|plan.iris.contains_key(*n) || plan.binders.contains_key(*n))))
        .cloned()
        .collect();
    rows.extend(facts.iter().cloned());
    facts.append(&mut heads);
    let policy =
        Policy::new(contracts::rules().constraints.clone()).expect("trusted constraint policy");
    let run = match derive(facts, policy.into()) {
        Ok(run) => run,
        Err(error) => {
            // Exhaustion cannot turn a computed selector into a known field.
            edge(rows, x.name(0), "deferredCheck", label(&error));
            return Rc::new(plan);
        }
    };
    let ids: HashMap<_, _> = x
        .nodes
        .occurrences
        .iter()
        .map(|(_, n, id)| (id, n))
        .collect();
    let bindings: HashMap<_, _> = x
        .nodes
        .bindings
        .iter()
        .enumerate()
        .map(|(id, node)| (node, id))
        .collect();
    let mut labels = BTreeMap::<_, BTreeMap<_, _>>::new();
    let mut called = HashSet::new();
    let mut conflicting_iris = HashSet::new();
    for ([site, pred, value], firing) in run.rows().zip(run.firings()) {
        if firing.is_none() {
            continue;
        }
        rows.push(Triple::new(
            (*site).clone(),
            (*pred).clone(),
            (*value).clone(),
        ));
        if *pred == e("requiresCapture")
            && let Some(&binding) = bindings.get(&*site)
        {
            let parameter = ids[&*value];
            let owner = x.nodes.occurrences[x.ids[parameter]].0;
            plan.captures
                .entry(binding)
                .or_default()
                .push((owner, parameter.clone()));
        }
        let Some(&node) = ids.get(&*site) else {
            continue;
        };
        match pred.as_str().strip_prefix("urn:ebo:semantic:v1:") {
            Some("maskedScores") => {
                plan.masked_scores.insert(node.clone());
            }
            Some("sourceConstraint") => {
                let op = value
                    .as_str()
                    .strip_prefix("urn:ebo:semantic:v1:native:")
                    .expect("trusted contract");
                plan.source_constraints.insert(node.clone(), op.into());
            }
            Some("lexicalInput") => {
                plan.lexical
                    .entry(node.clone())
                    .or_default()
                    .push(ids[&*value].clone());
            }
            Some("requiredIri") => {
                if !conflicting_iris.contains(node)
                    && plan
                        .required_iris
                        .insert(node.clone(), (*value).clone())
                        .is_some_and(|previous| previous != *value)
                {
                    plan.required_iris.remove(node);
                    conflicting_iris.insert(node.clone());
                }
            }
            Some("proposalOperation") if *value == contracts::identity("propose") => {
                plan.proposals.insert(node.clone());
            }
            Some("valueRule") => {
                let rule = value
                    .as_str()
                    .strip_prefix("urn:ebo:semantic:v1:transfer:")
                    .expect("trusted result policy");
                plan.transfers.insert(node.clone(), rule.into());
            }
            Some("callsParameter") => {
                let binder = ids[&*value];
                if binder.kind() == Kind::Parameter
                    && binder.first_child().is_none()
                    && let Some(head) = callbacks.get(node).cloned().or_else(|| node.first_child())
                    && head.kind() == Kind::Reference
                    && plan.binders.get(&head).is_some_and(|(_, b)| b == binder)
                    && head.first_token().unwrap().text() == binder.first_token().unwrap().text()
                {
                    plan.called_only.insert(binder.clone());
                    called.insert(head);
                }
            }
            Some("bindsCondition") => {
                plan.booleans.insert(node.clone());
            }
            Some("usesCondition") => {
                plan.conditions.insert(node.clone());
            }
            Some("fixedIndex") => {
                plan.index_keys.insert(ids[&*value].clone());
            }
            Some("subjectKey") => {
                plan.subject_keys.insert(node.clone());
            }
            Some("indexParameter" | "guardedIndex") => {
                plan.index_keys.insert(node.clone());
            }
            Some("keyParameter" | "guardedKey") => {
                plan.dynamic_keys.insert(node.clone());
            }
            Some("usesShape") => {
                plan.views.insert(node.clone(), ids[&*value].clone());
            }
            Some("nestedShape") => {
                plan.nested.insert(node.clone(), ids[&*value].clone());
            }
            Some("endpointKind") => {
                if let Some(kind) = value.as_str().strip_prefix("urn:ebo:semantic:v1:native:") {
                    plan.endpoint_kinds.insert(node.clone(), kind.to_owned());
                }
            }
            Some("rowSource") => {
                plan.row_sources.insert(node.clone(), ids[&*value].clone());
            }
            Some("outputColumn") => {
                if let Some(t) = ids[&*value].first_token() {
                    let key = t.text().trim_start_matches('?');
                    plan.columns
                        .entry(node.clone())
                        .or_default()
                        .insert(key.to_owned());
                }
            }
            Some("bindsType") => {
                plan.type_binders.insert(node.clone());
            }
            Some("usesTypeParameter") => {
                plan.type_uses.insert(node.clone());
            }
            Some("usesSizeParameter") => {
                plan.sizes.insert(node.clone(), ids[&*value].clone());
            }
            Some("requiresField") => {
                let (pos, key) = &keys[&*value];
                labels.entry(site).or_default().insert(*pos, key.clone());
            }
            Some("copiesField") => {
                plan.copies.insert(node.clone());
            }
            Some("disjointFromPrefix") => {
                plan.disjoint.insert(node.clone());
            }
            Some("mergeRow") => {
                plan.spreads.insert(ids[&*value].clone());
            }
            _ => {}
        }
    }
    // If a function escapes as a result or carries an explicit arrow
    // contract, it still needs a single usable signature. Specializations
    // describe applications, never a general signature for an escaping value.
    for (use_site, (_, binder)) in &plan.binders {
        if !called.contains(use_site) {
            plan.called_only.remove(binder);
        }
    }
    for (site, names) in labels {
        plan.fields
            .insert(ids[&*site].clone(), names.into_values().collect());
    }
    for binders in plan.lexical.values_mut() {
        binders.sort_by_key(|n| x.ids[n]);
    }
    for captures in plan.captures.values_mut() {
        captures.sort_by_key(|(_, n)| x.ids[n]);
    }
    plan.complete = true;
    Rc::new(plan)
}

// Limit a comprehension filter to the emitted expression and to simple
// paths rooted at a generator. Rule premises check lexical identity, so
// repeated names under a nested binder are independent.
fn filter_equality(x: &Index, guard: &Node, plan: &Constraints, facts: &mut Vec<Triple>) {
    let Some(test) = guard.first_child() else {
        return;
    };
    if test.kind() != Kind::Binary || super::super::operator(&test).text() != "==" {
        return;
    }
    let Some(output) = guard.parent().and_then(|n| n.first_child()) else {
        return;
    };
    let Some((left, right)) = test.first_child().zip(test.children().nth(1)) else {
        return;
    };
    let (path, value) = if plan.iris.contains_key(&left) {
        (right, left)
    } else {
        (left, right)
    };
    if path.kind() != Kind::Reference
        || !plan.iris.contains_key(&value)
        || !plan
            .binders
            .get(&path)
            .is_some_and(|(_, n)| n.kind() == Kind::Generator)
    {
        return;
    }
    let tested = x.name(x.ids[&path]);
    edge(facts, tested, "equalInGuard", x.name(x.ids[&value]).clone());
    for use_site in output.descendants().filter(|v| {
        v.kind() == Kind::Reference
            && v.first_token()
                .zip(path.first_token())
                .is_some_and(|(a, b)| a.text() == b.text())
    }) {
        edge(
            facts,
            x.name(x.ids[&use_site]),
            "guardedUse",
            tested.clone(),
        );
    }
}

// The linker records lexical operands separately from fixed syntax IRIs.
// Runtime reference resolution also admits local RDF declarations and
// implicit default-vocabulary values. Never turn an unbound explicit name
// or a parameter into an IRI. Legacy bare calls try a built-in first.
fn rdf_values(
    p: &Program,
    x: &Index,
    rows: &[Triple],
    facts: &mut Vec<Triple>,
    plan: &mut Constraints,
) {
    let fixed: HashMap<_, _> = rows
        .iter()
        .filter_map(|t| {
            let (NamedOrBlankNode::NamedNode(site), Term::NamedNode(iri)) = (&t.subject, &t.object)
            else {
                return None;
            };
            (t.predicate.as_str() == "urn:ebo:syntax:iri").then_some((site, iri))
        })
        .collect();
    for (m, n, site) in &x.nodes.occurrences {
        if n.kind() != Kind::Reference
            || plan.inputs.contains_key(n)
            || plan.binders.contains_key(n)
        {
            continue;
        }
        let Some(token) = n.first_token() else {
            continue;
        };
        let name = token.text();
        let module = p.module(*m);
        if !module.explicit()
            && token.kind() == Kind::Name
            && n.parent()
                .is_some_and(|v| v.kind() == Kind::Call && v.first_child().as_ref() == Some(n))
        {
            continue;
        }
        let iri = if let Some(iri) = fixed.get(site) {
            (*iri).clone()
        } else if token.kind() == Kind::Name
            && matches!(p.resolve_expr(*m, n), Ok(ebo_modules::Target::Dynamic))
            && matches!(p.lexical(*m, name, n), Ok(None))
            && !module.locals.contains_key(name)
            && !module.opens.contains_key(name)
        {
            if let Some(iri) = module.vocabulary_alias(name) {
                NamedNode::new_unchecked(iri.as_str())
            } else if module.declared_default
                && (!module.explicit()
                    || module
                        .declarations(name)
                        .any(|id| p.binding(id).kind == ebo_modules::KindOfBinding::Rdf))
                && let Ok(term) = module.vocabularies.resolve(n)
            {
                NamedNode::new_unchecked(term.value.as_str())
            } else {
                continue;
            }
        } else {
            continue;
        };
        plan.iris.insert(n.clone(), iri.clone());
        edge(facts, site, "valueIri", iri);
    }
}

// Recognize only the model runner's explicitly reserved root names. Keep
// ordinary declarations, lexical shadows, module vocabularies and RDF terms
// in their own scopes. A supplied value has no assumed schema or dtype.
fn binding_inputs(
    p: &Program,
    x: &Index,
    rows: &mut Vec<Triple>,
    facts: &mut Vec<Triple>,
    plan: &mut Constraints,
) {
    let bound: HashSet<_> = rows
        .iter()
        .filter_map(|t| {
            if matches!(
                t.predicate.as_str(),
                "urn:ebo:syntax:target" | "urn:ebo:syntax:iri"
            ) && let NamedOrBlankNode::NamedNode(subject) = &t.subject
            {
                Some(subject.clone())
            } else {
                None
            }
        })
        .collect();
    let mut names = BTreeMap::new();
    let owners: HashMap<_, _> = p
        .bindings()
        .filter(|(_, b)| b.body().is_some())
        .map(|(id, b)| (&b.statement, &x.nodes.bindings[id]))
        .collect();
    let mut captured = false;
    // Visit references in source order. A hash table iteration here would
    // change both the order of the premises and the proofs they produce.
    for (m, n, site) in &x.nodes.occurrences {
        // Only parameters outside a nested declaration are free there.
        if let Some((_, parameter)) = plan.binders.get(n)
            && parameter.kind() == Kind::Parameter
            && let Some(statement) = n.ancestors().find(|v| owners.contains_key(v))
            && !statement
                .text_range()
                .contains_range(parameter.text_range())
        {
            edge(facts, owners[&statement], "captureUse", site.clone());
            captured = true;
        }
        if !matches!(n.kind(), Kind::Reference | Kind::Lookup) || bound.contains(site) {
            continue;
        }
        let Some(token) = n.first_token() else {
            continue;
        };
        let text = token.text().trim_start_matches('$');
        let key = ebo_syntax::first_part(text);
        if !ebo_modules::supplied(key)
            || p.module(*m).vocabulary(key).is_some()
            || !matches!(p.lexical(*m, key, n), Ok(None))
        {
            continue;
        }
        let index = names.len();
        let input = names.entry(key.to_owned()).or_insert_with(|| {
            let input = child(x.name(0), "input", index);
            edge(rows, &input, "type", e("ExternalInput"));
            edge(rows, &input, "inputName", label(key));
            input
        });
        plan.inputs.insert(n.clone(), key.into());
        edge(facts, site, "readsInput", input.clone());
        if let Some(b) = n.ancestors().find_map(|outer| owners.get(&outer)) {
            edge(facts, b, "inputAccess", site.clone());
        }
        let field = text
            .split("::")
            .nth(1)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .or_else(|| n.first_child().and_then(|v| ebo_modules::string(&v)));
        if let Some(field) = field {
            let slot = child(site, "inputKey", 0);
            edge(rows, &slot, "type", e("FieldKey"));
            edge(rows, &slot, "fieldName", label(&field));
            edge(facts, site, "inputKey", slot);
        }
    }
    if names.is_empty() && !captured {
        return;
    }
    if captured {
        let declarations: HashMap<_, _> = p
            .bindings()
            .filter(|(_, b)| b.body().is_some())
            .map(|(_, b)| (&b.statement, b))
            .collect();
        for (id, binding) in p.bindings().filter(|(_, b)| b.body().is_some()) {
            let owner = &x.nodes.bindings[id];
            for outer in binding
                .statement
                .ancestors()
                .skip(1)
                .filter_map(|n| declarations.get(&n))
            {
                for parameter in outer.parameters() {
                    if let Some(site) = parameter.parent().and_then(|n| x.ids.get(&n)) {
                        edge(facts, owner, "enclosingParameter", x.name(*site).clone());
                    }
                }
            }
        }
    }
    let definitions: HashMap<_, _> = owners
        .iter()
        .filter_map(|(statement, b)| Some((x.name(*x.ids.get(*statement)?), *b)))
        .collect();
    let nodes: HashMap<_, _> = x
        .nodes
        .occurrences
        .iter()
        .map(|(_, n, site)| (site, n))
        .collect();
    let mut uses = HashSet::new();
    for t in rows
        .iter()
        .filter(|v| v.predicate.as_str() == "urn:ebo:syntax:target")
    {
        if let (NamedOrBlankNode::NamedNode(site), Term::NamedNode(definition)) =
            (&t.subject, &t.object)
            && let Some(dep) = definitions.get(definition)
            && let Some(owner) = nodes
                .get(site)
                .and_then(|v| v.ancestors().find_map(|n| owners.get(&n)))
            && dep != owner
            && uses.insert((owner, dep))
        {
            edge(facts, owner, "usesBinding", (*dep).clone());
        }
    }
}

// Run after context specialization. A fresh proof never inherits the
// generic declaration's unresolved effects or a sibling caller's binding.
pub(super) fn effect_bindings(x: &Index, rows: &mut Vec<Triple>) {
    let calls = e("callsParameter");
    if !rows.iter().any(|t| t.predicate == calls) {
        return;
    }
    let rules = &contracts::rules().effect_bindings;
    let predicates = rules
        .iter()
        .flat_map(|clause| clause.body().iter())
        .map(|[_, p, _]| {
            let crate::logic::Part::Name(name) = p else {
                panic!("expected fixed effect premise")
            };
            &**name
        })
        .collect::<HashSet<_>>();
    let facts = rows
        .iter()
        .filter(|t| predicates.contains(&t.predicate))
        .cloned()
        .collect();
    let policy = Policy::new(rules.clone()).expect("trusted effect bindings");
    match derive(facts, policy.into()) {
        Ok(proof) => {
            for ([s, p, o], firing) in proof.rows().zip(proof.firings()) {
                if firing.is_some() {
                    rows.push(Triple::new((*s).clone(), (*p).clone(), (*o).clone()));
                }
            }
        }
        Err(error) => edge(rows, x.name(0), "deferredCheck", label(&error)),
    }
}
