use crate::app::{Result, link};
use ebo_modules::{Target, string};
use ebo_syntax::Kind;
use serde_json::json;
use std::collections::BTreeSet;

pub fn run(args: Vec<String>) -> Result<bool> {
    let [file, entry] = args.as_slice() else {
        return Err("expected effects FILE ENTRY".into());
    };
    let p = link(file)?;
    let mut stack = vec![*p.module(0).locals.get(entry).ok_or("unknown entry")?];
    let mut visited = BTreeSet::new();
    let mut effects = BTreeSet::new();
    let mut unresolved = BTreeSet::new();
    while let Some(id) = stack.pop() {
        if !visited.insert(id) {
            continue;
        }
        let b = p.binding(id);
        let Some(body) = b.body() else { continue };
        for n in body.descendants() {
            if n.kind() == Kind::Record {
                let field = |name: &str| {
                    n.children()
                        .find(|a| {
                            a.kind() == Kind::NamedArgument
                                && a.first_token().unwrap().text() == name
                        })
                        .and_then(|a| a.first_child())
                        .and_then(|v| string(&v))
                };
                if let Some(tag) = field("tag")
                    && matches!(
                        tag.as_str(),
                        "Ask" | "Clock" | "Get" | "Process" | "Open" | "ReadLine" | "Close"
                    )
                {
                    effects.insert(format!(
                        "{tag}:{}",
                        field("key").unwrap_or_else(|| "*".into())
                    ));
                    if let Some(id) = p.module(0).locals.get("resume") {
                        stack.push(*id);
                    }
                }
            }
            if n.kind() == Kind::Reference
                && let Ok(Target::Declaration(child)) = p.resolve_expr(b.owner, &n)
            {
                stack.push(child);
            }
            if n.kind() != Kind::Call {
                continue;
            }
            let head = n.first_child().ok_or("missing call target")?;
            if let Some(op) = p.native(b.owner, &head) {
                if matches!(
                    op.as_str(),
                    "observe" | "load" | "resolveCells" | "scoreFrame" | "scoreGraph" | "propose"
                ) {
                    let key = n
                        .children()
                        .nth(1)
                        .and_then(|n| string(&n))
                        .unwrap_or_else(|| "*".into());
                    effects.insert(format!("{op}:{key}"));
                }
            } else if let Ok(Target::Declaration(child)) = p.resolve_expr(b.owner, &head) {
                stack.push(child)
            } else {
                unresolved.insert(head.text().to_string());
            }
        }
    }
    println!(
        "{}",
        json!({"entry":entry,"effects":effects,"unresolved":unresolved,"declarations":visited.len()})
    );
    Ok(true)
}
