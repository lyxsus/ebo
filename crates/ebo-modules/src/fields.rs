//! Names that lead through the fields of records.
use crate::{BindingId, KindOfBinding, ModuleId, Program, Target};
use ebo_syntax::{Kind, Node};
use std::collections::BTreeSet;

/// How a name or a path leads to its meaning.
pub enum Route {
    /// By declarations alone.
    Static,
    /// Through this declaration, of which it then reads these fields.
    Field(BindingId, String),
    /// Through a record that no declaration names.
    Computed,
}

impl Program {
    /// Whether a name leads through a field of a record. The linker follows
    /// such a name to what the field holds. But a record has a value only if
    /// all its fields have one, so the record must not be left out.
    pub fn route(&self, owner: ModuleId, node: &Node) -> Route {
        self.route_at(owner, node, 0)
    }

    fn route_at(&self, owner: ModuleId, node: &Node, depth: usize) -> Route {
        if depth > 80 {
            return Route::Computed;
        }
        let Some(token) = node.last_token() else {
            return Route::Static;
        };
        match node.kind() {
            Kind::Group => match node.first_child() {
                Some(inner) => self.route_at(owner, &inner, depth + 1),
                None => Route::Static,
            },
            Kind::Reference => {
                let path = token.text().trim_start_matches('$');
                let mut parts = path.split("::");
                let first = parts.next().unwrap_or("");
                if first.is_empty() || crate::exports::shadowed(node, first) {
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
                    Some(head) => match self.route_at(owner, head, depth + 1) {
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
                !matches!(self.route_at(b.owner, &body, depth + 1), Route::Static)
            }),
            KindOfBinding::Member => {
                let source = b.statement.first_child();
                return match source.map(|s| self.resolve_expr(b.owner, &s)) {
                    Some(Ok(Target::Record(..))) => Route::Field(id, names.join("::")),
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

    /// The declaration to compute first when a name reads a field of a record
    /// that can fail, and the fields to read from it.
    pub fn field(&self, owner: ModuleId, node: &Node) -> Option<(BindingId, String)> {
        match self.route(owner, node) {
            Route::Field(id, names) if !self.plain_binding(id, &mut 200) => Some((id, names)),
            _ => None,
        }
    }

    /// Whether an expression has a value without any computation: a literal,
    /// a function, a name of one of these, or a record or list of them.
    pub fn plain(&self, owner: ModuleId, node: &Node) -> bool {
        self.plain_within(owner, node, &mut 200)
    }

    fn plain_within(&self, owner: ModuleId, node: &Node, budget: &mut usize) -> bool {
        if *budget == 0 {
            return false;
        }
        *budget -= 1;
        match node.kind() {
            Kind::Lambda => true,
            Kind::Literal => node.first_child().is_none(),
            Kind::Group => node
                .first_child()
                .is_some_and(|inner| self.plain_within(owner, &inner, budget)),
            Kind::List | Kind::Tuple | Kind::Record => {
                let mut names = BTreeSet::new();
                node.children().all(|item| match item.kind() {
                    Kind::NamedArgument => {
                        item.first_token()
                            .is_some_and(|name| names.insert(name.text().to_owned()))
                            && item
                                .first_child()
                                .is_some_and(|value| self.plain_within(owner, &value, budget))
                    }
                    Kind::Generator | Kind::Guard | Kind::Spread => false,
                    _ => self.plain_within(owner, &item, budget),
                })
            }
            Kind::Reference => {
                let target = match self.route(owner, node) {
                    Route::Static => self.resolve_expr(owner, node),
                    Route::Field(id, _) => return self.plain_binding(id, budget),
                    Route::Computed => return false,
                };
                match target {
                    Ok(Target::Declaration(id)) => self.plain_binding(id, budget),
                    Ok(Target::Standard(_) | Target::Term(..)) => true,
                    Ok(Target::Record(owner, record)) => self.plain_within(owner, &record, budget),
                    _ => false,
                }
            }
            _ => false,
        }
    }

    fn plain_binding(&self, id: BindingId, budget: &mut usize) -> bool {
        let b = self.binding(id);
        match b.kind {
            KindOfBinding::Function => true,
            KindOfBinding::Value => {
                b.annotation().is_none()
                    && b.body()
                        .is_some_and(|body| self.plain_within(b.owner, &body, budget))
            }
            _ => false,
        }
    }
}
