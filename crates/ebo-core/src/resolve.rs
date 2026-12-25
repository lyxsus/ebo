use crate::{Iri, Located, Pattern, Profile, Request, Snapshot, Vocabularies};
use ebo_syntax::{Diagnostic, Entry, Kind, Node, Parse, TextRange};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
};

pub(crate) type Result<T> = std::result::Result<T, Diagnostic>;

pub(crate) fn error(node: &Node, code: &'static str, message: impl Into<String>) -> Diagnostic {
    Diagnostic {
        code,
        range: node.text_range(),
        message: message.into(),
    }
}

#[derive(Default)]
pub(crate) struct Scope {
    vocabularies: Vocabularies,
    definitions: HashMap<String, Node>,
}

impl Scope {
    /// In RDF positions a shadowed name must be qualified explicitly.
    pub(crate) fn term(&self, node: &Node) -> Result<Located<Iri>> {
        if let Some(token) = node.first_token()
            && token.kind() == Kind::Name
            && self.definitions.contains_key(token.text())
        {
            let text = token.text();
            return Err(error(
                node,
                "R002",
                format!("{text} is a local binding. Use ::{text} for the RDF term"),
            ));
        }
        self.vocabularies.resolve(node)
    }
}

fn local(node: &Node) -> Result<String> {
    node.first_token()
        .filter(|t| node.kind() == Kind::Reference && t.kind() == Kind::Name)
        .map(|t| t.text().into())
        .ok_or_else(|| error(node, "R003", "expected a local name"))
}

fn named(node: &Node) -> Result<(String, Node)> {
    if node.kind() != Kind::NamedArgument {
        return Err(error(node, "R003", "expected a labeled argument"));
    }
    Ok((
        node.first_token().unwrap().text().into(),
        node.first_child().unwrap(),
    ))
}

#[derive(Clone)]
struct Rows {
    snapshot: Snapshot,
    pattern: Arc<Pattern>,
    range: TextRange,
}

#[derive(Clone)]
enum Value {
    Read(Located<String>),
    Snapshot(Snapshot),
    Pattern(Arc<Pattern>),
    Rows(Rows),
}

#[derive(Default)]
struct Resolver {
    scope: Scope,
    active: HashSet<String>,
    resolved: HashMap<String, Value>,
}

impl Resolver {
    fn lookup(&mut self, name: &str, site: &Node, depth: usize) -> Result<Value> {
        // Forward aliases consume no call stack, regardless of declaration order.
        let mut name = name.to_owned();
        let mut site = site.clone();
        let mut aliases = Vec::new();
        let value =
            loop {
                if let Some(value) = self.resolved.get(&name) {
                    break value.clone();
                }
                let expr =
                    self.scope.definitions.get(&name).cloned().ok_or_else(|| {
                        error(&site, "R004", format!("unresolved local name {name}"))
                    })?;
                if !self.active.insert(name.clone()) {
                    return Err(error(
                        &site,
                        "R004",
                        format!("strict definition cycle at {name}"),
                    ));
                }
                aliases.push(name);
                if expr.kind() != Kind::Reference {
                    break self.value(&expr, depth)?;
                }
                name = local(&expr)?;
                site = expr;
            };
        for alias in aliases {
            self.active.remove(&alias);
            self.resolved.insert(alias, value.clone());
        }
        Ok(value)
    }

    fn value(&mut self, node: &Node, depth: usize) -> Result<Value> {
        // Nested calls can cross declarations even with a bounded parser.
        if depth >= 64 {
            return Err(error(node, "R004", "resolution nesting limit exceeded"));
        }
        match node.kind() {
            Kind::Reference => self.lookup(&local(node)?, node, depth),
            Kind::Pattern => Ok(Value::Pattern(Arc::new(self.scope.pattern(node)?))),
            Kind::Call => self.call(node, depth + 1),
            _ => Err(error(
                node,
                "R001",
                format!("unsupported M1 expression {:?}", node.kind()),
            )),
        }
    }

    fn call(&mut self, node: &Node, depth: usize) -> Result<Value> {
        let mut children = node.children();
        let head = children.next().unwrap();
        let op = local(&head)?;
        let args: Vec<_> = children.collect();
        match (op.as_str(), args.as_slice()) {
            ("load", [arg]) => {
                let token = arg
                    .first_token()
                    .filter(|t| {
                        arg.kind() == Kind::Literal
                            && t.kind() == Kind::StringLit
                            && arg.first_child().is_none()
                    })
                    .ok_or_else(|| error(arg, "R003", "load expects one quoted path"))?;
                let value = serde_json::from_str::<String>(
                    &ebo_syntax::normalize_string_continuations(token.text()),
                )
                .map_err(|e| error(arg, "R003", format!("invalid path string ({e})")))?;
                Ok(Value::Read(Located {
                    value,
                    range: token.text_range(),
                }))
            }
            ("snapshot", [read, options]) => {
                let Value::Read(resource) = self.value(read, depth)? else {
                    return Err(error(read, "R003", "snapshot expects a load request"));
                };
                let (label, arg) = named(options)?;
                if label != "infer" {
                    return Err(error(
                        options,
                        "R003",
                        "snapshot requires infer: none or infer: subclass",
                    ));
                }
                let value = match local(&arg)?.as_str() {
                    "none" => Profile::None,
                    "subclass" => Profile::Subclass,
                    _ => {
                        return Err(error(
                            &arg,
                            "R003",
                            "unknown inference profile. Use none or subclass",
                        ));
                    }
                };
                let profile = Located {
                    value,
                    range: arg.text_range(),
                };
                Ok(Value::Snapshot(Snapshot { resource, profile }))
            }
            ("match", [view, pattern]) => {
                let Value::Snapshot(snapshot) = self.value(view, depth)? else {
                    return Err(error(view, "R003", "match expects a snapshot first"));
                };
                let Value::Pattern(pattern) = self.value(pattern, depth)? else {
                    return Err(error(pattern, "R003", "match expects a pattern second"));
                };
                Ok(Value::Rows(Rows {
                    snapshot,
                    pattern,
                    range: node.text_range(),
                }))
            }
            ("why", _) => Err(error(node, "R003", "why must be the final observation")),
            ("load" | "snapshot" | "match", _) => Err(error(
                node,
                "R003",
                format!("wrong number of arguments for {op}"),
            )),
            _ => Err(error(&head, "R001", format!("unsupported call {op}"))),
        }
    }

    fn observe(mut self, call: &Node) -> Result<Request> {
        let mut args = call.children();
        let head = args.next().unwrap();
        let name = local(&head)?;
        if name != "why" {
            return Err(error(
                &head,
                "R003",
                format!("expected a final why request, found {name}"),
            ));
        }
        let arg = args
            .next()
            .ok_or_else(|| error(call, "R003", "why expects a match result"))?;
        let Value::Rows(rows) = self.value(&arg, 0)? else {
            return Err(error(&arg, "R003", "why expects a match result"));
        };
        let mut values: HashMap<_, _> = rows
            .pattern
            .names()
            .map(|name| (&name[1..], None))
            .collect();
        for node in args {
            let (label, expr) = named(&node)?;
            let slot = values
                .get_mut(label.as_str())
                .ok_or_else(|| error(&node, "R003", format!("unknown output label {label}")))?;
            if slot.replace(self.scope.term(&expr)?.value).is_some() {
                return Err(error(
                    &node,
                    "R003",
                    format!("duplicate output label {label}"),
                ));
            }
        }
        let selected = rows
            .pattern
            .names()
            .map(|name| {
                values.remove(&name[1..]).flatten().ok_or_else(|| {
                    error(call, "R003", format!("missing output label {}", &name[1..]))
                })
            })
            .collect::<Result<_>>()?;
        Ok(Request {
            snapshot: rows.snapshot,
            pattern: rows.pattern,
            selected,
            vocabularies: self.scope.vocabularies.0,
            match_range: rows.range,
            why_range: call.text_range(),
        })
    }
}

/// Resolve every declaration before granting access to any dependency. Call on
/// a program parse. Syntax diagnostics take precedence over semantic errors.
pub fn prepare(parsed: &Parse) -> Result<Request> {
    prepare_at(parsed, "")
}
pub fn prepare_at(parsed: &Parse, resource: &str) -> Result<Request> {
    if let Some(diagnostic) = parsed.diagnostics.first() {
        return Err(diagnostic.clone());
    }
    let mut resolver = Resolver::default();
    resolver
        .scope
        .vocabularies
        .seed(&crate::resource_iri(resource));
    let root = parsed.root();
    if parsed.entry() != Entry::Program {
        return Err(error(&root, "R001", "execution requires a program"));
    }
    // Namespace declarations are scope-wide in the data reader too.
    for namespace in root
        .children()
        .filter(|node| node.kind() == Kind::Namespace)
    {
        if namespace.first_token().unwrap().kind() == Kind::NamespaceKw {
            return Err(error(
                &namespace,
                "R001",
                "use a concrete vocabulary such as :: = <urn:example:>.",
            ));
        }
        resolver.scope.vocabularies.declare(&namespace)?;
    }
    for import in root
        .children()
        .filter(|node| node.kind() == Kind::VocabularyImport)
    {
        resolver.scope.vocabularies.declare_import(&import)?;
    }
    let mut nodes = root.children().peekable();
    let mut definitions = Vec::new();
    let mut observation = None;
    while let Some(node) = nodes.next() {
        match node.kind() {
            Kind::Namespace | Kind::VocabularyImport => (),
            Kind::Definition => {
                let name = node.first_token().unwrap().text().to_owned();
                if matches!(name.as_str(), "load" | "snapshot" | "match" | "why") {
                    return Err(error(
                        &node,
                        "R004",
                        format!("cannot redefine built-in {name}"),
                    ));
                }
                let expr = node.first_child().unwrap();
                if matches!(expr.kind(), Kind::Parameters | Kind::Annotation) {
                    return Err(error(&expr, "R001", "M1 requires a simple definition"));
                }
                resolver.scope.definitions.insert(name.clone(), expr);
                definitions.push((name, node));
            }
            Kind::Call if nodes.peek().is_none() => observation = Some(node),
            _ => {
                return Err(error(
                    &node,
                    "R001",
                    "expected a definition, vocabulary or one final why request",
                ));
            }
        }
    }
    for (name, node) in definitions {
        resolver.lookup(&name, &node, 0)?;
    }
    let final_call =
        observation.ok_or_else(|| error(&root, "R003", "expected a final why request"))?;
    resolver.observe(&final_call)
}
