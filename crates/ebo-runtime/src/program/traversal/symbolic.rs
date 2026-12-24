//! Paths while a program is checked against a certificate. A path from a
//! symbolic graph only records its start and its relationships. A path from
//! a plain graph is evaluated as usual and keeps the same record beside it.
use super::{Engine, Env, Relation, Shape, Value, View, shape::FieldContract};
use crate::{
    Ground,
    logic::replay::{Question, Start},
};
use ebo_core::Iri;
use ebo_modules::Result;
use ebo_syntax::Node;
use std::{collections::BTreeSet, rc::Rc};

fn resource(term: &Ground) -> bool {
    matches!(term, Ground::Iri(_)) || term.text().starts_with("_:")
}

impl Engine<'_> {
    pub(super) fn replayed(
        &self,
        env: &Env,
        node: &Node,
        view: &View,
        start: impl FnOnce() -> Start,
    ) -> Result<Option<Question>> {
        if !self.symbolic {
            return Ok(None);
        }
        Question::raw(view.data.clone())
            .start(start())
            .map(Some)
            .map_err(|e| self.error(env, node, "K001", e))
    }

    pub(super) fn symbolic_subject(
        &self,
        env: &Env,
        node: &Node,
        graph: &Question,
        key: &Value,
    ) -> Result<Value> {
        let subject = key.as_ground().filter(resource).ok_or_else(|| {
            self.error(
                env,
                node,
                "G001",
                "an RDF subject must be an IRI or scoped blank node",
            )
        })?;
        graph
            .clone()
            .start(Start::Given(Rc::new([subject].into())))
            .map(|v| Value::Question(Box::new(v)))
            .map_err(|e| self.error(env, node, "K001", e))
    }

    pub(super) fn symbolic_start(&self, env: &Env, node: &Node, by: &Value) -> Result<Start> {
        match by {
            Value::Iri(class) => Ok(Start::Class(class.clone())),
            Value::Pattern(p) if p.columns.len() == 1 => Ok(Start::Match(*p.clone())),
            Value::List(items) => items
                .iter()
                .map(|v| v.as_ground().filter(resource))
                .collect::<Option<BTreeSet<_>>>()
                .map(|terms| Start::Given(Rc::new(terms)))
                .ok_or_else(|| self.error(env, node, "G001", "expected RDF subjects")),
            _ => Err(self.error(
                env,
                node,
                "G001",
                "subjects expects a unary pattern or explicit subject list",
            )),
        }
    }

    pub(super) fn symbolic_step(
        &self,
        env: &Env,
        node: &Node,
        path: &Question,
        relation: &Relation,
        field: Option<FieldContract>,
    ) -> Result<Value> {
        if field.as_ref().is_some_and(|f| f.list) {
            return Err(self.error(env, node, "K001", "an RDF list has no proof replay yet"));
        }
        path.follow(relation, field.and_then(|f| f.shape))
            .map(|v| Value::Question(Box::new(v)))
            .map_err(|e| self.error(env, node, "K001", e))
    }

    pub(in crate::program) fn symbolic_member(
        &mut self,
        env: &Env,
        node: &Node,
        path: &Question,
        key: &str,
        iri: Option<Iri>,
    ) -> Result<Value> {
        let shape = path.path().and_then(|p| p.shape()).cloned();
        let (relation, field) = self.selection(env, node, shape.as_ref(), None, key, iri)?;
        self.symbolic_step(env, node, path, &relation, field)
    }

    pub(super) fn symbolic_view(
        &self,
        env: &Env,
        node: &Node,
        path: &Question,
        target: Value,
        blocked: BTreeSet<Iri>,
    ) -> Result<Value> {
        let shape: Rc<Shape> = match target {
            Value::Shape(shape) => shape,
            _ => {
                return Err(self.error(
                    env,
                    node,
                    "K001",
                    "a view by class has no proof replay yet. Name a shape",
                ));
            }
        };
        path.shaped(shape, blocked)
            .map(|v| Value::Question(Box::new(v)))
            .map_err(|e| self.error(env, node, "K001", e))
    }

    /// The proof question of an ordinary path.
    pub(in crate::program) fn asked(
        &self,
        env: &Env,
        node: &Node,
        path: &super::Traversal,
    ) -> Result<Question> {
        let question = match &path.replay {
            _ if !path.valid() => Err("this path breaks its contract".to_owned()),
            _ if path.keys.is_empty() => Err("no positive witness to replay".to_owned()),
            Some(q)
                if path.operation.is_none()
                    && path.projection.is_none()
                    && path.lists.is_none() =>
            {
                q.reached()
            }
            _ => Err(
                "proof replay supports the endpoints of a path, not its fields, lists or totals"
                    .to_owned(),
            ),
        };
        question.map_err(|e| self.error(env, node, "K001", e))
    }
}
