//! Read-only pass over the caller's linked entry. No synthetic imports or evaluation.
use ebo_modules::{Binding, KindOfBinding, Program};
use ebo_syntax::{Kind, Node};
use serde_json::{Value, json};

fn children<const N: usize>(node: &Node, kind: Kind) -> Option<[Node; N]> {
    if node.kind() != kind {
        return None;
    }
    node.children().collect::<Vec<_>>().try_into().ok()
}

fn compare(node: &Node, op: &str) -> Option<[Node; 2]> {
    let pair = children(node, Kind::Binary)?;
    node.children_with_tokens()
        .filter_map(|c| c.into_token())
        .any(|t| t.kind() == Kind::Compare && t.text() == op)
        .then_some(pair)
}

fn zero(node: &Node) -> bool {
    node.kind() == Kind::Literal && node.text() == "0"
}

fn name(node: &Node) -> Option<String> {
    let token = node.first_token()?;
    (node.kind() == Kind::Reference && token.kind() == Kind::Name).then(|| token.text().to_owned())
}

fn native(p: &Program, b: &Binding, node: &Node, expected: &str) -> Option<Node> {
    let [head, arg] = children(node, Kind::Call)?;
    (head.kind() == Kind::Reference && p.native(b.owner, &head).as_deref() == Some(expected))
        .then_some(arg)
}

// Restrict the proof of lexical identity to direct function bodies. There
// are no intervening scopes except the single generator below.
fn classify(p: &Program, b: &Binding, body: &Node) -> Option<(&'static str, String)> {
    let params = b.parameters();
    if body.kind() == Kind::Call {
        let list = native(p, b, body, "sortOrder")?;
        let [key, gen_node] = children(&list, Kind::List)?;
        let [range] = children(&gen_node, Kind::Generator)?;
        let bound = native(p, b, &range, "arange")?;
        let [n] = params.as_slice() else { return None };
        return (zero(&key) && name(&bound)? == n.text())
            .then(|| ("B01", range.text().to_string()));
    }
    let [call, threshold] = compare(body, ">")?;
    if !zero(&threshold) {
        return None;
    }
    let list = native(p, b, &call, "count")?;
    let [item, gen_node, guard] = children(&list, Kind::List)?;
    let [source] = children(&gen_node, Kind::Generator)?;
    let [predicate] = children(&guard, Kind::Guard)?;
    let [lhs, rhs] = compare(&predicate, "==")?;
    let binder = gen_node
        .children_with_tokens()
        .filter_map(|c| c.into_token())
        .filter(|t| t.kind() == Kind::Name)
        .nth(1)?;
    let (xs, x) = (name(&source)?, name(&rhs)?);
    if params.len() != 2
        || xs == x
        || !params.iter().any(|t| t.text() == xs)
        || !params.iter().any(|t| t.text() == x)
        || binder.text() == x
        || name(&item)? != binder.text()
        || name(&lhs)? != binder.text()
    {
        return None;
    }
    Some(("B03", format!("{x} in {xs}")))
}

pub fn inventory(p: &Program) -> Vec<Value> {
    let source = &p.module(0).source;
    let mut rows = Vec::new();
    for (id, b) in p.bindings() {
        if b.owner != 0
            || b.kind != KindOfBinding::Function
            || p.module(0).locals.get(b.key()) != Some(&id)
        {
            continue;
        }
        let Some(body) = b.body() else { continue };
        let Some((rule, proposal)) = classify(p, b, &body) else {
            continue;
        };
        let span = body.text_range();
        rows.push(json!({"rule":rule, "helper":b.key(), "site":source.site(span),
            "start":u32::from(span.start()), "end":u32::from(span.end()),
            "digest":p.module(0).digest, "expression":body.text().to_string(),
            "proposal":proposal, "status":if rule=="B03" {"requires-list-and-scalar-proof"} else {"requires-range-qualification"}}));
    }
    rows.sort_by_key(|r| r["start"].as_u64());
    rows
}
