//! First-order specialization. The application never runs. Local parameters
//! become edges to one argument, even when the parameter occurs twice.
use ebo_modules::{BindingId, KindOfBinding, Program, Source};
use ebo_syntax::{Kind, Node};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
type Result<T> = std::result::Result<T, String>;

#[derive(Debug, Serialize)]
pub struct Row {
    pub op: &'static str,
    pub left: usize,
    pub right: usize,
    pub number: i64,
    pub start: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub binder: Option<u32>,
}

struct Reader {
    program: Program,
    rows: Vec<Row>,
    values: BTreeMap<BindingId, usize>,
    active: BTreeSet<BindingId>,
}

pub fn read(text: &str, selected: &str) -> Result<Vec<Row>> {
    build(text, selected, false)
}

pub fn build(text: &str, selected: &str, open: bool) -> Result<Vec<Row>> {
    if text.len() > 65536 {
        return Err("source exceeds 64 KiB".into());
    }
    let program = Program::link(Source::new("input.ebo", text), |_, _| {
        Err("imports unsupported".into())
    })
    .map_err(|e| e.to_string())?;
    if program.module(0).root.children().any(|n| {
        n.kind() != Kind::Definition
            || n.descendants().any(|c| {
                !matches!(
                    c.kind(),
                    Kind::Definition
                        | Kind::Parameters
                        | Kind::Parameter
                        | Kind::Binary
                        | Kind::Literal
                        | Kind::Call
                        | Kind::Reference
                        | Kind::Group
                )
            })
    }) {
        return Err("expected plain scalar definitions".into());
    }
    let mut reader = Reader {
        program,
        rows: vec![],
        values: BTreeMap::new(),
        active: BTreeSet::new(),
    };
    let args = if open {
        let id = *reader
            .program
            .module(0)
            .locals
            .get(selected)
            .ok_or("missing function")?;
        let params = reader.program.binding(id).parameters();
        if !(1..=8).contains(&params.len()) {
            return Err("expected one to eight open parameters".into());
        }
        for (i, p) in params.iter().enumerate() {
            let start = p.text_range().start().into();
            reader.rows.push(Row {
                op: "input",
                left: 0,
                right: 0,
                number: i as i64,
                start,
                binder: Some(start),
            });
        }
        Some((0..params.len()).collect())
    } else {
        None
    };
    reader.binding(selected, args, 0)?;
    Ok(reader.rows)
}

impl Reader {
    fn binding(
        &mut self,
        name: &str,
        arg: Option<Vec<usize>>,
        depth: usize,
    ) -> Result<(usize, u32)> {
        let id = *self
            .program
            .module(0)
            .locals
            .get(name)
            .ok_or_else(|| format!("unknown binding {name}"))?;
        let b = self.program.binding(id);
        let pos = b.name.text_range().start().into();
        let params = b.parameters();
        if b.statement
            .children()
            .filter(|c| c.kind() == Kind::Parameters)
            .count()
            > 1
        {
            return Err("curried functions unsupported".into());
        }
        let env: Vec<_> = match (b.kind, &arg, params.as_slice()) {
            (KindOfBinding::Value, None, []) => vec![],
            (KindOfBinding::Function, Some(args), ps)
                if !args.is_empty() && args.len() == ps.len() =>
            {
                ps.iter().cloned().zip(args.iter().copied()).collect()
            }
            _ => {
                return Err(format!(
                    "expected a scalar or matching first-order call at {name}"
                ));
            }
        };
        if let Some(i) = self.values.get(&id) {
            return Ok((*i, pos));
        }
        if !self.active.insert(id) {
            return Err(format!("cycle at {name}"));
        }
        let ix = self.expr(b.body().ok_or("missing body")?, &env, depth + 1)?;
        self.active.remove(&id);
        if arg.is_none() {
            self.values.insert(id, ix);
        }
        Ok((ix, pos))
    }

    fn expr(&mut self, n: Node, env: &[(ebo_syntax::Token, usize)], depth: usize) -> Result<usize> {
        if depth > 32 {
            return Err("specialization depth exceeded".into());
        }
        let mut row = Row {
            op: "literal",
            left: 0,
            right: 0,
            number: 0,
            start: n.text_range().start().into(),
            binder: None,
        };
        let mut kids = n.children();
        let first = n.first_token().ok_or("empty expression")?;
        match n.kind() {
            Kind::Group => return self.expr(kids.next().ok_or("empty group")?, env, depth + 1),
            Kind::Literal
                if first.kind() == Kind::Number
                    && first.text().bytes().all(|x| x.is_ascii_digit())
                    && n.text() == first.text() =>
            {
                row.number = first.text().parse().map_err(|_| "expected i64 literal")?;
            }
            Kind::Binary => {
                row.op = match n
                    .children_with_tokens()
                    .filter_map(|e| e.into_token())
                    .find(|t| !matches!(t.kind(), Kind::Space | Kind::Comment))
                    .map(|t| t.kind())
                {
                    Some(Kind::Plus) => "add",
                    Some(Kind::Star) => "mul",
                    _ => return Err("unsupported arithmetic".into()),
                };
                row.left = self.expr(kids.next().ok_or("missing left")?, env, depth + 1)?;
                row.right = self.expr(kids.next().ok_or("missing right")?, env, depth + 1)?;
            }
            Kind::Reference | Kind::Call if first.kind() == Kind::Name => {
                let call = n.kind() == Kind::Call;
                let callee = if call {
                    kids.next().ok_or("missing callee")?
                } else {
                    n.clone()
                };
                if callee.kind() != Kind::Reference || callee.text() != first.text() {
                    return Err("expected simple name".into());
                }
                let local = env.iter().find(|(p, _)| p.text() == first.text());
                let (target, pos) = if let Some((p, i)) = local {
                    if call {
                        return Err("dynamic call".into());
                    }
                    row.op = "parameter";
                    (*i, p.text_range().start().into())
                } else {
                    let arg = if call {
                        row.op = "inline";
                        Some(
                            kids.map(|x| self.expr(x, env, depth + 1))
                                .collect::<Result<Vec<_>>>()?,
                        )
                    } else {
                        row.op = "reference";
                        None
                    };
                    self.binding(first.text(), arg, depth)?
                };
                row.left = target;
                row.binder = Some(pos);
            }
            _ => return Err(format!("unsupported expression at {}", row.start)),
        }
        let ix = self.rows.len();
        if ix >= 48 {
            return Err("selected graph exceeds 48 nodes".into());
        }
        self.rows.push(row);
        Ok(ix)
    }
}

// The optimizer consumes ordinary RDF. Replay never trusts this projection.
pub fn graph(src: &str, target: &str, rows: &[Row]) -> ebo_runtime::program::Value {
    use ebo_runtime::{program::Value, view::Data};
    use oxrdf::{Literal, NamedNode, Triple};
    let base = format!(
        "urn:ebo:specialization:{}:{}:",
        ebo_modules::content_id(src.as_bytes()),
        ebo_modules::content_id(target.as_bytes())
    );
    let id = |i: usize| NamedNode::new_unchecked(format!("{base}{i}"));
    let key = |name: &str| NamedNode::new_unchecked(format!("urn:ebo:resolved:{name}"));
    let mut facts = vec![];
    facts.push(Triple::new(
        NamedNode::new_unchecked(format!("{base}program")),
        key("result"),
        id(rows.len() - 1),
    ));
    for (i, n) in rows.iter().enumerate() {
        let mut add =
            |name: &str, object: oxrdf::Term| facts.push(Triple::new(id(i), key(name), object));
        add("index", Literal::from(i as i64).into());
        add("op", Literal::new_simple_literal(n.op).into());
        add("start", Literal::from(n.start as i64).into());
        if let Some(k) = n.binder {
            add(
                "binder",
                NamedNode::new_unchecked(format!("{base}binding:{k}")).into(),
            )
        }
        if matches!(n.op, "literal" | "input") {
            add("number", Literal::from(n.number).into())
        } else {
            add("left", id(n.left).into());
            add("dependsOn", id(n.left).into());
        }
        if matches!(n.op, "add" | "mul") {
            add("right", id(n.right).into());
            add("dependsOn", id(n.right).into());
        }
    }
    Value::Graph(std::rc::Rc::new(Data::new(
        base,
        ebo_data::Dataset::from_triples(facts),
    )))
}
