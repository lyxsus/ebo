use crate::{
    Atom, Column, Ground, Iri, Located, Pattern, Port,
    resolve::{Result, Scope, error},
};
use oxrdf::vocab::rdf;
use rdfx_syntax::{Kind, Node};
use std::{collections::BTreeSet, sync::Arc};

impl Scope {
    pub(crate) fn pattern(&self, node: &Node) -> Result<Pattern> {
        lower_pattern(node, |n| {
            let value = self.term(n)?;
            Ok(Located {
                value: Ground::Iri(value.value),
                range: value.range,
            })
        })
    }
}

/// Compile a checked pattern in its defining lexical environment. Only its
/// signature is shared with another invocation. The resolver supplies constants
/// and captures, while this pass owns the local slots and atom order.
pub fn lower_pattern(
    node: &Node,
    resolve: impl FnMut(&Node) -> Result<Located<Ground>>,
) -> Result<Pattern> {
    lower(node, resolve, true)
}

/// Lower the relational body and output slots. The linked evaluator
/// compiles its expression-valued contracts in their lexical scope.
pub fn lower_body(
    node: &Node,
    resolve: impl FnMut(&Node) -> Result<Located<Ground>>,
) -> Result<Pattern> {
    lower(node, resolve, false)
}

fn lower(
    node: &Node,
    mut resolve: impl FnMut(&Node) -> Result<Located<Ground>>,
    class_hints: bool,
) -> Result<Pattern> {
    if node.kind() != Kind::Pattern {
        return Err(error(node, "R001", "expected a pattern literal"));
    }
    let mut names = BTreeSet::new();
    for fact in node.children().filter(|n| n.kind() == Kind::Fact) {
        for token in fact
            .descendants_with_tokens()
            .filter_map(|e| e.into_token())
        {
            if token.kind() == Kind::Var {
                names.insert(token.text().to_owned());
            }
        }
    }
    let mut pattern = Pattern {
        variables: names.into_iter().collect(),
        columns: Vec::new(),
        atoms: Vec::new(),
    };
    for child in node.children() {
        match child.kind() {
            Kind::Output => {
                let name = child.first_token().unwrap();
                let value = pattern.slot(name.text()).ok_or_else(|| {
                    error(&child, "R005", format!("unbound output {}", name.text()))
                })?;
                let slot = Located {
                    value,
                    range: name.text_range(),
                };
                let hint = child
                    .first_child()
                    .filter(|_| class_hints)
                    .map(|annotation| {
                        iri(&annotation, resolve(&annotation.first_child().unwrap())?)
                    })
                    .transpose()?;
                pattern.columns.push(Column { slot, hint });
            }
            Kind::Fact => pattern.fact(&mut resolve, &child)?,
            _ => {
                return Err(error(&child, "R001", "expected a positive triple pattern"));
            }
        }
    }
    Ok(pattern)
}

fn iri(node: &Node, term: Located<Ground>) -> Result<Located<Iri>> {
    let Ground::Iri(value) = term.value else {
        return Err(error(
            node,
            "R002",
            "expected an IRI for predicate or class",
        ));
    };
    Ok(Located {
        value,
        range: term.range,
    })
}

impl Pattern {
    fn slot(&self, name: &str) -> Option<usize> {
        self.variables
            .binary_search_by(|n| n.as_str().cmp(name))
            .ok()
    }

    fn port(
        &self,
        resolve: &mut impl FnMut(&Node) -> Result<Located<Ground>>,
        node: &Node,
    ) -> Result<Located<Port>> {
        let value = if let Some(var) = node.first_token().filter(|t| t.kind() == Kind::Var) {
            Port::Slot(self.slot(var.text()).unwrap())
        } else {
            Port::Constant(resolve(node)?.value)
        };
        Ok(Located {
            value,
            range: node.text_range(),
        })
    }

    fn fact(
        &mut self,
        resolve: &mut impl FnMut(&Node) -> Result<Located<Ground>>,
        fact: &Node,
    ) -> Result<()> {
        let mut children = fact.children().peekable();
        let subject = self.port(resolve, &children.next().unwrap())?;
        // Count punctuation, not children. "?x: A, B" and "?x A B" both
        // contain three references but have different predicates.
        let colon = fact
            .children_with_tokens()
            .find(|el| el.kind() == Kind::Colon);
        if let Some(colon) = colon {
            let predicate = Located {
                value: Arc::new(rdf::TYPE.into_owned()),
                range: colon.text_range(),
            };
            while let Some(class) = children.next_if(|n| n.kind() != Kind::Fields) {
                self.atoms.push(Atom {
                    subject: subject.clone(),
                    predicate: predicate.clone(),
                    object: self.port(resolve, &class)?,
                });
            }
        } else if let Some(pred) = children.next_if(|n| n.kind() != Kind::Fields) {
            self.atoms.push(Atom {
                subject,
                predicate: iri(&pred, resolve(&pred)?)?,
                object: self.port(resolve, &children.next().unwrap())?,
            });
            return Ok(());
        }
        if let Some(fields) = children.next() {
            for field in fields.children() {
                let mut items = field.children();
                let pred = items.next().unwrap();
                let predicate = iri(&pred, resolve(&pred)?)?;
                for object in items {
                    self.atoms.push(Atom {
                        subject: subject.clone(),
                        predicate: predicate.clone(),
                        object: self.port(resolve, &object)?,
                    });
                }
            }
        }
        Ok(())
    }
}
