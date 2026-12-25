use crate::{
    Binding, KindOfBinding, Module, ModuleId, Profile, Program, Result, Source, requests, string,
    tokens,
};
use ebo_syntax::{Entry, Kind, Node, Parse, is_public, parse, parse_all};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;

impl Program {
    /// Resolve a finite dependency graph without evaluating any definition,
    /// graph expression or top-level observation. Check every dependency,
    /// including imports below unused functions. A request solely for static
    /// data or syntax terminates at that source without traversing its imports.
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
        // A call selecting an inert facet can itself be imported, renamed
        // or supplied by a custom prelude. First register possible data
        // dependencies without traversing their programs. Once names resolve,
        // upgrade only opaque consumers. Memoize host reads across passes.
        let sources: Vec<_> = std::iter::once(entry).chain(clients).map(Rc::new).collect();
        let mut required = HashSet::new();
        type Loaded = std::result::Result<Rc<Source>, String>;
        let mut loaded = HashMap::<(String, String), Loaded>::new();
        loop {
            let mut graph = Self::link_pass(&sources, &required, |from, path| {
                let key = (from.to_owned(), path.to_owned());
                let source = loaded.entry(key);
                source
                    .or_insert_with(|| read(from, path).map(Rc::new))
                    .clone()
            })?;
            let resolution = graph.resolve_exports();
            let before = required.len();
            for (owner, m) in graph.modules.iter().enumerate() {
                if m.parent.is_some() || !m.imports.values().any(|&id| graph.module(id).facet_only)
                {
                    continue;
                }
                // Every request was already parsed and wired in link_pass.
                let requests = requests(&m.root).unwrap();
                let data = graph.facet_requests(owner, &requests, true);
                for req in requests {
                    let source = graph.module(m.imports[&req.range]);
                    if source.facet_only && !data.contains(&req.path) {
                        required.insert(source.source.location.clone());
                    }
                }
            }
            if before == required.len() {
                resolution?;
                graph.known = Some(Default::default());
                return Ok(graph);
            }
        }
    }

    fn link_pass(
        sources: &[Rc<Source>],
        required: &HashSet<String>,
        mut read: impl FnMut(&str, &str) -> std::result::Result<Rc<Source>, String>,
    ) -> Result<Self> {
        let mut program = Self::default();
        let mut by_location = HashMap::new();
        for source in sources.iter().cloned() {
            if by_location
                .insert(source.location.clone(), program.modules.len())
                .is_some()
            {
                return Err(source.error("M001", Default::default(), "duplicate client location"));
            }
            program.register(source, false)?;
        }
        let mut pending: VecDeque<_> = (0..program.modules.len()).collect();
        let mut parents = HashMap::new();
        while let Some(id) = pending.pop_front() {
            let root = program.module(id).parse.root();
            let mut local = HashMap::new();
            let requested = requests(&root).map_err(|range| {
                program.module(id).source.error(
                    "M001",
                    range,
                    "import requires a literal source path",
                )
            })?;
            let static_paths = program.facet_requests(id, &requested, false);
            // The loop below reports a source that cannot be read or parsed.
            let mut ahead: Vec<Rc<Source>> = vec![];
            for request in &requested {
                let owner = &program.module(id).source.location;
                let Ok(source) = read(owner, &request.path) else {
                    break;
                };
                if source.tree.get().is_none()
                    && !by_location.contains_key(&source.location)
                    && ahead.iter().all(|s| s.location != source.location)
                {
                    ahead.push(source);
                }
            }
            parse_ahead(&ahead);
            for request in requested {
                let owner = &program.module(id).source;
                let range = request.range;
                let path = &request.path;
                let (dep, consumed) = if let Some(&known) = local.get(path) {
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
                    let source = read(&owner.location, path).map_err(|message| {
                        let mut e =
                            owner.error("M001", range, format!("cannot link {path:?} ({message})"));
                        e.notes = trace.clone();
                        e
                    })?;
                    let consumed = source.components;
                    let facet = static_paths.contains(path) && !required.contains(&source.location);
                    let dep = if let Some(&other) = by_location.get(&source.location) {
                        let previous = &program.module(other).source;
                        if previous.archive().is_some() != source.archive().is_some()
                            || program.module(other).digest != source.digest()
                        {
                            return Err(owner.error(
                                "M001",
                                range,
                                format!("content changed during link for {}", source.location),
                            ));
                        }
                        if program.module(other).facet_only && !facet {
                            let start = program.bindings.len();
                            program.register(source, false)?;
                            let full = program.modules.pop().unwrap();
                            program.modules[other] = full;
                            for binding in &mut program.bindings[start..] {
                                binding.owner = other
                            }
                            parents.insert(other, (id, range));
                            pending.push_back(other);
                        }
                        other
                    } else {
                        let dep = program.modules.len();
                        by_location.insert(source.location.clone(), dep);
                        let site = owner.site(range);
                        program.register(source, facet).map_err(|mut e| {
                            e.notes.push(format!("imported at {site}"));
                            e.notes.extend(trace);
                            e
                        })?;
                        if !facet {
                            pending.push_back(dep);
                        }
                        parents.insert(dep, (id, range));
                        dep
                    };
                    local.insert(path.clone(), (dep, consumed));
                    (dep, consumed)
                };
                if !program.module(dep).facet_only && program.module(id).explicit() {
                    program.inherit_explicit(dep)?;
                }
                program.modules[id].imports.insert(range, dep);
                if let Some(root) = request.resource(consumed) {
                    let module = &mut program.modules[id];
                    let bindings = if request.literal_path {
                        &mut module.literal_resources
                    } else {
                        &mut module.resources
                    };
                    if let Some(other) = bindings.insert(root.clone(), dep)
                        && other != dep
                    {
                        return Err(module.source.error(
                            "M004",
                            range,
                            format!("conflicting resources for {root}"),
                        ));
                    }
                }
            }
            program.wire_imports(id);
        }
        // Link inline scopes after files, so a block cannot change the file ID of a dependency.
        let mut i = 0;
        while i < program.modules.len() {
            let blocks = program.module(i).inner_blocks();
            for block in blocks {
                let child = program.modules.len();
                program.modules[i].blocks.insert(block.text_range(), child);
                let parent = program.module(i);
                program.register_scope(
                    parent.source.clone(),
                    parent.parse.clone(),
                    block,
                    Some(i),
                    Profile::Explicit,
                    false,
                )?;
                program.wire_imports(child);
            }
            i += 1;
        }
        Ok(program)
    }

    // An auto-profile file can first arrive through a legacy route (or
    // as an open editor buffer). Propagate explicit visibility over all
    // previously linked descendants too. Each module changes at most once.
    // An edition supplied by the host is a boundary, never an inference.
    fn inherit_explicit(&mut self, start: ModuleId) -> Result<()> {
        let mut pending = vec![start];
        while let Some(id) = pending.pop() {
            let m = &mut self.modules[id];
            if m.explicit() || m.source.profile != Profile::Auto || m.facet_only {
                continue;
            }
            m.profile = Profile::Explicit;
            for &binding in m.locals.values() {
                let b = &self.bindings[binding];
                check_root(&m.source, b.kind, &b.name)?;
                if !is_public(&b.statement) && m.source.archive().is_none() {
                    m.exports.remove(b.name.text());
                }
            }
            pending.extend(m.imports.values().copied());
        }
        Ok(())
    }

    fn register(&mut self, source: Rc<Source>, facet: bool) -> Result<()> {
        // Linking can register one source several times.
        let tree = source
            .tree
            .get_or_init(|| parse(&source.text, Entry::Program).into());
        let parse = (**tree).clone();
        if let Some(error) = parse.diagnostics.first() {
            return Err(source.diagnostic(error.clone()));
        }
        let root = parse.root();
        let profile = if source.profile == Profile::Auto {
            let modern = root.descendants().any(|n| {
                matches!(
                    n.kind(),
                    Kind::Open
                        | Kind::Destructure
                        | Kind::Expose
                        | Kind::Block
                        | Kind::Record
                        | Kind::Tuple
                        | Kind::Spread
                        | Kind::Select
                        | Kind::TargetShape
                        | Kind::Shape
                        | Kind::Projection
                ) || is_public(&n)
                    || (matches!(n.kind(), Kind::Reference | Kind::Lookup)
                        && !crate::is_structural(&n)
                        && n.first_token().is_some_and(|t| {
                            let base = ebo_syntax::first_part(t.text());
                            (t.kind() == Kind::Path || n.kind() == Kind::Lookup)
                                && (crate::resources::root_name(base)
                                    || matches!(base, "std" | "host"))
                                && !crate::resources::hidden(&n, base)
                        }))
            });
            if modern {
                Profile::Explicit
            } else {
                Profile::Legacy
            }
        } else {
            source.profile
        };
        self.register_scope(source, parse, root, None, profile, facet)
    }

    fn register_scope(
        &mut self,
        source: Rc<Source>,
        parse: Parse,
        root: Node,
        parent: Option<usize>,
        profile: Profile,
        facet_only: bool,
    ) -> Result<()> {
        let owner = self.modules.len();
        let outer = parent.map(|id| self.module(id));
        let mut module = Module {
            digest: outer.map_or_else(|| source.digest(), |m| m.digest.clone()),
            source,
            parse,
            parent,
            profile,
            root: root.clone(),
            facet_only,
            blocks: Default::default(),
            declared_default: false,
            vocabularies: outer.map(|m| m.vocabularies.clone()).unwrap_or_default(),
            locals: Default::default(),
            opens: Default::default(),
            imports: outer.map(|m| m.imports.clone()).unwrap_or_default(),
            resources: outer.map(|m| m.resources.clone()).unwrap_or_default(),
            literal_resources: outer
                .map(|m| m.literal_resources.clone())
                .unwrap_or_default(),
            statements: Vec::new(),
            declarations: Vec::new(),
            exports: Default::default(),
        };
        // Vocabularies and named RDF aliases are lexical, not host imports.
        // Register concrete prefixes before selecting terms, regardless of
        // declaration order within this scope, matching the dataset reader.
        for statement in root
            .children()
            .filter(|node| !facet_only && node.kind() == Kind::Namespace)
        {
            module
                .vocabularies
                .declare(&statement)
                .map_err(|d| module.source.diagnostic(d))?;
        }
        for statement in root
            .children()
            .filter(|node| !facet_only && node.kind() == Kind::VocabularyImport)
        {
            module
                .vocabularies
                .declare_import(&statement)
                .map_err(|d| module.source.diagnostic(d))?;
        }
        for statement in root.children().filter(|_| !facet_only) {
            let kind = match statement.kind() {
                Kind::Namespace => KindOfBinding::Vocabulary,
                Kind::VocabularyImport => continue,
                Kind::Open | Kind::Expose => {
                    module.declarations.push(statement);
                    continue;
                }
                Kind::Destructure => KindOfBinding::Member,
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
                if module.vocabularies.named_alias(name.text()).is_some() {
                    return Err(module.source.error(
                        "M004",
                        name.text_range(),
                        format!(
                            "lexical binding {} conflicts with a named RDF import",
                            name.text()
                        ),
                    ));
                }
                if module.explicit() {
                    check_root(&module.source, kind, &name)?;
                }
                let id = self.bindings.len();
                module.locals.insert(name.text().into(), id);
                if !module.explicit() || is_public(&statement) || module.source.archive().is_some()
                {
                    module
                        .exports
                        .entry(name.text().into())
                        .or_default()
                        .insert(id);
                }
                self.bindings.push(Binding {
                    owner,
                    name,
                    statement: statement.clone(),
                    opened_name: None,
                    kind,
                });
            }
        }
        module.declared_default = parent.map(|i| self.module(i)).map_or_else(
            || module.vocabulary("").is_some(),
            |m| {
                m.declared_default
                    || root.children().any(|n| {
                        n.kind() == Kind::Namespace
                            && n.first_token().is_some_and(|t| t.text() == "::")
                    })
            },
        );
        module.vocabularies.seed(&module.source.resource_iri);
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

fn check_root(source: &Source, kind: KindOfBinding, name: &ebo_syntax::Token) -> Result<()> {
    if kind != KindOfBinding::Vocabulary
        && matches!(
            name.text(),
            "std" | "host" | "src" | "project" | "packages" | "self"
        )
    {
        return Err(source.error(
            "M002",
            name.text_range(),
            format!("{} is a sealed root", name.text()),
        ));
    }
    Ok(())
}

pub fn import_path(node: &Node) -> Option<String> {
    if node.kind() != Kind::Import {
        return None;
    }
    if let Some(child) = node.first_child() {
        string(&child)
    } else {
        let path = tokens(node).find(|t| t.kind() == Kind::StringLit)?;
        serde_json::from_str(&ebo_syntax::normalize_string_continuations(path.text())).ok()
    }
}

/// Parse several sources at once, which takes most of the time of linking.
fn parse_ahead(sources: &[Rc<Source>]) {
    if sources.len() > 1 {
        let texts: Vec<_> = sources.iter().map(|s| s.text.as_str()).collect();
        for (source, tree) in sources.iter().zip(parse_all(&texts, Entry::Program)) {
            let _ = source.tree.set(tree.into());
        }
    }
}
