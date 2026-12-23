use super::{Engine, Env, Value, names::same};
use crate::{
    algebra::{Operator, Plan},
    logic::replay::Question,
    view::Data,
};
use ebo_core::{Located, lower_body};
use ebo_data::Dataset;
use ebo_modules::{Result, string};
use ebo_syntax::{Diagnostic, Kind, Node};
use std::{collections::HashMap, rc::Rc};

impl Engine<'_> {
    fn constant(&mut self, env: &Env, node: &Node) -> Result<crate::Ground> {
        if matches!(node.kind(), Kind::Literal | Kind::Triple) {
            let mut names = HashMap::new();
            for reference in node.descendants().filter(|n| n.kind() == Kind::Reference) {
                names.insert(reference.text_range(), self.rdf(env, &reference)?);
            }
            return Dataset::constant(node, names).map(Into::into).map_err(|d| {
                self.program
                    .module(self.module_of(env.instance))
                    .source
                    .diagnostic(d)
            });
        }
        if node.kind() == Kind::Reference && node.first_token().unwrap().kind() == Kind::Capture {
            let v = self.reference(env, node, node.first_token().unwrap().text(), true)?;
            return v
                .as_ground()
                .ok_or_else(|| self.error(env, node, "R002", "capture requires an RDF term"));
        }
        self.rdf(env, node).map(crate::Ground::Iri)
    }

    pub(super) fn expression(&mut self, env: &Env, node: &Node) -> Result<Value> {
        let first = node.first_token().unwrap();
        match node.kind() {
            Kind::Quotation => {
                let text = first.next_token().unwrap();
                let tree = crate::syntax_graph::ResourceSyntax::expression(text.text())
                    .map_err(|e| self.error(env, node, "K001", e))?;
                Ok(Value::ResourceSyntax(Rc::new(tree)))
            }
            Kind::ArgumentSlot => Ok(env.slots[first.text().parse::<usize>().unwrap()].clone()),
            Kind::Reference if first.kind() == Kind::Var => Ok(Value::Residual(
                crate::exact::Expr::variable(first.text(), self.site(env, node)),
            )),
            Kind::Reference if first.kind() == Kind::Blank => Err(self.error(
                env,
                node,
                "R002",
                "blank labels belong to a single graph. Use a logical variable",
            )),
            Kind::Reference => self.reference(env, node, first.text(), false),
            Kind::Import => {
                let m = self.program.module(self.module_of(env.instance));
                Ok(Value::Module(m.imports[&node.text_range()]))
            }
            Kind::Tuple | Kind::Record => self.product_value(env, node),
            Kind::Projection | Kind::Select => self.selector(env, node),
            Kind::Block => self.block(env, node),
            Kind::Lookup => {
                let ns = self.reference(env, node, first.text(), false)?;
                let key = self.eval(env, &node.first_child().unwrap())?;
                self.computed_selector(env, node, ns, key)
            }
            Kind::Triple => self.constant(env, node).map(Value::Term),
            Kind::Literal if first.kind() == Kind::Localized || node.first_child().is_some() => {
                self.constant(env, node).map(Value::Term)
            }
            Kind::Index => self.index_expr(env, node),
            Kind::Literal => match first.kind() {
                Kind::ByteLiteral => super::binary::literal(first.text())
                    .map(Value::Bytes)
                    .map_err(|e| self.error(env, node, "B001", e)),
                Kind::Bool => Ok(Value::Bool(first.text() == "true")),
                Kind::Number => crate::exact::parse_number(first.text())
                    .map(Value::from_atom)
                    .map_err(|e| self.math_error(env, node, e)),
                _ => string(node).map(Value::String).ok_or_else(|| {
                    self.error(
                        env,
                        node,
                        "R001",
                        "expected a plain string in this expression",
                    )
                }),
            },
            Kind::List if node.children().any(|n| n.kind() == Kind::Generator) => {
                self.comprehension(env, node)
            }
            Kind::List => node
                .children()
                .map(|v| self.eval(env, &v))
                .collect::<Result<_>>()
                .map(Value::List),
            Kind::Group => self.eval(env, &node.first_child().unwrap()),
            Kind::Graph => self.graph(env, &node.first_child().unwrap()),
            Kind::Shape => self.shape(env, node),
            Kind::Structure => self.type_expr(env, node).map(Value::Type),
            Kind::Pattern
                if node
                    .children()
                    .any(|n| !matches!(n.kind(), Kind::Fact | Kind::Output)) =>
            {
                self.constraint_pattern(env, node)
            }
            Kind::Pattern => {
                let mut problem = None;
                let result = lower_body(node, |n| match self.constant(env, n) {
                    Ok(value) => Ok(Located {
                        value,
                        range: n.text_range(),
                    }),
                    Err(e) => {
                        let d = Diagnostic {
                            code: e.code,
                            range: n.text_range(),
                            message: e.message.clone(),
                        };
                        problem = Some(e);
                        Err(d)
                    }
                });
                let pattern = result.map_err(|d| {
                    problem.unwrap_or_else(|| {
                        self.program
                            .module(self.module_of(env.instance))
                            .source
                            .diagnostic(d)
                    })
                })?;
                let contracts = self.contracts(env, node, &pattern)?;
                Ok(Value::Pattern(Plan::typed_leaf(
                    pattern,
                    self.site(env, node),
                    contracts,
                )))
            }
            Kind::Call => self.call(env, node),
            Kind::Lambda => Ok(Value::Lambda(Rc::new(super::Lambda {
                frame: env.clone(),
                syntax: node.clone(),
            }))),
            Kind::Unary => {
                let v = self.eval(env, &node.first_child().unwrap())?;
                let op = match first.kind() {
                    Kind::Bang => crate::exact::Op::Not,
                    Kind::Minus => crate::exact::Op::Neg,
                    _ => crate::exact::Op::Pos,
                };
                self.math_op(env, node, op, &[v])
            }
            Kind::Binary => {
                let op = node
                    .children_with_tokens()
                    .filter_map(|e| e.into_token())
                    .find(|t| !matches!(t.kind(), Kind::Space | Kind::Comment))
                    .unwrap();
                if op.kind() == Kind::Arrow
                    || (matches!(op.kind(), Kind::Amp | Kind::Pipe)
                        && node
                            .children()
                            .any(|part| self.primitive(env, &part).is_some()))
                {
                    return self.type_expr(env, node).map(Value::Type);
                }
                if op.text() == "<:" {
                    let a = self.type_expr(env, &node.first_child().unwrap())?;
                    let b = self.type_expr(env, &node.last_child().unwrap())?;
                    return a
                        .subtype(&b)
                        .map(Value::Bool)
                        .map_err(|f| self.fault(env, node, f));
                }
                let left = self.eval(env, &node.first_child().unwrap())?;
                let rhs = node.last_child().unwrap();
                let gate = matches!(op.kind(), Kind::Amp | Kind::Pipe | Kind::Implies);
                match (&left, op.kind()) {
                    (Value::Bool(false), Kind::Amp) => return Ok(Value::Bool(false)),
                    (Value::Bool(false), Kind::Implies) if self.demand == super::Demand::Law => (),
                    (Value::Bool(true), Kind::Pipe) | (Value::Bool(false), Kind::Implies) => {
                        return Ok(Value::Bool(true));
                    }
                    _ => (),
                }
                if op.kind() == Kind::At
                    && self.tape.is_none()
                    && matches!(&left,Value::Dense(t) if t.shape().len()>=2 && t.dtype().bits()<=32)
                    && rhs.kind() == Kind::Call
                    && let Some(value) = self.project_transposed(env, &rhs, &left)?
                {
                    return Ok(value);
                }
                let right = if op.kind() == Kind::In {
                    self.domain_arg(env, &rhs)?
                } else if gate && matches!(left, Value::Residual(_)) {
                    self.branch(env, &rhs)?
                } else {
                    self.eval(env, &rhs)?
                };
                if op.kind() == Kind::Amp
                    && let (Value::Shape(a), Value::Shape(b)) = (&left, &right)
                {
                    return a
                        .conjoin(b)
                        .map(|s| Value::Shape(Rc::new(s)))
                        .map_err(|msg| self.error(env, node, "G003", msg));
                }
                if op.kind() == Kind::At
                    && (matches!(left, Value::Relationship(_) | Value::Pattern(_))
                        || matches!(right, Value::Relationship(_) | Value::Pattern(_)))
                {
                    let a = self.relationship(env, node, left)?;
                    let b = self.relationship(env, node, right)?;
                    return a
                        .then(&b)
                        .map(Value::Relationship)
                        .map_err(|e| self.error(env, node, "G002", e));
                }
                if op.kind() == Kind::At
                    && let (Value::Tensor(a), Value::Tensor(b)) = (&left, &right)
                {
                    if a.algebra() != b.algebra() {
                        return Err(self.error(
                            env,
                            node,
                            "A001",
                            "@ requires equal element algebras. Convert explicitly",
                        ));
                    }
                    return a
                        .contract(b, a.algebra(), crate::tensor::Permission::Exact)
                        .map(|t| Value::Tensor(t.into()))
                        .map_err(|e| self.fault(env, node, e));
                }
                if (matches!(
                    op.kind(),
                    Kind::In
                        | Kind::Range
                        | Kind::At
                        | Kind::Implies
                        | Kind::Star
                        | Kind::Slash
                        | Kind::Caret
                        | Kind::Plus
                ) || matches!(left, Value::Residual(_) | Value::Exact(_) | Value::Fixed(_))
                    || matches!(
                        right,
                        Value::Residual(_) | Value::Exact(_) | Value::Fixed(_)
                    )
                    || (op.kind() == Kind::Minus
                        && (matches!(left, Value::Dense(_) | Value::Labeled(_))
                            || matches!(right, Value::Dense(_) | Value::Labeled(_))))
                    || super::numeric::floating(&left)
                    || super::numeric::floating(&right)
                    || (matches!(left, Value::Integer(_)) && matches!(right, Value::Integer(_)))
                    || (matches!(left, Value::Bool(_)) && gate)
                    || (op.kind() == Kind::Compare && !matches!(op.text(), "==" | "!=")))
                    && let Some(operation) = crate::exact::binary(op.text())
                {
                    return self.math_op(env, node, operation, &[left, right]);
                }
                let invalid = || {
                    self.error(
                        env,
                        node,
                        "P001",
                        format!(
                            "unsupported operation {} {} {}",
                            left.kind(),
                            op.text(),
                            right.kind()
                        ),
                    )
                };
                if op.kind() == Kind::Compare && matches!(op.text(), "==" | "!=") {
                    if matches!(left, Value::Function(..) | Value::Partial(_))
                        && matches!(right, Value::Function(..) | Value::Partial(_))
                    {
                        return self.finite_equality(env, node, &left, &right, op.text() == "==");
                    }
                    let equal = match (&left, &right) {
                        (Value::Graph(a), Value::Graph(b)) => super::ordered::graph_eq(a, b),
                        (Value::Rows(a), Value::Rows(b)) => {
                            a.columns == b.columns && a.keys.keys().eq(b.keys.keys())
                        }
                        _ => same(&left, &right),
                    };
                    return Ok(Value::Bool(equal == (op.text() == "==")));
                }
                let operator = match op.kind() {
                    Kind::Amp => Operator::Join,
                    Kind::Pipe => Operator::Union,
                    Kind::Minus => Operator::Minus,
                    _ => return Err(invalid()),
                };
                let err = |text| self.error(env, node, "P001", text);
                match (&left, &right) {
                    (
                        Value::Type(_) | Value::Iri(_) | Value::Record(_),
                        Value::Type(_) | Value::Iri(_) | Value::Record(_),
                    ) if operator != Operator::Minus => {
                        let a = self.as_type(env, node, left)?.into();
                        let b = self.as_type(env, node, right)?.into();
                        let ty = if operator == Operator::Union {
                            crate::types::Type::Either(a, b)
                        } else {
                            crate::types::Type::Both(a, b)
                        };
                        ty.bounded()
                            .map(Value::Type)
                            .map_err(|f| self.fault(env, node, f))
                    }
                    (Value::Pattern(l), Value::Pattern(r)) => l
                        .clone()
                        .combine(operator, r.clone())
                        .map(Value::Pattern)
                        .map_err(err),
                    (Value::Rows(l), Value::Rows(r)) => l
                        .combine(operator, r)
                        .map(|v| Value::Rows(Rc::new(v)))
                        .map_err(err),
                    (Value::Question(l), Value::Question(r)) => {
                        l.combine(operator, r).map(Value::Question).map_err(err)
                    }
                    (Value::Question(l), Value::Graph(r)) => l
                        .combine(operator, &Question::raw(r.clone()))
                        .map(Value::Question)
                        .map_err(err),
                    (Value::Graph(l), Value::Question(r)) => Question::raw(l.clone())
                        .combine(operator, r)
                        .map(Value::Question)
                        .map_err(err),
                    (Value::Graph(l), Value::Graph(r)) if operator == Operator::Union => {
                        l.union(r).map(|v| Value::Graph(Rc::new(v))).map_err(err)
                    }
                    (Value::Graph(l), Value::Graph(r)) if operator == Operator::Minus => l
                        .difference(r)
                        .map(|v| Value::Graph(Rc::new(v)))
                        .map_err(err),
                    _ => Err(invalid()),
                }
            }
            _ => Err(self.error(
                env,
                node,
                "R001",
                format!("unsupported expression {:?}", node.kind()),
            )),
        }
    }

    pub(super) fn graph(&mut self, env: &Env, node: &Node) -> Result<Value> {
        let module = self.program.module(self.module_of(env.instance));
        let mut names = HashMap::new();
        for statement in node
            .children()
            .filter(|n| matches!(n.kind(), Kind::Fact | Kind::NamedGraph))
        {
            for reference in statement
                .descendants()
                .filter(|n| n.kind() == Kind::Reference)
            {
                if reference.first_token().unwrap().kind() != Kind::Blank {
                    names.insert(reference.text_range(), self.rdf(env, &reference)?);
                }
            }
        }
        let body = (node.kind() == Kind::GraphBody).then(|| node.text_range());
        let dataset = Dataset::from_program(&module.parse, body, names)
            .map_err(|d| module.source.diagnostic(d))?;
        let source = format!("{}@{}", self.site(env, node), module.digest);
        let mut data = Data::new(source, dataset);
        for spread in node.children().filter(|n| n.kind() == Kind::Spread) {
            let other = self.data_arg(env, &spread.first_child().unwrap())?;
            if other.dataset.named_graphs().len() != 0 {
                return Err(self.error(env,&spread,"D004","graph spread would lose named graphs. Use selectGraph(resource, name) or dataset(resource)"));
            }
            data = data
                .union(&other)
                .map_err(|e| self.error(env, &spread, "D004", e))?;
        }
        Ok(self.own_graph(env, data))
    }
}

impl Engine<'_> {
    fn comprehension(&mut self, env: &Env, node: &Node) -> Result<Value> {
        let body = node.first_child().unwrap();
        let clauses = node.children().skip(1).collect::<Vec<_>>();
        if clauses.len() > 32 {
            return Err(self.error(env, node, "P001", "too many generators"));
        }
        let mut out = vec![];
        let mut budget = 65536;
        self.generate(env, &body, &clauses, &mut out, &mut budget)?;
        Ok(Value::List(out.into()))
    }
    fn generate(
        &mut self,
        env: &Env,
        body: &Node,
        clauses: &[Node],
        out: &mut Vec<Value>,
        budget: &mut usize,
    ) -> Result<()> {
        let Some((clause, rest)) = clauses.split_first() else {
            out.push(self.eval(env, body)?);
            return Ok(());
        };
        let value = self.eval(env, &clause.first_child().unwrap())?;
        if clause.kind() == Kind::Guard {
            return match value {
                Value::Bool(true) => self.generate(env, body, rest, out, budget),
                Value::Bool(false) => Ok(()),
                _ => Err(self.error(env, clause, "P001", "expected Boolean guard")),
            };
        }
        let name = clause
            .children_with_tokens()
            .filter_map(|n| n.into_token())
            .filter(|t| t.kind() == Kind::Name)
            .nth(1)
            .unwrap()
            .text()
            .to_owned();
        let items = match value {
            Value::List(xs) => xs,
            Value::Rows(_) => match super::collections::run("rowRecords", &[value])
                .map_err(|e| self.error(env, clause, "P001", e))?
            {
                Value::List(xs) => xs,
                _ => unreachable!(),
            },
            Value::Map(m) => m
                .values()
                .map(|(k, v)| {
                    Value::Record([("key".into(), k.clone()), ("value".into(), v.clone())].into())
                })
                .collect(),
            _ => super::ordered::window(&value, 0, usize::MAX)
                .map_err(|e| self.error(env, clause, "P001", e))?
                .into(),
        };
        *budget = budget
            .checked_sub(items.len())
            .ok_or_else(|| self.error(env, clause, "P001", "generator budget exceeded"))?;
        let mut inner = env.clone();
        for item in items {
            inner.locals.insert(name.clone(), item);
            self.generate(&inner, body, rest, out, budget)?
        }
        Ok(())
    }
}
