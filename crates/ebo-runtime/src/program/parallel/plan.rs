//! Only direct reads of entry bindings cross a scheduling boundary. A closed
//! allowlist excludes implicit host access and calls with lazy argument modes.
use super::{Plan, Task};
use ebo_modules::{BindingId, KindOfBinding, Program, Source};
use ebo_syntax::{Kind, Node};
use std::collections::BTreeSet;

pub(super) fn link(location: &str, text: &str) -> Result<Program, String> {
    Program::link(Source::new(location, text), |_, path| {
        Err(format!("parallel evaluation cannot import {path}"))
    })
    .map_err(|e| e.to_string())
}

impl Plan {
    pub fn compile(location: &str, text: &str, target: &str) -> Result<Self, String> {
        if text.len() > super::SOURCE_LIMIT {
            return Err("parallel source exceeds 64 KiB".into());
        }
        let program = link(location, text)?;
        let entry = program.module(0);
        for statement in entry.root.children() {
            match statement.kind() {
                Kind::Definition | Kind::Namespace | Kind::VocabularyImport => (),
                Kind::Open
                    if statement.first_child().is_some_and(|path| {
                        path.kind() == Kind::Reference
                            && matches!(
                                path.first_token().unwrap().text(),
                                "std::prelude" | "std::tensor::prelude" | "std::rdf::prelude"
                            )
                    }) => {}
                _ => {
                    return Err(unsupported(
                        &program,
                        &statement,
                        "expected a definition or standard prelude",
                    ));
                }
            }
        }
        let &root = entry
            .locals
            .get(target)
            .ok_or_else(|| format!("unknown entry definition {target}"))?;
        let mut tasks = vec![];
        visit(&program, root, &mut BTreeSet::new(), &mut tasks)?;
        Ok(Self { program, tasks })
    }
}

fn unsupported(p: &Program, node: &Node, why: &str) -> String {
    p.error(
        0,
        node,
        "P001",
        format!("{why} in parallel fragment ({:?})", node.kind()),
    )
    .to_string()
}

fn visit(
    p: &Program,
    id: BindingId,
    visiting: &mut BTreeSet<BindingId>,
    tasks: &mut Vec<Task>,
) -> Result<(), String> {
    let binding = p.binding(id);
    if tasks.iter().any(|t| t.name == binding.key()) {
        return Ok(());
    }
    if !visiting.insert(id) {
        return Err(unsupported(
            p,
            &binding.statement,
            "strict initialization cycle",
        ));
    }
    if visiting.len() > 64 || visiting.len() + tasks.len() > 256 {
        return Err("parallel plan exceeds 64 levels or 256 definitions".into());
    }
    if binding.kind != KindOfBinding::Value || binding.annotation().is_some() {
        return Err(unsupported(
            p,
            &binding.statement,
            "expected an unannotated value",
        ));
    }
    let body = binding.body().unwrap();
    let mut reads = vec![];
    let contraction = inspect(p, &body, true, &mut reads)?;
    for &dep in &reads {
        visit(p, dep, visiting, tasks)?;
    }
    visiting.remove(&id);
    tasks.push(Task {
        name: binding.key().to_owned(),
        site: p.site(id),
        reads: reads
            .into_iter()
            .map(|r| p.binding(r).key().to_owned())
            .collect(),
        placement: if contraction { "contract" } else { "cpu" },
    });
    Ok(())
}

/// The only device candidate is a whole-binding contraction. This keeps one
/// receipt per node and prevents nested or implicitly skipped device work.
fn inspect(
    p: &Program,
    node: &Node,
    root: bool,
    reads: &mut Vec<BindingId>,
) -> Result<bool, String> {
    let reject = |why: &str| unsupported(p, node, why);
    match node.kind() {
        Kind::Graph => return super::rdf::literal(p, node).map(|()| false),
        Kind::Reference if super::rdf::iri(node) => (),
        Kind::Literal
            if node.first_child().is_none()
                && matches!(
                    node.first_token().unwrap().kind(),
                    Kind::Number | Kind::StringLit | Kind::Bool
                ) => {}
        Kind::Reference => {
            let token = node.first_token().unwrap();
            if token.kind() != Kind::Name {
                return Err(reject("expected a direct lexical read"));
            }
            let id = p
                .lexical(0, token.text(), node)
                .map_err(|e| e.to_string())?
                .filter(|id| p.module(0).locals.get(token.text()) == Some(id))
                .ok_or_else(|| reject(&format!("unknown or nonlocal read {}", token.text())))?;
            if !reads.contains(&id) {
                reads.push(id);
            }
        }
        Kind::Call => {
            let mut parts = node.children();
            let callee = parts.next().unwrap();
            let token = callee.first_token().unwrap();
            if callee.kind() != Kind::Reference
                || token.kind() != Kind::Name
                || p.module(0).locals.contains_key(token.text())
            {
                return Err(reject("dynamic or shadowed call"));
            }
            let name = p.native(0, &callee).ok_or_else(|| reject("unknown call"))?;
            let arity = match name.as_str() {
                "sum" | "rowSums" | "asNat" | "transpose" | "values" | "snapshot" => 1,
                "weighted" | "incidence" => 4,
                "contract" if root => 3,
                _ => return Err(reject(&format!("unsupported or non-strict call {name}"))),
            };
            let args: Vec<_> = parts.collect();
            if args.len() != arity
                || args
                    .iter()
                    .any(|arg| matches!(arg.kind(), Kind::NamedArgument | Kind::Spread))
            {
                return Err(reject("expected positional arguments of fixed arity"));
            }
            if name == "snapshot" {
                let input = &args[0];
                let direct_graph = input.kind() == Kind::Reference
                    && p.module(0)
                        .locals
                        .get(input.first_token().unwrap().text())
                        .and_then(|&id| p.binding(id).body())
                        .is_some_and(|body| body.kind() == Kind::Graph);
                if input.kind() != Kind::Graph && !direct_graph {
                    return Err(reject("snapshot requires an in-memory static graph"));
                }
            }
            for (i, arg) in args.iter().enumerate() {
                if i + 1 == arity && matches!(name.as_str(), "contract" | "weighted") {
                    let tag = arg.first_token().unwrap();
                    if arg.kind() != Kind::Reference
                        || !matches!(tag.text(), "Natural" | "Boolean")
                        || p.module(0).locals.contains_key(tag.text())
                    {
                        return Err(reject("expected an unshadowed Natural or Boolean algebra"));
                    }
                } else {
                    inspect(p, arg, false, reads)?;
                }
            }
            return Ok(name == "contract");
        }
        Kind::Binary
        | Kind::Unary
        | Kind::Group
        | Kind::List
        | Kind::Record
        | Kind::NamedArgument => {
            if node.kind() == Kind::Binary
                && !node.children_with_tokens().any(|t| {
                    matches!(
                        t.kind(),
                        Kind::Plus | Kind::Minus | Kind::Star | Kind::Slash
                    )
                })
            {
                return Err(reject("unsupported or short-circuit operator"));
            }
            for child in node.children() {
                inspect(p, &child, false, reads)?;
            }
        }
        _ => return Err(reject("unsupported expression")),
    }
    Ok(false)
}
