use crate::{host::Host, results, write_stdout};
use rdfx_analysis::Analysis;
use rdfx_modules::{BindingId, KindOfBinding, Program};
use rdfx_runtime::program::Engine;
use serde_json::{Value, json};
use std::fmt::Write;

/// Keep the original single-request streaming output and diagnostics. The
/// general entry also supports libraries, multiple observations and selectors.
pub fn single_request(analysis: &Analysis) -> bool {
    analysis
        .prepare()
        .is_ok_and(|request| !request.snapshot().resource.value.ends_with(".rdfx"))
}

pub fn execute(
    command: &str,
    path: &str,
    analysis: &Analysis,
    select: Option<&str>,
    json: bool,
    network: bool,
) -> Result<bool, String> {
    let (host, entry) = Host::open(path, analysis.source(), network)?;
    let program = match Program::link(entry, |from, req| host.import(from, req)) {
        Ok(program) => program,
        Err(e) => {
            eprintln!("{e}");
            return Ok(false);
        }
    };
    if command != "run" {
        let text = if json {
            format!("{}\n", json!({"modules":summary(&program)}))
        } else {
            describe(&program, command == "doc")
        };
        return write_stdout(&text);
    }
    let mut reader = |from: &str, req: &str| host.graph(from, req);
    let mut engine = Engine::new(&program, &mut reader);
    match engine.run(select) {
        Ok(report) => results::emit(&program, &report, json),
        Err(e) => {
            eprintln!("{e}");
            Ok(false)
        }
    }
}

fn category(program: &Program, id: BindingId) -> &'static str {
    match program.binding(id).kind {
        KindOfBinding::Vocabulary => "vocabulary",
        KindOfBinding::Module(_) => "module",
        KindOfBinding::Selective(_) => "import",
        KindOfBinding::Function => "function",
        KindOfBinding::Value if program.alias_targets(id).is_some() => "alias",
        KindOfBinding::Value => "value",
    }
}

fn summary(program: &Program) -> Vec<Value> {
    program.modules().iter().enumerate().map(|(i,module)| {
        let mut exports=serde_json::Map::new();
        for name in module.exports() {
            let choices=program.candidates(i,name);
            let status=match choices.as_slice() {
                [] => "ungrounded",
                [only] if only.iri.is_some() => "unique",
                many if many.iter().all(|c|c.iri.is_some()) => "ambiguous",
                _ => "deferred",
            };
            let candidates:Vec<_>=choices.into_iter().map(|c|json!({
                "iri":c.iri.as_ref().map(|iri|iri.as_str()),
                "kind":category(program,c.binding),
                "signature":program.signature(c.binding),
                "documentation":program.documentation(c.binding),
                "origins":c.origins.into_iter().map(|id|program.site(id)).collect::<Vec<_>>()
            })).collect();
            exports.insert(name.to_owned(),json!({
                "status":status,"candidates":candidates,
                "declarations":module.declarations(name).map(|id|program.site(id)).collect::<Vec<_>>()
            }));
        }
        json!({"location":module.source.location,"sha256":module.digest,"exports":exports})
    }).collect()
}

fn describe(program: &Program, docs: bool) -> String {
    let mut text = String::new();
    for (i, module) in program.modules().iter().enumerate() {
        if docs {
            writeln!(text, "## Module \x60{}\x60\n", module.source.location).unwrap();
        } else {
            writeln!(text, "{}  sha256 {}", module.source.location, module.digest).unwrap();
        }
        if let Some(default) = module.vocabulary("") {
            writeln!(text, "  :: = {default}").unwrap();
        }
        for name in module.exports() {
            let choices = program.candidates(i, name);
            if choices.is_empty() {
                writeln!(text, "  {name}  ungrounded").unwrap();
            }
            for c in choices {
                let id = c.binding;
                let signature = program.signature(id);
                let category = category(program, id);
                let label = c
                    .iri
                    .as_ref()
                    .map(|i| i.to_string())
                    .unwrap_or_else(|| category.into());
                let origins = c
                    .origins
                    .into_iter()
                    .map(|i| program.site(i))
                    .collect::<Vec<_>>()
                    .join(", ");
                if docs {
                    writeln!(
                        text,
                        "\n### \x60{name}\x60\n\n\x60{signature}\x60 · {label}\n"
                    )
                    .unwrap();
                    let comment = program.documentation(id);
                    if !comment.is_empty() {
                        writeln!(text, "{comment}\n").unwrap();
                    }
                    writeln!(text, "Defined at \x60{origins}\x60\n").unwrap();
                } else {
                    writeln!(text, "  {name}  {label}  {origins}").unwrap();
                }
            }
        }
    }
    text
}
