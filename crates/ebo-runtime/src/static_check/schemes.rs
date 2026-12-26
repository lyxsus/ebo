//! Rank-one inference over the pure expression fragment. Each reference to
//! a closed definition gets fresh variables. Lambda parameters stay monomorphic.
use super::{Sort, UNKNOWN, accepts_other, arithmetic, constant_guard, literal, operator};
use ebo_modules::{BindingId, Program, Target};
use ebo_syntax::{Kind, Node};
use std::collections::BTreeMap;

type Result<T> = std::result::Result<T, String>;
type Id = usize;
type Scope = BTreeMap<String, Id>;
#[derive(Default)]
struct Types {
    nodes: Vec<Option<(String, Vec<Id>)>>,
    parent: Vec<Id>,
    active: BTreeMap<BindingId, Id>,
    // Only declared parameter contracts admit coercions. A variable
    // monomorphized at an earlier use must still unify exactly.
    annotated: std::collections::BTreeSet<Id>,
    // A lambda can be visited before its caller supplies concrete operands.
    arithmetic: Vec<(Kind, Id, Id, Id)>,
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
            if self.occurs(a, b) {
                return Err("infinite type".into());
            }
            if let (Some((f, x)), Some((g, y))) = (&self.nodes[a], &self.nodes[b]) {
                if f != g || x.len() != y.len() {
                    return Err(format!("incompatible types {f} and {g}"));
                }
                pairs.extend(x.iter().copied().zip(y.iter().copied()));
            }
            self.parent[a] = b;
        }
        Ok(())
    }
    fn binding(&mut self, p: &Program, id: Id, depth: usize) -> Result<Id> {
        if let Some(&t) = self.active.get(&id) {
            return Ok(t);
        }
        let b = p.binding(id);
        let t = self.var();
        self.active.insert(id, t);
        let mut scope = Scope::new();
        let mut args = vec![];
        for param in b.parameters() {
            let x = self.var();
            if let Some(n) = param
                .parent()
                .and_then(|v| v.first_child())
                .and_then(|a| a.first_child())
            {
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
            scope.insert(param.text().into(), x);
            args.push(x);
        }
        let mut result = self.expr(
            p,
            b.owner,
            &b.body().ok_or("no definition body")?,
            &scope,
            depth + 1,
        )?;
        if let Some(ann) = b.annotation().and_then(|a| a.first_child()) {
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
        let signature = if b.kind == ebo_modules::KindOfBinding::Function {
            args.push(result);
            self.make("fn", args)
        } else {
            result
        };
        self.unify(t, signature)?;
        self.active.remove(&id);
        Ok(t)
    }
    fn apply(&mut self, function: Id, actuals: &[Id]) -> Result<Id> {
        if let Some((name, signature)) = &self.nodes[self.root(function)]
            && name == "fn"
            && signature.len() == actuals.len() + 1
        {
            let mut params = signature.clone();
            let result = params.pop().unwrap();
            for (formal, &actual) in params.into_iter().zip(actuals) {
                if self.annotated.contains(&formal)
                    && accepts_other(self.sort(formal), self.sort(actual))
                {
                    continue;
                }
                self.unify(formal, actual)?;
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
        Ok(self.make(sort, vec![]))
    }

    fn expr(&mut self, p: &Program, m: usize, n: &Node, s: &Scope, d: usize) -> Result<Id> {
        if d > 96 || self.nodes.len() > 16384 {
            return Err("inference budget exceeded".into());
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
                    let t = self.var();
                    for i in items {
                        self.unify(t, i)?
                    }
                    return Ok(self.make("List", vec![t]));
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
        if let Some(value) = constant_guard(guard) {
            return self.expr(p, m, if value { yes } else { no }, s, d + 1);
        }
        let condition = self.expr(p, m, guard, s, d + 1)?;
        let boolean = self.make("Bool", vec![]);
        self.unify(condition, boolean)?;
        let yes = self.expr(p, m, yes, s, d + 1)?;
        let no = self.expr(p, m, no, s, d + 1)?;
        self.unify(yes, no)?;
        Ok(yes)
    }

    fn sort(&self, id: Id) -> Sort {
        let Some((name, _)) = &self.nodes[self.root(id)] else {
            return UNKNOWN;
        };
        match name.as_str() {
            "fn" => "Function",
            "Tuple" => "Tuple",
            "List" => "List",
            "Float" => "Float",
            "Decimal" => "Decimal",
            n if n.starts_with("record:") => "Record",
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
            return Ok(names.entry(t).or_insert_with(|| format!("T{i}")).clone());
        };
        let mut args = args
            .iter()
            .map(|&a| self.render(a, names, budget))
            .collect::<Result<Vec<_>>>()?;
        Ok(if name == "fn" {
            let result = args.pop().unwrap();
            format!("({}) -> {result}", args.join(", "))
        } else if let Some(labels) = name.strip_prefix("record:") {
            let fields = labels
                .split(',')
                .zip(args)
                .map(|(key, value)| format!("{key}: {value}"))
                .collect::<Vec<_>>();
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
    let mut types = Types::default();
    let function = p.binding(id).kind == ebo_modules::KindOfBinding::Function;
    let id = types.binding(p, id, 0)?;
    // Constraints in a function body may precede the call's arguments.
    // Bound the number of passes just like structural inference depth.
    for _ in 0..96 {
        let pending = types.arithmetic.len();
        if pending == 0 {
            break;
        }
        for (op, a, b, out) in std::mem::take(&mut types.arithmetic) {
            if types.sort(a) == UNKNOWN || types.sort(b) == UNKNOWN {
                types.arithmetic.push((op, a, b, out));
                continue;
            }
            let number = types.operation(op, a, b)?;
            types.unify(out, number)?;
        }
        if types.arithmetic.len() == pending {
            return Err("unresolved arithmetic operands".into());
        }
    }
    if !types.arithmetic.is_empty() {
        return Err("inference budget exceeded".into());
    }
    Ok(Signature {
        types,
        id,
        function,
    })
}
