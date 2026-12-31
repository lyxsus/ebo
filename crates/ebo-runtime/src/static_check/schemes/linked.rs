//! Additional contracts for linked semantic inspection. Keep the compiler's
//! smaller proof fragment independent from these successful-result types.
use super::super::semantic::contracts;
use super::{Id, Kind, Node, Program, Result, Scope, Target, Types, operator};
use ebo_modules::standard::Native;

impl Types {
    pub(super) fn infix_result(&mut self, symbol: &str, a: Id, b: Id) -> Option<Id> {
        let left = &self.nodes[self.root(a)].as_ref()?.0;
        let right = &self.nodes[self.root(b)].as_ref()?.0;
        let (key, result) = contracts::infix(symbol, left, right)?;
        self.contracts.insert(key.into());
        Some(self.make(result, vec![]))
    }

    pub(super) fn dense_head(&self, p: &Program, m: usize, n: &Node, s: &Scope) -> Option<String> {
        if self.trace.is_none() || n.kind() != Kind::Index {
            return None;
        }
        let head = n.first_child()?;
        if s.contains_key(ebo_syntax::first_part(head.first_token()?.text())) {
            return None;
        }
        let dtype = p.native(m, &head)?;
        dtype.parse::<ebo_binary::DType>().ok()?;
        Some(dtype)
    }
    pub(super) fn dense(&mut self, p: &Program, m: usize, n: &Node, s: &Scope) -> Option<Id> {
        let dtype = self.dense_head(p, m, n, s)?;
        let elem = self.make(&dtype, vec![]);
        let kind = if crate::program::features::optional(n) {
            "FeatureCells"
        } else {
            "DenseTensor"
        };
        let ty = self.make(kind, vec![elem]);
        self.annotated_shape(p, m, n, s, ty).ok()?;
        Some(ty)
    }

    pub(super) fn numeric_list(&self, mut id: Id) -> bool {
        let mut nested = false;
        while let Some((kind, params)) = &self.nodes[self.root(id)] {
            match (kind.as_str(), params.as_slice()) {
                ("List", [element]) => {
                    nested = true;
                    id = *element;
                }
                ("Int" | "Float" | "Decimal" | "Rational" | "Float32" | "Float64", []) => {
                    return nested;
                }
                _ => return false,
            }
        }
        false
    }

    // Only statically visible result contracts count. In particular a
    // session payload alone supplies no type evidence.
    pub(super) fn contract_result(
        &mut self,
        p: &Program,
        m: usize,
        n: &Node,
        s: &Scope,
        annotation: Option<&Node>,
    ) -> Option<Id> {
        self.trace.as_ref()?;
        if n.kind() != Kind::Call
            || s.contains_key(ebo_syntax::first_part(n.first_token()?.text()))
            || n.children()
                .any(|a| matches!(a.kind(), Kind::NamedArgument | Kind::Spread))
            || (!s.is_empty()
                && n.descendants().any(|r| {
                    r.first_token().is_some_and(|t| {
                        s.get(ebo_syntax::first_part(t.text()))
                            .is_some_and(|&id| self.nodes[self.root(id)].is_none())
                    })
                }))
        {
            return None;
        }
        let op = p.native(m, &n.first_child()?)?;
        let c = contracts::native(&op)?;
        let pos: usize = c.get("contractPosition")?.parse().ok()?;
        if let Some(field) = c.get("resultField") {
            let mut record = n.children().nth(pos + 1)?;
            if record.kind() == Kind::Reference {
                if s.contains_key(ebo_syntax::first_part(record.first_token()?.text())) {
                    return None;
                }
                record = match p.resolve_expr(m, &record).ok()? {
                    Target::Record(_, literal) => literal,
                    Target::Declaration(id)
                        if p.binding(id).kind == ebo_modules::KindOfBinding::Value =>
                    {
                        p.binding(id).body()?
                    }
                    _ => return None,
                };
            }
            if record.kind() != Kind::Record
                || record.children().any(|v| v.kind() != Kind::NamedArgument)
            {
                return None;
            }
            let mut fields = record
                .children()
                .filter(|v| v.first_token().is_some_and(|t| t.text() == field));
            let kind = ebo_modules::string(&fields.next()?.first_child()?)?;
            if fields.next().is_some() || !c.outputs.contains(&kind) {
                return None;
            }
            self.contracts.insert(op);
            return Some(self.make(&kind, vec![]));
        }
        let mut decode = |node: &Node| {
            if let Some(id) = self.dense(p, m, node, s) {
                return Some(id);
            }
            if s.contains_key(ebo_syntax::first_part(node.first_token()?.text())) {
                return None;
            }
            let ty = p.native(m, node)?;
            let kind = match ty.as_str() {
                "IRI" | "Iri" => "IRI",
                "Bytes" | "Buffer" => "Bytes",
                "Bool" | "Int" | "String" | "Float32" | "Float64" => &ty,
                _ => return None,
            };
            Some(self.make(kind, vec![]))
        };
        let result = n
            .children()
            .nth(pos + 1)
            .as_ref()
            .and_then(&mut decode)
            .or_else(|| {
                if c.get("acceptsAnnotation") == Some("true") && n.children().count() <= pos + 2 {
                    decode(annotation?)
                } else {
                    None
                }
            })?;
        self.contracts.insert(op);
        Some(result)
    }

    // rule consumes templates, not homogeneous Ebo lists. Logical variables
    // are allowed in any of the three positions alongside ground IRIs.
    fn rule_template(&mut self, triple: &Node, s: &Scope) -> Result<()> {
        if triple.kind() != Kind::List || triple.children().count() != 3 {
            return Err("expected a triple template".into());
        }
        for part in triple.children() {
            if part.kind() == Kind::Reference
                && let Some(t) = part.first_token()
                && let Some(&id) = s.get(t.text())
            {
                if self.nodes[self.root(id)].is_none() {
                    let slot = self.make("RulePart", vec![]);
                    self.unify(id, slot)?;
                } else if !matches!(
                    self.nodes[self.root(id)].as_ref().unwrap().0.as_str(),
                    "IRI" | "RulePart"
                ) {
                    return Err("rule requires an IRI or logical variable".into());
                }
            }
        }
        Ok(())
    }

    pub(super) fn linked(
        &mut self,
        p: &Program,
        m: usize,
        n: &Node,
        s: &Scope,
        d: usize,
    ) -> Option<Result<Id>> {
        let name = n.first_token()?;
        let args = || n.children().skip(1);
        if let Some(input) = self.plan.as_ref()?.inputs.get(n) {
            return Some(Err(format!("type requires supplied input {input}")));
        }
        if self.plan.as_ref()?.iris.contains_key(n)
            && !s.contains_key(ebo_syntax::first_part(name.text()))
        {
            return Some(Ok(self.make("IRI", vec![])));
        }
        if self.plan.as_ref()?.proposals.contains(n) {
            let fields = n.children().skip(1).collect::<Vec<_>>();
            if !fields.iter().all(|f| f.kind() == Kind::NamedArgument)
                || !fields
                    .iter()
                    .any(|f| f.first_token().is_some_and(|t| t.text() == "id"))
            {
                return Some(Err("proposal needs named fields and id".into()));
            }
            for field in fields {
                let arg = field.first_child()?;
                match self.expr(p, m, &arg, s, d + 1) {
                    Ok(ty) if field.first_token()?.text() == "id" => {
                        let iri = self.make("IRI", vec![]);
                        if let Err(e) = self.unify(ty, iri) {
                            return Some(Err(e));
                        }
                    }
                    Ok(ty) if self.nodes[self.root(ty)].is_none() => {
                        return Some(Err("unknown proposal field".into()));
                    }
                    Err(e) => return Some(Err(e)),
                    _ => (),
                }
            }
            let result = contracts::native("propose")?.get("resultKind")?;
            self.contracts.insert("propose".into());
            return Some(Ok(self.make(result, vec![])));
        }
        if let Some(ty) = self.dense_literal(p, m, n, s) {
            return Some(ty);
        }
        if n.kind() == Kind::Call
            && n.children().count() == 2
            && let Some(closure) = self.deferred_derivative(p, m, &n.first_child()?, s)
        {
            let arg = self.expr(p, m, &n.last_child()?, s, d + 1);
            return Some(arg.and_then(|v| self.apply_derivative(p, closure, d, &[v])));
        }
        if n.kind() == Kind::Call
            && let Some(result) = self.dependent_call(p, m, n, s, d)
        {
            return Some(result);
        }
        match n.kind() {
            Kind::Binary if operator(n).kind() == Kind::Arrow => Some(
                self.read_type(p, m, n, s, d)
                    .map(|t| self.witness(t))
                    .ok_or_else(|| "unresolved arrow type".into()),
            ),
            Kind::List if n.children().any(|v| v.kind() == Kind::Generator) => {
                Some(self.comprehension(p, m, n, s, d))
            }
            Kind::Block => {
                let child = *p.module(m).blocks.get(&n.text_range())?;
                let result = n.children().find(|v| v.kind() == Kind::ResultExpr);
                let Some(result) = result else {
                    return Some(Ok(self.make("Module", vec![])));
                };
                // A shadowed parameter must not leak into the inner scope.
                let mut scope = s.clone();
                scope.retain(|k, _| !p.module(child).locals.contains_key(k));
                let body = result.first_child()?;
                let previous = self.environments.insert(child, scope.clone());
                let answer = self.expr(p, child, &body, &scope, d + 1);
                if let Some(old) = previous {
                    self.environments.insert(child, old);
                } else {
                    self.environments.remove(&child);
                }
                Some(answer)
            }
            Kind::Index => {
                let base = n.first_child()?;
                Some((|| {
                    let mut ty = self.expr(p, m, &base, s, d + 1)?;
                    for key in args() {
                        let k = self.expr(p, m, &key, s, d + 1)?;
                        ty = self.index(ty, k, &key)?;
                    }
                    Ok(ty)
                })())
            }
            Kind::Record | Kind::Tuple => Some(self.product(p, m, n, s, d)),
            Kind::Reference | Kind::Lookup | Kind::Select | Kind::Projection => {
                if let Some(answer) = self.selection(p, m, n, s, d) {
                    return Some(answer);
                }
                if n.kind() == Kind::Reference && s.contains_key(name.text()) {
                    return None;
                }
                let first = ebo_syntax::first_part(name.text());
                if let Some(&id) = s.get(first) {
                    if n.kind() != Kind::Reference {
                        return None;
                    }
                    let mut ty = id;
                    for field in name.text().split("::").skip(1) {
                        ty = self.field(ty, field)?;
                    }
                    return Some(Ok(ty));
                }
                match p.resolve_expr(m, n).ok() {
                    Some(Target::Projection(source, _)) => {
                        if n.kind() == Kind::Reference
                            && name.kind() == Kind::Name
                            && let Some(id) = p.lexical(m, first, n).ok().flatten()
                            && p.binding(id).kind == ebo_modules::KindOfBinding::Value
                        {
                            return Some(self.binding(p, id, d + 1));
                        }
                        // Record projections preserve selected field types. Only
                        // module projections have the nominal Namespace type.
                        if let Some(fields) = super::super::Checker::new(p).record_fields(m, n) {
                            let mut keys = Vec::new();
                            let mut types = Vec::new();
                            for (key, (owner, expr)) in fields {
                                keys.push(key);
                                match self.expr(p, owner, &expr, &Scope::new(), d + 1) {
                                    Ok(v) => types.push(v),
                                    Err(e) => return Some(Err(e)),
                                }
                            }
                            return Some(Ok(
                                self.make(&format!("record:{}", keys.join(",")), types)
                            ));
                        }
                        matches!(
                            *source,
                            Target::Module(_)
                                | Target::Standard(Native::Namespace(_))
                                | Target::Resources(..)
                        )
                        .then(|| Ok(self.make("Namespace", vec![])))
                    }
                    Some(Target::Record(owner, record)) => {
                        let scope = self.environments.get(&owner).cloned().unwrap_or_default();
                        if let Some(id) = p.lexical(m, first, n).ok().flatten()
                            && p.binding(id).body().as_ref() == Some(&record)
                        {
                            Some(self.binding(p, id, d + 1))
                        } else {
                            Some(self.expr(p, owner, &record, &scope, d + 1))
                        }
                    }
                    Some(Target::Module(_)) => Some(Ok(self.make("Module", vec![]))),
                    Some(Target::Standard(Native::Namespace(_)) | Target::Resources(..)) => {
                        Some(Ok(self.make("Namespace", vec![])))
                    }
                    Some(Target::Standard(Native::Declaration(k)))
                        if ebo_modules::standard::is_type(&k) =>
                    {
                        Some(Ok(self.make("Type", vec![])))
                    }
                    Some(Target::Term(..)) => Some(Ok(self.make("IRI", vec![]))),
                    Some(Target::Declaration(id)) if n.kind() != Kind::Reference => {
                        Some(self.binding(p, id, d + 1))
                    }
                    Some(Target::Field(owner, field)) => {
                        let scope = self.environments.get(&owner).cloned().unwrap_or_default();
                        Some(self.expr(p, owner, &field.first_child()?, &scope, d + 1))
                    }
                    _ if name.kind() == Kind::Iri => Some(Ok(self.make("IRI", vec![]))),
                    _ => None,
                }
            }
            Kind::Binary if operator(n).kind() == Kind::At => {
                let left = n.first_child()?;
                let right = n.last_child()?;
                Some((|| {
                    let a = self.expr(p, m, &left, s, d + 1)?;
                    let b = self.expr(p, m, &right, s, d + 1)?;
                    let kind = |id| {
                        self.nodes[self.root(id)]
                            .as_ref()
                            .map(|(k, _)| k.as_str())
                            .unwrap_or("?")
                    };
                    let (key, result) = contracts::infix(operator(n).text(), kind(a), kind(b))
                        .ok_or_else(|| format!("unresolved product {} @ {}", kind(a), kind(b)))?;
                    self.contracts.insert(key.into());
                    if contracts::native(key).and_then(|v| v.get("resultPolicy")) == Some("product")
                    {
                        return self.dense_product(a, b);
                    }
                    Ok(self.make(result, vec![]))
                })())
            }
            Kind::Binary if matches!(operator(n).kind(), Kind::Amp | Kind::Pipe) => {
                let a = self.expr(p, m, &n.first_child()?, s, d + 1);
                let b = self.expr(p, m, &n.last_child()?, s, d + 1);
                Some((|| {
                    let (a, b) = (a?, b?);
                    self.unify(a, b)?;
                    if let Some(out) = self.infix_result(operator(n).text(), a, b) {
                        return Ok(out);
                    }
                    match self.nodes[self.root(a)].as_ref().map(|(k, _)| k.as_str()) {
                        Some("Bool" | "Constraint" | "Type") => Ok(a),
                        Some("Shape") if operator(n).kind() == Kind::Amp => Ok(a),
                        _ => Err("unresolved overloaded connective".into()),
                    }
                })())
            }
            Kind::Unary if name.kind() == Kind::Bang => {
                let arg = self.expr(p, m, &n.first_child()?, s, d + 1);
                Some(arg.and_then(|v| {
                    let b = self.make("Bool", vec![]);
                    self.unify(v, b)?;
                    Ok(b)
                }))
            }
            Kind::Graph
            | Kind::Pattern
            | Kind::Shape
            | Kind::Structure
            | Kind::Quotation
            | Kind::Triple
            | Kind::Call => {
                // A captured bare parameter must supply an RDF ground term.
                // A field capture constrains a member, never the whole record.
                if matches!(n.kind(), Kind::Graph | Kind::Pattern) && !s.is_empty() {
                    for r in n.descendants().filter(|c| c.kind() == Kind::Reference) {
                        let t = r.first_token()?;
                        if t.kind() != Kind::Capture {
                            continue;
                        }
                        let Some(&v) = s.get(t.text().trim_start_matches('$')) else {
                            continue;
                        };
                        if self.nodes[self.root(v)].is_none() {
                            let term = self.make("Term", vec![]);
                            self.annotated.insert(v);
                            if let Err(err) = self.unify(v, term) {
                                return Some(Err(err));
                            }
                        } else if !matches!(
                            self.sort(v),
                            "Term" | "Int" | "Bool" | "String" | "IRI"
                        ) {
                            return Some(Err("capture requires an RDF term".into()));
                        }
                    }
                }
                if n.kind() == Kind::Call && !s.contains_key(ebo_syntax::first_part(name.text())) {
                    let op = p.native(m, &n.first_child()?)?;
                    let parts = args().collect::<Vec<_>>();
                    if self
                        .plan
                        .as_ref()?
                        .transfers
                        .get(n)
                        .is_some_and(|rule| rule == "domain")
                    {
                        return Some((|| {
                            let inputs = parts
                                .iter()
                                .map(|v| self.expr(p, m, v, s, d + 1))
                                .collect::<Result<Vec<_>>>()?;
                            self.domain_result(&op, &inputs)
                        })());
                    }
                    if let Some(ty) = self.observe_path(p, m, n, s, d, &parts) {
                        if ty.is_ok() {
                            self.contracts.insert(op);
                        }
                        return Some(ty);
                    }
                    if let Some(ty) = self.state_call(p, m, n, s, d, &parts) {
                        if ty.is_ok() {
                            self.contracts.insert(op);
                        }
                        return Some(ty);
                    }
                    if let Some(ty) = self.derivative(p, m, n, s, d, &parts) {
                        if ty.is_ok() {
                            self.contracts.insert(op);
                        }
                        return Some(ty);
                    }
                    if let Some(ty) = self.feature_call(p, m, n, s, d, &parts) {
                        if ty.is_ok() {
                            self.contracts.insert(op);
                        }
                        return Some(ty);
                    }
                    if let Some(ty) = self.finite_choices(p, m, n, s, d, &parts) {
                        if ty.is_ok() {
                            self.contracts.insert(op);
                        }
                        return Some(ty);
                    }
                    if let Some(ty) = self.collection(p, m, n, s, d, &parts) {
                        if ty.is_ok() {
                            self.contracts.insert(op);
                        }
                        return Some(ty);
                    }
                    if let Some(ty) = self.keyed_call(p, m, n, s, d, &parts) {
                        if ty.is_ok() {
                            self.contracts.insert(op);
                        }
                        return Some(ty);
                    }
                    if let Some(ty) = self.transfer(p, m, n, s, d, &parts) {
                        return Some(ty);
                    }
                    // Some overloads constrain only the first argument.
                    // Leave the other arguments for the free-parameter check
                    // below, so an unrelated formal cannot become generic.
                    if !s.is_empty()
                        && !parts
                            .iter()
                            .any(|v| matches!(v.kind(), Kind::Spread | Kind::NamedArgument))
                        && let Some(kind) = contracts::native(&op).and_then(|c| match parts.len() {
                            1 => c.get("unaryFirstKind"),
                            2 => c.get("binaryFirstKind"),
                            3 => c.get("ternaryFirstKind"),
                            _ => None,
                        })
                    {
                        let result = self.expr(p, m, &parts[0], s, d + 1).and_then(|actual| {
                            let expected = self.make(kind, vec![]);
                            self.unify(actual, expected)
                        });
                        if let Err(e) = result {
                            return Some(Err(e));
                        }
                    }
                    match (op.as_str(), parts.as_slice()) {
                        ("rule", [body, head]) if body.kind() == Kind::List => {
                            for triple in body.children().chain(std::iter::once(head.clone())) {
                                if let Err(e) = self.rule_template(&triple, s) {
                                    return Some(Err(e));
                                }
                            }
                        }
                        (_, [input, ..])
                            if contracts::native(&op).is_some_and(|c| !c.preserves.is_empty()) =>
                        {
                            let contract = contracts::native(&op)?;
                            return Some((|| {
                                let ty = self.expr(p, m, input, s, d + 1)?;
                                let Some((kind, params)) = &self.nodes[self.root(ty)] else {
                                    return Err(format!("unresolved input to {op}"));
                                };
                                if !contract.preserves.contains(kind)
                                    || (kind == "DenseTensor" && params.len() != 1)
                                {
                                    return Err(format!("unsupported input {kind} to {op}"));
                                }
                                self.contracts.insert(op);
                                Ok(match contract.get("wrapResult") {
                                    Some(wrapper) => self.make(wrapper, vec![ty]),
                                    None => ty,
                                })
                            })());
                        }
                        (_, [first, second, ..])
                            if !s.is_empty()
                                && contracts::native(&op)
                                    .is_some_and(|c| c.get("firstInputKind").is_some()) =>
                        {
                            let contract = contracts::native(&op)?;
                            return Some((|| {
                                for (arg, key) in
                                    [(first, "firstInputKind"), (second, "secondInputKind")]
                                {
                                    let actual = self.expr(p, m, arg, s, d + 1)?;
                                    let ty = self.make(
                                        contract.get(key).ok_or("missing input kind")?,
                                        vec![],
                                    );
                                    self.unify(actual, ty)?;
                                }
                                self.native_result(p, m, op, &parts)
                                    .ok_or_else(|| "missing result contract".into())
                            })());
                        }
                        ("require", [guard, body, ..]) => {
                            return Some((|| {
                                let cond = self.expr(p, m, guard, s, d + 1)?;
                                let boolean = self.make("Bool", vec![]);
                                self.unify(cond, boolean)?;
                                self.expr(p, m, body, s, d + 1)
                            })());
                        }
                        ("concat", [first, rest @ ..]) => {
                            return Some((|| {
                                let ty = self.expr(p, m, first, s, d + 1)?;
                                for v in rest {
                                    let t = self.expr(p, m, v, s, d + 1)?;
                                    self.unify(ty, t)?;
                                }
                                if matches!(
                                    self.nodes[self.root(ty)].as_ref().map(|(k, _)| k.as_str()),
                                    Some("List" | "String" | "Bytes")
                                ) {
                                    // Concatenation preserves the element type, not
                                    // either argument's length or literal values.
                                    let (name, parts) = self.nodes[self.root(ty)].clone().unwrap();
                                    Ok(self.make(&name, parts))
                                } else {
                                    Err("unresolved concatenation".into())
                                }
                            })());
                        }
                        _ => {}
                    }
                }
                // A native return contract alone cannot infer the domain of
                // an untyped parameter. Do not generalize it to arbitrary T.
                if !s.is_empty()
                    && n.descendants().any(|r| {
                        matches!(r.kind(), Kind::Reference | Kind::Lookup)
                            && r.first_token().is_some_and(|t| {
                                let key = ebo_syntax::first_part(t.text().trim_start_matches('$'));
                                s.get(key)
                                    .is_some_and(|&v| self.nodes[self.root(v)].is_none())
                            })
                    })
                {
                    return None;
                }
                let kind = match n.kind() {
                    Kind::Graph => "Graph",
                    Kind::Pattern
                        if n.children()
                            .any(|c| !matches!(c.kind(), Kind::Fact | Kind::Output)) =>
                    {
                        "Constraint"
                    }
                    Kind::Pattern => "Pattern",
                    Kind::Shape => "Shape",
                    Kind::Structure => "Type",
                    Kind::Quotation => "Syntax",
                    Kind::Triple => "Term",
                    Kind::Call => {
                        if s.contains_key(ebo_syntax::first_part(name.text())) {
                            return None;
                        }
                        let op = p.native(m, &n.first_child()?)?;
                        if let Some(id) = self.contract_result(p, m, n, s, None) {
                            return Some(Ok(id));
                        }
                        if contracts::native(&op)
                            .is_some_and(|c| c.get("readsAnswer") == Some("true"))
                            && n.descendants().any(|r| {
                                r.kind() == Kind::Reference
                                    && r.first_token().is_some_and(|t| {
                                        s.contains_key(ebo_syntax::first_part(t.text()))
                                    })
                            })
                        {
                            return None;
                        }
                        return self
                            .native_result(p, m, op, &args().collect::<Vec<_>>())
                            .map(Ok);
                    }
                    _ => return None,
                };
                Some(Ok(self.make(kind, vec![])))
            }
            _ => None,
        }
    }

    // Training accepts floating leaves only. Unlike differentiation, an
    // optimizer does not promote integer inputs to scalar cotangents.
    fn check_parameters(&self, ty: Id, depth: usize) -> Result<()> {
        if depth > 64 {
            return Err("optimizer parameter budget exceeded".into());
        }
        let (kind, parts) = self.nodes[self.root(ty)]
            .as_ref()
            .ok_or("unresolved optimizer input")?;
        match kind.as_str() {
            "Float" => Ok(()),
            "DenseTensor"
                if self
                    .dtype(ty)
                    .is_some_and(|(_, k)| matches!(k, "Float32" | "Float64")) =>
            {
                Ok(())
            }
            name if (name.starts_with("record:") || name == "List") && !parts.is_empty() => {
                for &field in parts {
                    self.check_parameters(field, depth + 1)?;
                }
                Ok(())
            }
            _ => Err("optimizer needs floating parameters".into()),
        }
    }

    fn state_call(
        &mut self,
        p: &Program,
        m: usize,
        n: &Node,
        s: &Scope,
        d: usize,
        parts: &[Node],
    ) -> Option<Result<Id>> {
        let plan = self.plan.clone()?;
        let rule = plan.transfers.get(n)?.as_str();
        if let ("iterate", [seed, steps, step]) = (rule, parts) {
            return Some((|| {
                let state = self.expr(p, m, seed, s, d + 1)?;
                let count = self.expr(p, m, steps, s, d + 1)?;
                let count = self.settled_input(count, "iteration");
                let index = self.make("Int", vec![]);
                self.unify(count, index)?;
                if let Some(domain) = p
                    .native(m, &n.first_child().unwrap())
                    .and_then(|op| contracts::native(&op))
                    .and_then(|c| c.get("positionDomain"))
                {
                    self.iteration_indices
                        .insert(index, (n.clone(), domain.into()));
                }
                let n = self.shapes.index_constant(count);
                if n == Some(0) {
                    return Ok(state);
                }
                let input = if n == Some(1) {
                    state
                } else {
                    self.without_value(state)
                };
                let next = self.callback(p, m, step, s, d + 1, &[input, index])?;
                self.unify(state, next)?;
                Ok(if n == Some(1) {
                    next
                } else {
                    self.without_value(state)
                })
            })());
        }
        if !matches!(rule, "optimizer" | "restoreState")
            || parts.iter().any(|v| v.kind() == Kind::Spread)
        {
            return None;
        }
        // Keep the ordinary arity contract when the state has no known
        // parameter layout. A free gradient or parameter may not become T.
        let (first, rest) = parts.split_first()?;
        let initialize =
            rule == "optimizer" && rest.iter().all(|v| v.kind() == Kind::NamedArgument);
        if !initialize && (rest.len() != 1 || rest[0].kind() == Kind::NamedArgument) {
            return None;
        }
        if n.descendants().any(|r| {
            matches!(r.kind(), Kind::Reference | Kind::Lookup)
                && r.first_token().is_some_and(|t| {
                    s.get(ebo_syntax::first_part(t.text()))
                        .is_some_and(|&v| self.nodes[self.root(v)].is_none())
                })
        }) {
            return None;
        }
        if n.descendants().any(|r| {
            plan.binders
                .get(&r)
                .is_some_and(|(_, binder)| binder.kind() == Kind::Parameter)
                && r.first_token()
                    .is_some_and(|t| !s.contains_key(ebo_syntax::first_part(t.text())))
        }) {
            self.shapes
                .residuals
                .insert("parameter tree depends on a captured value".into());
            return None;
        }
        Some((|| {
            let actual = self.expr(p, m, first, s, d + 1)?;
            if initialize {
                self.check_parameters(actual, 0)?;
                let tree = self.derivative_tree(actual, 0)?;
                let optimizer = self.make("Optimizer", vec![]);
                self.parameter_trees.insert(optimizer, tree);
                return Ok(optimizer);
            }
            if !matches!(&self.nodes[self.root(actual)],Some((name,_)) if name=="Optimizer") {
                return Err("expected optimizer state".into());
            }
            let other = self.expr(p, m, &rest[0], s, d + 1)?;
            if rule == "restoreState" {
                let bytes = self.make("Bytes", vec![]);
                self.unify(bytes, other)?;
                self.shapes
                    .residuals
                    .insert("training checkpoint must match the supplied state".into());
            } else if let Some(&tree) = self.parameter_trees.get(&self.root(actual)) {
                self.check_seed(tree, other, 0)?;
            }
            Ok(actual)
        })())
    }

    // Follow immutable plan aliases without evaluating the plan. A computed
    // option cannot be replaced by the default, even if its value looks likely.
    fn answer(&mut self, p: &Program, m: usize, n: &Node, depth: usize) -> Option<&'static str> {
        if depth > 64 {
            return None;
        }
        if n.kind() == Kind::Group {
            return self.answer(p, m, &n.first_child()?, depth + 1);
        }
        if n.kind() != Kind::Call {
            let Target::Declaration(id) = p.resolve_expr(m, n).ok()? else {
                return None;
            };
            let b = p.binding(id);
            if b.kind != ebo_modules::KindOfBinding::Value {
                return None;
            }
            return self.answer(p, b.owner, &b.body()?, depth + 1);
        }
        let op = p.native(m, &n.first_child()?)?;
        let c = contracts::native(&op)?;
        self.contracts.insert(op);
        if n.children().any(|v| v.kind() == Kind::Spread) {
            return None;
        }
        if c.get("passesAnswer") == Some("true") {
            return self.answer(p, m, &n.children().nth(1)?, depth + 1);
        }
        if let Some(key) = c.get("answerOption") {
            let mut opt = n.children().filter(|a| {
                a.kind() == Kind::NamedArgument && a.first_token().is_some_and(|t| t.text() == key)
            });
            let value = if let Some(arg) = opt.next() {
                if opt.next().is_some() {
                    return None;
                }
                ebo_modules::string(&arg.first_child()?)?
            } else {
                c.get("defaultAnswer")?.to_owned()
            };
            let (rule, result) = contracts::option(key, &value)?;
            self.contracts.insert(rule.into());
            return Some(result);
        }
        c.get("answerKind")
    }

    // Successful-result contracts for resolved declarations only. Preserve
    // the element type for lists and dense tensors, never a coarse estimate.
    fn native_result(&mut self, p: &Program, m: usize, op: String, parts: &[Node]) -> Option<Id> {
        let contract = contracts::native(&op)?;
        if contract.get("readsAnswer") == Some("true") && parts.len() == 1 {
            let result = self.answer(p, m, &parts[0], 0)?;
            self.contracts.insert(op);
            return Some(self.make(result, vec![]));
        }
        let arity = parts
            .iter()
            .filter(|c| c.kind() != Kind::NamedArgument)
            .count();
        let result = contract.get("resultKind").or_else(|| match arity {
            1 => contract.get("unaryResult"),
            2 => contract.get("binaryResult").or_else(|| {
                if parts[0].kind() == Kind::List {
                    contract.get("listDomainResult")
                } else if contract.get("typeDomainResult").is_some()
                    && p.native(m, &parts[0])
                        .is_some_and(|k| ebo_modules::standard::is_type(&k))
                {
                    contract.get("typeDomainResult")
                } else {
                    None
                }
            }),
            3 => contract.get("ternaryResult"),
            _ => None,
        })?;
        let params = contract
            .get("elementKind")
            .map(|k| self.make(k, vec![]))
            .into_iter()
            .collect();
        self.contracts.insert(op);
        Some(self.make(result, params))
    }

    fn field(&self, ty: Id, key: &str) -> Option<Id> {
        let (name, args) = self.nodes[self.root(ty)].as_ref()?;
        let i = name
            .strip_prefix("record:")?
            .split(',')
            .position(|s| s == key)?;
        args.get(i).copied()
    }

    fn subject_index(&mut self, k: Id) -> Result<Id> {
        if self.nodes[self.root(k)].is_none() {
            let term = self.make("Term", vec![]);
            self.annotated.insert(k);
            self.unify(k, term)?;
        }
        match self.sort(k) {
            "IRI" => (),
            "Term" => {
                self.shapes
                    .residuals
                    .insert("an RDF subject must be an IRI or scoped blank node".into());
            }
            _ => return Err("invalid RDF subject".into()),
        }
        Ok(self.make("Path", vec![]))
    }
    fn index(&mut self, t: Id, k: Id, key: &Node) -> Result<Id> {
        let k = self.settled_input(k, "indexing");
        let source = self.origins.get(&k).copied().unwrap_or(k);
        if let Some(&(guard, yes, no)) = self.guarded_selectors.get(&source)
            && self.shapes.index_constant(yes).is_some()
            && self.shapes.index_constant(no).is_some()
        {
            let a = self.index(t, yes, key)?;
            let b = self.index(t, no, key)?;
            return Ok(self.case(guard, a, b));
        }
        let position = self
            .shapes
            .index_constant(source)
            .or_else(|| key.to_string().parse::<usize>().ok());
        let Some((name, args)) = &self.nodes[self.root(t)] else {
            if let Some(op) = self
                .plan
                .as_ref()
                .and_then(|plan| plan.source_constraints.get(key))
            {
                self.domains.checks.push((t, op.clone()));
                return self.subject_index(k);
            }
            return self.indexed_result(t, k, key, position);
        };
        if let Some(policy) = contracts::native(name).and_then(|c| c.get("indexPolicy")) {
            self.contracts.insert(name.clone());
            match policy {
                "subjectOrTriple" if self.sort(k) == "Int" => {
                    let term = self.make("Term", vec![]);
                    let list = self.make("List", vec![term]);
                    self.shapes.remember_length(list, 3);
                    return Ok(list);
                }
                "subjectOrTriple"
                    if self.nodes[self.root(k)].is_none()
                        && !self
                            .plan
                            .as_ref()
                            .is_some_and(|plan| plan.subject_keys.contains(key)) =>
                {
                    return self.indexed_result(t, k, key, position);
                }
                "subject" | "subjectOrTriple" => return self.subject_index(k),
                "axisKey" if args.len() == 1 => {
                    let item = args[0];
                    self.require_ground_key(k)?;
                    self.shapes
                        .residuals
                        .insert("mapped key must belong to its source axis".into());
                    return Ok(item);
                }
                "term" | "rowKey" => {
                    let int = self.make("Int", vec![]);
                    self.unify(k, int)?;
                    let term = self.make("Term", vec![]);
                    if policy == "term" {
                        return Ok(term);
                    }
                    let origin = self.origins.get(&t).unwrap_or(&t);
                    let Some(cols) = self
                        .row_sources
                        .get(origin)
                        .and_then(|src| self.plan.as_ref()?.columns.get(src))
                        .map(|v| v.len())
                    else {
                        return self.indexed_result(t, k, key, position);
                    };
                    if cols == 1 {
                        return Ok(term);
                    }
                    let list = self.make("List", vec![term]);
                    self.shapes.remember_length(list, cols);
                    return Ok(list);
                }
                "sequence" => (),
                _ => return Err("unsupported index policy".into()),
            }
        }
        if matches!(name.as_str(), "Tuple" | "FixedList" | "List" | "Bytes") {
            let length = match name.as_str() {
                "Tuple" | "FixedList" => Some(args.len()),
                _ => self
                    .shapes
                    .known_length(self.origins.get(&t).copied().unwrap_or(t)),
            };
            self.shapes.sequence_index(source, length, position)?;
        }
        if position.is_none() && matches!(name.as_str(), "Tuple" | "FixedList") {
            let int = self.make("Int", vec![]);
            self.unify(k, int)?;
            return self.indexed_result(t, k, key, None);
        }
        match name.as_str() {
            "DenseTensor" => self.dense_index(t, k, key),
            "FixedList" => position
                .and_then(|i| args.get(i).copied())
                .ok_or_else(|| "unknown fixed-list index".into()),
            "Bytes" => {
                let int = self.make("Int", vec![]);
                self.unify(k, int)?;
                Ok(self.make("Int", vec![]))
            }
            "List" if args.len() == 1 => {
                if let Some(index) = position
                    && let Some(slots) = self
                        .elements
                        .get(self.origins.get(&t).unwrap_or(&t))
                        .or_else(|| self.positions.get(&self.root(t)))
                {
                    return slots
                        .get(index)
                        .copied()
                        .ok_or_else(|| "list index out of bounds".into());
                }
                let elem = args[0];
                let int = self.make("Int", vec![]);
                self.unify(k, int)?;
                if let Some(i) = position
                    && let Some(dim) = self
                        .shapes
                        .index_value(*self.origins.get(&t).unwrap_or(&t), i)?
                {
                    let v = self.make("Int", vec![]);
                    self.shapes.set_value(v, dim);
                    return Ok(v);
                }
                Ok(elem)
            }
            "Tuple" => position
                .and_then(|i| args.get(i).copied())
                .ok_or_else(|| "unknown tuple index".into()),
            _ => Err(format!("unsupported index on {name}")),
        }
    }
}
