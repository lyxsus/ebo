//! The terms, triples and quads of queries and updates. The types are those of spargebra 0.4.9
//! (Oxigraph developers, MIT or Apache-2.0); `sparql.ebo` builds them.
use oxrdf::{BlankNode, Literal, NamedNode, NamedOrBlankNode, Term, Variable};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GroundTerm {
    NamedNode(NamedNode),
    Literal(Literal),
    Triple(Box<GroundTriple>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroundTriple {
    pub subject: NamedNode,
    pub predicate: NamedNode,
    pub object: GroundTerm,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GraphName {
    NamedNode(NamedNode),
    DefaultGraph,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Quad {
    pub subject: NamedOrBlankNode,
    pub predicate: NamedNode,
    pub object: Term,
    pub graph_name: GraphName,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroundQuad {
    pub subject: NamedNode,
    pub predicate: NamedNode,
    pub object: GroundTerm,
    pub graph_name: GraphName,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NamedNodePattern {
    NamedNode(NamedNode),
    Variable(Variable),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TermPattern {
    NamedNode(NamedNode),
    BlankNode(BlankNode),
    Literal(Literal),
    Triple(Box<TriplePattern>),
    Variable(Variable),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GroundTermPattern {
    NamedNode(NamedNode),
    Literal(Literal),
    Variable(Variable),
    Triple(Box<GroundTriplePattern>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GraphNamePattern {
    NamedNode(NamedNode),
    DefaultGraph,
    Variable(Variable),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TriplePattern {
    pub subject: TermPattern,
    pub predicate: NamedNodePattern,
    pub object: TermPattern,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroundTriplePattern {
    pub subject: GroundTermPattern,
    pub predicate: NamedNodePattern,
    pub object: GroundTermPattern,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuadPattern {
    pub subject: TermPattern,
    pub predicate: NamedNodePattern,
    pub object: TermPattern,
    pub graph_name: GraphNamePattern,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GroundQuadPattern {
    pub subject: GroundTermPattern,
    pub predicate: NamedNodePattern,
    pub object: GroundTermPattern,
    pub graph_name: GraphNamePattern,
}
impl From<NamedNode> for TermPattern {
    fn from(node: NamedNode) -> Self {
        Self::NamedNode(node)
    }
}
impl From<Literal> for TermPattern {
    fn from(literal: Literal) -> Self {
        Self::Literal(literal)
    }
}
impl From<Variable> for TermPattern {
    fn from(variable: Variable) -> Self {
        Self::Variable(variable)
    }
}
impl From<TriplePattern> for TermPattern {
    fn from(triple: TriplePattern) -> Self {
        Self::Triple(Box::new(triple))
    }
}
impl From<NamedNode> for NamedNodePattern {
    fn from(node: NamedNode) -> Self {
        Self::NamedNode(node)
    }
}
impl From<Variable> for NamedNodePattern {
    fn from(variable: Variable) -> Self {
        Self::Variable(variable)
    }
}
