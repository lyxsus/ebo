//! Queries shared by command-line and editor clients. No graph access.
use ebo_core::Request;
use ebo_data::Dataset;
use ebo_syntax::{Diagnostic, Entry, Kind, Parse, TextRange, ast::Definition, parse};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{Arc, OnceLock},
};

#[derive(Clone, Default)]
pub struct Database {
    files: HashMap<PathBuf, Arc<File>>,
}

struct File {
    resource: String,
    source: Arc<str>,
    queries: HashMap<Entry, OnceLock<Analysis>>,
}

impl Database {
    /// Identical text keeps all memoized queries. Existing snapshots stay readable.
    pub fn set_source(&mut self, path: impl Into<PathBuf>, source: impl Into<Arc<str>>) {
        let path = path.into();
        let source: Arc<str> = source.into();
        if self
            .files
            .get(&path)
            .is_some_and(|f| f.source.as_ref() == source.as_ref())
        {
            return;
        }
        self.set_resource(
            path.clone(),
            source,
            ebo_core::resource_iri(&path.to_string_lossy()),
        )
    }
    pub fn set_resource(&mut self, path: PathBuf, source: impl Into<Arc<str>>, resource: String) {
        let source = source.into();
        if self
            .files
            .get(&path)
            .is_some_and(|file| file.source == source && file.resource == resource)
        {
            return;
        }
        let queries = [Entry::Program, Entry::Dataset, Entry::Expression]
            .into_iter()
            .map(|mode| (mode, OnceLock::new()))
            .collect();
        self.files.insert(
            path,
            Arc::new(File {
                resource,
                source,
                queries,
            }),
        );
    }
    pub fn remove(&mut self, path: &Path) {
        self.files.remove(path);
    }
    pub fn analyze(&self, path: &Path, entry: Entry) -> Option<&Analysis> {
        let file = self.files.get(path)?;
        Some(file.queries[&entry].get_or_init(|| Analysis {
            resource: file.resource.clone(),
            source: file.source.clone(),
            lines: OnceLock::new(),
            parse: parse(&file.source, entry),
            request: OnceLock::new(),
            dataset: OnceLock::new(),
            definitions: OnceLock::new(),
            lints: OnceLock::new(),
        }))
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    pub name: String,
    pub range: TextRange,
    pub definition_range: TextRange,
    pub is_function: bool,
}

pub struct Analysis {
    pub resource: String,
    source: Arc<str>,
    lines: OnceLock<Vec<usize>>,
    pub parse: Parse,
    request: OnceLock<Result<Request, Diagnostic>>,
    dataset: OnceLock<Result<Dataset, Diagnostic>>,
    definitions: OnceLock<Vec<Symbol>>,
    lints: OnceLock<Vec<Diagnostic>>,
}

impl Analysis {
    /// The original UTF-8 source of this snapshot.
    pub fn source(&self) -> &str {
        &self.source
    }

    /// Lower a dataset at most once per snapshot, preserving blank identity
    /// across observations of the same load.
    pub fn dataset(&self) -> Result<&Dataset, &Diagnostic> {
        self.dataset
            .get_or_init(|| Dataset::from_parse_at(&self.parse, &self.resource))
            .as_ref()
    }

    /// Resolve and type-check the M1 observation without acquiring a graph.
    pub fn prepare(&self) -> Result<&Request, &Diagnostic> {
        self.request
            .get_or_init(|| ebo_core::prepare_at(&self.parse, &self.resource))
            .as_ref()
    }

    pub fn definitions(&self) -> &[Symbol] {
        self.definitions.get_or_init(|| {
            self.parse
                .root()
                .children()
                .filter_map(Definition::cast)
                .filter_map(|def| {
                    let name = def.name()?;
                    Some(Symbol {
                        name: name.text().into(),
                        range: name.text_range(),
                        definition_range: def.syntax().text_range(),
                        is_function: def
                            .syntax()
                            .children()
                            .any(|n| n.kind() == Kind::Parameters),
                    })
                })
                .collect()
        })
    }

    pub fn lints(&self) -> &[Diagnostic] {
        self.lints.get_or_init(|| {
            self.parse
                .root()
                .children()
                .filter(|node| node.kind() == Kind::Namespace)
                .filter_map(|node| node.first_token())
                .filter(|token| token.kind() == Kind::NamespaceKw)
                .map(|token| Diagnostic {
                    code: "L001",
                    range: token.text_range(),
                    message: "legacy namespace declaration. Prefer the :: = <IRI> spelling".into(),
                })
                .collect()
        })
    }
}

/// One-based Unicode scalar positions for humans and zero-based UTF-16 for editors.
#[derive(Debug, PartialEq, Eq)]
pub struct Position {
    pub line: usize,
    pub column: usize,
    pub utf16_column: usize,
}

impl Analysis {
    /// Translate a byte offset in this exact snapshot. Reject partial code points.
    pub fn position(&self, offset: ebo_syntax::TextSize) -> Option<Position> {
        let offset = usize::from(offset);
        if !self.source.is_char_boundary(offset) {
            return None;
        }
        let starts = self.line_starts();
        let line = starts.partition_point(|&start| start <= offset);
        let prefix = &self.source[starts[line - 1]..offset];
        Some(Position {
            line,
            column: 1 + prefix.chars().count(),
            utf16_column: prefix.encode_utf16().count(),
        })
    }

    fn line_starts(&self) -> &[usize] {
        self.lines.get_or_init(|| {
            let mut starts = vec![0];
            for (i, byte) in self.source.bytes().enumerate() {
                if byte == b'\n'
                    || (byte == b'\r' && self.source.as_bytes().get(i + 1) != Some(&b'\n'))
                {
                    starts.push(i + 1);
                }
            }
            starts
        })
    }

    /// Reverse the LSP position using the same line map as diagnostics.
    /// Positions inside a surrogate pair are not valid edit boundaries.
    pub fn offset(&self, line: usize, column: usize) -> Option<ebo_syntax::TextSize> {
        let start = *self.line_starts().get(line)?;
        let mut at = start;
        let mut units = 0;
        for ch in self.source[start..].chars() {
            if units >= column || matches!(ch, '\r' | '\n') {
                break;
            }
            at += ch.len_utf8();
            units += ch.len_utf16();
        }
        (units == column)
            .then(|| ebo_syntax::TextSize::try_from(at).ok())
            .flatten()
    }
}
