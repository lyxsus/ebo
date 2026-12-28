//! Checked constructors for RDF terms used by the `rdf` standard module.
use super::{Args, Engine, Env, Node, Result, Value};
use crate::program::graph_program;
use crate::{Ground, exact::Atom};
use oxrdf::{Literal, NamedNode, NamedOrBlankNode, Term, Triple};
use std::{fmt, sync::Arc};

/// Keep recursive quoted values finite, even when a host supplies a value
/// assembled outside the Ebo parser.
const MAX_TERM_BYTES: usize = graph_program::MAX_BYTES;
pub(super) const MAX_QUOTED_DEPTH: usize = 32;

pub(super) fn checked_iri(text: &str) -> std::result::Result<NamedNode, String> {
    if text.len() > MAX_TERM_BYTES {
        return Err("RDF IRI exceeds the term byte limit".into());
    }
    NamedNode::new(text).map_err(|e| format!("invalid absolute IRI: {e}"))
}

pub(super) fn term_from_value(value: &Value) -> std::result::Result<Term, String> {
    match value {
        Value::Iri(iri) | Value::Term(Ground::Iri(iri)) => {
            if iri.as_str().len() > MAX_TERM_BYTES {
                return Err("RDF term exceeds the term byte limit".into());
            }
            Ok(iri.as_ref().clone().into())
        }
        Value::Term(Ground::Other(text)) => {
            if text.len() > MAX_TERM_BYTES {
                return Err("RDF term exceeds the term byte limit".into());
            }
            let term = text
                .parse::<Term>()
                .map_err(|e| format!("invalid RDF term: {e}"))?;
            check_depth(term.as_ref())?;
            Ok(term)
        }
        _ => Err("expected an RDF term".into()),
    }
}

/// Count the serialized spelling without allocating a temporary string.
pub(super) struct ByteBudget(pub(super) usize);

impl fmt::Write for ByteBudget {
    fn write_str(&mut self, text: &str) -> fmt::Result {
        self.0 = self.0.checked_sub(text.len()).ok_or(fmt::Error)?;
        Ok(())
    }
}

fn constructed_term(term: Term) -> std::result::Result<Value, &'static str> {
    use fmt::Write;
    write!(ByteBudget(MAX_TERM_BYTES), "{term}")
        .map_err(|_| "constructed RDF term exceeds the term byte limit")?;
    Ok(Value::from_atom(Atom::Term(term.into())))
}

pub(super) fn check_depth(mut term: oxrdf::TermRef<'_>) -> std::result::Result<(), &'static str> {
    let mut depth = 0;
    while let oxrdf::TermRef::Triple(triple) = term {
        depth += 1;
        if depth > MAX_QUOTED_DEPTH {
            return Err("quoted RDF term exceeds the nesting limit");
        }
        term = triple.object.as_ref();
    }
    Ok(())
}

pub(super) fn checked_quoted(
    subject: Term,
    predicate: Term,
    object: Term,
) -> std::result::Result<Term, String> {
    let subject = match subject {
        Term::NamedNode(n) => NamedOrBlankNode::NamedNode(n),
        Term::BlankNode(n) => NamedOrBlankNode::BlankNode(n),
        Term::Literal(_) | Term::Triple(_) => {
            return Err("quoted triple subject must be an IRI or blank node".into());
        }
    };
    let Term::NamedNode(predicate) = predicate else {
        return Err("quoted triple predicate must be an IRI".into());
    };
    let quoted = Term::Triple(Box::new(Triple::new(subject, predicate, object)));
    check_depth(quoted.as_ref())?;
    Ok(quoted)
}

impl Engine<'_> {
    /// Native implementation behind `rdf::iri(text)`.
    pub(super) fn rdf_iri(&mut self, env: &Env, node: &Node, args: &Args) -> Result<Value> {
        self.signature(env, node, args, 1, &[])?;
        let value = self.eval(env, &args.positional[0])?;
        let Value::String(text) = value else {
            return Err(self.error(env, node, "D004", "rdf::iri requires text"));
        };
        let iri = checked_iri(text.as_str()).map_err(|e| self.error(env, node, "D004", e))?;
        Ok(Value::Iri(Arc::new(iri)))
    }

    /// Native implementation behind both literal overloads.
    pub(super) fn rdf_literal(&mut self, env: &Env, node: &Node, args: &Args) -> Result<Value> {
        self.signature(env, node, args, 1, &["datatype", "language"])?;
        if args.named.len() != 1 {
            return Err(self.error(
                env,
                node,
                "R003",
                "rdf::literal requires exactly one datatype or language label",
            ));
        }
        let lexical = match self.eval(env, &args.positional[0])? {
            Value::String(text) if text.len() <= MAX_TERM_BYTES => text.to_string(),
            Value::String(_) => {
                return Err(self.error(
                    env,
                    node,
                    "M009",
                    "literal lexical form exceeds the term byte limit",
                ));
            }
            _ => return Err(self.error(env, node, "D004", "literal lexical form must be text")),
        };
        let (label, argument) = args.named.first_key_value().unwrap();
        let second = self.eval(env, argument)?;
        let literal = match (label.as_str(), second) {
            ("datatype", value) => {
                let Ok(Term::NamedNode(datatype)) = term_from_value(&value) else {
                    return Err(self.error(
                        env,
                        node,
                        "D004",
                        "literal datatype must be an IRI within the term byte limit",
                    ));
                };
                if datatype == oxrdf::vocab::rdf::LANG_STRING
                    || datatype == oxrdf::vocab::rdf::DIR_LANG_STRING
                {
                    return Err(self.error(
                        env,
                        node,
                        "D004",
                        "language literal datatypes require a language tag",
                    ));
                }
                Literal::new_typed_literal(lexical, datatype)
            }
            ("language", Value::String(language)) if language.len() <= MAX_TERM_BYTES => {
                Literal::new_language_tagged_literal(lexical, language.as_str()).map_err(|e| {
                    self.error(env, node, "D004", format!("invalid language tag: {e}"))
                })?
            }
            ("language", Value::String(_)) => {
                return Err(self.error(
                    env,
                    node,
                    "M009",
                    "language tag exceeds the term byte limit",
                ));
            }
            ("language", _) => {
                return Err(self.error(env, node, "D004", "literal language tag must be text"));
            }
            _ => unreachable!("signature rejects unsupported literal label"),
        };
        constructed_term(Term::Literal(literal)).map_err(|e| self.error(env, node, "M009", e))
    }

    /// Native implementation behind `rdf::quoted(subject, predicate, object)`.
    pub(super) fn rdf_quoted(&mut self, env: &Env, node: &Node, args: &Args) -> Result<Value> {
        self.signature(env, node, args, 3, &[])?;
        let mut term = |index: usize| {
            let value = self.eval(env, &args.positional[index])?;
            term_from_value(&value).map_err(|e| self.error(env, node, "D004", e))
        };
        let quoted = checked_quoted(term(0)?, term(1)?, term(2)?)
            .map_err(|e| self.error(env, node, "D004", e))?;
        constructed_term(quoted).map_err(|e| self.error(env, node, "M009", e))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iri_must_be_absolute_and_literal_lexical_form_is_not_normalized() {
        assert!(checked_iri("relative/path").is_err());
        assert_eq!(
            checked_iri("urn:example:item").unwrap().as_str(),
            "urn:example:item"
        );
        for lexical in ["041", "41"] {
            let literal = Literal::new_typed_literal(lexical, oxrdf::vocab::xsd::INTEGER);
            assert_eq!(literal.value(), lexical);
        }
    }

    #[test]
    fn literal_tags_and_quoted_positions_are_checked() {
        assert!(Literal::new_language_tagged_literal("x", "not a tag").is_err());
        assert!(
            checked_quoted(
                Term::Literal(Literal::new_simple_literal("x")),
                Term::NamedNode(checked_iri("urn:p").unwrap()),
                Term::NamedNode(checked_iri("urn:o").unwrap()),
            )
            .is_err()
        );
        assert!(
            checked_quoted(
                Term::NamedNode(checked_iri("urn:s").unwrap()),
                Term::BlankNode(oxrdf::BlankNode::new("p").unwrap()),
                Term::NamedNode(checked_iri("urn:o").unwrap()),
            )
            .is_err()
        );
    }
    #[test]
    fn checks_serialized_output_size_and_quoted_depth() {
        let literal: Term = Literal::new_simple_literal("\n".repeat(MAX_TERM_BYTES / 2)).into();
        assert!(constructed_term(literal).is_err());

        let object: Term = Literal::new_simple_literal("x".repeat(MAX_TERM_BYTES - 2)).into();
        assert!(constructed_term(object.clone()).is_ok());
        let s: Term = checked_iri("urn:s").unwrap().into();
        let p: Term = checked_iri("urn:p").unwrap().into();
        let quoted = checked_quoted(s.clone(), p.clone(), object).unwrap();
        assert!(constructed_term(quoted).is_err());

        let mut object = s.clone();
        for _ in 0..MAX_QUOTED_DEPTH {
            object = checked_quoted(s.clone(), p.clone(), object).unwrap();
        }
        assert!(checked_quoted(s, p, object).is_err());
    }

    #[test]
    fn conversion_requires_explicit_rdf_values() {
        for value in [
            Value::String("urn:s".into()),
            Value::Integer(41),
            Value::Bool(true),
        ] {
            assert_eq!(term_from_value(&value).unwrap_err(), "expected an RDF term");
        }
    }
}
