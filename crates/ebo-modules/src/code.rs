//! The syntax of whole files as RDF in which every name leads to what it
//! means. Nothing is evaluated. The lossless tree of one file is
//! `syntax(module)`, which knows no meanings.
mod semantic;
use crate::{
    BindingId, KindOfBinding, ModuleId, Program, Target, fields::Route, library,
    resources::defines_local, scope::parameter_of, standard::Native,
};
use ebo_syntax::{Kind, Node, is_public};
use oxrdf::{Literal, NamedNode, Term, Triple};
use std::collections::HashMap;

/// The vocabulary that `reflect` already uses for syntax.
const NS: &str = "urn:ebo:syntax:";

/// Identity map for analyses that enrich the linked RDF snapshot.
#[derive(Default)]
pub struct SemanticIndex {
    pub occurrences: Vec<(ModuleId, Node, NamedNode)>,
    pub bindings: Vec<NamedNode>,
}

enum Meaning {
    /// Declared by this node: a definition, a parameter, a loop or a file.
    Place(Node),
    Standard(String),
    Term(String),
}

impl Program {
    /// Each node has its `kind`, its `child` nodes and its own words as
    /// `text`. `index` numbers all nodes from 0 in source order, a parent
    /// before its children. A literal has its RDF term as `value`. A name has a `target`, which is the node that
    /// declares it or a standard name, or else an `iri`. `member` holds the
    /// fields that a path then reads.
    pub fn code(&self, files: &[ModuleId]) -> Vec<Triple> {
        self.project_code(files, None, None)
    }

    /// All linked sources, augmented by the linker and optional static checker results.
    pub fn semantic_graph(
        &self,
        kinds: impl IntoIterator<Item = (BindingId, &'static str)>,
    ) -> Vec<Triple> {
        self.project_code(&self.files(), Some(kinds.into_iter().collect()), None)
    }

    pub fn indexed_semantics(
        &self,
        kinds: impl IntoIterator<Item = (BindingId, &'static str)>,
    ) -> (Vec<Triple>, SemanticIndex) {
        let mut ids = SemanticIndex::default();
        let rows = self.project_code(
            &self.files(),
            Some(kinds.into_iter().collect()),
            Some(&mut ids),
        );
        (rows, ids)
    }

    fn project_code(
        &self,
        files: &[ModuleId],
        kinds: Option<HashMap<BindingId, &'static str>>,
        ids: Option<&mut SemanticIndex>,
    ) -> Vec<Triple> {
        let mut nodes: Vec<(ModuleId, Node)> = vec![];
        for &file in files {
            self.collect(file, self.module(file).root.clone(), &mut nodes);
        }
        let index: HashMap<&Node, usize> =
            nodes.iter().enumerate().map(|(i, (_, n))| (n, i)).collect();
        let digest = files.first().map_or("", |&f| &self.module(f).digest);
        let prefix = if kinds.is_some() {
            semantic::prefix(self)
        } else {
            format!("{NS}program:{digest}")
        };
        let name = |i: usize| NamedNode::new_unchecked(format!("{prefix}:{i}"));
        let word = |w: &str| NamedNode::new_unchecked(format!("{NS}{w}"));
        let mut facts = vec![];
        let graph = semantic::Graph {
            program: self,
            prefix: &prefix,
            index: &index,
        };
        if let Some(kinds) = &kinds {
            graph.link(&mut facts, kinds);
        }
        for (i, (owner, node)) in nodes.iter().enumerate() {
            let mut say = |p: &str, o: Term| facts.push(Triple::new(name(i), word(p), o));
            say("kind", word(&format!("{:?}", node.kind())).into());
            say("index", Literal::from(i as i64).into());
            for child in node.children() {
                say("child", name(index[&child]).into());
            }
            if is_public(node) {
                say("public", Literal::from(true).into());
            }
            let text = if node.kind() == Kind::Root {
                let location = &self.module(*owner).source.location;
                location
                    .rsplit(['/', '\\'])
                    .next()
                    .unwrap_or(location)
                    .to_owned()
            } else {
                words(node)
            };
            if !text.is_empty() {
                say("text", Literal::new_simple_literal(text).into());
            }
            if node.kind() == Kind::Literal
                && let Ok(value) = ebo_data::literal(node, |datatype| {
                    let names = &self.module(*owner).vocabularies;
                    names.resolve(datatype).map(|iri| (*iri.value).clone())
                })
            {
                say("value", value.into());
            }
            let meaning = self
                .meaning(*owner, node)
                .or_else(|| self.term(*owner, node));
            if let Some((meaning, members)) = &meaning {
                match meaning {
                    // A file that only gives data is not among the nodes.
                    Meaning::Place(node) => {
                        if let Some(&at) = index.get(node) {
                            say("target", name(at).into());
                        }
                    }
                    Meaning::Standard(iri) => {
                        say("target", NamedNode::new_unchecked(iri.as_str()).into());
                    }
                    Meaning::Term(iri) => say("iri", NamedNode::new_unchecked(iri.as_str()).into()),
                }
                if !members.is_empty() {
                    say(
                        "member",
                        Literal::new_simple_literal(members.as_str()).into(),
                    );
                }
            }
            if kinds.is_some() {
                graph.describe(&mut facts, *owner, node, meaning.as_ref());
            }
        }
        if let Some(ids) = ids {
            ids.bindings = self.bindings().map(|(id, _)| graph.binding(id)).collect();
            ids.occurrences = nodes
                .into_iter()
                .enumerate()
                .map(|(i, (m, n))| (m, n, name(i)))
                .collect();
        }
        facts
    }

    fn collect(&self, owner: ModuleId, node: Node, out: &mut Vec<(ModuleId, Node)>) {
        let mut todo = vec![(owner, node)];
        while let Some((owner, node)) = todo.pop() {
            // The inside of a block belongs to a module of its own.
            let inside = match node.kind() {
                Kind::Block => self.module(owner).blocks.get(&node.text_range()),
                _ => None,
            };
            let inside = inside.copied().unwrap_or(owner);
            let children: Vec<_> = node.children().map(|n| (inside, n)).collect();
            todo.extend(children.into_iter().rev());
            out.push((owner, node));
        }
    }

    /// A bare name that nothing declares is an RDF name in a graph, and also
    /// in a file without imports that declares a default vocabulary.
    fn term(&self, owner: ModuleId, node: &Node) -> Option<(Meaning, String)> {
        if node.kind() != Kind::Reference {
            return None;
        }
        if !crate::is_structural(node) && !self.defaulted(owner, node) {
            return None;
        }
        let iri = self.module(owner).vocabularies.resolve(node).ok()?.value;
        Some((Meaning::Term(iri.as_str().to_owned()), String::new()))
    }

    /// Whether the evaluator reads this name in the default vocabulary.
    fn defaulted(&self, owner: ModuleId, node: &Node) -> bool {
        let module = self.module(owner);
        let token = node.first_token();
        let name = token.as_ref().map_or("", |t| t.text());
        !module.explicit()
            && module.declared_default
            && ebo_syntax::is_name(name)
            && !name.starts_with('_')
            && matches!(self.resolve_expr(owner, node), Ok(Target::Dynamic))
            && matches!(self.lexical(owner, name, node), Ok(None))
    }

    fn meaning(&self, owner: ModuleId, node: &Node) -> Option<(Meaning, String)> {
        if !matches!(node.kind(), Kind::Reference | Kind::Lookup | Kind::Select) {
            return None;
        }
        let token = node.first_token()?;
        let captured = token.text().starts_with('$');
        let module = self.module(owner);
        let named = token.kind() == Kind::Iri || token.text().starts_with("::");
        let fixed = named || module.explicit() && crate::is_structural(node);
        if node.kind() == Kind::Reference && fixed && !captured {
            let iri = module.vocabularies.resolve(node).ok()?.value;
            return Some((Meaning::Term(iri.as_str().to_owned()), String::new()));
        }
        let path = token.text().trim_start_matches('$');
        let (first, members) = path.split_once("::").unwrap_or((path, ""));
        if node.kind() != Kind::Select
            && !first.is_empty()
            && let Some(place) = binder(node, first)
        {
            return Some((Meaning::Place(place), members.to_owned()));
        }
        match self.route(owner, node) {
            Route::Static => {}
            Route::Field(id, members) => return Some((self.declared(id)?, members)),
            Route::Computed => return None,
        }
        let target = self.resolve_expr(owner, node).unwrap_or(Target::Dynamic);
        if let Some(found) = self.place(&target) {
            return Some((found, String::new()));
        }
        if node.kind() == Kind::Select || first.is_empty() {
            return None;
        }
        let id = self.lexical(owner, first, node).ok()??;
        let found = self
            .declared(id)
            .or_else(|| self.place(&self.declaration_target(id).ok()?))?;
        Some((found, members.to_owned()))
    }

    fn declared(&self, id: BindingId) -> Option<Meaning> {
        let b = self.binding(id);
        matches!(b.kind, KindOfBinding::Function | KindOfBinding::Value)
            .then(|| Meaning::Place(b.statement.clone()))
    }

    fn place(&self, target: &Target) -> Option<Meaning> {
        Some(match target {
            Target::Declaration(id) => return self.declared(*id),
            Target::Module(m) => Meaning::Place(self.module(*m).root.clone()),
            Target::Standard(name) => Meaning::Standard(match library::of(target) {
                // One entry describes all widths of a whole number.
                Some(entry) => match (entry.label.as_str(), name) {
                    ("IntN" | "UIntN", Native::Declaration(name)) => {
                        entry.iri.replace(&entry.label, name)
                    }
                    _ => entry.iri.clone(),
                },
                None => match name {
                    Native::Declaration(name) | Native::Namespace(name) => {
                        format!("urn:ebo:std:{name}")
                    }
                },
            }),
            Target::Term(id, name) => {
                let b = self.binding(*id);
                Meaning::Term(if b.kind == KindOfBinding::Vocabulary {
                    let base = self.module(b.owner).vocabulary(b.name.text())?;
                    format!("{}{name}", base.as_str())
                } else {
                    name.clone()
                })
            }
            _ => return None,
        })
    }
}

/// The parameter or loop that gives a name its value here.
fn binder(node: &Node, name: &str) -> Option<Node> {
    let mut inner = node.clone();
    for scope in node.ancestors() {
        match scope.kind() {
            Kind::Lambda | Kind::Definition => {
                if let Some(token) = parameter_of(&scope, name) {
                    return token.parent();
                }
            }
            Kind::List => {
                // The element sees every loop, and a loop those before it.
                let element = scope.first_child().as_ref() == Some(&inner);
                let clauses = scope.children().filter(|n| n.kind() == Kind::Generator);
                let start = inner.text_range().start();
                let seen = clauses.filter(|n| element || n.text_range().start() < start);
                let found = seen
                    .filter(|n| loop_variable(n).as_deref() == Some(name))
                    .last();
                if found.is_some() {
                    return found;
                }
            }
            Kind::Block if defines_local(&scope, name) => return None,
            _ => {}
        }
        inner = scope;
    }
    None
}

fn loop_variable(clause: &Node) -> Option<String> {
    let mut names = crate::tokens(clause).filter(|t| t.kind() == Kind::Name);
    Some(names.nth(1)?.text().to_owned())
}

/// The words of a node itself, without those of its children.
fn words(node: &Node) -> String {
    let own = crate::tokens(node).filter(|t| !matches!(t.kind(), Kind::Space | Kind::Comment));
    let own: Vec<_> = own.map(|t| t.text().to_owned()).collect();
    own.join(" ")
}
