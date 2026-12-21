//! Lossless Ebo source trees. Parsing performs no I/O or evaluation.
mod format;
mod lexer;
mod parser;
pub use format::format;
pub use parser::parse;
pub use rowan::{TextRange, TextSize};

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
        impl rowan::Language for Ebo {
            type Kind = Kind;
            fn kind_from_raw(raw: rowan::SyntaxKind) -> Kind {
                const ALL: &[Kind] = &[$(Kind::$name),*];
                ALL[raw.0 as usize]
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
    Parameter, Annotation, Pattern, Output, Structure, ShapeField, Group, List,
    Lookup, Call, Index, ByteLiteral, NamedArgument, Unary, Binary, Lambda,
}

/// A single bare, non-reserved name. Binary module keys need not be source text.
pub fn is_name(text: &str) -> bool {
    matches!(lexer::lex(text).as_slice(), [token, _] if token.kind == Kind::Name)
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
