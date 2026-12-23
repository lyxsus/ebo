//! Quote scalar syntax without running or resolving the function body.
use super::*;
use crate::exact::{binary, parse_number};
use ebo_modules::{Binding, Program};
use ebo_syntax::{Kind, Node};

impl Description {
    pub(crate) fn exists(d: Domain, lambda: &Node) -> Result<Self> {
        if lambda.kind() != Kind::Lambda {
            return Err("exists expects a single-argument lambda".into());
        }
        let p = Parameter {
            label: lambda.first_token().unwrap().text().into(),
            domain: Some(d),
        };
        Self::quote(
            Form::Exists,
            vec![p],
            BTreeMap::new(),
            lambda.first_child().unwrap(),
        )
    }
    pub(crate) fn function(
        program: &Program,
        b: &Binding,
        captures: BTreeMap<String, Atom>,
    ) -> Result<Self> {
        let groups: Vec<_> = b
            .statement
            .children()
            .filter(|n| n.kind() == Kind::Parameters)
            .collect();
        if groups.len() != 1 || b.annotation().is_some() {
            return Err(
                "portable functions take one argument group and no return annotation".into(),
            );
        }
        let mut params = vec![];
        for p in groups[0].children() {
            let domain = p
                .first_child()
                .map(|ty| {
                    Domain::named(&ty.first_child().unwrap().to_string())
                        .ok_or("expected a scalar domain")
                })
                .transpose()?;
            params.push(Parameter {
                label: p.first_token().unwrap().text().into(),
                domain,
            });
        }
        let body = b.body().ok_or("missing function body")?;
        if body.descendants().any(|n| n.kind() == Kind::Call)
            && program.module(b.owner).locals.contains_key("if")
        {
            return Err("cannot quote a shadowed conditional".into());
        }
        Self::quote(Form::Function, params, captures, body)
    }
    fn quote(
        form: Form,
        params: Vec<Parameter>,
        captures: BTreeMap<String, Atom>,
        body: Node,
    ) -> Result<Self> {
        let mut slots: BTreeMap<_, _> = params
            .iter()
            .enumerate()
            .map(|(i, p)| (p.label.clone(), format!("@{i}")))
            .collect();
        slots.extend(captures.keys().map(|k| (k.clone(), format!("#{k}"))));
        Self::new(form, params, captures, read(&body, &slots, 0)?)
    }
}

fn read(node: &Node, slots: &BTreeMap<String, String>, depth: usize) -> Result<Expr> {
    if depth >= 80 {
        return Err("quotation depth exceeds 80".into());
    }
    let first = node.first_token().unwrap();
    let text = first.text();
    let op = match node.kind() {
        Kind::Group => return read(&node.first_child().unwrap(), slots, depth + 1),
        Kind::Literal if node.first_child().is_none() => {
            return Ok(Expr::constant(match first.kind() {
                Kind::Number => parse_number(text).map_err(|e| e.to_string())?,
                Kind::Bool => Atom::Bool(text == "true"),
                _ => return Err("expected a portable scalar literal".into()),
            }));
        }
        Kind::Reference if first.kind() == Kind::Var => return Ok(Expr::variable(text, "<free>")),
        Kind::Reference if first.kind() == Kind::Name => {
            let slot = slots
                .get(text)
                .ok_or_else(|| format!("provide explicit capture {text}"))?;
            return Ok(Expr::variable(slot, "<slot>"));
        }
        Kind::Call
            if !slots.contains_key("if")
                && node
                    .first_child()
                    .is_some_and(|n| n.kind() == Kind::Reference && n.to_string() == "if")
                && node.children().count() == 4 =>
        {
            let branches = node
                .children()
                .skip(1)
                .map(|n| read(&n, slots, depth + 1))
                .collect::<Result<_>>()?;
            return Expr::new(Op::If, branches, "<quoted>").map_err(|e| e.to_string());
        }
        Kind::Choice => Op::If,
        Kind::Binary => {
            let token = node
                .children_with_tokens()
                .filter_map(|e| e.into_token())
                .find(|t| !matches!(t.kind(), Kind::Space | Kind::Comment))
                .unwrap();
            binary(token.text()).ok_or("unsupported binary operator")?
        }
        Kind::Unary => match first.kind() {
            Kind::Bang => Op::Not,
            Kind::Minus => Op::Neg,
            _ => Op::Pos,
        },
        _ => {
            return Err(
                "portable quotation accepts only scalar operators and slot references".into(),
            );
        }
    };
    let args = node
        .children()
        .map(|child| read(&child, slots, depth + 1))
        .collect::<Result<_>>()?;
    Expr::new(op, args, "<quoted>").map_err(|e| e.to_string())
}
