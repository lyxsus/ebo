use crate::{
    Atom, Column, Located, Pattern, Port,
    resolve::{Result, Scope, error},
};
use oxrdf::vocab::rdf;
use rdfx_syntax::{Kind, Node};
use std::{collections::BTreeSet, sync::Arc};

impl Scope {
    pub(crate) fn pattern(&self, node: &Node) -> Result<Pattern> {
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
                        .map(|annotation| self.term(&annotation.first_child().unwrap()))
                        .transpose()?;
                    pattern.columns.push(Column { slot, hint });
                }
                Kind::Fact => pattern.fact(self, &child)?,
                _ => {
                    return Err(error(
                        &child,
                        "R001",
                        "M1 requires a positive triple pattern",
                    ));
                }
            }
        }
        Ok(pattern)
    }
}

impl Pattern {
    fn slot(&self, name: &str) -> Option<usize> {
        self.variables
            .binary_search_by(|n| n.as_str().cmp(name))
            .ok()
    }

    fn port(&self, scope: &Scope, node: &Node) -> Result<Located<Port>> {
        let value = if let Some(var) = node.first_token().filter(|t| t.kind() == Kind::Var) {
            Port::Slot(self.slot(var.text()).unwrap())
        } else {
            Port::Constant(scope.term(node)?.value)
        };
        Ok(Located {
            value,
            range: node.text_range(),
        })
    }

    fn fact(&mut self, scope: &Scope, fact: &Node) -> Result<()> {
        let mut children = fact.children().peekable();
        let subject = self.port(scope, &children.next().unwrap())?;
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
                    object: self.port(scope, &class)?,
                });
            }
        } else if let Some(pred) = children.next_if(|n| n.kind() != Kind::Fields) {
            self.atoms.push(Atom {
                subject,
                predicate: scope.term(&pred)?,
                object: self.port(scope, &children.next().unwrap())?,
            });
            return Ok(());
        }
        if let Some(fields) = children.next() {
            for field in fields.children() {
                let mut items = field.children();
                let predicate = scope.term(&items.next().unwrap())?;
                for object in items {
                    self.atoms.push(Atom {
                        subject: subject.clone(),
                        predicate: predicate.clone(),
                        object: self.port(scope, &object)?,
                    });
                }
            }
        }
        Ok(())
    }
}
