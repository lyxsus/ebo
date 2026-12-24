//! The answer of `sparql.ebo` as types. What it leaves as written is resolved
//! and unescaped here.
use super::{
    GraphUpdateOperation, Query, Update,
    algebra::{
        AggregateExpression, AggregateFunction, Expression, Function, GraphPattern, GraphTarget,
        OrderExpression, PropertyPathExpression, QueryDataset,
    },
    term::{
        GraphName, GraphNamePattern, GroundQuad, GroundQuadPattern, GroundTerm, GroundTermPattern,
        GroundTriple, GroundTriplePattern, NamedNodePattern, Quad, QuadPattern, TermPattern,
        TriplePattern,
    },
};
use ebo_runtime::program::Value;
use oxiri::Iri;
use oxrdf::{
    BaseDirection, BlankNode, Literal, NamedNode, NamedOrBlankNode, Term, Variable,
    vocab::{rdf, xsd},
};
use std::collections::{HashMap, HashSet};

type R<T> = Result<T, String>;

fn bad() -> String {
    "the SPARQL parser returned an unexpected value".into()
}
fn list(v: &Value) -> R<&[Value]> {
    match v {
        Value::List(items) => Ok(items),
        _ => Err(bad()),
    }
}
fn word(v: &Value) -> R<&str> {
    match v {
        Value::String(s) => Ok(s),
        _ => Err(bad()),
    }
}
fn number(v: &Value) -> R<i64> {
    match v {
        Value::Integer(n) => Ok(*n),
        _ => Err(bad()),
    }
}
fn flag(v: &Value) -> R<bool> {
    match v {
        Value::Bool(b) => Ok(*b),
        _ => Err(bad()),
    }
}
fn at(items: &[Value], i: usize) -> R<&Value> {
    items.get(i).ok_or_else(bad)
}
fn field<'a>(v: &'a Value, name: &str) -> R<&'a Value> {
    match v {
        Value::Record(fields) => fields.get(name).ok_or_else(bad),
        _ => Err(bad()),
    }
}
/// A node: its kind and the whole list.
fn node(v: &Value) -> R<(&str, &[Value])> {
    let items = list(v)?;
    Ok((word(at(items, 0)?)?, items))
}

/// Replace `\uXXXX` and `\UXXXXXXXX`, and in strings the other escapes.
fn unescape(mut input: &str, string: bool) -> R<String> {
    let mut out = String::with_capacity(input.len());
    while let Some((before, after)) = input.split_once('\\') {
        out.push_str(before);
        let mut chars = after.chars();
        let escape = chars.next().ok_or("a string cannot end with '\\'")?;
        let mut rest = chars.as_str();
        out.push(match escape {
            'u' | 'U' => {
                let size = if escape == 'u' { 4 } else { 8 };
                let c = rest
                    .get(..size)
                    .and_then(|hex| u32::from_str_radix(hex, 16).ok())
                    .and_then(char::from_u32)
                    .ok_or("\\u escape sequence should be followed by hexadecimal digits")?;
                rest = &rest[size..];
                c
            }
            't' if string => '\t',
            'b' if string => '\u{8}',
            'n' if string => '\n',
            'r' if string => '\r',
            'f' if string => '\u{c}',
            '"' | '\'' | '\\' if string => escape,
            _ => return Err("unknown escape sequence".into()),
        });
        input = rest;
    }
    out.push_str(input);
    Ok(out)
}

/// The text of a quoted string.
fn string(raw: &str) -> R<String> {
    let long = raw.len() >= 6 && (raw.starts_with("\"\"\"") || raw.starts_with("'''"));
    let quotes = if long { 3 } else { 1 };
    let inner = raw.get(quotes..raw.len() - quotes).ok_or_else(bad)?;
    unescape(inner, true)
}

pub struct Decoder<'a> {
    body: &'a Value,
    base: Option<Iri<String>>,
    /// The bases that the text declares.
    bases: Vec<Iri<String>>,
    prefixes: Vec<String>,
    blanks: HashMap<String, BlankNode>,
}

impl<'a> Decoder<'a> {
    pub fn new(answer: &'a Value, text: &str, base: Option<Iri<String>>) -> R<Self> {
        if !flag(field(answer, "ok")?)? {
            let found = usize::try_from(number(field(answer, "at")?)?).map_err(|_| bad())?;
            let before: String = text.chars().take(found).collect();
            let line = before.matches('\n').count() + 1;
            let column = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
            let message = word(field(answer, "message")?)?;
            return Err(format!("error at {line}:{column}: {message}"));
        }
        let mut decoder = Self {
            body: field(answer, "body")?,
            base,
            bases: vec![],
            prefixes: vec![],
            blanks: HashMap::new(),
        };
        for declared in list(field(answer, "bases")?)? {
            let declared = list(declared)?;
            let iri = decoder.resolve(word(at(declared, 0)?)?, number(at(declared, 1)?)?)?;
            decoder.bases.push(iri);
        }
        for declared in list(field(answer, "prefixes")?)? {
            let declared = list(declared)?;
            let iri = decoder.resolve(word(at(declared, 0)?)?, number(at(declared, 1)?)?)?;
            decoder.prefixes.push(iri.into_inner());
        }
        Ok(decoder)
    }

    /// The base that holds after the declaration of this number.
    fn base(&self, index: i64) -> Option<&Iri<String>> {
        usize::try_from(index)
            .ok()
            .and_then(|i| self.bases.get(i))
            .or(self.base.as_ref())
    }

    /// An IRI written between angle brackets.
    fn resolve(&self, raw: &str, base: i64) -> R<Iri<String>> {
        let inner = raw.get(1..raw.len() - 1).ok_or_else(bad)?;
        let text = unescape(inner, false)?;
        match self.base(base) {
            Some(base) => base.resolve(&text),
            None => Iri::parse(text),
        }
        .map_err(|e| format!("IRI parsing failed: {e}"))
    }

    fn iri(&self, v: &Value) -> R<NamedNode> {
        let (kind, items) = node(v)?;
        match kind {
            "I" => {
                let iri = self.resolve(word(at(items, 1)?)?, number(at(items, 2)?)?)?;
                Ok(NamedNode::new_unchecked(iri.into_inner()))
            }
            "P" => {
                let prefix = usize::try_from(number(at(items, 1)?)?).map_err(|_| bad())?;
                let mut iri = self.prefixes.get(prefix).ok_or_else(bad)?.clone();
                let (_, local) = word(at(items, 2)?)?.split_once(':').ok_or_else(bad)?;
                iri.extend(local.split('\\'));
                let iri = Iri::parse(iri).map_err(|e| format!("IRI parsing failed: {e}"))?;
                Ok(NamedNode::new_unchecked(iri.into_inner()))
            }
            "R" => Ok(match word(at(items, 1)?)? {
                "type" => rdf::TYPE,
                "first" => rdf::FIRST,
                "rest" => rdf::REST,
                "nil" => rdf::NIL,
                "reifies" => rdf::REIFIES,
                _ => return Err(bad()),
            }
            .into_owned()),
            _ => Err("expected an IRI".into()),
        }
    }

    fn variable(v: &Value) -> R<Variable> {
        let (kind, items) = node(v)?;
        match kind {
            "V" => Ok(Variable::new_unchecked(word(at(items, 1)?)?)),
            _ => Err(bad()),
        }
    }

    fn literal(&self, v: &Value) -> R<Literal> {
        let (kind, items) = node(v)?;
        let raw = word(at(items, 1)?)?;
        Ok(match kind {
            "S" => Literal::new_simple_literal(string(raw)?),
            "L" => {
                let value = string(raw)?;
                let tag = word(at(items, 2)?)?.trim_start_matches('@');
                let (language, direction) = match tag.split_once("--") {
                    Some((language, direction)) => (language, Some(direction)),
                    None => (tag, None),
                };
                let language = language.to_ascii_lowercase();
                let literal = match direction {
                    None => Literal::new_language_tagged_literal(value, language),
                    Some(direction) => {
                        let direction = match direction {
                            "ltr" => BaseDirection::Ltr,
                            "rtl" => BaseDirection::Rtl,
                            _ => {
                                return Err(
                                    "the only base directions allowed are 'rtl' and 'ltr'".into()
                                );
                            }
                        };
                        Literal::new_directional_language_tagged_literal(value, language, direction)
                    }
                };
                literal.map_err(|_| "language tag parsing failed")?
            }
            "D" => Literal::new_typed_literal(string(raw)?, self.iri(at(items, 2)?)?),
            "N" => {
                let datatype = match word(at(items, 2)?)? {
                    "integer" => xsd::INTEGER,
                    "decimal" => xsd::DECIMAL,
                    "double" => xsd::DOUBLE,
                    "boolean" => xsd::BOOLEAN,
                    _ => return Err(bad()),
                };
                Literal::new_typed_literal(raw, datatype)
            }
            _ => return Err(bad()),
        })
    }

    fn blank(&mut self, kind: &str, key: &Value) -> R<BlankNode> {
        Ok(match (kind, key) {
            ("B", Value::String(label)) => BlankNode::new_unchecked(label.to_string()),
            ("A", Value::String(key)) => self.blanks.entry(key.to_string()).or_default().clone(),
            ("A", Value::Integer(key)) => self.blanks.entry(key.to_string()).or_default().clone(),
            _ => return Err(bad()),
        })
    }

    fn term(&mut self, v: &Value) -> R<TermPattern> {
        let (kind, items) = node(v)?;
        Ok(match kind {
            "V" => TermPattern::Variable(Self::variable(v)?),
            "I" | "P" | "R" => TermPattern::NamedNode(self.iri(v)?),
            "B" | "A" => TermPattern::BlankNode(self.blank(kind, at(items, 1)?)?),
            "T" => TermPattern::Triple(Box::new(TriplePattern {
                subject: self.term(at(items, 1)?)?,
                predicate: self.predicate(at(items, 2)?)?,
                object: self.term(at(items, 3)?)?,
            })),
            _ => TermPattern::Literal(self.literal(v)?),
        })
    }

    fn predicate(&self, v: &Value) -> R<NamedNodePattern> {
        Ok(match node(v)?.0 {
            "V" => NamedNodePattern::Variable(Self::variable(v)?),
            _ => NamedNodePattern::NamedNode(self.iri(v)?),
        })
    }

    /// A triple written as `[s, p, o]`.
    fn triple(&mut self, v: &Value) -> R<TriplePattern> {
        let items = list(v)?;
        Ok(TriplePattern {
            subject: self.term(at(items, 0)?)?,
            predicate: self.predicate(at(items, 1)?)?,
            object: self.term(at(items, 2)?)?,
        })
    }

    fn triples(&mut self, v: &Value) -> R<Vec<TriplePattern>> {
        list(v)?.iter().map(|t| self.triple(t)).collect()
    }

    fn path(&self, v: &Value) -> R<PropertyPathExpression> {
        use PropertyPathExpression as P;
        let (kind, items) = node(v)?;
        let part = |i| Ok::<_, String>(Box::new(self.path(at(items, i)?)?));
        Ok(match kind {
            "Rev" => P::Reverse(part(1)?),
            "Seq" => P::Sequence(part(1)?, part(2)?),
            "Alt" => P::Alternative(part(1)?, part(2)?),
            "ZoM" => P::ZeroOrMore(part(1)?),
            "OoM" => P::OneOrMore(part(1)?),
            "ZoO" => P::ZeroOrOne(part(1)?),
            "Neg" => P::NegatedPropertySet(
                list(at(items, 1)?)?
                    .iter()
                    .map(|n| self.iri(n))
                    .collect::<R<_>>()?,
            ),
            _ => P::NamedNode(self.iri(v)?),
        })
    }

    fn ground(&self, v: &Value) -> R<GroundTerm> {
        let (kind, items) = node(v)?;
        Ok(match kind {
            "I" | "P" | "R" => GroundTerm::NamedNode(self.iri(v)?),
            "T" => GroundTerm::Triple(Box::new(GroundTriple {
                subject: self.iri(at(items, 1)?)?,
                predicate: self.iri(at(items, 2)?)?,
                object: self.ground(at(items, 3)?)?,
            })),
            _ => GroundTerm::Literal(self.literal(v)?),
        })
    }

    fn variables(v: &Value) -> R<Vec<Variable>> {
        list(v)?.iter().map(Self::variable).collect()
    }

    fn pattern(&mut self, v: &Value) -> R<GraphPattern> {
        use GraphPattern as G;
        let (kind, items) = node(v)?;
        let item = |i| at(items, i);
        Ok(match kind {
            "Bgp" => G::Bgp {
                patterns: self.triples(item(1)?)?,
            },
            "Path" => G::Path {
                subject: self.term(item(1)?)?,
                path: self.path(item(2)?)?,
                object: self.term(item(3)?)?,
            },
            "Join" => G::Join {
                left: Box::new(self.pattern(item(1)?)?),
                right: Box::new(self.pattern(item(2)?)?),
            },
            "Union" => G::Union {
                left: Box::new(self.pattern(item(1)?)?),
                right: Box::new(self.pattern(item(2)?)?),
            },
            "Minus" => G::Minus {
                left: Box::new(self.pattern(item(1)?)?),
                right: Box::new(self.pattern(item(2)?)?),
            },
            "Lateral" => G::Lateral {
                left: Box::new(self.pattern(item(1)?)?),
                right: Box::new(self.pattern(item(2)?)?),
            },
            "LeftJoin" => G::LeftJoin {
                left: Box::new(self.pattern(item(1)?)?),
                right: Box::new(self.pattern(item(2)?)?),
                expression: match list(item(3)?)? {
                    [] => None,
                    _ => Some(self.expression(item(3)?)?),
                },
            },
            "Filter" => G::Filter {
                expr: self.expression(item(1)?)?,
                inner: Box::new(self.pattern(item(2)?)?),
            },
            "Graph" => G::Graph {
                name: self.predicate(item(1)?)?,
                inner: Box::new(self.pattern(item(2)?)?),
            },
            "Extend" => G::Extend {
                inner: Box::new(self.pattern(item(1)?)?),
                variable: Self::variable(item(2)?)?,
                expression: self.expression(item(3)?)?,
            },
            "Values" => G::Values {
                variables: Self::variables(item(1)?)?,
                bindings: list(item(2)?)?
                    .iter()
                    .map(|row| {
                        list(row)?
                            .iter()
                            .map(|v| match list(v)? {
                                [] => Ok(None),
                                _ => self.ground(v).map(Some),
                            })
                            .collect()
                    })
                    .collect::<R<_>>()?,
            },
            "OrderBy" => G::OrderBy {
                inner: Box::new(self.pattern(item(1)?)?),
                expression: list(item(2)?)?
                    .iter()
                    .map(|order| {
                        let (way, items) = node(order)?;
                        let key = self.expression(at(items, 1)?)?;
                        Ok(if way == "DESC" {
                            OrderExpression::Desc(key)
                        } else {
                            OrderExpression::Asc(key)
                        })
                    })
                    .collect::<R<_>>()?,
            },
            "Project" => G::Project {
                inner: Box::new(self.pattern(item(1)?)?),
                variables: Self::variables(item(2)?)?,
            },
            "Distinct" => G::Distinct {
                inner: Box::new(self.pattern(item(1)?)?),
            },
            "Reduced" => G::Reduced {
                inner: Box::new(self.pattern(item(1)?)?),
            },
            "Slice" => {
                let count = |i, what| {
                    list(item(i)?)?
                        .first()
                        .map(|n| {
                            word(n)?.parse::<usize>().map_err(|_| {
                                format!("the query {what} should be a non negative integer")
                            })
                        })
                        .transpose()
                };
                G::Slice {
                    inner: Box::new(self.pattern(item(1)?)?),
                    start: count(2, "offset")?.unwrap_or(0),
                    length: count(3, "limit")?,
                }
            }
            "Group" => G::Group {
                inner: Box::new(self.pattern(item(1)?)?),
                variables: Self::variables(item(2)?)?,
                aggregates: list(item(3)?)?
                    .iter()
                    .map(|pair| {
                        let pair = list(pair)?;
                        Ok((
                            Self::variable(at(pair, 0)?)?,
                            self.aggregate(at(pair, 1)?)?,
                        ))
                    })
                    .collect::<R<_>>()?,
            },
            "Service" => G::Service {
                name: self.predicate(item(1)?)?,
                inner: Box::new(self.pattern(item(2)?)?),
                silent: flag(item(3)?)?,
            },
            _ => return Err(bad()),
        })
    }

    fn aggregate(&mut self, v: &Value) -> R<AggregateExpression> {
        let (kind, items) = node(v)?;
        if kind == "CountAll" {
            return Ok(AggregateExpression::CountSolutions {
                distinct: flag(at(items, 1)?)?,
            });
        }
        let name = match word(at(items, 1)?)? {
            "COUNT" => AggregateFunction::Count,
            "SUM" => AggregateFunction::Sum,
            "MIN" => AggregateFunction::Min,
            "MAX" => AggregateFunction::Max,
            "AVG" => AggregateFunction::Avg,
            "SAMPLE" => AggregateFunction::Sample,
            "GROUP_CONCAT" => AggregateFunction::GroupConcat {
                separator: list(at(items, 4)?)?
                    .first()
                    .map(|s| string(word(s)?))
                    .transpose()?,
            },
            _ => return Err(bad()),
        };
        Ok(AggregateExpression::FunctionCall {
            name,
            expr: self.expression(at(items, 2)?)?,
            distinct: flag(at(items, 3)?)?,
        })
    }

    fn expressions(&mut self, v: &Value) -> R<Vec<Expression>> {
        list(v)?.iter().map(|e| self.expression(e)).collect()
    }

    fn expression(&mut self, v: &Value) -> R<Expression> {
        use Expression as E;
        let (kind, items) = node(v)?;
        let item = |i| at(items, i);
        macro_rules! one {
            ($as:path) => {
                $as(Box::new(self.expression(item(1)?)?))
            };
        }
        macro_rules! two {
            ($as:path) => {
                $as(
                    Box::new(self.expression(item(1)?)?),
                    Box::new(self.expression(item(2)?)?),
                )
            };
        }
        Ok(match kind {
            "V" => E::Variable(Self::variable(v)?),
            "I" | "P" | "R" => E::NamedNode(self.iri(v)?),
            "S" | "L" | "D" | "N" => E::Literal(self.literal(v)?),
            "Or" => two!(E::Or),
            "And" => two!(E::And),
            "Equal" => two!(E::Equal),
            "SameTerm" => two!(E::SameTerm),
            "Greater" => two!(E::Greater),
            "GreaterOrEqual" => two!(E::GreaterOrEqual),
            "Less" => two!(E::Less),
            "LessOrEqual" => two!(E::LessOrEqual),
            "Add" => two!(E::Add),
            "Subtract" => two!(E::Subtract),
            "Multiply" => two!(E::Multiply),
            "Divide" => two!(E::Divide),
            "Plus" => one!(E::UnaryPlus),
            "Neg-" => one!(E::UnaryMinus),
            "Not" => one!(E::Not),
            "In" => E::In(
                Box::new(self.expression(item(1)?)?),
                self.expressions(item(2)?)?,
            ),
            "Exists" => E::Exists(Box::new(self.pattern(item(1)?)?)),
            "Bound" => E::Bound(Self::variable(item(1)?)?),
            "If" => E::If(
                Box::new(self.expression(item(1)?)?),
                Box::new(self.expression(item(2)?)?),
                Box::new(self.expression(item(3)?)?),
            ),
            "Coalesce" => E::Coalesce(self.expressions(item(1)?)?),
            "Call" => {
                let function = match item(1)? {
                    Value::String(name) => function(name)?,
                    iri => Function::Custom(self.iri(iri)?),
                };
                E::FunctionCall(function, self.expressions(item(2)?)?)
            }
            "Agg" => return Err("Unexpected aggregate".into()),
            _ => return Err(bad()),
        })
    }

    fn dataset(&self, v: &Value) -> R<Option<QueryDataset>> {
        let all = |v| list(v)?.iter().map(|g| self.iri(g)).collect::<R<Vec<_>>>();
        Ok(match list(v)? {
            [] => None,
            [default] => Some(QueryDataset {
                default: all(default)?,
                named: None,
            }),
            [default, named] => Some(QueryDataset {
                default: all(default)?,
                named: Some(all(named)?),
            }),
            _ => return Err(bad()),
        })
    }

    pub fn query(mut self) -> R<Query> {
        let (form, items) = node(self.body)?;
        let dataset = self.dataset(at(items, 1)?)?;
        let pattern = self.pattern(at(items, 2)?)?;
        let template = match form {
            "Construct" => self.triples(at(items, 3)?)?,
            _ => vec![],
        };
        let base_iri = self.bases.pop().or(self.base);
        Ok(match form {
            "Select" => Query::Select {
                dataset,
                pattern,
                base_iri,
            },
            "Ask" => Query::Ask {
                dataset,
                pattern,
                base_iri,
            },
            "Describe" => Query::Describe {
                dataset,
                pattern,
                base_iri,
            },
            "Construct" => Query::Construct {
                template,
                dataset,
                pattern,
                base_iri,
            },
            _ => return Err(bad()),
        })
    }

    /// A quad written as `[s, p, o, graph]`, where `[]` is the default graph.
    fn quad(&mut self, v: &Value) -> R<QuadPattern> {
        let items = list(v)?;
        let graph = at(items, 3)?;
        Ok(QuadPattern {
            subject: self.term(at(items, 0)?)?,
            predicate: self.predicate(at(items, 1)?)?,
            object: self.term(at(items, 2)?)?,
            graph_name: match list(graph)? {
                [] => GraphNamePattern::DefaultGraph,
                _ => match self.predicate(graph)? {
                    NamedNodePattern::NamedNode(n) => GraphNamePattern::NamedNode(n),
                    NamedNodePattern::Variable(v) => GraphNamePattern::Variable(v),
                },
            },
        })
    }

    fn quads(&mut self, v: &Value) -> R<Vec<QuadPattern>> {
        list(v)?.iter().map(|q| self.quad(q)).collect()
    }

    fn graph_name(&self, v: &Value) -> R<GraphName> {
        Ok(match list(v)? {
            [] => GraphName::DefaultGraph,
            [iri] => GraphName::NamedNode(self.iri(iri)?),
            _ => return Err(bad()),
        })
    }

    pub fn update(mut self) -> R<Update> {
        let mut operations = vec![];
        // Blank node labels of the INSERT DATA operations before this one.
        let mut used = HashSet::new();
        for operation in list(self.body)? {
            self.operation(operation, &mut operations)?;
            if let Some(GraphUpdateOperation::InsertData { data }) = operations.last()
                && node(operation)?.0 == "InsertData"
            {
                let mut found = vec![];
                for quad in data {
                    if let NamedOrBlankNode::BlankNode(b) = &quad.subject {
                        found.push(b.clone());
                    }
                    blanks(&quad.object, &mut found);
                }
                if let Some(shared) = found.iter().find(|b| used.contains(*b)) {
                    return Err(format!(
                        "The blank node {shared} cannot be shared by multiple blocks"
                    ));
                }
                used.extend(found);
            }
        }
        Ok(Update {
            base_iri: self.bases.pop().or(self.base),
            operations,
        })
    }

    fn operation(&mut self, v: &Value, out: &mut Vec<GraphUpdateOperation>) -> R<()> {
        use GraphUpdateOperation as U;
        let (kind, items) = node(v)?;
        let item = |i| at(items, i);
        match kind {
            "InsertData" => out.push(U::InsertData {
                data: self
                    .quads(item(1)?)?
                    .into_iter()
                    .map(inserted)
                    .collect::<R<_>>()?,
            }),
            "DeleteData" => out.push(U::DeleteData {
                data: self
                    .quads(item(1)?)?
                    .into_iter()
                    .map(|q| deleted(inserted(q)?))
                    .collect::<R<_>>()?,
            }),
            "DeleteWhere" => out.push(U::DeleteInsert {
                delete: self.deletions(item(1)?)?,
                insert: vec![],
                using: None,
                pattern: Box::new(self.pattern(item(2)?)?),
            }),
            "Modify" => out.push(U::DeleteInsert {
                delete: self.deletions(item(1)?)?,
                insert: self.quads(item(2)?)?,
                using: self.dataset(item(3)?)?,
                pattern: Box::new(self.pattern(item(4)?)?),
            }),
            "Load" => out.push(U::Load {
                silent: flag(item(1)?)?,
                source: self.iri(item(2)?)?,
                destination: self.graph_name(item(3)?)?,
            }),
            "CLEAR" | "DROP" => {
                let silent = flag(item(1)?)?;
                let graph = match node(item(2)?)?.0 {
                    "DEFAULT" => GraphTarget::DefaultGraph,
                    "NAMED" => GraphTarget::NamedGraphs,
                    "ALL" => GraphTarget::AllGraphs,
                    _ => GraphTarget::NamedNode(self.iri(item(2)?)?),
                };
                out.push(if kind == "CLEAR" {
                    U::Clear { silent, graph }
                } else {
                    U::Drop { silent, graph }
                });
            }
            "CREATE" => out.push(U::Create {
                silent: flag(item(1)?)?,
                graph: self.iri(item(2)?)?,
            }),
            // As SPARQL 1.1 Update rewrites them.
            "ADD" | "MOVE" | "COPY" => {
                let silent = flag(item(1)?)?;
                let source = self.graph_name(item(2)?)?;
                let to = self.graph_name(item(3)?)?;
                if source == to {
                    return Ok(());
                }
                if kind != "ADD" {
                    out.push(U::Drop {
                        silent: true,
                        graph: target(to.clone()),
                    });
                }
                out.push(copy(source.clone(), to));
                if kind == "MOVE" {
                    out.push(U::Drop {
                        silent,
                        graph: target(source),
                    });
                }
            }
            _ => return Err(bad()),
        }
        Ok(())
    }

    fn deletions(&mut self, v: &Value) -> R<Vec<GroundQuadPattern>> {
        self.quads(v)?.into_iter().map(deletion).collect()
    }
}

fn function(name: &str) -> R<Function> {
    use Function as F;
    Ok(match name {
        "STR" => F::Str,
        "LANG" => F::Lang,
        "LANGMATCHES" => F::LangMatches,
        "LANGDIR" => F::LangDir,
        "DATATYPE" => F::Datatype,
        "IRI" | "URI" => F::Iri,
        "BNODE" => F::BNode,
        "RAND" => F::Rand,
        "ABS" => F::Abs,
        "CEIL" => F::Ceil,
        "FLOOR" => F::Floor,
        "ROUND" => F::Round,
        "CONCAT" => F::Concat,
        "SUBSTR" => F::SubStr,
        "STRLEN" => F::StrLen,
        "REPLACE" => F::Replace,
        "UCASE" => F::UCase,
        "LCASE" => F::LCase,
        "ENCODE_FOR_URI" => F::EncodeForUri,
        "CONTAINS" => F::Contains,
        "STRSTARTS" => F::StrStarts,
        "STRENDS" => F::StrEnds,
        "STRBEFORE" => F::StrBefore,
        "STRAFTER" => F::StrAfter,
        "YEAR" => F::Year,
        "MONTH" => F::Month,
        "DAY" => F::Day,
        "HOURS" => F::Hours,
        "MINUTES" => F::Minutes,
        "SECONDS" => F::Seconds,
        "TIMEZONE" => F::Timezone,
        "TZ" => F::Tz,
        "NOW" => F::Now,
        "UUID" => F::Uuid,
        "STRUUID" => F::StrUuid,
        "MD5" => F::Md5,
        "SHA1" => F::Sha1,
        "SHA256" => F::Sha256,
        "SHA384" => F::Sha384,
        "SHA512" => F::Sha512,
        "STRLANG" => F::StrLang,
        "STRLANGDIR" => F::StrLangDir,
        "STRDT" => F::StrDt,
        "ISIRI" | "ISURI" => F::IsIri,
        "ISBLANK" => F::IsBlank,
        "ISLITERAL" => F::IsLiteral,
        "ISNUMERIC" => F::IsNumeric,
        "HASLANG" => F::HasLang,
        "HASLANGDIR" => F::HasLangDir,
        "REGEX" => F::Regex,
        "TRIPLE" => F::Triple,
        "SUBJECT" => F::Subject,
        "PREDICATE" => F::Predicate,
        "OBJECT" => F::Object,
        "ISTRIPLE" => F::IsTriple,
        "ADJUST" => F::Adjust,
        _ => return Err(bad()),
    })
}

fn subject(term: TermPattern) -> R<NamedOrBlankNode> {
    match term {
        TermPattern::NamedNode(n) => Ok(n.into()),
        TermPattern::BlankNode(b) => Ok(b.into()),
        _ => Err("Variables are not allowed in INSERT DATA".into()),
    }
}

fn object(term: TermPattern) -> R<Term> {
    Ok(match term {
        TermPattern::NamedNode(n) => n.into(),
        TermPattern::BlankNode(b) => b.into(),
        TermPattern::Literal(l) => l.into(),
        TermPattern::Triple(t) => {
            let NamedNodePattern::NamedNode(predicate) = t.predicate else {
                return Err("Variables are not allowed in INSERT DATA".into());
            };
            oxrdf::Triple::new(subject(t.subject)?, predicate, object(t.object)?).into()
        }
        TermPattern::Variable(_) => return Err("Variables are not allowed in INSERT DATA".into()),
    })
}

fn inserted(q: QuadPattern) -> R<Quad> {
    let (NamedNodePattern::NamedNode(predicate), graph) = (q.predicate, q.graph_name) else {
        return Err("Variables are not allowed in INSERT DATA".into());
    };
    Ok(Quad {
        subject: subject(q.subject)?,
        predicate,
        object: object(q.object)?,
        graph_name: match graph {
            GraphNamePattern::NamedNode(n) => GraphName::NamedNode(n),
            GraphNamePattern::DefaultGraph => GraphName::DefaultGraph,
            GraphNamePattern::Variable(_) => {
                return Err("Variables are not allowed in INSERT DATA".into());
            }
        },
    })
}

fn deleted(q: Quad) -> R<GroundQuad> {
    let blank = || String::from("Variables and blank nodes are not allowed in DELETE DATA");
    fn ground(term: Term) -> Option<GroundTerm> {
        Some(match term {
            Term::NamedNode(n) => GroundTerm::NamedNode(n),
            Term::Literal(l) => GroundTerm::Literal(l),
            Term::BlankNode(_) => return None,
            Term::Triple(t) => {
                let NamedOrBlankNode::NamedNode(subject) = t.subject else {
                    return None;
                };
                GroundTerm::Triple(Box::new(GroundTriple {
                    subject,
                    predicate: t.predicate,
                    object: ground(t.object)?,
                }))
            }
        })
    }
    let NamedOrBlankNode::NamedNode(subject) = q.subject else {
        return Err(blank());
    };
    Ok(GroundQuad {
        subject,
        predicate: q.predicate,
        object: ground(q.object).ok_or_else(blank)?,
        graph_name: q.graph_name,
    })
}

fn pattern_term(term: TermPattern) -> R<GroundTermPattern> {
    Ok(match term {
        TermPattern::NamedNode(n) => GroundTermPattern::NamedNode(n),
        TermPattern::Literal(l) => GroundTermPattern::Literal(l),
        TermPattern::Variable(v) => GroundTermPattern::Variable(v),
        TermPattern::Triple(t) => GroundTermPattern::Triple(Box::new(GroundTriplePattern {
            subject: pattern_term(t.subject)?,
            predicate: t.predicate,
            object: pattern_term(t.object)?,
        })),
        TermPattern::BlankNode(_) => {
            return Err("Blank nodes are not allowed in DELETE WHERE".into());
        }
    })
}

fn deletion(q: QuadPattern) -> R<GroundQuadPattern> {
    Ok(GroundQuadPattern {
        subject: pattern_term(q.subject)?,
        predicate: q.predicate,
        object: pattern_term(q.object)?,
        graph_name: q.graph_name,
    })
}

fn blanks(term: &Term, found: &mut Vec<BlankNode>) {
    match term {
        Term::BlankNode(b) => found.push(b.clone()),
        Term::Triple(t) => {
            if let NamedOrBlankNode::BlankNode(b) = &t.subject {
                found.push(b.clone());
            }
            blanks(&t.object, found);
        }
        _ => {}
    }
}

fn target(graph: GraphName) -> GraphTarget {
    match graph {
        GraphName::NamedNode(n) => GraphTarget::NamedNode(n),
        GraphName::DefaultGraph => GraphTarget::DefaultGraph,
    }
}

/// Insert every triple of one graph into another.
fn copy(source: GraphName, to: GraphName) -> GraphUpdateOperation {
    let [s, p, o] = ["s", "p", "o"].map(Variable::new_unchecked);
    let all = GraphPattern::Bgp {
        patterns: vec![TriplePattern {
            subject: TermPattern::Variable(s.clone()),
            predicate: NamedNodePattern::Variable(p.clone()),
            object: TermPattern::Variable(o.clone()),
        }],
    };
    GraphUpdateOperation::DeleteInsert {
        delete: vec![],
        insert: vec![QuadPattern {
            subject: TermPattern::Variable(s),
            predicate: NamedNodePattern::Variable(p),
            object: TermPattern::Variable(o),
            graph_name: match to {
                GraphName::NamedNode(n) => GraphNamePattern::NamedNode(n),
                GraphName::DefaultGraph => GraphNamePattern::DefaultGraph,
            },
        }],
        using: None,
        pattern: Box::new(match source {
            GraphName::NamedNode(name) => GraphPattern::Graph {
                name: NamedNodePattern::NamedNode(name),
                inner: Box::new(all),
            },
            GraphName::DefaultGraph => all,
        }),
    }
}
