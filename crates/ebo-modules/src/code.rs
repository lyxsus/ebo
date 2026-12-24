//! The syntax of whole files as RDF in which every name leads to what it
//! means. Nothing is evaluated. The lossless tree of one file is
//! `syntax(module)`, which knows no meanings.
use crate::{
    BindingId, KindOfBinding, ModuleId, Program, Target, library, resources::defines_local,
    scope::parameter_of, standard::Native,
};
use ebo_syntax::{Kind, Node, is_public};
use oxrdf::{Literal, NamedNode, Term, Triple};
use std::collections::HashMap;

/// The vocabulary that `reflect` already uses for syntax.
const NS: &str = "urn:ebo:syntax:";

enum Meaning {
    /// Declared by this node: a definition, a parameter, a loop or a file.
    Place(Node),
    Standard(String),
    Term(String),
}

/// How a name leads to its meaning.
enum Route {
    /// By declarations alone.
    Static,
    /// Through this declaration, of which it then reads these fields.
    Field(BindingId, String),
    /// Through a record that no declaration names.
    Computed,
}

impl Program {
    /// Each node has its `kind`, its `child` nodes and its own words as
    /// `text`. `index` numbers all nodes from 0 in source order, a parent
    /// before its children. A literal has its RDF term as `value`. A name has a `target`, which is the node that
    /// declares it or a standard name, or else an `iri`. `member` holds the
    /// fields that a path then reads.
    pub fn code(&self, files: &[ModuleId]) -> Vec<Triple> {
        let mut nodes: Vec<(ModuleId, Node)> = vec![];
        for &file in files {
            self.collect(file, self.module(file).root.clone(), &mut nodes);
        }
        let index: HashMap<&Node, usize> =
            nodes.iter().enumerate().map(|(i, (_, n))| (n, i)).collect();
        let digest = files.first().map_or("", |&f| &self.module(f).digest);
        let name = |i: usize| NamedNode::new_unchecked(format!("{NS}program:{digest}:{i}"));
        let word = |w: &str| NamedNode::new_unchecked(format!("{NS}{w}"));
        let mut facts = vec![];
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
            let meaning = self.meaning(*owner, node);
            if let Some((meaning, members)) = meaning.or_else(|| self.term(*owner, node)) {
                match meaning {
                    // A file that only gives data is not among the nodes.
                    Meaning::Place(node) => {
                        if let Some(&at) = index.get(&node) {
                            say("target", name(at).into());
                        }
                    }
                    Meaning::Standard(iri) => {
                        say("target", NamedNode::new_unchecked(iri).into());
                    }
                    Meaning::Term(iri) => say("iri", NamedNode::new_unchecked(iri).into()),
                }
                if !members.is_empty() {
                    say("member", Literal::new_simple_literal(members).into());
                }
            }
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

    /// A bare name in a graph that nothing declares is an RDF name.
    fn term(&self, owner: ModuleId, node: &Node) -> Option<(Meaning, String)> {
        if node.kind() != Kind::Reference || !crate::is_structural(node) {
            return None;
        }
        let iri = self.module(owner).vocabularies.resolve(node).ok()?.value;
        Some((Meaning::Term(iri.as_str().to_owned()), String::new()))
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
        match self.route(owner, node, 0) {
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

    /// Whether a name leads through a field of a record. The linker follows
    /// such a name to what the field holds. But a record has a value only if
    /// all its fields have one, so the graph must not leave the record out.
    fn route(&self, owner: ModuleId, node: &Node, depth: usize) -> Route {
        if depth > 80 {
            return Route::Computed;
        }
        let Some(token) = node.last_token() else {
            return Route::Static;
        };
        match node.kind() {
            Kind::Group => match node.first_child() {
                Some(inner) => self.route(owner, &inner, depth + 1),
                None => Route::Static,
            },
            Kind::Reference => {
                let path = token.text().trim_start_matches('$');
                let mut parts = path.split("::");
                let first = parts.next().unwrap_or("");
                if first.is_empty() {
                    return Route::Static;
                }
                if let Ok(Some(id)) = self.lexical(owner, first, node) {
                    return self.along(owner, node, id, parts.collect(), depth);
                }
                // A path to another file, such as `src::shapes::unit`.
                let ends = path.match_indices("::").map(|(at, _)| at);
                for end in ends.collect::<Vec<_>>().into_iter().rev() {
                    if let Ok(Target::Module(file)) = self.resolve_name(owner, &path[..end], node) {
                        let rest = path[end + 2..].split("::").collect();
                        return self.within(owner, node, file, rest, depth);
                    }
                }
                Route::Static
            }
            Kind::Select | Kind::Lookup => {
                let mut parts = node.children();
                let head = match node.kind() {
                    Kind::Select => parts.next(),
                    _ => None,
                };
                let base = match &head {
                    Some(head) => match self.route(owner, head, depth + 1) {
                        Route::Static => self.resolve_expr(owner, head),
                        _ => return Route::Computed,
                    },
                    None => {
                        let name = node.first_token().map(|t| t.text().to_owned());
                        self.resolve_name(owner, &name.unwrap_or_default(), node)
                    }
                };
                let key = parts.next().map(|key| crate::resources::literal_key(&key));
                let names = match &key {
                    Some(Some(key)) => vec![key.as_str()],
                    Some(None) => return Route::Static,
                    None => token.text().split("::").skip(1).collect(),
                };
                let route = match base {
                    Ok(Target::Module(file)) => self.within(owner, node, file, names, depth),
                    Ok(Target::Record(..)) => Route::Computed,
                    _ => Route::Static,
                };
                match route {
                    Route::Static => Route::Static,
                    _ => Route::Computed,
                }
            }
            _ => Route::Static,
        }
    }

    /// The rest of a path that has come to a file or a block.
    fn within(
        &self,
        owner: ModuleId,
        node: &Node,
        file: ModuleId,
        mut names: Vec<&str>,
        depth: usize,
    ) -> Route {
        if names.is_empty() {
            return Route::Static;
        }
        match self.public_id(file, names.remove(0), owner, node) {
            Ok(Some(id)) => self.along(owner, node, id, names, depth),
            _ => Route::Static,
        }
    }

    /// The rest of a path that has come to a declaration.
    fn along(
        &self,
        owner: ModuleId,
        node: &Node,
        id: BindingId,
        names: Vec<&str>,
        depth: usize,
    ) -> Route {
        let leaves = self.terminals(id);
        let id = match leaves.first() {
            Some(&leaf) if leaves.len() == 1 => leaf,
            _ => return Route::Static,
        };
        let b = self.binding(id);
        let through = match b.kind {
            KindOfBinding::Value => b.body().is_some_and(|body| {
                !matches!(self.route(b.owner, &body, depth + 1), Route::Static)
            }),
            KindOfBinding::Member => {
                let source = b.statement.first_child();
                return match source.map(|s| self.resolve_expr(b.owner, &s)) {
                    Some(Ok(Target::Record(..))) => Route::Computed,
                    _ => Route::Static,
                };
            }
            _ => false,
        };
        match self.declaration_target(id) {
            _ if through => Route::Field(id, names.join("::")),
            Ok(Target::Record(..)) if !names.is_empty() => Route::Field(id, names.join("::")),
            Ok(Target::Module(file)) => self.within(owner, node, file, names, depth + 1),
            _ => Route::Static,
        }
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
