use crate::app::{Result, link};
use ebo_modules::{Target, string};
use ebo_syntax::Kind;
use serde_json::json;
use std::collections::BTreeSet;

pub fn run(args: Vec<String>) -> Result<bool> {
    if let [file, entry, flag] = args.as_slice()
        && flag == "--prove-reader"
    {
        return reader(&link(file)?, entry);
    }
    let [file, entry] = args.as_slice() else {
        return Err(crate::USAGE.into());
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
                && let Some((record, _)) = p.field(b.owner, &n)
            {
                stack.push(record);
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

// Prove a straight-line reader protocol by specializing the resume dispatcher
// at each closed stage. Never evaluate user code or acquire the resource.
fn reader(p: &ebo_modules::Program, entry: &str) -> Result<bool> {
    use ebo_syntax::Node;
    use std::collections::BTreeMap;
    fn tokens(n: &Node) -> Vec<String> {
        n.descendants_with_tokens()
            .filter_map(|v| v.into_token())
            .filter(|t| !matches!(t.kind(), Kind::Space | Kind::Comment))
            .map(|t| t.text().into())
            .collect()
    }
    fn fields(n: &Node) -> Result<BTreeMap<String, Node>> {
        if n.kind() != Kind::Record {
            return Err("expected action record".into());
        }
        let mut map = BTreeMap::new();
        for item in n.children() {
            if item.kind() != Kind::NamedArgument
                || map
                    .insert(
                        item.first_token().unwrap().text().to_owned(),
                        item.first_child().ok_or("missing value")?,
                    )
                    .is_some()
            {
                return Err("expected distinct explicit fields".into());
            }
        }
        Ok(map)
    }
    let binding = |name: &str| {
        p.module(0)
            .locals
            .get(name)
            .map(|id| p.binding(*id))
            .ok_or("missing reader definition")
    };
    let start = binding(entry)?;
    let resume = binding("resume")?;
    let params = start.parameters();
    let [key] = params.as_slice() else {
        return Err("expected one reader parameter".into());
    };
    let key = key.text().to_string();
    let params = resume.parameters();
    let [stage, reply] = params.as_slice() else {
        return Err("expected resume(stage, reply)".into());
    };
    let (stage, reply) = (stage.text(), reply.text());
    if stage == reply {
        return Err("duplicate dispatcher parameter".into());
    }
    let mut action = start.body().ok_or("missing initial action")?;
    let mut trace = vec![];
    let mut seen = BTreeSet::new();
    let mut prior = "";
    for generation in 0..64 {
        let map = fields(&action)?;
        let tag = map
            .get("tag")
            .and_then(string)
            .ok_or("expected literal action tag")?;
        let get = |k: &str| map.get(k).ok_or("missing protocol field");
        let keys = map.keys().map(String::as_str).collect::<Vec<_>>();
        match tag.as_str() {
            "Open"
                if prior.is_empty()
                    && keys == ["key", "state", "tag"]
                    && tokens(get("key")?) == [key.as_str()] =>
            {
                prior = "Open"
            }
            "ReadLine" | "Close"
                if matches!(prior, "Open" | "ReadLine") && keys == ["handle", "state", "tag"] =>
            {
                let handle = tokens(get("handle")?);
                if !(if prior == "Open" {
                    handle == [reply]
                } else {
                    handle.concat() == format!("{reply}::handle")
                }) {
                    return Err("expected current handle exactly once".into());
                }
                prior = if tag == "Close" { "Close" } else { "ReadLine" };
            }
            "Done" if prior == "Close" && keys == ["tag", "value"] => {
                let v = get("value")?;
                if v.kind() != Kind::Literal && tokens(v) != [stage] && tokens(v) != [reply] {
                    return Err("unsupported final value".into());
                }
                trace.push(tag);
                let mut rdf = format!(
                    ":: = <urn:ebo:reader/>.\nproof: ReaderTrace {{ source {}; entry {}; steps [{}] }}.",
                    oxrdf::Literal::new_simple_literal(p.module(0).digest.clone()),
                    oxrdf::Literal::new_simple_literal(entry),
                    (0..trace.len())
                        .map(|i| format!("step{i}"))
                        .collect::<Vec<_>>()
                        .join(", ")
                );
                for (i, t) in trace.iter().enumerate() {
                    rdf.push_str(&format!("\nstep{i}: {t} {{ position {i} }}."))
                }
                ebo_data::Dataset::parse(&rdf).map_err(|_| "invalid trace RDF")?;
                println!("{rdf}");
                return Ok(true);
            }
            _ => {
                return Err(format!(
                    "invalid reader lifetime at step {generation}: {tag}"
                ));
            }
        }
        trace.push(tag);
        let state = get("state")?;
        let index = if prior == "Close"
            && tokens(state).concat() == format!("{reply}::line")
            && generation >= 2
        {
            None
        } else {
            Some(
                state
                    .to_string()
                    .trim()
                    .parse::<u32>()
                    .map_err(|_| "expected integer stage, no handle capture")?,
            )
        };
        if !seen.insert(index) {
            return Err("cyclic reader stages".into());
        }
        action = resume.body().ok_or("no dispatcher")?;
        while matches!(action.kind(), Kind::Call | Kind::Choice) {
            let mut parts = action.children().collect::<Vec<_>>();
            if action.kind() == Kind::Call {
                let head = parts.remove(0);
                if p.native(resume.owner, &head).as_deref() != Some("if")
                    || tokens(&head) == [stage]
                    || tokens(&head) == [reply]
                {
                    return Err("expected if dispatcher".into());
                }
            }
            let [test, yes, no] = parts.as_slice() else {
                return Err("expected if dispatcher".into());
            };
            let words = tokens(test);
            if words.len() != 3 || words[0] != stage || words[1] != "==" {
                return Err("expected literal stage comparison".into());
            }
            let case = words[2]
                .parse::<u32>()
                .map_err(|_| "expected integer comparison")?;
            action = if Some(case) == index { yes } else { no }.clone();
        }
    }
    Err("reader exceeds 64 actions".into())
}
