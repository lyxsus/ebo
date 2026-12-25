//! What the operating system does for `ebo add`, `ebo package fetch` and the
//! modules of a project, whose programs are `lang/packages.ebo` and the files
//! that it imports.
use super::{System, err, field, items, list, record, size, text, values::word};
use crate::{
    app::{Result, decode},
    host::{self, Fetch},
    packages::root_for,
};
use ebo_binary::{Archive, Bytes};
use ebo_modules::{Profile, Program, Source, package, standard};
use ebo_runtime::{
    lang::{Host, Tool},
    program::Value,
};
use ebo_syntax::{Entry, Kind, parse};
use std::{
    env, fs,
    io::{ErrorKind, Write},
    path::Path,
    process::Command,
};
use tempfile::{NamedTempFile, TempDir};

/// Run a function of `lang/packages.ebo`. Its program is loaded once.
pub fn run(start: &'static str, arguments: Vec<Value>, files: &mut Files) -> Result<Value> {
    thread_local! {
        static TOOL: Tool = Tool::named("packages");
    }
    TOOL.with(|tool| tool.run(start, arguments, files))
}

pub struct Files {
    fetch: Fetch,
    /// Folders that go away with this.
    temporary: Vec<TempDir>,
    system: System,
}

impl Files {
    pub fn new(fetch: Fetch) -> Self {
        Self {
            fetch,
            temporary: vec![],
            system: System::default(),
        }
    }

    /// Link a program. A function of `lang/packages.ebo` reads its imports.
    fn link(&mut self, value: &Value) -> Result<Value> {
        let start = match word(field(value, "read")?)? {
            "replayRead" => "replayRead",
            _ => "resolveRead",
        };
        let mut state = field(value, "state")?.clone();
        let entry = source(field(value, "source")?)?;
        let program = Program::link(entry, |from, request| {
            let arguments = vec![state.clone(), text(from), text(request)];
            let answer = run(start, arguments, self)?;
            state = field(&answer, "state")?.clone();
            source(field(&answer, "source")?)
        });
        let modules = modules(&program.map_err(err)?);
        Ok(record([("state", state), ("modules", modules)]))
    }
}

fn bytes(bytes: impl Into<Bytes>) -> Value {
    Value::Bytes(bytes.into().into())
}

fn raw(value: &Value) -> Result<&Bytes> {
    match value {
        Value::Bytes(bytes) => Ok(bytes),
        _ => Err("expected bytes".into()),
    }
}

fn utf8(value: &Value) -> Result<&str> {
    std::str::from_utf8(raw(value)?.as_slice()).map_err(err)
}

fn optional(value: &Value) -> Result<Option<&str>> {
    match value {
        Value::Null => Ok(None),
        value => word(value).map(Some),
    }
}

fn utf8_path(path: &Path) -> Result<Value> {
    Ok(text(path.to_str().ok_or("a path is not UTF-8")?))
}

pub fn profile_name(profile: Profile) -> Value {
    text(match profile {
        Profile::Auto => "auto",
        Profile::Explicit => "explicit",
        Profile::Legacy => "legacy",
    })
}

/// A module as the linker takes it.
pub fn source(value: &Value) -> Result<Source> {
    let location = word(field(value, "location")?)?;
    let content = field(value, "bytes")?;
    let mut source = match word(field(value, "kind")?)? {
        "binary" => Source::binary(location, raw(content)?.clone())?,
        "indexed" => {
            let shards = items(field(value, "shards")?)?;
            let archive = Archive::indexed(utf8(content)?, |name| {
                let named = |s: &&Value| {
                    let known = field(s, "name").and_then(word);
                    known.is_ok_and(|known| known == name)
                };
                let shard = shards.iter().find(named).ok_or("missing shard")?;
                raw(field(shard, "bytes")?).cloned()
            })?;
            Source::from_archive(location, archive)?
        }
        "table" => {
            let text = super::columnar::module(&location, raw(content)?.as_slice())?;
            Source::new(location, text)
        }
        "rdf" => Source::rdf(location, raw(content)?.as_slice().to_vec()),
        _ if raw(content)?.len() as u64 > host::MAX_MODULE_BYTES => {
            return Err("module larger than 8 MiB".into());
        }
        _ => Source::new(location, utf8(content)?),
    };
    source.profile = match word(field(value, "profile")?)? {
        "explicit" => Profile::Explicit,
        "legacy" => Profile::Legacy,
        _ => Profile::Auto,
    };
    source.components = match field(value, "components")? {
        Value::Null => None,
        count => Some(size(count)?),
    };
    if let Some(iri) = optional(field(value, "iri")?)? {
        source.resource_iri = iri.into();
    }
    Ok(source)
}

/// The modules of a program, and what those with a file of their own import.
pub fn modules(program: &Program) -> Value {
    let modules = program.modules().iter().map(|module| {
        let own = module.parent.is_none() && !module.facet_only;
        let requests = own.then(|| ebo_modules::requests(&module.root).ok());
        let requests = requests.flatten().map_or(Value::Null, |found| {
            list(found.into_iter().map(|request| {
                let to = module.imports.get(&request.range);
                let to = to.map_or(Value::Null, |&to| {
                    text(program.module(to).source.location.as_str())
                });
                record([("path", text(request.path)), ("to", to)])
            }))
        });
        record([
            ("location", text(module.source.location.as_str())),
            ("own", Value::Bool(own)),
            ("requests", requests),
        ])
    });
    list(modules)
}

fn kind(path: &str) -> Result<Value> {
    let missing =
        |e: &std::io::Error| matches!(e.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory);
    Ok(text(match fs::symlink_metadata(path) {
        Err(e) if missing(&e) => "none",
        Err(e) => return Err(err(e)),
        Ok(found) if found.is_symlink() => "link",
        Ok(found) => super::kind(&found),
    }))
}

fn manifest(source: &str) -> Result<Value> {
    let found = package::Manifest::parse(source)?;
    let maybe = |value: Option<String>| value.map_or(Value::Null, text);
    let dependencies = found.dependencies.into_iter().map(|(alias, dependency)| {
        record([
            ("alias", text(alias)),
            ("source", text(dependency.source)),
            ("requirement", text(dependency.requirement)),
            ("revision", maybe(dependency.revision)),
        ])
    });
    let mappings = found.mappings.into_iter();
    let mappings =
        mappings.map(|(alias, source)| record([("alias", text(alias)), ("source", text(source))]));
    Ok(record([
        ("base", maybe(found.base)),
        ("name", text(found.name)),
        ("version", text(found.version)),
        ("edition", text(found.edition)),
        ("entry", maybe(found.entry)),
        ("dependencies", list(dependencies)),
        ("mappings", list(mappings)),
    ]))
}

/// The text around the end of the first list that is the value of a field.
fn list_end(value: &Value) -> Result<Value> {
    let source = word(field(value, "text")?)?;
    let name = word(field(value, "field")?)?;
    let parsed = parse(source, Entry::Dataset);
    let found = parsed.root().descendants().find(|n| {
        let owner = n.parent().and_then(|p| p.first_child());
        n.kind() == Kind::Collection && owner.is_some_and(|field| field.to_string() == name)
    });
    let Some(end) = found.as_ref().and_then(|list| list.last_token()) else {
        return Ok(Value::Null);
    };
    let (before, after) = source.split_at(end.text_range().start().into());
    let empty = found.is_some_and(|list| list.first_child().is_none());
    Ok(record([
        ("before", text(before)),
        ("after", text(after)),
        ("empty", Value::Bool(empty)),
    ]))
}

/// Run a program with only the environment that the step names.
fn run_program(value: &Value) -> Result<Value> {
    let mut command = Command::new(word(field(value, "program")?)?);
    command.current_dir(word(field(value, "folder")?)?);
    command.env_clear();
    for name in items(field(value, "keep")?)? {
        let name = word(name)?;
        command.env(name, env::var_os(name).unwrap_or_default());
    }
    for pair in items(field(value, "environment")?)? {
        let [name, value] = items(pair)? else {
            return Err("expected a name and a value".into());
        };
        command.env(word(name)?, word(value)?);
    }
    for argument in items(field(value, "arguments")?)? {
        command.arg(word(argument)?);
    }
    let run = command.output().map_err(err)?;
    Ok(record([
        ("succeeded", Value::Bool(run.status.success())),
        ("output", bytes(run.stdout)),
        ("errors", text(String::from_utf8_lossy(&run.stderr))),
    ]))
}

impl Host for Files {
    fn perform(&mut self, primitive: &str, value: Value) -> Result<Value> {
        Ok(match primitive {
            "surroundings" => record([
                ("library", text(standard::REVISION)),
                (
                    "registry",
                    env::var("EBO_REGISTRY").map_or(Value::Null, text),
                ),
            ]),
            // The project of a file, or of the current folder.
            "projectRoot" => {
                let folder = match optional(&value)? {
                    Some(file) => Path::new(file)
                        .parent()
                        .ok_or("expected entry file")?
                        .into(),
                    None => env::current_dir().map_err(err)?,
                };
                record([
                    ("root", utf8_path(root_for(&folder))?),
                    ("folder", utf8_path(&folder)?),
                ])
            }
            "entryKinds" => {
                let kinds = items(&value)?.iter().map(|path| kind(word(path)?));
                list(kinds.collect::<Result<Vec<_>>>()?.into_iter())
            }
            "folders" => {
                let mut names = vec![];
                for item in fs::read_dir(word(&value)?).map_err(err)? {
                    let item = item.map_err(err)?;
                    if item.file_type().map_err(err)?.is_dir() {
                        names.extend(item.file_name().into_string());
                    }
                }
                list(names.into_iter().map(text))
            }
            "contents" => {
                let path = word(field(&value, "path")?)?;
                let (found, whole) = match field(&value, "limit")? {
                    Value::Null => (fs::read(path).map_err(err)?, true),
                    limit => {
                        let file = fs::File::open(path).map_err(err)?;
                        host::most(file, size(limit)? as u64)?
                    }
                };
                record([("bytes", bytes(found)), ("whole", Value::Bool(whole))])
            }
            "snapshot" => bytes(Bytes::snapshot(Path::new(word(&value)?))?),
            "textOf" => text(utf8(&value)?),
            // The file is replaced at once.
            "saveFile" => {
                let path = Path::new(word(field(&value, "path")?)?);
                let folder = path.parent().ok_or("expected a file path")?;
                let mut file = NamedTempFile::new_in(folder).map_err(err)?;
                let content = raw(field(&value, "bytes")?)?;
                file.write_all(content.as_slice()).map_err(err)?;
                file.as_file().sync_all().map_err(err)?;
                file.persist(path).map_err(err)?;
                Value::Null
            }
            "readManifest" => manifest(word(&value)?)?,
            "readData" => {
                let vocabulary = word(field(&value, "vocabulary")?)?;
                let data = package::Document::parse(word(field(&value, "text")?)?, vocabulary)?;
                decode(data.nodes())?
            }
            "listEnd" => list_end(&value)?,
            "resourceIri" => {
                let base = word(field(&value, "base")?)?;
                text(package::resource(base, word(field(&value, "path")?)?)?)
            }
            "indexNames" => list(Archive::shards(utf8(&value)?)?.into_iter().map(text)),
            "urls" => {
                let urls = items(&value)?.iter().map(|url| {
                    let base = optional(field(url, "base")?)?;
                    host::remote(base, word(field(url, "path")?)?).map(|url| text(url.as_str()))
                });
                list(urls.collect::<Result<Vec<_>>>()?.into_iter())
            }
            "download" => {
                let fetch = self.fetch;
                bytes(fetch(&host::remote(None, word(&value)?)?)?)
            }
            "runProgram" => run_program(&value)?,
            "temporaryFolder" => {
                let folder = tempfile::tempdir().map_err(err)?;
                let path = utf8_path(folder.path())?;
                self.temporary.push(folder);
                path
            }
            "linkWith" => self.link(&value)?,
            _ => return self.system.perform(primitive, value),
        })
    }
}
