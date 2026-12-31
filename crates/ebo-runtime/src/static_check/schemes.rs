//! Rank-one inference over the pure expression fragment. Each reference to
//! a closed definition gets fresh variables. Lambda parameters stay monomorphic.
mod choices;
mod collections;
mod dependent;
mod derivatives;
mod domains;
mod explanations;
mod features;
mod keyed;
mod linked;
mod maps;
mod observations;
mod operators;
mod records;
mod shapes;
use super::semantic::Constraints;
use super::{Sort, UNKNOWN, accepts_other, arithmetic, constant_guard, literal, operator};
use ebo_modules::{BindingId, Program, Target};
use ebo_syntax::{Kind, Node};
pub(super) use shapes::Extent;
use std::{collections::BTreeMap, rc::Rc};

type Result<T> = std::result::Result<T, String>;
type Id = usize;
type Scope = BTreeMap<String, Id>;
#[derive(Default)]
struct Types {
    trace: Option<Vec<(Node, Id)>>,
    shapes: shapes::Shapes,
    keyed: keyed::Keyed,
    maps: maps::Maps,
    domains: domains::Domains,
    choices: choices::Choices,
    callbacks: BTreeMap<Id, collections::Callback>,
    instances: BTreeMap<Id, Node>,
    parameters: BTreeMap<Id, Node>,
    lexical_inputs: Vec<(Node, Id)>,
    booleans: BTreeMap<Id, bool>,
    // Guard parameter, true value and false value of a finite selector.
    guarded_selectors: BTreeMap<Id, (Id, Id, Id)>,
    strings: BTreeMap<Id, String>,
    origins: BTreeMap<Id, Id>,
    path_shapes: BTreeMap<Id, Node>,
    row_sources: BTreeMap<Id, Node>,
    explanations: BTreeMap<Id, Node>,
    reductions: BTreeMap<Id, Node>,
    mapped_from: BTreeMap<Id, Node>,
    parameter_trees: BTreeMap<Id, Id>,
    iteration_indices: BTreeMap<Id, (Node, String)>,
    iteration_selections: BTreeMap<Id, Node>,
    selection_requirements: BTreeMap<Id, Id>,
    positions: BTreeMap<Id, Vec<Id>>,
    elements: BTreeMap<Id, Vec<Id>>,
    dtype_vars: std::collections::BTreeSet<Id>,
    plan: Option<Rc<Constraints>>,
    type_arguments: Vec<(Node, Id)>,
    lacks: BTreeMap<Id, std::collections::BTreeSet<String>>,
    environments: BTreeMap<usize, Scope>,
    contracts: std::collections::BTreeSet<String>,
    nodes: Vec<Option<(String, Vec<Id>)>>,
    parent: Vec<Id>,
    active: BTreeMap<BindingId, Id>,
    // Only declared parameter contracts admit coercions. A variable
    // monomorphized at an earlier use must still unify exactly.
    annotated: std::collections::BTreeSet<Id>,
    // A lambda can be visited before its caller supplies concrete operands.
    arithmetic: Vec<(Kind, Id, Id, Id)>,
    operators: BTreeMap<Id, Vec<&'static str>>,
}
impl Types {
    fn var(&mut self) -> Id {
        let i = self.nodes.len();
        self.nodes.push(None);
        self.parent.push(i);
        i
    }
    fn make(&mut self, n: &str, args: Vec<Id>) -> Id {
        let i = self.var();
        self.nodes[i] = Some((n.into(), args));
        i
    }
    fn root(&self, mut i: Id) -> Id {
        while i != self.parent[i] {
            i = self.parent[i]
        }
        i
    }
    fn occurs(&self, x: Id, y: Id) -> bool {
        let mut stack = vec![y];
        let mut seen = std::collections::BTreeSet::new();
        while let Some(v) = stack.pop() {
            let v = self.root(v);
            if v == x {
                return true;
            }
            if seen.insert(v)
                && let Some((_, args)) = &self.nodes[v]
            {
                stack.extend(args)
            }
        }
        false
    }
    fn unify(&mut self, x: Id, y: Id) -> Result<()> {
        self.unify_mode(x, y, false)
    }
    fn unify_mode(&mut self, x: Id, y: Id, required: bool) -> Result<()> {
        let mut pairs = vec![(x, y)];
        while let Some((x, y)) = pairs.pop() {
            let (a, b) = (self.root(x), self.root(y));
            if a == b {
                continue;
            }
            let (a, b) = if self.nodes[b].is_none() {
                (b, a)
            } else {
                (a, b)
            };
            if self.occurs(a, b) || (self.plan.is_some() && self.occurs(b, a)) {
                return Err("infinite type".into());
            }
            if self.plan.is_some() && self.unify_records(a, b, &mut pairs)? {
                self.parent[a] = b;
                continue;
            }
            if let (Some((f, x)), Some((g, y))) = (&self.nodes[a], &self.nodes[b]) {
                if f != g || x.len() != y.len() {
                    return Err(format!("incompatible types {f} and {g}"));
                }
                pairs.extend(x.iter().copied().zip(y.iter().copied()));
                if f == "Path" && self.path_shapes.get(&a) != self.path_shapes.get(&b) {
                    self.path_shapes.remove(&b);
                } else if matches!(f.as_str(), "Keyed" | "Axis") {
                    self.keyed.merge(a, b);
                } else if f == "Map" {
                    self.maps.merge(a, b);
                } else if f == "Mapped" && self.mapped_from.get(&a) != self.mapped_from.get(&b) {
                    self.mapped_from.remove(&b);
                } else if f == "Optimizer" && self.plan.is_some() {
                    match (self.parameter_trees.get(&a), self.parameter_trees.get(&b)) {
                        (Some(&left), Some(&right)) => pairs.push((left, right)),
                        _ => {
                            self.parameter_trees.remove(&b);
                        }
                    }
                } else if f == "Quantized" && self.plan.is_some() {
                    self.unify_weights(a, b, &mut pairs);
                } else if matches!(f.as_str(), "DenseTensor" | "FeatureCells") {
                    self.align_shapes(a, b, required)?;
                }
            }
            self.parent[a] = b;
        }
        Ok(())
    }
    fn binding(&mut self, p: &Program, id: Id, depth: usize) -> Result<Id> {
        self.instantiate(p, id, depth, &[])
    }
    fn instantiate(&mut self, p: &Program, id: Id, depth: usize, supplied: &[Id]) -> Result<Id> {
        if depth > 96 || self.nodes.len() > 16384 {
            return Err("inference budget exceeded".into());
        }
        if let Some(&t) = self.active.get(&id) {
            return Ok(t);
        }
        let b = p.binding(id);
        let t = self.var();
        self.active.insert(id, t);
        let mut scope = self.environments.get(&b.owner).cloned().unwrap_or_default();
        let mut args = vec![];
        for param in b.parameters() {
            let x = self.var();
            if let Some(n) = param
                .parent()
                .and_then(|v| v.first_child())
                .and_then(|a| a.first_child())
            {
                if self
                    .plan
                    .as_ref()
                    .is_some_and(|v| v.type_binders.contains(&param.parent().unwrap()))
                {
                    let witness = self.var();
                    let ann = self.witness(witness);
                    self.unify(x, ann)?;
                } else if let Some(ann) = self.read_type(p, b.owner, &n, &scope, depth + 1) {
                    if p.native(b.owner, &n).is_some() {
                        self.annotated.insert(x);
                    }
                    self.unify(x, ann)?;
                } else {
                    let name = p.native(b.owner, &n).ok_or("unsupported annotation")?;
                    let params = if name == "List" {
                        vec![self.var()]
                    } else {
                        vec![]
                    };
                    self.annotated.insert(x);
                    let ann = self.make(&name, params);
                    self.unify(x, ann)?
                }
            }
            if self.active.len() == 1
                && let Some(trace) = &mut self.trace
            {
                trace.push((param.parent().unwrap(), x));
            }
            if self.plan.is_some() && self.sort(x) == "Int" {
                self.shapes.parameter(x, &param.parent().unwrap());
            }
            if self.plan.is_some() {
                self.parameters.insert(x, param.parent().unwrap());
                if let Some(&actual) = supplied.get(args.len()) {
                    self.bind_argument(x, actual)?;
                }
            }
            scope.insert(param.text().into(), x);
            args.push(x);
        }
        let body = b.body().ok_or("no definition body")?;
        let annotation = b.annotation().and_then(|a| a.first_child());
        let mut result = if let Some(ann) = annotation.as_ref()
            && let Some(ty) = self.contract_result(p, b.owner, &body, &scope, Some(ann))
        {
            if self.active.len() == 1
                && let Some(trace) = &mut self.trace
            {
                trace.push((body.clone(), ty));
            }
            ty
        } else {
            self.expr(p, b.owner, &body, &scope, depth + 1)?
        };
        if let Some(ann) = annotation {
            if p.native(b.owner, &ann).is_none()
                && ann.kind() != Kind::Index
                && let Some(ty) = self.read_type(p, b.owner, &ann, &scope, depth + 1)
            {
                self.unify_mode(result, ty, true)?;
            } else if let Some(ty) = self.dense(p, b.owner, &ann, &scope) {
                let dtype = self.dense_head(p, b.owner, &ann, &scope).unwrap();
                self.literal_contract(&dtype, &ann, &body, ty)?;
                if self.feature_materialization(result, ty, &dtype)?
                    || self.numeric_list(result)
                    || self.sort(result) == "Bytes"
                    || (self.sort(result) == "List"
                        && body.kind() == Kind::List
                        && body.first_child().is_none())
                {
                    // A checked dense annotation materializes numeric lists.
                    result = ty;
                } else {
                    self.unify_mode(result, ty, true)?;
                }
            } else {
                let name = p
                    .native(b.owner, &ann)
                    .ok_or("unsupported return annotation")?;
                // These are value contracts, not type equality. In particular
                // an exact quotient may still be integral at execution.
                match (name.as_str(), self.sort(result)) {
                    ("List", "List") => (),
                    (_, actual) if accepts_other(&name, actual) => {
                        result = self.make(&name, vec![]);
                    }
                    _ => {
                        let annotation = self.make(&name, vec![]);
                        self.unify(result, annotation)?
                    }
                }
            }
        }
        let signature = if b.kind == ebo_modules::KindOfBinding::Function {
            if self.trace.is_some() {
                // Preserve the individual application stages in the RDF scheme.
                let arities: Vec<_> = b
                    .statement
                    .children()
                    .filter(|n| n.kind() == Kind::Parameters)
                    .map(|n| n.children().count())
                    .collect();
                for arity in arities.into_iter().rev() {
                    let mut group = args.split_off(args.len() - arity);
                    group.push(result);
                    result = self.make("fn", group);
                }
                result
            } else {
                args.push(result);
                self.make("fn", args)
            }
        } else {
            result
        };
        if self.plan.is_some() {
            self.value_alias(t, signature);
        }
        self.unify(t, signature)?;
        self.active.remove(&id);
        Ok(t)
    }
    fn bind_argument(&mut self, formal: Id, actual: Id) -> Result<()> {
        if self.plan.is_some() && formal != actual {
            self.value_alias(formal, actual);
        }
        if self.plan.is_some()
            && self.sort(actual) == "Function"
            && self.sort(formal) == "Record"
            && let Some(f) = self.single_callable_field(formal)
        {
            self.unify(f, actual)?;
            return Ok(());
        }
        if self.trace.is_some()
            && self.sort(actual) == "IRI"
            && self.nodes[self.root(formal)]
                .as_ref()
                .is_some_and(|(k, _)| k == "RulePart")
        {
            return Ok(());
        }
        if self.annotated.contains(&formal) && accepts_other(self.sort(formal), self.sort(actual)) {
            return Ok(());
        }
        // A parameter forwarded into a pattern capture inherits the
        // Term domain, including its admitted ground scalar values.
        if self.trace.is_some()
            && self.annotated.contains(&formal)
            && self.sort(formal) == "Term"
            && self.nodes[self.root(actual)].is_none()
        {
            self.annotated.insert(actual);
        }
        self.shapes.bind(formal, actual);
        self.unify_mode(formal, actual, true)?;
        Ok(())
    }
    fn apply(&mut self, function: Id, actuals: &[Id]) -> Result<Id> {
        if self.plan.is_some()
            && let Some((kind, _)) = &self.nodes[self.root(function)]
            && let Some(result) = super::semantic::contracts::method_result(kind, actuals.len())
        {
            if actuals.iter().any(|&v| self.nodes[self.root(v)].is_none()) {
                return Err(format!("unresolved argument of {kind}"));
            }
            self.contracts.insert(kind.clone());
            return Ok(self.make(result, vec![]));
        }
        if self.plan.is_some() && self.sort(function) == "Record" {
            let apply = self.callable_field(function).ok_or("no callable field")?;
            return self.apply(apply, actuals);
        }
        if self.trace.is_some()
            && let [arg] = actuals
            && let Some((kind, _)) = &self.nodes[self.root(function)]
            && let Some(c) = super::semantic::contracts::native(kind)
            && let (Some(input), Some(result)) = (c.get("applicationInput"), c.get("resultKind"))
        {
            self.contracts.insert(kind.clone());
            let formal = self.make(input, vec![]);
            self.unify(formal, *arg)?;
            return Ok(self.make(result, vec![]));
        }
        if let Some((name, signature)) = &self.nodes[self.root(function)]
            && name == "fn"
            && signature.len() == actuals.len() + 1
        {
            let mut params = signature.clone();
            let result = params.pop().unwrap();
            for (formal, &actual) in params.into_iter().zip(actuals) {
                self.bind_argument(formal, actual)?;
            }
            return Ok(result);
        }
        let result = self.var();
        let mut args = actuals.to_vec();
        args.push(result);
        let f = self.make("fn", args);
        self.unify(function, f)?;
        Ok(result)
    }

    fn operation(&mut self, op: Kind, left: Id, right: Id) -> Result<Id> {
        let (left, right) = (self.numeric_input(left), self.numeric_input(right));
        if self.plan.is_some()
            && let Some(symbol) = operators::symbol(op)
            && let (Some((a, _)), Some((b, _))) =
                (&self.nodes[self.root(left)], &self.nodes[self.root(right)])
        {
            let (key, result) = super::semantic::contracts::infix(symbol, a, b)
                .ok_or_else(|| format!("unsupported arithmetic operands {a} and {b}"))?;
            self.contracts.insert(key.into());
            if result == "DenseTensor" {
                return self.dense_arithmetic(op, left, right);
            }
            return Ok(self.make(result, vec![]));
        }
        let (a, b) = (self.sort(left), self.sort(right));
        if a == UNKNOWN || b == UNKNOWN {
            let out = self.var();
            self.arithmetic.push((op, left, right, out));
            return Ok(out);
        }
        let sort = match op {
            Kind::Unary => super::unary(a),
            _ => arithmetic(op, a, b),
        };
        if sort == UNKNOWN {
            return Err(format!("unsupported arithmetic operands {a} and {b}"));
        }
        if self.plan.is_some() && sort == "DenseTensor" {
            return self.dense_arithmetic(op, left, right);
        }
        Ok(self.make(sort, vec![]))
    }

    fn resolve_arithmetic(&mut self) -> Result<()> {
        // Constraints in a function body may precede the call's arguments.
        // Bound the number of passes just like structural inference depth.
        for _ in 0..96 {
            let pending = self.arithmetic.len();
            if pending == 0 {
                break;
            }
            for (op, a, b, out) in std::mem::take(&mut self.arithmetic) {
                // A loop can reveal the settled alternatives only after
                // the state and callback output have been unified.
                let (a, b) = (self.numeric_input(a), self.numeric_input(b));
                if self.sort(a) == UNKNOWN || self.sort(b) == UNKNOWN {
                    self.arithmetic.push((op, a, b, out));
                    continue;
                }
                let number = self.operation(op, a, b)?;
                let result = self.numeric_input(out);
                self.unify(result, number)?;
            }
            if self.arithmetic.len() == pending {
                break;
            }
        }
        Ok(())
    }

    fn expr(&mut self, p: &Program, m: usize, n: &Node, s: &Scope, d: usize) -> Result<Id> {
        let id = self.expression(p, m, n, s, d)?;
        if self.plan.is_some() {
            self.scalar_evidence(p, m, n, s, id);
            if let Some(iri) = self.plan.as_ref().and_then(|p| p.iris.get(n)) {
                self.maps.iris.insert(id, iri.clone());
            }
            if self.sort(id) == "Rows"
                && self
                    .plan
                    .as_ref()
                    .is_some_and(|plan| plan.columns.contains_key(n))
            {
                let source = self.origins.get(&id).copied().unwrap_or(id);
                self.row_sources.insert(source, n.clone());
            }
            if let Some(value) = constant_guard(n) {
                self.booleans.insert(id, value);
            }
            if let Some(text) = ebo_modules::string(n) {
                self.strings.insert(id, text);
            }
        }
        if self.active.len() == 1
            && let Some(trace) = &mut self.trace
        {
            trace.push((n.clone(), id));
        }
        Ok(id)
    }

    fn expression(&mut self, p: &Program, m: usize, n: &Node, s: &Scope, d: usize) -> Result<Id> {
        if d > 96 || self.nodes.len() > 16384 {
            return Err("inference budget exceeded".into());
        }
        if self.trace.is_some()
            && let Some(result) = self.linked(p, m, n, s, d)
        {
            return result;
        }
        let token = n.first_token().ok_or("missing expression")?;
        let children = n.children().collect::<Vec<_>>();
        let mut sub = |node: &Node| self.expr(p, m, node, s, d + 1);
        match n.kind() {
            Kind::Literal => Ok(self.make(literal(n), vec![])),
            Kind::Unary if matches!(token.kind(), Kind::Plus | Kind::Minus) => {
                let operand = sub(&children[0])?;
                self.operation(Kind::Unary, operand, operand)
            }
            Kind::Binary
                if matches!(
                    operator(n).kind(),
                    Kind::Plus | Kind::Minus | Kind::Star | Kind::Slash | Kind::Caret
                ) =>
            {
                let a = sub(&children[0])?;
                let b = sub(&children[1])?;
                self.operation(operator(n).kind(), a, b)
            }
            Kind::Binary
                if matches!(operator(n).kind(), Kind::Compare | Kind::In | Kind::Implies) =>
            {
                sub(&children[0])?;
                sub(&children[1])?;
                Ok(self.make("Bool", vec![]))
            }
            Kind::Group => sub(&children[0]),
            Kind::Lambda => {
                let x = self.var();
                let mut body = s.clone();
                body.insert(token.text().into(), x);
                let y = self.expr(p, m, children.last().unwrap(), &body, d + 1)?;
                Ok(self.make("fn", vec![x, y]))
            }
            Kind::Reference if s.contains_key(token.text()) => Ok(s[token.text()]),
            Kind::Reference
                if token
                    .text()
                    .strip_prefix("::")
                    .is_some_and(ebo_syntax::is_name)
                    && p.module(m).vocabulary("").is_some() =>
            {
                Ok(self.make("IRI", vec![]))
            }
            Kind::Reference => match p.resolve_expr(m, n).map_err(|e| e.to_string())? {
                Target::Declaration(id) => self.binding(p, id, d + 1),
                Target::Term(..) => Ok(self.make("IRI", vec![])),
                _ => Err(format!("unresolved type of {n}")),
            },
            Kind::Record => {
                let mut fields = BTreeMap::new();
                for field in &children {
                    if field.kind() != Kind::NamedArgument {
                        return Err("record spread requires a known shape".into());
                    }
                    let key = field.first_token().unwrap().text().to_string();
                    let value = sub(&field.first_child().ok_or("missing field value")?)?;
                    if fields.insert(key, value).is_some() {
                        return Err("duplicate record label".into());
                    }
                }
                let labels = fields.keys().cloned().collect::<Vec<_>>().join(",");
                Ok(self.make(&format!("record:{labels}"), fields.into_values().collect()))
            }
            Kind::Choice => self.branch(p, m, &children, s, d),
            Kind::Call
                if !s.contains_key(children[0].first_token().unwrap().text())
                    && p.native(m, &children[0]).is_some() =>
            {
                match (p.native(m, &children[0]).as_deref(), &children[1..]) {
                    (Some("if"), parts) => self.branch(p, m, parts, s, d),
                    (Some("map"), [mapper, items]) => {
                        let mapper = sub(mapper)?;
                        let items = sub(items)?;
                        let a = self.var();
                        let list = self.make("List", vec![a]);
                        self.unify(items, list)?;
                        let b = self.apply(mapper, &[a])?;
                        Ok(self.make("List", vec![b]))
                    }
                    (Some("variant"), [_, _, payload]) => {
                        let value = sub(payload)?;
                        let tag = self.make("String", vec![]);
                        Ok(self.make("record:tag,value", vec![tag, value]))
                    }
                    (Some("map" | "variant"), _) => Err("incorrect argument count".into()),
                    _ => Err(format!("outside inference fragment: {}", children[0])),
                }
            }
            Kind::List | Kind::Tuple | Kind::Call => {
                let items = children.iter().map(&mut sub).collect::<Result<Vec<_>>>()?;
                if n.kind() == Kind::Tuple {
                    return Ok(self.make("Tuple", items));
                }
                if n.kind() == Kind::List {
                    if self.plan.is_some()
                        && let Some(list) = self
                            .tensor_list(&items)
                            .or_else(|| self.positional_list(&items))
                    {
                        return Ok(list);
                    }
                    let t = self.var();
                    for &i in &items {
                        self.unify(t, i)?
                    }
                    let list = self.make("List", vec![t]);
                    if self.plan.is_some() {
                        self.remember_elements(list, items);
                    }
                    return Ok(list);
                }
                self.apply(items[0], &items[1..])
            }
            _ => Err(format!("outside inference fragment: {:?}", n.kind())),
        }
    }
    fn branch(&mut self, p: &Program, m: usize, parts: &[Node], s: &Scope, d: usize) -> Result<Id> {
        let [guard, yes, no] = parts else {
            return Err("incorrect argument count".into());
        };
        if let Some(value) = self.guard_value(guard, s) {
            return self.expr(p, m, if value { yes } else { no }, s, d + 1);
        }
        let condition = self.expr(p, m, guard, s, d + 1)?;
        let boolean = self.make("Bool", vec![]);
        let condition = self.settled_input(condition, "conditional");
        self.unify(condition, boolean)?;
        if let Some(param) = self.guard(guard, s) {
            if [yes, no].iter().all(|n| {
                p.native(m, n)
                    .is_some_and(|op| ebo_modules::standard::is_type(&op))
            }) {
                let a = self
                    .read_type(p, m, yes, s, d + 1)
                    .ok_or("unresolved positive type")?;
                let b = self
                    .read_type(p, m, no, s, d + 1)
                    .ok_or("unresolved negative type")?;
                let case = self.case(param, a, b);
                return Ok(self.witness(case));
            }
            let a = self.expr(p, m, yes, s, d + 1)?;
            let b = self.expr(p, m, no, s, d + 1)?;
            return Ok(self.case(param, a, b));
        }
        let yes = self.expr(p, m, yes, s, d + 1)?;
        let no = self.expr(p, m, no, s, d + 1)?;
        self.join_alternatives(yes, no, d + 1)
    }

    fn sort(&self, id: Id) -> Sort {
        let Some((name, _)) = &self.nodes[self.root(id)] else {
            return UNKNOWN;
        };
        match name.as_str() {
            "fn" => "Function",
            "Tuple" => "Tuple",
            "List" | "FixedList" => "List",
            "Float" => "Float",
            "DenseTensor" if self.plan.is_some() => "DenseTensor",
            "Decimal" => "Decimal",
            n if n.starts_with("record:") || n.starts_with("row:") => "Record",
            n => match crate::types::Type::primitive(n) {
                Some(crate::types::Type::Primitive(t)) => t,
                _ => UNKNOWN,
            },
        }
    }

    fn render(
        &self,
        t: Id,
        names: &mut BTreeMap<Id, String>,
        budget: &mut usize,
    ) -> Result<String> {
        *budget = budget.checked_sub(1).ok_or("type output too large")?;
        let t = self.root(t);
        let Some((name, args)) = &self.nodes[t] else {
            let i = names.len();
            let prefix = if self.lacks.contains_key(&t) {
                "R"
            } else {
                "T"
            };
            return Ok(names
                .entry(t)
                .or_insert_with(|| {
                    if let Some(bound) = self.domains.bounds.get(&t) {
                        let ops = bound
                            .policies
                            .iter()
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(" & ");
                        format!("{prefix}{i}{{{ops}}}")
                    } else {
                        format!("{prefix}{i}")
                    }
                })
                .clone());
        };
        let mut args = args
            .iter()
            .map(|&a| self.render(a, names, budget))
            .collect::<Result<Vec<_>>>()?;
        Ok(if name == "fn" {
            let result = args.pop().unwrap();
            format!("({}) -> {result}", args.join(", "))
        } else if name == "FixedList" {
            format!("List[{}]", args.join(", "))
        } else if let Some(operator) = name.strip_prefix("operator:") {
            format!("{operator}({}, {})", args[0], args[1])
        } else if let Some(test) = name.strip_prefix("byKind:") {
            format!("IfKind({}, {test}, {}, {})", args[0], args[1], args[2])
        } else if name.starts_with("reduce:") {
            format!("IfEmpty({})", args.join(", "))
        } else if name.starts_with("explain:") {
            format!("ByKey({})", args.join(", "))
        } else if name.starts_with("frame:") {
            format!("FrameElement({})", args.join(" | "))
        } else if let Some(source) = self.row_source(name) {
            if source.kind() == Kind::Parameter {
                format!("Columns({})", source.first_token().unwrap())
            } else {
                "Columns(Rows)".into()
            }
        } else if let Some((param, member)) = self.selection_parameter(name) {
            let key = param.first_token().unwrap();
            let family = if member { "Member" } else { "Index" };
            format!("{family}({}, {key})", args[0])
        } else if let Some(index) = name.strip_prefix("at:") {
            format!("Index({}, {index})", args[0])
        } else if let Some(param) = self.case_parameter(name) {
            let field = param.first_token().unwrap();
            format!("if({field}, {}, {})", args[0], args[1])
        } else if let Some(labels) = name
            .strip_prefix("record:")
            .or_else(|| name.strip_prefix("row:"))
        {
            let tail = if name.starts_with("row:") {
                args.pop()
            } else {
                None
            };
            let mut fields = labels
                .split(',')
                .zip(args)
                .map(|(key, value)| format!("{key}: {value}"))
                .collect::<Vec<_>>();
            if let Some(row) = tail {
                fields.push(format!("...{row}"));
            }
            format!("({})", fields.join(", "))
        } else if args.is_empty() {
            name.clone()
        } else {
            format!("{name}({})", args.join(", "))
        })
    }
}

pub(super) struct Signature {
    types: Types,
    id: Id,
    function: bool,
}
impl Signature {
    pub(super) fn render(&self) -> Result<String> {
        self.types.render(self.id, &mut BTreeMap::new(), &mut 512)
    }
    pub(super) fn result_sort(&self) -> Sort {
        let t = &self.types;
        if self.function
            && let Some((_, args)) = &t.nodes[t.root(self.id)]
        {
            return args.last().map_or(UNKNOWN, |&x| t.sort(x));
        }
        t.sort(self.id)
    }
}

pub(super) fn solve(p: &Program, id: BindingId) -> Result<Signature> {
    solve_with_trace(p, id, None)
}

pub(super) fn solve_with_trace(
    p: &Program,
    id: BindingId,
    plan: Option<Rc<Constraints>>,
) -> Result<Signature> {
    let mut types = Types {
        trace: plan.is_some().then(Vec::new),
        plan,
        ..Default::default()
    };
    let function = p.binding(id).kind == ebo_modules::KindOfBinding::Function;
    let id = types.binding(p, id, 0)?;
    finish(types, id, function)
}

// A failed expression cannot donate constraints to a sibling. Recreate the
// lexical inputs from Ebo obligations and solve each call with fresh state.
pub(super) fn solve_call(
    p: &Program,
    m: usize,
    call: &Node,
    plan: Rc<Constraints>,
) -> Result<Signature> {
    let mut types = Types {
        trace: Some(Vec::new()),
        plan: Some(plan.clone()),
        ..Default::default()
    };
    let mut scope = Scope::new();
    for binder in plan.lexical.get(call).into_iter().flatten() {
        let (key, id) = types.lexical_input(p, m, binder, &scope)?;
        if scope.insert(key, id).is_some() {
            return Err("ambiguous lexical input".into());
        }
    }
    let id = types.expr(p, m, call, &scope, 0)?;
    // Nested declarations may have been instantiated at this site. Their
    // local traces are not facts about calls in other invocations.
    types.trace = None;
    let signature = finish(types, id, false)?;
    if !signature.closed() {
        return Err("open expression result".into());
    }
    Ok(signature)
}

impl Types {
    fn lexical_input(
        &mut self,
        p: &Program,
        m: usize,
        binder: &Node,
        scope: &Scope,
    ) -> Result<(String, Id)> {
        let plan = self.plan.clone().ok_or("no lexical constraints")?;
        let key = if binder.kind() == Kind::Generator {
            binder
                .children_with_tokens()
                .filter_map(|n| n.into_token())
                .filter(|t| t.kind() == Kind::Name)
                .nth(1)
        } else {
            binder.first_token()
        }
        .ok_or("missing lexical input")?;
        let id = self.var();
        if binder.kind() == Kind::Parameter {
            self.parameters.insert(id, binder.clone());
            if let Some(ann) = binder.first_child().and_then(|a| a.first_child()) {
                let ty = if plan.type_binders.contains(binder) {
                    let v = self.var();
                    self.witness(v)
                } else {
                    self.read_type(p, m, &ann, scope, 0)
                        .ok_or("unresolved lexical annotation")?
                };
                self.annotated.insert(id);
                self.unify(id, ty)?;
                if self.sort(id) == "Int" {
                    self.shapes.parameter(id, binder);
                }
            }
        }
        self.lexical_inputs.push((binder.clone(), id));
        Ok((key.text().into(), id))
    }
}

impl Signature {
    pub(super) fn closed(&self) -> bool {
        let mut todo = vec![self.root()];
        todo.extend(self.operators());
        let mut seen = std::collections::BTreeSet::new();
        while let Some(item) = todo.pop() {
            if seen.insert(item) {
                let Some((_, args)) = self.structure(item) else {
                    return false;
                };
                todo.extend(args);
            }
        }
        true
    }
}

// Reconstruct a generic enclosing frame, never an observed caller. Nested
// aliases can reach a parameter declared more than one block above them.
pub(super) fn solve_captured(
    p: &Program,
    id: BindingId,
    plan: Rc<Constraints>,
) -> Option<Signature> {
    let inputs = plan.captures.get(&id)?;
    let mut types = Types {
        trace: Some(Vec::new()),
        plan: Some(plan.clone()),
        ..Default::default()
    };
    let b = p.binding(id);
    for (owner, binder) in inputs {
        let scope = types.environments.get(owner).cloned().unwrap_or_default();
        let (key, ty) = types.lexical_input(p, *owner, binder, &scope).ok()?;
        let mut module = b.owner;
        let mut chain = vec![];
        while module != *owner {
            chain.push(module);
            module = p.module(module).parent?;
        }
        for m in chain.into_iter().rev() {
            if p.module(m).locals.contains_key(&key) {
                break;
            }
            types
                .environments
                .entry(m)
                .or_default()
                .insert(key.clone(), ty);
        }
    }
    let root = types.binding(p, id, 0).ok()?;
    let mut result = finish(types, root, b.kind == ebo_modules::KindOfBinding::Function).ok()?;
    if !result.closed() {
        result.types.trace = None;
    }
    Some(result)
}

fn finish(mut types: Types, id: Id, function: bool) -> Result<Signature> {
    types.resolve_arithmetic()?;
    types.shapes.validate()?;
    types.flatten_records()?;
    // A position bound by an iteration is local to the callback. A
    // discharged selection can explain a result, but cannot escape in it.
    if types.iteration_selections.keys().any(|&item| {
        types.occurs(types.root(item), id)
            || types
                .lexical_inputs
                .iter()
                .any(|&(_, arg)| types.occurs(types.root(item), arg))
    }) {
        return Err("iteration-local selector would escape its scope".into());
    }
    types.resolve_domains()?;
    types.solve_overloads(id)?;
    if types.plan.is_some() {
        types.reduce_kind_cases()?;
    }
    Ok(Signature {
        types,
        id,
        function,
    })
}

impl Signature {
    pub(super) fn selection_requirements(&self) -> impl Iterator<Item = (Id, Id)> + '_ {
        self.types
            .selection_requirements
            .iter()
            .map(|(id, ty)| (self.types.root(*id), self.types.root(*ty)))
    }
    pub(super) fn iteration_selections(&self) -> impl Iterator<Item = (Id, &Node)> {
        self.types
            .iteration_selections
            .iter()
            .map(|(id, site)| (self.types.root(*id), site))
    }
    pub(super) fn inputs(&self) -> impl Iterator<Item = (&Node, Id)> {
        self.types
            .lexical_inputs
            .iter()
            .map(|(n, id)| (n, self.types.root(*id)))
    }
    pub(super) fn mapped_from(&self, ty: Id) -> Option<&Node> {
        self.types.mapped_from.get(&ty)
    }
    pub(super) fn row_source(&self, name: &str) -> Option<&Node> {
        self.types.row_source(name)
    }
    pub(super) fn case_parameter(&self, name: &str) -> Option<&Node> {
        self.types.case_parameter(name)
    }
    pub(super) fn parameter_tree(&self, id: Id) -> Option<Id> {
        self.types
            .parameter_trees
            .get(&id)
            .map(|&tree| self.types.root(tree))
    }
    pub(super) fn instantiated_at(&self, id: Id) -> Option<&Node> {
        self.types.instances.get(&id)
    }

    pub(super) fn positions(&self, id: Id) -> impl Iterator<Item = Id> + '_ {
        self.types
            .positions
            .get(&id)
            .into_iter()
            .flatten()
            .map(|&v| self.types.root(v))
    }
    pub(super) fn dtype_var(&self, id: Id) -> bool {
        self.types
            .dtype_vars
            .iter()
            .any(|&v| self.types.root(v) == id)
    }
    pub(super) fn row_lacks(&self, id: usize) -> Option<&std::collections::BTreeSet<String>> {
        self.types.lacks.get(&id)
    }
    pub(super) fn contracts(&self) -> impl Iterator<Item = &str> {
        self.types.contracts.iter().map(String::as_str)
    }

    pub(super) fn root(&self) -> usize {
        self.types.root(self.id)
    }

    pub(super) fn type_arguments(&self) -> impl Iterator<Item = (&Node, usize)> {
        self.types
            .type_arguments
            .iter()
            .map(|(n, t)| (n, self.types.root(*t)))
    }
    pub(super) fn occurrences(&self) -> impl Iterator<Item = (&Node, usize)> {
        self.types
            .trace
            .iter()
            .flatten()
            .map(|(n, id)| (n, self.types.root(*id)))
    }

    pub(super) fn structure(&self, id: usize) -> Option<(&str, Vec<usize>)> {
        let (name, args) = self.types.nodes[id].as_ref()?;
        Some((name, args.iter().map(|&a| self.types.root(a)).collect()))
    }
}
