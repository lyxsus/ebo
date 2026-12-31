//! Bounded observations from the ordinary evaluator. Never force an input,
//! or retain payloads, paths or captured values.
use super::{Engine, Instance, Value};
use ebo_modules::{BindingId, Result};
use ebo_syntax::Node;
use oxrdf::{Literal, NamedNode, Triple};
use std::collections::HashMap;

pub(super) struct Trace {
    limit: usize,
    omitted: usize,
    events: Vec<(Node, Instance, Event)>,
}
enum Event {
    Value(&'static str),
    Error(&'static str),
    Dispatch(BindingId, Instance, usize),
    Other(&'static str),
    Native(String),
    Read(bool),
}
impl Trace {
    fn push(&mut self, n: &Node, instance: Instance, event: Event) {
        if self.events.len() < self.limit {
            self.events.push((n.clone(), instance, event))
        } else {
            self.omitted += 1
        }
    }
    pub(super) fn dispatch(&mut self, n: &Node, i: Instance, v: &Value) {
        self.push(
            n,
            i,
            match v {
                Value::Function(instance, b) => Event::Dispatch(*b, *instance, 0),
                Value::Partial(f) => Event::Dispatch(f.binding, f.frame.instance, f.group),
                Value::Native(_) => return,
                _ => Event::Other(v.kind()),
            },
        )
    }
    pub(super) fn native(&mut self, n: &Node, i: Instance, op: &str) {
        self.push(n, i, Event::Native(op.into()))
    }
    pub(super) fn read(&mut self, n: &Node, i: Instance, ok: bool) {
        self.push(n, i, Event::Read(ok))
    }
    pub(super) fn value(&mut self, n: &Node, i: Instance, v: &Result<Value>) {
        self.push(
            n,
            i,
            match v {
                Ok(value) => Event::Value(value.kind()),
                Err(err) => Event::Error(err.code),
            },
        )
    }
}
fn e(local: &str) -> NamedNode {
    NamedNode::new_unchecked(format!("urn:ebo:semantic:v1:{local}"))
}

impl Engine<'_> {
    /// Start a new trace. Execution modes are unchanged. External and VM work can skip events.
    pub fn begin_semantic_trace(&mut self, limit: usize) {
        self.semantic_trace = Some(Box::new(Trace {
            limit,
            events: Vec::new(),
            omitted: 0,
        }));
    }

    /// Return static facts plus the recorded events. Supply a fresh run IRI per trace.
    pub fn take_semantic_trace(&mut self, run: NamedNode) -> Option<Vec<Triple>> {
        let trace = self.semantic_trace.take()?;
        let (mut rows, nodes) = crate::static_check::semantic::snapshot(self.program);
        let ids: HashMap<_, _> = nodes
            .occurrences
            .into_iter()
            .map(|(_, n, id)| (n, id))
            .collect();
        rows.push(Triple::new(
            run.clone(),
            oxrdf::vocab::rdf::TYPE,
            e("Execution"),
        ));
        rows.push(Triple::new(run.clone(), e("coverage"), e("Partial")));
        rows.push(Triple::new(
            run.clone(),
            e("omitted"),
            Literal::from(trace.omitted as i64),
        ));
        for (seq, (node, instance, event)) in trace.events.into_iter().enumerate() {
            let id = NamedNode::new_unchecked(format!("{}:event:{seq}", run.as_str()));
            rows.push(Triple::new(run.clone(), e("event"), id.clone()));
            let mut say = |p: &str, o: oxrdf::Term| rows.push(Triple::new(id.clone(), e(p), o));
            say("position", Literal::from(seq as i64).into());
            say("instance", Literal::from(instance as i64).into());
            if let Some(site) = ids.get(&node) {
                say("atOccurrence", site.clone().into());
            }
            match event {
                Event::Dispatch(b, owner, group) => {
                    say("observedTarget", nodes.bindings[b].clone().into());
                    say("targetInstance", Literal::from(owner as i64).into());
                    say("parameterGroup", Literal::from(group as i64).into());
                }
                Event::Other(kind) => say("callableKind", Literal::from(kind).into()),
                Event::Value(kind) => say("observedType", Literal::from(kind).into()),
                Event::Error(code) => say("errorCode", Literal::from(code).into()),
                Event::Native(op) => say("nativeDispatch", Literal::new_simple_literal(op).into()),
                Event::Read(ok) => say("readSucceeded", Literal::from(ok).into()),
            }
        }
        Some(rows)
    }
}
