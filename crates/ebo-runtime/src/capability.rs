//! Small contextual questions common to the static checker, evaluator and
//! incremental planner. Establishing a call boundary makes no claim about
//! termination, effects, semantic laws, or the cost of running its body.
use crate::types::Type;
use ebo_modules::{BindingId, KindOfBinding, ModuleId, Program, Target, standard::Native};
use ebo_syntax::{Kind, Node};
use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Debug, PartialEq, Eq, Serialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Status {
    Established,
    Refuted,
    Unresolved,
    Blocked,
    Exhausted,
    Contradictory,
}

#[derive(Debug, Serialize)]
pub(crate) struct Decision {
    pub observation: String,
    pub status: Status,
    pub realization: Option<String>,
    pub evidence: Vec<String>,
    pub dependencies: Vec<String>,
    pub assumptions: Vec<String>,
    pub obligations: Vec<String>,
    pub estimated_calls: Option<usize>,
}
impl Decision {
    pub fn ask(observation: impl Into<String>) -> Self {
        Self {
            observation: observation.into(),
            status: Status::Unresolved,
            realization: None,
            evidence: vec![],
            dependencies: vec![],
            assumptions: vec![],
            obligations: vec![],
            estimated_calls: None,
        }
    }
    pub fn stop(mut self, status: Status, reason: impl Into<String>) -> Self {
        self.status = status;
        self.obligations.push(reason.into());
        self
    }
    pub fn establish(mut self, realization: impl Into<String>, why: impl Into<String>) -> Self {
        self.status = Status::Established;
        self.realization = Some(realization.into());
        self.evidence.push(why.into());
        self
    }
    pub fn reason(&self) -> String {
        format!(
            "{} · {:?} · {}",
            self.observation,
            self.status,
            self.evidence
                .iter()
                .chain(self.obligations.iter())
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        )
    }
}

/// Only the closed signature fragment. Never evaluate a declaration, call a
/// type constructor, read a graph, acquire an observation or run the callee.
pub(crate) fn simple_type(
    program: &Program,
    m: ModuleId,
    node: &Node,
    budget: &mut usize,
) -> Option<Type> {
    *budget = budget.checked_sub(1)?;
    match node.kind() {
        Kind::Group | Kind::Annotation => {
            return simple_type(program, m, &node.first_child()?, budget);
        }
        Kind::Tuple => {
            let types = node
                .children()
                .map(|t| simple_type(program, m, &t, budget))
                .collect::<Option<Vec<_>>>()?;
            return Some(Type::Tuple(types.into()));
        }
        Kind::Binary => {
            let op = node
                .children_with_tokens()
                .filter_map(|t| t.into_token())
                .find(|t| !matches!(t.kind(), Kind::Space | Kind::Comment))?;
            let first = node.first_child()?;
            let a = simple_type(program, m, &first, budget)?;
            let a = if op.kind() == Kind::Arrow && first.kind() == Kind::Tuple {
                let Type::Tuple(types) = a else { return None };
                Type::arguments(types.to_vec()).into()
            } else {
                a.into()
            };
            let b = simple_type(program, m, &node.last_child()?, budget)?.into();
            return Some(match op.kind() {
                Kind::Arrow => Type::Arrow(a, b),
                Kind::Amp => Type::Both(a, b),
                Kind::Pipe => Type::Either(a, b),
                _ => return None,
            });
        }
        _ => (),
    }
    match program.resolve_expr(m, node).ok()? {
        Target::Standard(Native::Declaration(name)) => {
            Type::primitive(&name).or(match name.as_str() {
                "Float32" => Some(Type::Primitive("Float32")),
                "Float64" => Some(Type::Primitive("Float64")),
                _ => None,
            })
        }
        Target::Declaration(id) => {
            let b = program.binding(id);
            if b.kind != KindOfBinding::Value {
                return None;
            }
            simple_type(program, b.owner, &b.body()?, budget)
        }
        Target::Record(owner, record) => {
            let mut map = BTreeMap::new();
            for field in record.children() {
                if field.kind() != Kind::NamedArgument {
                    return None;
                }
                map.insert(
                    field.first_token()?.text().to_owned(),
                    simple_type(program, owner, &field.first_child()?, budget)?,
                );
            }
            Some(Type::Product(map.into()))
        }
        _ => None,
    }
}

pub(crate) fn signature(
    program: &Program,
    id: BindingId,
    skip: usize,
    required: &Type,
) -> Decision {
    let b = program.binding(id);
    let mut answer = Decision::ask(format!("{} satisfies {required}", b.key()));
    answer.dependencies.push(format!(
        "{}@{}",
        program.site(id),
        program.module(b.owner).digest
    ));
    answer
        .assumptions
        .push("invocation checks annotated inputs and outputs".into());
    let mut groups = b
        .statement
        .children()
        .filter(|n| n.kind() == Kind::Parameters)
        .skip(skip);
    let Some(args) = groups.next() else {
        return answer.stop(Status::Refuted, "expected a callable declaration");
    };
    let mut budget = 96;
    let identity = args.children().count() == 1
        && groups.clone().next().is_none()
        && b.body().is_some_and(|n| {
            n.kind() == Kind::Reference
                && n.first_token().unwrap().text()
                    == args.first_child().unwrap().first_token().unwrap().text()
        });
    let mut inputs = vec![];
    let mut expected = required;
    for group in std::iter::once(args).chain(groups) {
        let Type::Arrow(domain, result) = expected else {
            return answer.stop(Status::Refuted, "too many parameter groups");
        };
        let arity = match domain.as_ref() {
            Type::Tuple(items) => items.len(),
            _ => 1,
        };
        if group.children().count() != arity {
            return answer.stop(
                Status::Refuted,
                format!(
                    "expected {arity} parameters, got {}",
                    group.children().count()
                ),
            );
        }
        let mut parameters = Vec::new();
        for a in group.children() {
            if let Some(ann) = a.first_child()
                && let Some(ty) = simple_type(program, b.owner, &ann, &mut budget)
            {
                parameters.push(ty);
            } else if identity && a.first_child().is_none() {
                parameters.push(match domain.as_ref() {
                    Type::Tuple(items) => items[0].clone(),
                    other => other.clone(),
                });
            } else {
                return answer.stop(
                    if budget == 0 {
                        Status::Exhausted
                    } else {
                        Status::Unresolved
                    },
                    "supply a closed parameter type",
                );
            }
        }
        inputs.push(Type::arguments(parameters));
        expected = result;
    }
    let mut actual = if let Some(ann) = b.annotation() {
        let Some(ty) = simple_type(program, b.owner, &ann, &mut budget) else {
            return answer.stop(
                if budget == 0 {
                    Status::Exhausted
                } else {
                    Status::Unresolved
                },
                "result type depends on a value",
            );
        };
        ty
    } else if identity {
        match &inputs[0] {
            Type::Tuple(items) => items[0].clone(),
            other => other.clone(),
        }
    } else {
        return answer.stop(Status::Unresolved, "supply a declared result type");
    };
    for input in inputs.into_iter().rev() {
        actual = Type::Arrow(input.into(), actual.into())
    }
    match actual.subtype(required) {
        Ok(true) => answer.establish(program.site(id), format!("checked call signature {actual}")),
        Ok(false) => answer.stop(
            Status::Refuted,
            format!("incompatible call signature {actual}"),
        ),
        Err(e) => answer.stop(Status::Unresolved, e.message),
    }
}
