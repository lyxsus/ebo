//! Explain a bare name that nothing binds. RDF positions and type positions
//! read a bare name as a term. An expression requires ::name for the same term,
//! so a misspelled binding can never turn into a valid IRI.
use crate::{KindOfBinding, ModuleId, Program, standard};
use ebo_syntax::{Kind, Node};

/// Root bindings that model commands supply when they run a program. A checker
/// that sees only the source must not report them.
const INPUTS: [&str; 5] = ["carry", "config", "position", "tokens", "weights"];

pub fn supplied(name: &str) -> bool {
    INPUTS.contains(&name)
}

impl Program {
    /// The message for an unbound name, with the closest name in scope.
    pub fn unknown_name(&self, owner: ModuleId, node: &Node, name: &str) -> String {
        let mut text = self.unknown("name", owner, node, name);
        let mut at = Some(owner);
        while let Some(id) = at {
            let m = self.module(id);
            if m.declared_default {
                let stop = if text.ends_with('?') { "" } else { "." };
                text.push_str(&format!("{stop} Write ::{name} for the RDF term"));
                break;
            }
            at = m.parent;
        }
        text
    }

    pub fn unknown_function(&self, owner: ModuleId, node: &Node, name: &str) -> String {
        self.unknown("function", owner, node, name)
    }

    fn unknown(&self, what: &str, owner: ModuleId, node: &Node, name: &str) -> String {
        let visible = self.visible_names(owner, node.text_range().start());
        if let Some(home) = standard::source(name) {
            format!("unknown {what} {name}. Bind it with {{ {name} }} = {home}")
        } else if let Some(near) = nearest(name, visible.iter().map(String::as_str)) {
            format!("unknown {what} {name}. Did you mean {near}?")
        } else {
            format!("unknown {what} {name}")
        }
    }

    /// A bare name in a value position of an explicit module that no scope,
    /// parameter or RDF declaration binds. Type and RDF positions, and the
    /// words that name a profile or direction, read a bare name differently.
    pub fn unbound(&self, owner: ModuleId, node: &Node) -> bool {
        let m = self.module(owner);
        if !m.explicit() || node.kind() != Kind::Reference || crate::is_structural(node) {
            return false;
        }
        let token = node.first_token().unwrap();
        let name = token.text();
        token.kind() == Kind::Name
            && !matches!(
                name,
                "std" | "src" | "project" | "packages" | "host" | "self"
            )
            && self.lexical(owner, name, node).is_ok_and(|id| id.is_none())
            && !m.resources.contains_key(name)
            && m.vocabulary_alias(name).is_none()
            && !m
                .declarations(name)
                .any(|id| self.binding(id).kind == KindOfBinding::Rdf)
            && !crate::resources::hidden(node, name)
            && !node.ancestors().any(|n| {
                n.kind() == Kind::List
                    && n.children().any(|g| {
                        g.kind() == Kind::Generator
                            && ebo_syntax::labels(&g).any(|t| t.text() == name && t != token)
                    })
            })
    }
}

/// The closest candidate within one edit, or two for names over eight letters.
/// A swap of neighbouring letters is one edit. Ties go to the first name.
pub fn nearest<'a>(name: &str, candidates: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let length = name.chars().count();
    let limit = match length {
        0..=2 => return None,
        3..=8 => 1,
        _ => 2,
    };
    candidates
        .filter(|c| *c != name && c.chars().count() > 2)
        .filter_map(|c| Some((distance(name, c, limit)?, c)))
        .min()
        .map(|(_, c)| c)
}

fn distance(a: &str, b: &str, limit: usize) -> Option<usize> {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a.len().abs_diff(b.len()) > limit {
        return None;
    }
    let mut rows = vec![vec![0; b.len() + 1]; a.len() + 1];
    for (i, row) in rows.iter_mut().enumerate() {
        row[0] = i
    }
    for (j, cell) in rows[0].iter_mut().enumerate() {
        *cell = j
    }
    for i in 1..=a.len() {
        for j in 1..=b.len() {
            let change = usize::from(a[i - 1] != b[j - 1]);
            let mut best = (rows[i - 1][j] + 1)
                .min(rows[i][j - 1] + 1)
                .min(rows[i - 1][j - 1] + change);
            if i > 1 && j > 1 && a[i - 1] == b[j - 2] && a[i - 2] == b[j - 1] {
                best = best.min(rows[i - 2][j - 2] + 1)
            }
            rows[i][j] = best;
        }
    }
    Some(rows[a.len()][b.len()]).filter(|d| *d <= limit)
}

#[cfg(test)]
mod tests {
    use super::nearest;

    #[test]
    fn suggests_only_close_names() {
        let names = ["status", "limit", "count", "sum"];
        let near = |s| nearest(s, names.into_iter());
        assert_eq!(near("statsu"), Some("status"));
        assert_eq!(near("limt"), Some("limit"));
        assert_eq!(near("smu"), Some("sum"));
        assert_eq!(near("lab"), None);
        assert_eq!(near("status"), None);
        assert_eq!(near("cy"), None);
    }
}
