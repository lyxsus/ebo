//! SPARQL 1.1 and 1.2. The parser is written in Ebo, in
//! `ebo-runtime/src/lang/sparql.ebo`, and the planner in
//! `integration/database/plan.ebo`; this turns the parser's answer into what
//! the host reads of it.
// The types say everything a text means; the executor does not use all of it.
#![allow(dead_code)]
mod decode;
pub mod term;

use ebo_runtime::program::Value;
use oxiri::Iri;
use oxrdf::NamedNode;
use term::{GraphName, GroundQuad, GroundQuadPattern, Quad, QuadPattern, TriplePattern};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueryDataset {
    pub default: Vec<NamedNode>,
    pub named: Option<Vec<NamedNode>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GraphTarget {
    NamedNode(NamedNode),
    DefaultGraph,
    NamedGraphs,
    AllGraphs,
}

#[derive(Debug)]
pub enum Query {
    Select {
        dataset: Option<QueryDataset>,
        /// The pattern as parsed, with its IRIs resolved.
        tree: Parsed,
        base_iri: Option<Iri<String>>,
    },
    Construct {
        template: Vec<TriplePattern>,
        dataset: Option<QueryDataset>,
        /// The pattern as parsed, with its IRIs resolved.
        tree: Parsed,
        base_iri: Option<Iri<String>>,
    },
    Describe {
        dataset: Option<QueryDataset>,
        /// The pattern as parsed, with its IRIs resolved.
        tree: Parsed,
        base_iri: Option<Iri<String>>,
    },
    Ask {
        dataset: Option<QueryDataset>,
        /// The pattern as parsed, with its IRIs resolved.
        tree: Parsed,
        base_iri: Option<Iri<String>>,
    },
}

#[derive(Debug)]
pub struct Update {
    pub base_iri: Option<Iri<String>>,
    pub operations: Vec<GraphUpdateOperation>,
}

#[derive(Debug)]
pub enum GraphUpdateOperation {
    InsertData {
        data: Vec<Quad>,
    },
    DeleteData {
        data: Vec<GroundQuad>,
    },
    DeleteInsert {
        delete: Vec<GroundQuadPattern>,
        insert: Vec<QuadPattern>,
        using: Option<QueryDataset>,
        /// The WHERE clause, as `Query` has it.
        tree: Parsed,
    },
    Load {
        silent: bool,
        source: NamedNode,
        destination: GraphName,
    },
    Clear {
        silent: bool,
        graph: GraphTarget,
    },
    Create {
        silent: bool,
        graph: NamedNode,
    },
    Drop {
        silent: bool,
        graph: GraphTarget,
    },
}

/// A parsed pattern as lists and atoms, which threads can hand on.
#[derive(Debug)]
pub enum Parsed {
    Text(String),
    Number(i64),
    Flag(bool),
    List(Vec<Parsed>),
}
impl Parsed {
    /// `?s ?p ?o`, in the graph of this name if there is one. A name that
    /// starts with `?` is a variable.
    pub fn all(graph: Option<&str>) -> Self {
        let node = |kind: &str, text: &str| {
            Self::List(vec![Self::Text(kind.into()), Self::Text(text.into())])
        };
        let triple = ["s", "p", "o"].map(|v| node("V", v));
        let all = Self::List(vec![
            Self::Text("Bgp".into()),
            Self::List(vec![Self::List(triple.into())]),
        ]);
        let Some(name) = graph else { return all };
        let name = match name.strip_prefix('?') {
            Some(variable) => node("V", variable),
            None => node("I", name),
        };
        Self::List(vec![Self::Text("Graph".into()), name, all])
    }
    pub fn value(&self) -> Value {
        match self {
            Self::Text(s) => Value::String(s.as_str().into()),
            Self::Number(n) => Value::Integer(*n),
            Self::Flag(b) => Value::Bool(*b),
            Self::List(items) => Value::List(items.iter().map(Self::value).collect()),
        }
    }
}

/// Reads queries and updates.
#[derive(Default)]
pub struct SparqlParser {
    base: Option<Iri<String>>,
}

impl SparqlParser {
    pub fn new() -> Self {
        Self::default()
    }

    /// Resolve the relative IRIs of a text that names no base against this.
    pub fn with_base_iri(mut self, base: &str) -> Result<Self, oxiri::IriParseError> {
        self.base = Some(Iri::parse(base.to_owned())?);
        Ok(self)
    }

    pub fn parse_query(self, text: &str) -> Result<Query, String> {
        let answer = ebo_runtime::lang::sparql(text, false)?;
        decode::Decoder::new(&answer, text, self.base)
            .and_then(|d| d.query())
            .map_err(syntax)
    }

    pub fn parse_update(self, text: &str) -> Result<Update, String> {
        let answer = ebo_runtime::lang::sparql(text, true)?;
        decode::Decoder::new(&answer, text, self.base)
            .and_then(|d| d.update())
            .map_err(syntax)
    }
}

/// Say that a text was refused. What the parser finds has a position already.
fn syntax(message: String) -> String {
    if message.starts_with("error at ") {
        message
    } else {
        format!("syntax error: {message}")
    }
}
