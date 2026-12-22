//! The static RDF subset has no evaluator callbacks. Only IRIs, anonymous
//! or labelled blanks and literals can contribute terms to the frozen graph.
use ebo_modules::Program;
use ebo_syntax::{Kind, Node};

pub(super) fn iri(node: &Node) -> bool {
    node.first_token().is_some_and(|t| {
        t.kind() == Kind::Iri
            || (t.kind() == Kind::Path
                && t.text().starts_with("::")
                && !t.text()[2..].contains("::"))
    })
}

pub(super) fn literal(p: &Program, node: &Node) -> Result<(), String> {
    for child in node.descendants() {
        if child.kind() == Kind::Spread
            || (child.kind() == Kind::Reference
                && !iri(&child)
                && !child.first_token().is_some_and(|t| t.kind() == Kind::Blank))
        {
            return Err(p
                .error(
                    0,
                    &child,
                    "P001",
                    "parallel graph literals require explicit IRIs or blanks and no spreads",
                )
                .to_string());
        }
    }
    Ok(())
}
