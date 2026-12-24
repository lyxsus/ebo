//! Offline linking of Ebo sources. The host supplies text for static imports.
//! A link has neither a graph reader nor an evaluator.
mod code;
mod docs;
mod exports;
pub mod library;
mod link;
mod names;
pub mod package;
mod reflect;
mod resolve;
mod resources;
mod scope;
pub mod standard;
// The tests need the parser that this crate declares.
#[cfg(test)]
use ebo_runtime as _;
pub use resolve::Target;
pub use resources::{Request, is_structural, requests};
pub use scope::{Site, Usage};

use ebo_core::{Iri, Vocabularies};
use ebo_syntax::{Diagnostic, Kind, Node, Parse, TextRange, Token, WalkEvent, find::find};
use oxrdf::{Literal, vocab::xsd};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashMap},
    fmt,
};

pub use exports::Candidate;
pub use link::import_path;
pub use names::{nearest, supplied};

pub type ModuleId = usize;
pub type BindingId = usize;
pub type Result<T> = std::result::Result<T, Problem>;

pub fn content_id(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// The identifier is a canonical host location. Two locations may have the
/// same bytes. One location cannot change content during a single link.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Profile {
    /// Keep old files readable. New syntax and package editions opt into explicit resolution.
    #[default]
    Auto,
    Explicit,
    Legacy,
}

#[derive(Clone, Debug)]
pub struct Source {
    pub location: String,
    pub resource_iri: String,
    text: String,
    binary: Option<std::sync::Arc<ebo_binary::Archive>>,
    foreign_rdf: Option<std::sync::Arc<[u8]>>,
    pub profile: Profile,
    /// Number of logical components consumed by a host resolving a project path.
    pub components: Option<usize>,
    /// The tree of `text`, once something parsed it.
    tree: std::sync::OnceLock<std::sync::Arc<ebo_syntax::Parse>>,
    /// The names in it all resolve, so linking does not check them.
    trusted: bool,
}

impl Source {
    pub fn new(location: impl Into<String>, text: impl Into<String>) -> Self {
        let location = location.into();
        Self {
            resource_iri: ebo_core::resource_iri(&location),
            location,
            text: text.into(),
            binary: None,
            profile: Profile::Auto,
            foreign_rdf: None,
            components: None,
            tree: Default::default(),
            trusted: false,
        }
    }

    /// A program source whose tree is already built, so that linking it
    /// does not parse. The tree must be of this text, whose names all resolve,
    /// because linking does not check the names in it again either.
    pub fn parsed(
        location: impl Into<String>,
        text: impl Into<String>,
        tree: ebo_syntax::Parse,
    ) -> Self {
        let mut source = Self::new(location, text);
        source.trusted = true;
        source.with_tree(tree)
    }

    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn into_text(self) -> String {
        self.text
    }

    /// The same source with another text, which nothing has parsed yet.
    pub fn set_text(&mut self, text: String) {
        self.text = text;
        self.tree = Default::default();
        self.trusted = false;
    }

    /// Take over the tree of a host that already parsed this text.
    pub fn with_tree(self, tree: ebo_syntax::Parse) -> Self {
        debug_assert!(tree.root().text() == self.text.as_str());
        if tree.entry() == ebo_syntax::Entry::Program {
            let _ = self.tree.set(tree.into());
        }
        self
    }

    /// Only a single identifier can be interpolated into a static export.
    /// Other keys (e.g. dotted parameter names) use dynamic lookup.
    pub fn binary(
        location: impl Into<String>,
        raw: ebo_binary::Bytes,
    ) -> std::result::Result<Self, String> {
        Self::from_archive(location, ebo_binary::Archive::decode(raw)?)
    }
    pub fn from_archive(
        location: impl Into<String>,
        archive: ebo_binary::Archive,
    ) -> std::result::Result<Self, String> {
        use std::fmt::Write;
        let mut text = String::new();
        for name in archive.tensors().keys().filter(|s| ebo_syntax::is_name(s)) {
            writeln!(text, "{name} = binaryResource(\"{name}\").").unwrap();
        }
        let location = location.into();
        Ok(Self {
            resource_iri: ebo_core::resource_iri(&location),
            location,
            text,
            binary: Some(archive.into()),
            profile: Profile::Auto,
            foreign_rdf: None,
            components: None,
            tree: Default::default(),
            trusted: false,
        })
    }

    pub fn rdf(location: impl Into<String>, data: Vec<u8>) -> Self {
        let mut source = Self::new(location, "");
        source.foreign_rdf = Some(data.into());
        source
    }
    pub fn rdf_content(&self) -> Option<&[u8]> {
        self.foreign_rdf.as_deref()
    }

    pub fn with_profile(mut self, profile: Profile) -> Self {
        self.profile = profile;
        self
    }

    pub fn archive(&self) -> Option<&ebo_binary::Archive> {
        self.binary.as_deref()
    }

    pub fn digest(&self) -> String {
        self.archive()
            .map_or_else(|| content_id(self.content()), |a| a.raw().sha256())
    }
    pub fn content(&self) -> &[u8] {
        self.archive().map_or_else(
            || self.rdf_content().unwrap_or(self.text.as_bytes()),
            |a| a.raw().as_slice(),
        )
    }

    pub fn site(&self, range: TextRange) -> String {
        let before = &self.text[..usize::from(range.start())];
        let lines = before.matches(['\r', '\n']).count() - before.matches("\r\n").count();
        let column = before.rsplit(['\r', '\n']).next().unwrap().chars().count();
        format!("{}:{}:{}", self.location, lines + 1, column + 1)
    }

    pub fn error(
        &self,
        code: &'static str,
        range: TextRange,
        message: impl Into<String>,
    ) -> Problem {
        Problem {
            code,
            site: self.site(range),
            message: message.into(),
            notes: Vec::new(),
        }
    }

    pub fn diagnostic(&self, d: Diagnostic) -> Problem {
        self.error(d.code, d.range, d.message)
    }
}

#[derive(Clone, Debug)]
pub struct Problem {
    pub code: &'static str,
    pub site: String,
    pub message: String,
    pub notes: Vec<String>,
}

impl fmt::Display for Problem {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} [{}] {}", self.site, self.code, self.message)?;
        for note in &self.notes {
            write!(f, "\n  {note}")?;
        }
        Ok(())
    }
}
impl std::error::Error for Problem {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KindOfBinding {
    Rdf,
    Vocabulary,
    Module(ModuleId),
    Selective(ModuleId),
    Member,
    Function,
    Value,
}

#[derive(Debug, Clone)]
pub struct Binding {
    pub owner: ModuleId,
    pub name: Token,
    pub statement: Node,
    pub kind: KindOfBinding,
    pub(crate) opened_name: Option<String>,
}

impl Binding {
    pub fn key(&self) -> &str {
        self.opened_name
            .as_deref()
            .unwrap_or_else(|| self.name.text())
    }

    pub fn body(&self) -> Option<Node> {
        matches!(self.kind, KindOfBinding::Function | KindOfBinding::Value)
            .then(|| self.statement.last_child().unwrap())
    }

    pub fn annotation(&self) -> Option<Node> {
        self.statement
            .children()
            .find(|n| n.kind() == Kind::Annotation)
    }

    pub fn parameters(&self) -> Vec<Token> {
        self.statement
            .children()
            .filter(|n| n.kind() == Kind::Parameters)
            .flat_map(|p| p.children())
            .map(|n| n.first_token().unwrap())
            .collect()
    }
}

pub struct Module {
    pub source: std::rc::Rc<Source>,
    pub digest: String,
    pub parse: Parse,
    pub profile: Profile,
    /// A block is linked once and instantiated in the captured environment on evaluation.
    pub parent: Option<ModuleId>,
    pub root: Node,
    /// This source was requested only as static RDF or syntax. No declarations linked.
    pub facet_only: bool,
    pub blocks: HashMap<TextRange, ModuleId>,
    pub resources: BTreeMap<String, ModuleId>,
    pub(crate) literal_resources: BTreeMap<String, ModuleId>,
    pub opens: BTreeMap<String, BTreeSet<BindingId>>,
    pub(crate) declarations: Vec<Node>,
    pub vocabularies: Vocabularies,
    pub declared_default: bool,
    pub locals: BTreeMap<String, BindingId>,
    pub imports: HashMap<TextRange, ModuleId>,
    pub statements: Vec<Node>,
    // Each name keeps its declaration identities, independent of value equality.
    exports: BTreeMap<String, BTreeSet<BindingId>>,
}

impl Module {
    /// Literal or computed path selection can only reuse a declared edge.
    /// A logical name and the exact file of that spelling need not coincide.
    pub fn literal_resource(&self, root: &str, key: &str) -> Option<ModuleId> {
        self.literal_resources
            .get(&format!("{root}::{key}"))
            .copied()
    }
    pub fn explicit(&self) -> bool {
        self.profile == Profile::Explicit
    }
    fn inner_blocks(&self) -> Vec<Node> {
        if self.facet_only {
            return vec![];
        }
        let inside = |kind| !matches!(kind, Kind::Root | Kind::Block);
        find(&self.root, |n| n.kind() == Kind::Block, inside)
    }
    pub fn nodes(&self) -> impl Iterator<Item = Node> + '_ {
        let mut walk = self.root.preorder();
        let empty = self.facet_only;
        std::iter::from_fn(move || {
            if empty {
                return None;
            }
            loop {
                let WalkEvent::Enter(n) = walk.next()? else {
                    continue;
                };
                if n == self.root {
                    continue;
                }
                // The inside of a block belongs to a module of its own.
                if matches!(n.kind(), Kind::Root | Kind::Block) {
                    walk.skip_subtree();
                }
                return Some(n);
            }
        })
    }
    pub fn is_resource(&self) -> bool {
        self.parent.is_none()
            || !self.statements.iter().any(|n| n.kind() == Kind::ResultExpr)
            || self
                .statements
                .iter()
                .any(|n| matches!(n.kind(), Kind::Fact | Kind::NamedGraph))
    }

    pub fn exports(&self) -> impl Iterator<Item = &str> {
        self.exports.keys().map(String::as_str)
    }

    pub fn declarations(&self, name: &str) -> impl Iterator<Item = BindingId> + '_ {
        self.exports.get(name).into_iter().flatten().copied()
    }

    pub fn vocabulary(&self, name: &str) -> Option<&Iri> {
        self.vocabularies.get(name)
    }
}

/// IDs belong to this program. Module zero is the entry source. Runtime
/// instances are allocated separately, including for explicit instantiation.
#[derive(Default)]
pub struct Program {
    modules: Vec<Module>,
    bindings: Vec<Binding>,
    aliases: BTreeMap<BindingId, Vec<BindingId>>,
    terms: BTreeMap<Iri, BindingId>,
    /// Nothing until the program is linked, because names can change until then.
    known: Option<resolve::Known>,
}

impl Program {
    pub fn modules(&self) -> &[Module] {
        &self.modules
    }
    pub fn module(&self, id: ModuleId) -> &Module {
        &self.modules[id]
    }
    pub fn binding(&self, id: BindingId) -> &Binding {
        &self.bindings[id]
    }
    pub fn bindings(&self) -> impl Iterator<Item = (BindingId, &Binding)> {
        self.bindings.iter().enumerate()
    }
    pub fn site(&self, id: BindingId) -> String {
        let b = self.binding(id);
        self.module(b.owner).source.site(b.name.text_range())
    }
    pub fn error(
        &self,
        module: ModuleId,
        node: &Node,
        code: &'static str,
        message: impl Into<String>,
    ) -> Problem {
        self.module(module)
            .source
            .error(code, node.text_range(), message)
    }
}

pub fn string(node: &Node) -> Option<String> {
    if node.kind() != Kind::Literal || node.first_child().is_some() {
        return None;
    }
    let first = node.first_token()?;
    (first.kind() == Kind::StringLit)
        .then(|| serde_json::from_str(first.text()).ok())
        .flatten()
}

/// The value of a literal that is text, a Boolean or a whole number.
fn literal_value(node: &Node) -> Option<Literal> {
    if node.kind() != Kind::Literal || node.first_child().is_some() {
        return None;
    }
    let token = node.first_token()?;
    let text = token.text();
    match token.kind() {
        Kind::Bool => Some(Literal::from(text == "true")),
        Kind::StringLit => string(node).map(Literal::new_simple_literal),
        Kind::Number if text.bytes().all(|b| b.is_ascii_digit()) => {
            Some(Literal::new_typed_literal(text, xsd::INTEGER))
        }
        _ => None,
    }
}

fn tokens(node: &Node) -> impl Iterator<Item = Token> {
    node.children_with_tokens()
        .filter_map(|child| child.into_token())
}
