//! Source-level information shared by documentation and editor requests.
use super::{BindingId, KindOfBinding, Program};
use ebo_syntax::Kind;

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
            comments.push(comment.trim());
        }
        comments.reverse();
        comments.join("\n")
    }
}
