use crate::{Binding, KindOfBinding, Module, ModuleId, Program, Result, Source, string, tokens};
use ebo_syntax::{Entry, Kind, Node, parse};
use std::collections::{HashMap, VecDeque};

impl Program {
    /// Resolve a finite dependency graph without evaluating any definition,
    /// graph expression or top-level observation. Check every dependency,
    /// including imports below unused functions.
    pub fn link(
        entry: Source,
        read: impl FnMut(&str, &str) -> std::result::Result<Source, String>,
    ) -> Result<Self> {
        Self::link_with_clients(entry, [], read)
    }

    /// Editor requests can include open reverse dependencies so that a
    /// reference or rename discovered at an export reaches its importers.
    pub fn link_with_clients(
        entry: Source,
        clients: impl IntoIterator<Item = Source>,
        mut read: impl FnMut(&str, &str) -> std::result::Result<Source, String>,
    ) -> Result<Self> {
        let mut program = Self::default();
        let mut by_location = HashMap::new();
        for source in std::iter::once(entry).chain(clients) {
            if by_location
                .insert(source.location.clone(), program.modules.len())
                .is_some()
            {
                return Err(source.error("M001", Default::default(), "duplicate client location"));
            }
            program.register(source)?;
        }
        let mut pending: VecDeque<_> = (0..program.modules.len()).collect();
        let mut parents = HashMap::new();
        while let Some(id) = pending.pop_front() {
            let root = program.module(id).parse.root();
            let mut local = HashMap::new();
            for node in root.descendants().filter(|n| n.kind() == Kind::Import) {
                let owner = &program.module(id).source;
                let path = import_path(&node).ok_or_else(|| {
                    owner.error(
                        "M001",
                        node.text_range(),
                        "import requires a literal source path",
                    )
                })?;
                let dep = if let Some(&known) = local.get(&path) {
                    known
                } else {
                    let mut trace = Vec::new();
                    let mut current = id;
                    while let Some(&(parent, range)) = parents.get(&current) {
                        trace.push(format!(
                            "imported at {}",
                            program.module(parent).source.site(range)
                        ));
                        current = parent;
                    }
                    let source = read(&owner.location, &path).map_err(|message| {
                        let mut e = owner.error(
                            "M001",
                            node.text_range(),
                            format!("cannot link {path:?} ({message})"),
                        );
                        e.notes = trace.clone();
                        e
                    })?;
                    let dep = if let Some(&other) = by_location.get(&source.location) {
                        let previous = &program.module(other).source;
                        if previous.archive().is_some() != source.archive().is_some()
                            || program.module(other).digest != source.digest()
                        {
                            return Err(owner.error(
                                "M001",
                                node.text_range(),
                                format!("content changed during link for {}", source.location),
                            ));
                        }
                        other
                    } else {
                        let dep = program.modules.len();
                        by_location.insert(source.location.clone(), dep);
                        let site = owner.site(node.text_range());
                        program.register(source).map_err(|mut e| {
                            e.notes.push(format!("imported at {site}"));
                            e.notes.extend(trace);
                            e
                        })?;
                        pending.push_back(dep);
                        parents.insert(dep, (id, node.text_range()));
                        dep
                    };
                    local.insert(path, dep);
                    dep
                };
                program.modules[id].imports.insert(node.text_range(), dep);
            }
            program.wire_imports(id);
        }
        program.resolve_exports()?;
        Ok(program)
    }

    fn register(&mut self, source: Source) -> Result<()> {
        let parse = parse(&source.text, Entry::Program);
        if let Some(error) = parse.diagnostics.first() {
            return Err(source.diagnostic(error.clone()));
        }
        let owner = self.modules.len();
        let mut module = Module {
            digest: source.digest(),
            source,
            parse,
            vocabularies: Default::default(),
            locals: Default::default(),
            imports: Default::default(),
            statements: Vec::new(),
            exports: Default::default(),
        };
        for statement in module.parse.root().children() {
            let kind = match statement.kind() {
                Kind::Namespace => {
                    module
                        .vocabularies
                        .declare(&statement)
                        .map_err(|d| module.source.diagnostic(d))?;
                    KindOfBinding::Vocabulary
                }
                Kind::Definition => {
                    if statement.children().any(|n| n.kind() == Kind::Parameters) {
                        KindOfBinding::Function
                    } else {
                        KindOfBinding::Value
                    }
                }
                Kind::Import if statement.first_child().is_none() => KindOfBinding::Value,
                _ => {
                    module.statements.push(statement);
                    continue;
                }
            };
            for name in tokens(&statement).filter(|t| t.kind() == Kind::Name) {
                let id = self.bindings.len();
                module.locals.insert(name.text().into(), id);
                module
                    .exports
                    .entry(name.text().into())
                    .or_default()
                    .insert(id);
                self.bindings.push(Binding {
                    owner,
                    name,
                    statement: statement.clone(),
                    kind,
                });
            }
        }
        self.modules.push(module);
        Ok(())
    }

    // Declarations have stable IDs before any edges are followed. Both legacy
    // import statements and import expressions point at the same source table.
    fn wire_imports(&mut self, module: ModuleId) {
        let m = &self.modules[module];
        for &id in m.locals.values() {
            let binding = &mut self.bindings[id];
            if binding.statement.kind() == Kind::Import {
                let dep = m.imports[&binding.statement.text_range()];
                binding.kind = if tokens(&binding.statement).any(|t| t.kind() == Kind::From) {
                    KindOfBinding::Selective(dep)
                } else {
                    KindOfBinding::Module(dep)
                };
            } else if binding.kind == KindOfBinding::Value
                && binding.annotation().is_none()
                && let Some(body) = binding.body()
                && body.kind() == Kind::Import
            {
                binding.kind = KindOfBinding::Module(m.imports[&body.text_range()]);
            }
        }
    }
}

pub fn import_path(node: &Node) -> Option<String> {
    if node.kind() != Kind::Import {
        return None;
    }
    if let Some(child) = node.first_child() {
        string(&child)
    } else {
        let path = tokens(node).find(|t| t.kind() == Kind::StringLit)?;
        serde_json::from_str(path.text()).ok()
    }
}
