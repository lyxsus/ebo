use super::{MANIFEST, Result, atomic, quote, read_text};
pub(super) use ebo_modules::package::{Dependency, Document, Manifest, iri, requirement_for, text};
use ebo_syntax::{Entry, Kind, parse};
use std::path::Path;

pub(super) fn add(folder: &Path, alias: &str, dependency: Dependency) -> Result<()> {
    if !ebo_syntax::is_name(alias) || alias == "project" {
        return Err("expected a local dependency alias".into());
    }
    let path = folder.join(MANIFEST);
    let mut source = if path.try_exists().map_err(|e| e.to_string())? {
        read_text(&path)?
    } else {
        let name = folder
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| {
                s.chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
            })
            .unwrap_or("app");
        format!(
            ":: = <ebo:project/>.\nproject: Package {{ name {}; version \"0.1.0\"; edition \"2027\"; dependencies [] }}.\n",
            quote(name)
        )
    };
    let current = Manifest::parse(&source)?;
    if current.dependencies.contains_key(alias) {
        return Err(format!("dependency alias {alias} already exists"));
    }
    let parsed = parse(&source, Entry::Dataset);
    let root = parsed.root();
    let list = root.descendants().find(|n| {
        n.kind() == Kind::Collection
            && n.parent().is_some_and(|p| {
                p.first_child()
                    .is_some_and(|field| field.to_string() == "dependencies")
            })
    });
    if let Some(list) = list {
        let end = usize::from(list.last_token().unwrap().text_range().start());
        source.insert_str(
            end,
            &format!(
                "{}{alias}",
                if list.first_child().is_some() {
                    ", "
                } else {
                    ""
                }
            ),
        );
    } else {
        source.push_str(&format!("\nproject dependencies [{alias}].\n"));
    }
    let revision = dependency
        .revision
        .map(|s| format!("; revision {}", quote(&s)))
        .unwrap_or_default();
    source.push_str(&format!(
        "\n{alias}: Dependency {{ source {}; version {}{revision} }}.\n",
        quote(&dependency.source),
        quote(&dependency.requirement)
    ));
    Manifest::parse(&source)?;
    atomic(&path, source.as_bytes())
}
