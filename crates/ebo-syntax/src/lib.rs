//! Lossless Ebo source trees. Parsing performs no I/O or evaluation.
//!
//! The parser is written in Ebo and supplied by `ebo-runtime`. A program or
//! test that parses must link that crate, with `use ebo_runtime as _;` if it
//! uses nothing else from it.
pub mod find;
pub mod image;
mod strings;
pub use strings::normalize_string_continuations;
pub use rowan::{NodeOrToken, TextRange, TextSize, WalkEvent};

unsafe extern "Rust" {
    safe fn ebo_parse_source(source: &str, entry: Entry) -> Parse;
    safe fn ebo_parse_all(sources: &[&str], entry: Entry) -> Vec<Parse>;
    safe fn ebo_is_name(text: &str) -> bool;
}

pub fn parse(source: &str, entry: Entry) -> Parse {
    ebo_parse_source(source, entry)
}

/// The trees of several sources, parsed at the same time.
pub fn parse_all(sources: &[&str], entry: Entry) -> Vec<Parse> {
    ebo_parse_all(sources, entry)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Entry {
    Program,
    Dataset,
    Expression,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diagnostic {
    pub code: &'static str,
    pub range: TextRange,
    pub message: String,
}

#[derive(Clone, Debug)]
pub struct Parse {
    entry: Entry,
    green: rowan::GreenNode,
    pub diagnostics: Vec<Diagnostic>,
}
impl Parse {
    pub fn entry(&self) -> Entry {
        self.entry
    }

    pub fn root(&self) -> Node {
        Node::new_root(self.green.clone())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Ebo {}
pub type Node = rowan::SyntaxNode<Ebo>;
pub type Token = rowan::SyntaxToken<Ebo>;

macro_rules! kinds {
    ($($name:ident),* $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
        #[repr(u16)]
        pub enum Kind { $($name),* }
        impl Kind {
            const ALL: &[Kind] = &[$(Kind::$name),*];
            /// The kind that prints as `name`.
            pub fn named(name: &str) -> Option<Kind> {
                match name {
                    $(stringify!($name) => Some(Kind::$name),)*
                    _ => None,
                }
            }
            pub fn name(self) -> &'static str {
                match self { $(Kind::$name => stringify!($name),)* }
            }
        }
        impl rowan::Language for Ebo {
            type Kind = Kind;
            fn kind_from_raw(raw: rowan::SyntaxKind) -> Kind {
                Kind::ALL[raw.0 as usize]
            }
            fn kind_to_raw(kind: Kind) -> rowan::SyntaxKind { kind.into() }
        }
        impl From<Kind> for rowan::SyntaxKind {
            fn from(kind: Kind) -> Self { Self(kind as u16) }
        }
    };
}

kinds! {
    Space, Comment, Invalid, Eof, Name, Path, Iri, Blank, Var, Capture, Number,
    StringLit, Localized, Bool, NamespaceKw, GraphKw, PatternKw, ImportKw, As, From,
    LParen, RParen, LBrace, RBrace, LBracket, RBracket, QuoteOpen, QuoteClose,
    Scope, Colon, Comma, Semi, Dot, Equal, FatArrow, Arrow, Implies, Pipe, Amp,
    Compare, In, Range, Plus, Minus, Star, Slash, At, Bang, Caret, Question, Datatype,
    Root, Error, Namespace, Import, NamedGraph, GraphBody, Graph, Fact, Fields,
    Field, Anonymous, Collection, Triple, Literal, Reference, Definition, Parameters,
    Parameter, Annotation, Pattern, Output, Structure, Shape, TargetShape, ShapeField, ProjectionItem, ProjectionFields, Group, List, Generator, Guard,
    Lookup, Call, Index, ByteLiteral, NamedArgument, Unary, Binary, Lambda,
    PubKw, Ellipsis, Open, Destructure, Expose, Select, Projection, Spread, Tuple, Record,
    Block, ResultExpr, ArgumentSlot, ExpressionOpen, ExpressionClose, Quotation, QuotedText, Choice, VocabularyImport,
}

/// An internal reference to a pre-evaluated argument. No lexer production
/// constructs this kind, so an unpacked value can never capture source names.
pub fn argument_slot(index: usize) -> Node {
    let mut builder = rowan::GreenNodeBuilder::new();
    builder.start_node(Kind::ArgumentSlot.into());
    builder.token(Kind::Number.into(), &index.to_string());
    builder.finish_node();
    Node::new_root(builder.finish())
}

/// Modifiers belong to the containing scope. A definition's range still starts at
/// its name, so navigation and source positions stay identical with or without pub.
pub fn is_public(node: &Node) -> bool {
    let mut previous = node.prev_sibling_or_token();
    while let Some(item) = previous {
        match item.kind() {
            Kind::Space | Kind::Comment => previous = item.prev_sibling_or_token(),
            k => return k == Kind::PubKw,
        }
    }
    false
}

/// The part of a path before its first `::`, or the whole text.
pub fn first_part(path: &str) -> &str {
    let end = path.as_bytes().windows(2).position(|pair| pair == b"::");
    &path[..end.unwrap_or(path.len())]
}

/// Labels of a projection, destructuring declaration or public list, never
/// names occurring inside its expression.
pub fn labels(node: &Node) -> impl Iterator<Item = Token> {
    // The last name of `import {A, B} from prefix` says where they come from.
    let source = (node.kind() == Kind::VocabularyImport)
        .then(|| node.last_token())
        .flatten();
    node.children_with_tokens().filter_map(move |e| {
        if e.kind() == Kind::ProjectionItem {
            return e.into_node()?.first_token();
        }
        e.into_token()
            .filter(|t| t.kind() == Kind::Name && Some(t) != source.as_ref())
    })
}

/// A single bare, non-reserved name. Binary module keys need not be source text.
pub fn is_name(text: &str) -> bool {
    ebo_is_name(text)
}

/// Typed views share the immutable tree. Incomplete nodes can lack a name token.
pub mod ast {
    use super::{Kind, Node, Token};
    macro_rules! views {
        ($($kind:ident),*) => {$(
            #[derive(Clone, Debug)]
            pub struct $kind(Node);
            impl $kind {
                pub fn cast(node: Node) -> Option<Self> {
                    (node.kind() == Kind::$kind).then_some(Self(node))
                }
                pub fn syntax(&self) -> &Node { &self.0 }
            }
        )*};
    }
    views!(
        Definition, Pattern, Output, Fact, Field, Call, Index, Binary, Reference, Parameter,
        Namespace
    );
    impl Definition {
        pub fn name(&self) -> Option<Token> {
            self.0.first_token().filter(|t| t.kind() == Kind::Name)
        }
    }
    impl Pattern {
        pub fn outputs(&self) -> impl Iterator<Item = Output> {
            self.0.children().filter_map(Output::cast)
        }
    }
}
