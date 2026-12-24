//! Source-level information shared by documentation and editor requests.
use super::{BindingId, KindOfBinding, ModuleId, Program};
use crate::library::{COMMENT, LABEL, SIGNATURE};
use ebo_syntax::Kind;
use oxrdf::Literal;
use std::fmt::Write;

impl Program {
    pub fn signature(&self, binding: BindingId) -> String {
        let b = self.binding(binding);
        let name = b.key();
        let annotation = b
            .annotation()
            .map(|a| a.text().to_string())
            .unwrap_or_default();
        match b.kind {
            KindOfBinding::Vocabulary => format!("{name}::"),
            KindOfBinding::Function => {
                let params: String = b
                    .statement
                    .children()
                    .filter(|n| n.kind() == Kind::Parameters)
                    .map(|p| p.text().to_string())
                    .collect();
                format!("{name}{params}{annotation}")
            }
            KindOfBinding::Value if b.body().is_some_and(|n| n.kind() == Kind::Pattern) => {
                let cols: Vec<_> = b
                    .body()
                    .unwrap()
                    .children()
                    .filter(|c| c.kind() == Kind::Output)
                    .map(|c| c.text().to_string())
                    .collect();
                format!("{name}{annotation} = pattern({})", cols.join(", "))
            }
            _ => format!("{name}{annotation}"),
        }
    }

    pub fn documentation(&self, binding: BindingId) -> String {
        let b = self.binding(binding);
        let prefix =
            &self.module(b.owner).source.text[..usize::from(b.statement.text_range().start())];
        let prefix = if ebo_syntax::is_public(&b.statement) {
            prefix
                .trim_end_matches([' ', '\t'])
                .strip_suffix("pub")
                .unwrap_or(prefix)
        } else {
            prefix
        };
        let mut lines = prefix.lines().rev();
        let mut comments = Vec::new();
        if !prefix.ends_with(['\r', '\n']) && lines.next().is_some_and(|s| !s.trim().is_empty()) {
            return String::new();
        }
        for line in lines {
            let Some(comment) = line.trim_start().strip_prefix('#') else {
                break;
            };
            comments.push(line_of(comment));
        }
        comments.reverse();
        trimmed(comments)
    }

    /// The comment at the top of a file, when a blank line or the end of the
    /// file sets it apart from the first statement.
    pub fn module_documentation(&self, module: ModuleId) -> String {
        let module = self.module(module);
        if module.parent.is_some() {
            return String::new();
        }
        let mut comments = Vec::new();
        for line in module.source.text.lines() {
            match line.strip_prefix('#') {
                Some(comment) => comments.push(line_of(comment)),
                None if line.trim().is_empty() => break,
                None => return String::new(),
            }
        }
        trimmed(comments)
    }

    /// A module and its exported definitions as RDF, one triple to a line.
    pub fn facts(&self, module: ModuleId) -> String {
        let location = &self.module(module).source.location;
        let file = location.rsplit(['/', '\\']).next().unwrap_or(location);
        let iri = self.module_iri(module);
        let mut out = String::new();
        let comment = self.module_documentation(module);
        describe(&mut out, &iri, "Module", file, comment);
        for name in self.module(module).exports() {
            for candidate in self.candidates(module, name) {
                let facts = self.binding_facts(candidate.binding);
                if !facts.is_empty() {
                    let subject = self.definition_iri(candidate.binding);
                    writeln!(out, "{iri} <{EXPORTS}> {subject}.").unwrap();
                    out.push_str(&facts);
                }
            }
        }
        out
    }

    /// The facts about one function or value. Other bindings have none.
    pub fn binding_facts(&self, id: BindingId) -> String {
        let mut out = String::new();
        let b = self.binding(id);
        let class = match b.kind {
            KindOfBinding::Function => "Function",
            KindOfBinding::Value => "Value",
            _ => return out,
        };
        let subject = self.definition_iri(id);
        describe(&mut out, &subject, class, b.key(), self.documentation(id));
        let module = self.module_iri(b.owner);
        writeln!(out, "{subject} <{PART_OF}> {module}.").unwrap();
        writeln!(
            out,
            "{subject} <{SIGNATURE}> {}.",
            literal(&self.signature(id))
        )
        .unwrap();
        out
    }

    /// The digest of a file names it, so the name is the same on every machine.
    pub(crate) fn module_iri(&self, module: ModuleId) -> String {
        let root = self.root_module(module);
        format!("<urn:ebo:module:{}>", self.module(root).digest)
    }

    /// A definition inside a block also carries its position, because blocks
    /// can reuse a name.
    pub fn definition_iri(&self, id: BindingId) -> String {
        let b = self.binding(id);
        let digest = &self.module(self.root_module(b.owner)).digest;
        let name = b.key();
        if self.module(b.owner).parent.is_none() {
            return format!("<urn:ebo:module:{digest}#{name}>");
        }
        let at = usize::from(b.name.text_range().start());
        format!("<urn:ebo:module:{digest}#{name}:{at}>")
    }
}

fn describe(out: &mut String, subject: &str, class: &str, label: &str, comment: String) {
    writeln!(out, "{subject} <{TYPE}> <urn:ebo:doc:{class}>.").unwrap();
    writeln!(out, "{subject} <{LABEL}> {}.", literal(label)).unwrap();
    if !comment.is_empty() {
        writeln!(out, "{subject} <{COMMENT}> {}.", literal(&comment)).unwrap();
    }
}

fn literal(text: &str) -> String {
    Literal::new_simple_literal(text).to_string()
}

/// One comment line without its `#` and the space after it. Indentation that
/// follows is kept, so that examples and lists keep their shape.
fn line_of(comment: &str) -> &str {
    comment.strip_prefix(' ').unwrap_or(comment).trim_end()
}

fn trimmed(lines: Vec<&str>) -> String {
    lines.join("\n").trim_matches('\n').to_owned()
}

const TYPE: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#type";
pub(crate) const DOC: &str = "urn:ebo:doc:";
const EXPORTS: &str = "urn:ebo:doc:exports";
const PART_OF: &str = "http://purl.org/dc/terms/isPartOf";
