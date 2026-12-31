//! Static evidence over linked occurrences. No evaluation or host access.
mod constraints;
mod contexts;
pub(super) mod contracts;
mod flow;
use super::{Analysis, analyze, schemes};
pub(super) use constraints::Constraints;
use ebo_modules::{Program, SemanticIndex, Site};
use ebo_syntax::{Kind, Node};
use oxrdf::{Literal, NamedNode, Term, Triple};
use std::collections::{HashMap, HashSet};

fn e(local: &str) -> NamedNode {
    NamedNode::new_unchecked(format!("urn:ebo:semantic:v1:{local}"))
}
fn child(s: &NamedNode, tag: &str, i: usize) -> NamedNode {
    NamedNode::new_unchecked(format!("{}:{tag}:{i}", s.as_str()))
}
fn edge(rows: &mut Vec<Triple>, s: &NamedNode, p: &str, o: impl Into<Term>) {
    let pred = if p == "type" {
        oxrdf::vocab::rdf::TYPE.into_owned()
    } else {
        e(p)
    };
    rows.push(Triple::new(s.clone(), pred, o));
}
fn label(s: &str) -> Literal {
    Literal::new_simple_literal(s)
}
struct Index<'a> {
    nodes: &'a SemanticIndex,
    ids: HashMap<Node, usize>,
}
impl Index<'_> {
    fn name(&self, i: usize) -> &NamedNode {
        &self.nodes.occurrences[i].2
    }
    fn node(&self, i: usize) -> &Node {
        &self.nodes.occurrences[i].1
    }
    fn children(&self, i: usize) -> impl Iterator<Item = usize> + '_ {
        self.node(i).children().map(|n| self.ids[&n])
    }
}

/// A complete static snapshot. Dynamic questions remain explicit in the graph.
pub fn semantic_graph(p: &Program) -> Vec<Triple> {
    snapshot(p).0
}

pub(crate) fn snapshot(p: &Program) -> (Vec<Triple>, SemanticIndex) {
    let analysis = analyze(p);
    let (mut rows, nodes) = p.indexed_semantics(analysis.kinds());
    let index = Index {
        nodes: &nodes,
        ids: nodes
            .occurrences
            .iter()
            .enumerate()
            .map(|(i, (_, n, _))| (n.clone(), i))
            .collect(),
    };
    let plan = constraints::infer(p, &index, &mut rows);
    let callable_values = types(p, &index, &analysis, &mut rows, &plan);
    flow::describe(p, &index, &mut rows, &callable_values, &plan);
    constraints::effect_bindings(&index, &mut rows);
    (rows, nodes)
}

fn describe_shape(
    rows: &mut Vec<Triple>,
    x: &Index,
    shape: NamedNode,
    dimensions: Option<Vec<schemes::Extent>>,
) {
    edge(rows, &shape, "type", e("TensorShape"));
    let mut status = "Unknown";
    if let Some(dims) = dimensions {
        status = if dims.iter().any(|v| v.partial) {
            "Partial"
        } else if dims.iter().any(|v| v.size.is_none()) {
            "Symbolic"
        } else {
            "Resolved"
        };
        edge(rows, &shape, "rank", Literal::from(dims.len() as i64));
        for (pos, dim) in dims.into_iter().enumerate() {
            let slot = child(&shape, "dimension", pos);
            edge(rows, &shape, "dimension", slot.clone());
            edge(rows, &slot, "type", e("Dimension"));
            edge(rows, &slot, "position", Literal::from(pos as i64));
            if let Some(size) = dim.size {
                edge(
                    rows,
                    &slot,
                    "size",
                    Literal::new_typed_literal(size.to_string(), oxrdf::vocab::xsd::INTEGER),
                );
            }
            for (pred, site) in dim
                .parameters
                .into_iter()
                .map(|p| ("sizeParameter", p))
                .chain(dim.expression.map(|v| ("sizeExpression", v)))
                .chain(dim.axis.map(|v| ("axisSource", v)))
                .chain(dim.last_of.map(|v| ("lastAxisOf", v)))
            {
                if let Some(&id) = x.ids.get(&site) {
                    edge(rows, &slot, pred, x.name(id).clone());
                }
            }
        }
    }
    edge(rows, &shape, "shapeStatus", e(status));
}

fn types(
    p: &Program,
    x: &Index,
    analysis: &Analysis,
    rows: &mut Vec<Triple>,
    plan: &std::rc::Rc<Constraints>,
) -> HashMap<usize, String> {
    let mut callable_values = HashMap::new();
    let checker = super::Checker::new(p);

    let sorts: HashMap<_, _> = analysis.kinds().collect();
    let mut inferred = HashSet::new();
    let mut sites = HashMap::new();
    for (id, b) in p.bindings() {
        if b.body().is_none() {
            continue;
        }
        let binding = &x.nodes.bindings[id];
        let type_id = |i| child(binding, "type", i);
        let signature = match schemes::solve_with_trace(p, id, Some(plan.clone())) {
            Err(reason) => {
                let framed = schemes::solve_captured(p, id, plan.clone());
                if let Some(signature) = framed.as_ref().filter(|s| !s.closed()) {
                    edge(
                        rows,
                        binding,
                        "conditionalScheme",
                        type_id(signature.root()),
                    );
                    if let Ok(text) = signature.render() {
                        edge(rows, binding, "conditionalSignature", label(&text));
                    }
                    emit_solution(x, rows, &mut inferred, binding, signature);
                }
                if let Some(sig) = framed.filter(|s| s.closed()) {
                    sig
                } else {
                    edge(rows, binding, "typeStatus", e("Unknown"));
                    edge(rows, binding, "typeReason", label(&reason));
                    partial_type(
                        rows,
                        x,
                        binding,
                        b,
                        &checker.parameters(id),
                        sorts.get(&id).copied(),
                    );
                    continue;
                }
            }
            Ok(sig) => sig,
        };
        if let Some((kind, _)) = signature.structure(signature.root())
            && contracts::native(kind).is_some_and(|c| c.get("applicationInput").is_some())
            && let Some(&site) = x.ids.get(&b.statement)
        {
            callable_values.insert(site, kind.into());
        }
        edge(rows, binding, "typeStatus", e("Inferred"));
        edge(rows, binding, "scheme", type_id(signature.root()));
        if let Ok(display) = signature.render() {
            edge(rows, binding, "signatureText", label(&display));
        }
        emit_solution(x, rows, &mut inferred, binding, &signature);
    }
    for (i, (module, n, name)) in x.nodes.occurrences.iter().enumerate() {
        sites.insert(
            Site {
                module: *module,
                range: n.text_range(),
            },
            i,
        );
        if n.kind() == Kind::Annotation
            && let Some(parent) = n.parent()
        {
            edge(
                rows,
                x.name(x.ids[&parent]),
                "declaredConstraint",
                name.clone(),
            );
        }
        if plan.complete
            && n.kind() == Kind::Call
            && !inferred.contains(&i)
            && let Ok(signature) = schemes::solve_call(p, *module, n, plan.clone())
        {
            let result = child(name, "type", signature.root());
            edge(rows, name, "localResult", result.clone());
            edge(rows, name, "inferredType", result);
            emit_solution(x, rows, &mut inferred, name, &signature);
            inferred.insert(i);
        }
        if inferred.contains(&i) {
            edge(rows, name, "typeStatus", e("Inferred"));
        } else if matches!(
            n.kind(),
            Kind::Parameter
                | Kind::Call
                | Kind::Reference
                | Kind::Lambda
                | Kind::Lookup
                | Kind::Select
                | Kind::Binary
                | Kind::Unary
                | Kind::Choice
                | Kind::Index
                | Kind::Tuple
                | Kind::Record
                | Kind::Block
                | Kind::Group
                | Kind::List
                | Kind::Literal
                | Kind::Graph
                | Kind::Pattern
                | Kind::Quotation
                | Kind::Triple
                | Kind::Shape
                | Kind::TargetShape
                | Kind::Projection
                | Kind::Structure
                | Kind::ResultExpr
                | Kind::Generator
        ) {
            if n.kind() == Kind::Literal && super::literal(n) != super::UNKNOWN {
                edge(rows, name, "literalType", label(super::literal(n)));
                edge(rows, name, "typeStatus", e("LiteralKind"));
            } else {
                edge(rows, name, "typeStatus", e("Unknown"));
                edge(rows, name, "typeReason", label("no static expression type"));
            }
        }
    }
    for (site, message) in &analysis.deferred {
        if let Some(&i) = sites.get(site) {
            edge(rows, x.name(i), "deferredCheck", label(message));
        }
    }
    for (site, problem) in &analysis.diagnostics {
        if let Some(&i) = sites.get(site) {
            edge(rows, x.name(i), "typeDiagnostic", label(&problem.message));
        }
    }
    for h in &analysis.host_calls {
        if let Some(&i) = sites.get(&h.site) {
            edge(rows, x.name(i), "requirement", label(h.requirement()));
        }
    }
    callable_values
}

fn emit_solution(
    x: &Index,
    rows: &mut Vec<Triple>,
    inferred: &mut HashSet<usize>,
    subject: &NamedNode,
    signature: &schemes::Signature,
) {
    let type_id = |i| child(subject, "type", i);
    for op in signature.contracts() {
        edge(rows, subject, "nativeResultContract", label(op));
        edge(rows, subject, "nativeContract", contracts::identity(op));
    }
    for reason in signature.residuals() {
        edge(rows, subject, "deferredCheck", label(reason));
    }
    for (pos, check) in signature.obligations().enumerate() {
        let node = child(subject, "check", pos);
        edge(rows, subject, "sizeConstraint", node.clone());
        edge(rows, &node, "type", e("SizeConstraint"));
        edge(rows, &node, "relation", e(check.relation));
        edge(
            rows,
            &node,
            "constraintStatus",
            e(if check.resolved {
                "Resolved"
            } else {
                "Unknown"
            }),
        );
        for (role, dims) in [("leftShape", check.left), ("rightShape", check.right)] {
            let shape = child(&node, role, 0);
            edge(rows, &node, role, shape.clone());
            describe_shape(rows, x, shape, Some(dims));
        }
    }
    let mut todo = vec![signature.root()];
    for (id, ty) in signature.selection_requirements() {
        edge(rows, subject, "selectionConstraint", type_id(id));
        edge(rows, &type_id(id), "requiredType", type_id(ty));
        todo.extend([id, ty]);
    }
    for (id, site) in signature.iteration_selections() {
        edge(rows, subject, "selectionConstraint", type_id(id));
        edge(
            rows,
            &type_id(id),
            "iterationSource",
            x.name(x.ids[site]).clone(),
        );
        todo.push(id);
    }
    for id in signature.operators() {
        edge(rows, subject, "operatorConstraint", type_id(id));
        todo.push(id);
    }
    for (pos, (binder, ty)) in signature.inputs().enumerate() {
        let slot = child(subject, "input", pos);
        edge(rows, subject, "inputConstraint", slot.clone());
        edge(rows, &slot, "type", e("TypeSlot"));
        edge(rows, &slot, "assumedBinder", x.name(x.ids[binder]).clone());
        edge(rows, &slot, "slotType", type_id(ty));
        todo.push(ty);
    }
    let mut seen = HashSet::new();
    for (pos, case) in signature.draws().enumerate() {
        let draw = child(subject, "draw", pos);
        edge(rows, subject, "drawCase", draw.clone());
        edge(rows, &draw, "type", e("DrawCase"));
        if let Some(parent) = case.parent {
            edge(rows, &draw, "parentDraw", child(subject, "draw", parent));
        }
        edge(
            rows,
            &draw,
            "expectationSite",
            x.name(x.ids[&case.site]).clone(),
        );
        edge(
            rows,
            &draw,
            "drawSource",
            x.name(x.ids[&case.source]).clone(),
        );
        edge(rows, &draw, "drawType", type_id(case.input));
        edge(rows, &draw, "callbackResult", type_id(case.output));
        todo.extend([case.input, case.output]);
    }
    for (node, t) in signature.type_arguments() {
        if let Some(&i) = x.ids.get(node) {
            edge(rows, x.name(i), "typeArgument", type_id(t));
            todo.push(t);
        }
    }
    for (node, t) in signature.occurrences() {
        if let Some(&i) = x.ids.get(node) {
            edge(rows, x.name(i), "inferredType", type_id(t));
            inferred.insert(i);
            todo.push(t);
        }
    }
    while let Some(t) = todo.pop() {
        if !seen.insert(t) {
            continue;
        }
        let ty = type_id(t);
        let Some((name, args)) = signature.structure(t) else {
            if let Some(bound) = signature.bound(t) {
                for op in &bound.policies {
                    edge(rows, &ty, "constrainedBy", contracts::identity(op));
                }
                for kind in &bound.allowed {
                    edge(rows, &ty, "allowedKind", label(kind));
                }
            }
            if let Some(lacks) = signature.row_lacks(t) {
                edge(rows, &ty, "type", e("RowVariable"));
                for field in lacks {
                    edge(rows, &ty, "lacksField", label(field));
                }
            } else if signature.dtype_var(t) {
                edge(rows, &ty, "type", e("DTypeVariable"));
            } else {
                edge(rows, &ty, "type", e("TypeVariable"));
            }
            edge(rows, subject, "typeVariable", ty);
            continue;
        };
        if let Some(slots) = signature.map_slots(t) {
            edge(rows, &ty, "type", e("FiniteMapType"));
            for (pos, (site, key, value)) in slots.enumerate() {
                let slot = child(&ty, "map", pos);
                edge(rows, &ty, "mapSlot", slot.clone());
                edge(rows, &slot, "type", e("TypeSlot"));
                edge(rows, &slot, "position", Literal::from(pos as i64));
                edge(rows, &slot, "slotKeySource", x.name(x.ids[site]).clone());
                edge(rows, &slot, "slotKeyType", type_id(key));
                edge(rows, &slot, "slotType", type_id(value));
                todo.extend([key, value]);
            }
        }
        if let Some(site) = signature.axis(t) {
            edge(rows, &ty, "keyedBy", x.name(x.ids[site]).clone());
        }
        if let Some(source) = signature.frame_source(name) {
            edge(rows, &ty, "type", e("FrameElementType"));
            edge(rows, &ty, "headerSource", x.name(x.ids[source]).clone());
            for &arg in &args {
                edge(rows, &ty, "possibleType", type_id(arg));
            }
            todo.extend(args);
            continue;
        }
        if let Some(site) = signature.reduction_site(t) {
            edge(rows, &ty, "type", e("EmptyCaseType"));
            edge(rows, &ty, "collectionSource", x.name(x.ids[site]).clone());
            edge(rows, &ty, "emptyResult", type_id(args[0]));
            edge(rows, &ty, "nonemptyResult", type_id(args[1]));
            todo.extend(args);
            continue;
        }
        if let Some(site) = signature.explanation_site(t) {
            edge(rows, &ty, "type", e("KeyCoverageType"));
            edge(rows, &ty, "coverageTest", x.name(x.ids[site]).clone());
            edge(rows, &ty, "completeResult", type_id(args[0]));
            edge(rows, &ty, "partialResult", type_id(args[1]));
            todo.extend(args);
            continue;
        }
        if let Some(site) = signature.row_source(name) {
            edge(rows, &ty, "type", e("RowFieldsType"));
            edge(rows, &ty, "columnsOf", x.name(x.ids[site]).clone());
            edge(rows, &ty, "rowsType", type_id(args[0]));
            todo.extend(args);
            continue;
        }
        if name.starts_with("iteration:") {
            edge(rows, &ty, "type", e("IndexedType"));
            edge(rows, &ty, "receiverType", type_id(args[0]));
            edge(rows, &ty, "selectorType", type_id(args[1]));
            todo.extend(args);
            continue;
        }
        if let Some((param, member)) = signature.selection_parameter(name) {
            edge(
                rows,
                &ty,
                "type",
                e(if member { "MemberType" } else { "IndexedType" }),
            );
            edge(rows, &ty, "receiverType", type_id(args[0]));
            edge(rows, &ty, "selectorType", type_id(args[1]));
            edge(rows, &ty, "selectorParameter", x.name(x.ids[param]).clone());
            todo.extend(args);
            continue;
        }
        if let Some(index) = name.strip_prefix("at:") {
            edge(rows, &ty, "type", e("IndexedType"));
            edge(rows, &ty, "receiverType", type_id(args[0]));
            edge(
                rows,
                &ty,
                "constantIndex",
                Literal::new_typed_literal(index, oxrdf::vocab::xsd::INTEGER),
            );
            todo.extend(args);
            continue;
        }
        if let Some(rule) = name.strip_prefix("operator:") {
            edge(rows, &ty, "type", e("OperatorType"));
            edge(rows, &ty, "operatorRule", contracts::identity(rule));
            edge(rows, &ty, "leftOperandType", type_id(args[0]));
            edge(rows, &ty, "rightOperandType", type_id(args[1]));
            for case in signature.cases(t) {
                edge(rows, &ty, "applicableCase", contracts::identity(case));
            }
            todo.extend(args);
            continue;
        }
        if let Some(test) = name.strip_prefix("byKind:") {
            edge(rows, &ty, "type", e("KindCaseType"));
            edge(rows, &ty, "kindInput", type_id(args[0]));
            edge(rows, &ty, "testedKind", label(test));
            edge(rows, &ty, "trueType", type_id(args[1]));
            edge(rows, &ty, "falseType", type_id(args[2]));
            todo.extend(args);
            continue;
        }
        if let Some(param) = signature.case_parameter(name) {
            edge(rows, &ty, "type", e("ConditionalType"));
            edge(
                rows,
                &ty,
                "conditionParameter",
                x.name(x.ids[param]).clone(),
            );
            edge(rows, &ty, "trueType", type_id(args[0]));
            edge(rows, &ty, "falseType", type_id(args[1]));
            todo.extend(args);
            continue;
        }
        if let Some(site) = signature.mapped_from(t) {
            edge(rows, &ty, "mappedFrom", x.name(x.ids[site]).clone());
        }
        if let Some(site) = signature.path_shape(t) {
            edge(rows, &ty, "pathShape", x.name(x.ids[site]).clone());
        }
        if name == "Path"
            && let [endpoint] = args.as_slice()
        {
            edge(rows, &ty, "endpointType", type_id(*endpoint));
        }
        if let Some(tree) = signature.parameter_tree(t) {
            edge(rows, &ty, "parameterTree", type_id(tree));
            todo.push(tree);
        }
        if let Some(layout) = signature.compute_type(t) {
            edge(rows, &ty, "computeType", type_id(layout));
            todo.push(layout);
        }
        if name == "Callback" {
            edge(rows, &ty, "type", e("CallbackType"));
            for &id in &args {
                edge(rows, &ty, "callSignature", type_id(id));
                if let Some(site) = signature.instantiated_at(id) {
                    edge(
                        rows,
                        &type_id(id),
                        "instantiatedAt",
                        x.name(x.ids[site]).clone(),
                    );
                }
            }
            todo.extend(args);
            continue;
        }
        if name == "RowUnion" {
            edge(rows, &ty, "type", e("RowUnion"));
            edge(rows, &ty, "leftRow", type_id(args[0]));
            edge(rows, &ty, "rightRow", type_id(args[1]));
            todo.extend(args);
            continue;
        }
        if name == "IfSettled" {
            edge(rows, &ty, "type", e("ObservationType"));
            edge(rows, &ty, "settledType", type_id(args[0]));
            edge(rows, &ty, "pendingType", type_id(args[1]));
            todo.extend(args);
            continue;
        }
        let fields = name
            .strip_prefix("record:")
            .or_else(|| name.strip_prefix("row:"));
        let function = name == "fn";
        edge(
            rows,
            &ty,
            "type",
            e(if name == "FixedList" {
                "FixedListType"
            } else if function {
                "FunctionType"
            } else if fields.is_some() {
                "RecordType"
            } else {
                "TypeConstructor"
            }),
        );
        edge(
            rows,
            &ty,
            "constructor",
            label(if fields.is_some() { "Record" } else { name }),
        );
        if matches!(name, "DenseTensor" | "FeatureCells" | "FeatureTable") {
            let shape = child(&ty, "shape", 0);
            edge(rows, &ty, "typeShape", shape.clone());
            describe_shape(rows, x, shape, signature.shape(t));
        }
        for (pos, item) in signature.positions(t).enumerate() {
            let slot = child(&ty, "index", pos);
            edge(rows, &ty, "indexedSlot", slot.clone());
            edge(rows, &slot, "type", e("TypeSlot"));
            edge(rows, &slot, "position", Literal::from(pos as i64));
            edge(rows, &slot, "slotType", type_id(item));
            todo.push(item);
        }
        let mut labels = fields.unwrap_or("").split(',');
        for (pos, &arg) in args.iter().enumerate() {
            todo.push(arg);
            if name == "Type" && args.len() == 1 {
                edge(rows, &ty, "denotesType", type_id(arg));
                continue;
            }
            if name.starts_with("row:") && pos + 1 == args.len() {
                edge(rows, &ty, "rowTail", type_id(arg));
                continue;
            }
            if function && pos + 1 == args.len() {
                edge(rows, &ty, "resultType", type_id(arg));
                continue;
            }
            let slot = child(&ty, "slot", pos);
            edge(rows, &ty, "typeSlot", slot.clone());
            edge(rows, &slot, "position", Literal::from(pos as i64));
            edge(rows, &slot, "slotType", type_id(arg));
            if fields.is_some()
                && let Some(key) = labels.next()
            {
                edge(rows, &slot, "fieldName", label(key));
            }
        }
    }
}

// A failed unification does not erase arity or written contracts. Each gap
// gets a separate identity: two unknowns need not denote the same type.
fn partial_type(
    rows: &mut Vec<Triple>,
    x: &Index,
    binding: &NamedNode,
    b: &ebo_modules::Binding,
    params: &super::Params,
    sort: Option<&str>,
) {
    let mut result = child(binding, "result", 0);
    evidence(rows, x, &result, sort, b.annotation());
    if let Some(body) = b.body()
        && let Some(&i) = x.ids.get(&body)
    {
        edge(rows, &result, "origin", x.name(i).clone());
    }
    let groups: Vec<_> = b
        .statement
        .children()
        .filter(|n| n.kind() == Kind::Parameters)
        .collect();
    for (j, group) in groups.iter().enumerate().rev() {
        let function = child(binding, "group", j);
        edge(rows, &function, "type", e("FunctionType"));
        edge(rows, &function, "resultType", result);
        for (pos, param) in group.children().enumerate() {
            let slot = child(&function, "slot", pos);
            let arg = child(&function, "input", pos);
            edge(rows, &function, "typeSlot", slot.clone());
            edge(rows, &slot, "position", Literal::from(pos as i64));
            edge(rows, &slot, "slotType", arg.clone());
            if let Some(&i) = x.ids.get(&param) {
                edge(rows, &arg, "origin", x.name(i).clone());
            }
            let kind = param
                .first_token()
                .and_then(|token| params.get(token.text()).copied());
            evidence(rows, x, &arg, kind, param.first_child());
        }
        result = function;
    }
    edge(rows, binding, "partialType", result);
}

fn evidence(
    rows: &mut Vec<Triple>,
    x: &Index,
    ty: &NamedNode,
    sort: Option<&str>,
    contract: Option<Node>,
) {
    if let Some(kind) = sort.filter(|s| *s != super::UNKNOWN) {
        edge(rows, ty, "type", e("CoarseType"));
        edge(rows, ty, "constructor", label(kind));
    } else {
        edge(rows, ty, "type", e("UnknownType"));
    }
    if let Some(n) = contract
        && let Some(&i) = x.ids.get(&n)
    {
        edge(rows, ty, "declaredConstraint", x.name(i).clone());
    }
}
