//! Rank-one inference over the pure expression fragment. Each reference to
//! a closed definition gets fresh variables. Lambda parameters stay monomorphic.
use crate::app::{Result, link};
use ebo_modules::{BindingId, Program, Target};
use ebo_syntax::{Kind, Node};
use std::collections::BTreeMap;
type Id = usize;
type Scope = BTreeMap<String, Id>;
#[derive(Default)]
struct Types {
    nodes: Vec<Option<(String, Vec<Id>)>>,
    parent: Vec<Id>,
    active: BTreeMap<BindingId, Id>,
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
                let ann = self.make(&name, vec![]);
                self.unify(x, ann)?
            }
            scope.insert(param.text().into(), x);
            args.push(x);
        }
        let result = self.expr(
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
            let annotation = self.make(&name, vec![]);
            self.unify(result, annotation)?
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
    fn expr(&mut self, p: &Program, m: usize, n: &Node, s: &Scope, d: usize) -> Result<Id> {
        if d > 96 || self.nodes.len() > 16384 {
            return Err("inference budget exceeded".into());
        }
        let token = n.first_token().ok_or("missing expression")?;
        let children = n.children().collect::<Vec<_>>();
        let mut sub = |node: &Node| self.expr(p, m, node, s, d + 1);
        match n.kind() {
            Kind::Literal => Ok(self.make(
                match token.kind() {
                    Kind::Bool => "Bool",
                    Kind::StringLit => "String",
                    Kind::Number if !token.text().contains(['.', 'E', 'e']) => "Int",
                    _ => return Err("unsupported literal".into()),
                },
                vec![],
            )),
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
            Kind::Call
                if !s.contains_key(children[0].first_token().unwrap().text())
                    && matches!(p.native(m, &children[0]).as_deref(), Some("if" | "map")) =>
            {
                let args = children[1..]
                    .iter()
                    .map(&mut sub)
                    .collect::<Result<Vec<_>>>()?;
                match (p.native(m, &children[0]).as_deref(), args.as_slice()) {
                    (Some("if"), [condition, yes, no]) => {
                        let boolean = self.make("Bool", vec![]);
                        self.unify(*condition, boolean)?;
                        self.unify(*yes, *no)?;
                        Ok(*yes)
                    }
                    (Some("map"), [mapper, items]) => {
                        let a = self.var();
                        let b = self.var();
                        let function = self.make("fn", vec![a, b]);
                        let list = self.make("List", vec![a]);
                        self.unify(*mapper, function)?;
                        self.unify(*items, list)?;
                        Ok(self.make("List", vec![b]))
                    }
                    _ => Err("incorrect argument count".into()),
                }
            }
            Kind::Choice => {
                let parts = children.iter().map(&mut sub).collect::<Result<Vec<_>>>()?;
                let boolean = self.make("Bool", vec![]);
                self.unify(parts[0], boolean)?;
                self.unify(parts[1], parts[2])?;
                Ok(parts[1])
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
                let result = self.var();
                let mut args = items[1..].to_vec();
                args.push(result);
                let f = self.make("fn", args);
                self.unify(items[0], f)?;
                Ok(result)
            }
            _ => Err(format!("outside inference fragment: {:?}", n.kind())),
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
pub fn run(args: Vec<String>) -> Result<bool> {
    let [path, name] = args.as_slice() else {
        return Err(crate::USAGE.into());
    };
    let p = link(path)?;
    let mut types = Types::default();
    let id = *p.module(0).locals.get(name).ok_or("unknown name")?;
    let t = types.binding(&p, id, 0)?;
    println!(
        "{name}: {}",
        types.render(t, &mut BTreeMap::new(), &mut 512)?
    );
    Ok(true)
}
