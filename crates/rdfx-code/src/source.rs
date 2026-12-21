//! Inert, source-addressed syntax for the first self-hosted fragment.
//! Resolve references by occurrence without forcing their targets. The reader
//! emits no type or opcode facts and cannot load imports or evaluate calls.
use crate::content_id;
use oxrdf::NamedNode;
use rdfx_syntax::{Entry, Kind, Node, parse};
use serde_json::{Value as Json, json};
use std::{collections::BTreeMap, sync::Arc};

pub const NS: &str = "urn:rdfx:syntax:";
pub const MAX_NODES: usize = 256;
pub const MAX_BYTES: usize = 65_536;
type Result<T> = std::result::Result<T, String>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Form {
    Integer(i64),
    Boolean(bool),
    Reference(usize),
    Add(usize, usize),
    Multiply(usize, usize),
    Equal(usize, usize),
}

impl Form {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Integer(_) => "Integer",
            Self::Boolean(_) => "Boolean",
            Self::Reference(_) => "Reference",
            Self::Add(..) => "Add",
            Self::Multiply(..) => "Multiply",
            Self::Equal(..) => "Equal",
        }
    }
    pub fn links(&self) -> Vec<(&'static str, usize)> {
        match *self {
            Self::Integer(_) | Self::Boolean(_) => vec![],
            Self::Reference(i) => vec![("target", i)],
            Self::Add(l, r) | Self::Multiply(l, r) | Self::Equal(l, r) => {
                vec![("left", l), ("right", r)]
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct Expression {
    pub form: Form,
    pub span: [u32; 2],
    pub id: Arc<NamedNode>,
}

#[derive(Clone, Debug)]
pub struct Syntax {
    digest: String,
    nodes: Vec<Expression>,
    bindings: BTreeMap<String, usize>,
    root: usize,
}

fn location(n: &Node) -> u32 {
    n.text_range().start().into()
}
fn error(n: &Node, msg: &str) -> String {
    format!("source byte {}: {msg}", location(n))
}
fn ungroup(mut n: Node) -> Node {
    while n.kind() == Kind::Group {
        n = n.first_child().expect("parsed group");
    }
    n
}
fn expression(n: &Node) -> bool {
    matches!(n.kind(), Kind::Literal | Kind::Binary | Kind::Reference)
}

impl Syntax {
    pub fn parse(source: &str) -> Result<Self> {
        if source.len() > MAX_BYTES {
            return Err("source exceeds 64 KiB".into());
        }
        let parsed = parse(source, Entry::Program);
        if let Some(d) = parsed.diagnostics.first() {
            return Err(format!(
                "source byte {}: {}",
                u32::from(d.range.start()),
                d.message
            ));
        }
        let root = parsed.root();
        let mut statements: Vec<_> = root.children().collect();
        let last = ungroup(statements.pop().ok_or("expected one final expression")?);
        if !expression(&last) {
            return Err(error(&last, "expected one final scalar expression"));
        }
        let mut bindings = BTreeMap::new();
        let mut raw = vec![];
        let mut offsets = BTreeMap::new();
        let mut collect = |n: &Node| -> Result<usize> {
            let first = raw.len();
            for child in n.descendants() {
                if child.kind() == Kind::Group {
                    continue;
                }
                if !expression(&child) {
                    return Err(error(&child, "unsupported syntax in scalar fragment"));
                }
                if raw.len() >= MAX_NODES {
                    return Err("source exceeds 256 expression nodes".into());
                }
                offsets.insert(
                    (location(&child), u32::from(child.text_range().end())),
                    raw.len(),
                );
                raw.push(child);
            }
            Ok(first)
        };
        for statement in statements {
            if statement.kind() != Kind::Definition || statement.children().count() != 1 {
                return Err(error(
                    &statement,
                    "expected a simple unannotated definition",
                ));
            }
            let name = statement
                .first_token()
                .ok_or("missing definition name")?
                .text()
                .to_string();
            let body = ungroup(statement.first_child().ok_or("missing definition body")?);
            let ix = collect(&body)?;
            if bindings.insert(name, ix).is_some() {
                return Err(error(&statement, "duplicate definition"));
            }
        }
        let root = collect(&last)?;
        let digest = content_id(source.as_bytes());
        let index = |n: Node| -> Result<usize> {
            let n = ungroup(n);
            offsets
                .get(&(location(&n), u32::from(n.text_range().end())))
                .copied()
                .ok_or_else(|| error(&n, "missing operand"))
        };
        let mut nodes = vec![];
        for n in raw {
            let t = n.first_token().ok_or("missing token")?;
            let form = match n.kind() {
                Kind::Literal if n.children().next().is_none() => match t.kind() {
                    Kind::Number if t.text().bytes().all(|c| c.is_ascii_digit()) => Form::Integer(
                        t.text()
                            .parse()
                            .map_err(|_| error(&n, "integer literal exceeds i64"))?,
                    ),
                    Kind::Bool => Form::Boolean(t.text() == "true"),
                    _ => return Err(error(&n, "expected an unsigned integer literal or Boolean")),
                },
                Kind::Reference if t.kind() == Kind::Name && n.text() == t.text() => {
                    Form::Reference(
                        *bindings
                            .get(t.text())
                            .ok_or_else(|| error(&n, "unresolved local name"))?,
                    )
                }
                Kind::Binary => {
                    let op = n
                        .children_with_tokens()
                        .filter_map(|e| e.into_token())
                        .find(|t| !matches!(t.kind(), Kind::Space | Kind::Comment))
                        .ok_or("missing operator")?;
                    let l = index(n.first_child().ok_or("missing left operand")?)?;
                    let r = index(n.last_child().ok_or("missing right operand")?)?;
                    match op.text() {
                        "+" => Form::Add(l, r),
                        "*" => Form::Multiply(l, r),
                        "==" => Form::Equal(l, r),
                        _ => return Err(error(&n, "supported operators are +, * and ==")),
                    }
                }
                _ => return Err(error(&n, "unsupported scalar syntax")),
            };
            let span = [location(&n), n.text_range().end().into()];
            let id = Arc::new(vocab(&format!("{digest}:n{}", nodes.len())));
            nodes.push(Expression { form, span, id });
        }
        Ok(Self {
            digest,
            nodes,
            bindings,
            root,
        })
    }
    pub fn root(&self) -> usize {
        self.root
    }
    pub fn nodes(&self) -> &[Expression] {
        &self.nodes
    }
    pub fn digest(&self) -> &str {
        &self.digest
    }
    pub fn bindings(&self) -> &BTreeMap<String, usize> {
        &self.bindings
    }
    pub fn report(&self) -> Json {
        let nodes=self.nodes.iter().map(|n| json!({"id":n.id.as_str(),"kind":n.form.kind(),"span":n.span,"links":n.form.links()})).collect::<Vec<_>>();
        json!({"kind":"syntax","source":self.digest,"root":self.root,"bindings":self.bindings,"nodes":nodes})
    }
    /// Canonical assertion order for proof premise IDs, independent of any
    /// RDF store or optimizer. The document root precedes occurrence facts.
    pub fn rows(&self) -> Vec<[String; 3]> {
        let mut rows = vec![[
            format!("{NS}{}", self.digest),
            format!("{NS}root"),
            self.nodes[self.root].id.as_str().to_owned(),
        ]];
        for n in &self.nodes {
            let mut add = |p: &str, value: NamedNode| {
                rows.push([
                    n.id.as_str().to_owned(),
                    format!("{NS}{p}"),
                    value.as_str().to_owned(),
                ])
            };
            add("kind", vocab(n.form.kind()));
            for (role, i) in n.form.links() {
                add(role, (*self.nodes[i].id).clone());
            }
            match n.form {
                Form::Integer(v) => add("value", vocab(&format!("int:{v}"))),
                Form::Boolean(v) => add("value", vocab(&format!("bool:{v}"))),
                _ => (),
            }
        }
        rows
    }
}

fn vocab(local: &str) -> NamedNode {
    NamedNode::new_unchecked(format!("{NS}{local}"))
}
