use crate::{
    checked::{Report, Trail},
    host::Host,
    results, write_stdout,
};
use ebo_analysis::Analysis;
use ebo_modules::{BindingId, KindOfBinding, Program};
use ebo_runtime::neural::device::{Device, Runner};
use ebo_runtime::{program::Engine, types::Type};
use serde_json::{Value, json};
use std::fmt::Write;

/// Keep the original single-request streaming output and diagnostics. The
/// general entry also supports libraries, multiple observations and selectors.
pub fn single_request(analysis: &Analysis) -> bool {
    analysis.prepare().is_ok_and(|request| {
        !request.snapshot().resource.value.ends_with(".ebo")
            && request.pattern().columns().iter().all(|col| {
                col.hint.as_ref().is_none_or(|hint| {
                    // The streaming evaluator understands only nominal class hints.
                    // Bare IRI is a primitive, while ::IRI names an RDF class.
                    let name = &analysis.source()[hint.range];
                    Type::primitive(name).is_none()
                        && matches!(Type::named(hint.value.clone()), Ok(Type::Class(_)))
                })
            })
    })
}

pub(super) fn device(name: &str) -> Result<Device, String> {
    match name {
        "auto" => Ok(Device::Auto),
        "metal" => Ok(Device::Metal),
        "cpu" => Ok(Device::Cpu),
        _ => Err("expected cpu, auto or metal".into()),
    }
}

// Only initialization may fall back: never replay partially executed effects.
pub(crate) fn select_device(
    requested: Device,
    enable_metal: impl FnOnce() -> Result<(), String>,
) -> Result<(Device, Option<String>), String> {
    if requested == Device::Cpu {
        return Ok((Device::Cpu, None));
    }
    match enable_metal() {
        Ok(()) => Ok((Device::Metal, None)),
        Err(error) if requested == Device::Auto => Ok((Device::Cpu, Some(error))),
        Err(error) => Err(error),
    }
}

#[derive(Default)]
pub struct Execution {
    pub strict: bool,
    pub reference: bool,
    pub profile: ebo_modules::Profile,
    pub locked: bool,
    pub offline: bool,
    pub device: Option<Device>,
    pub model: Option<String>,
    pub live: bool,
    pub backward: Option<String>,
    /// Print every item of long lists.
    pub full: bool,
}
fn open(
    path: &str,
    analysis: &Analysis,
    network: bool,
    execution: &Execution,
) -> Result<Option<(Host, Program, Trail)>, String> {
    let (mut host, mut entry) = Host::open(path, analysis.source(), network)?;
    host.configure(&mut entry, execution.profile, execution.locked)?;
    let entry = entry.with_tree(analysis.parse.clone());
    let mut trail = Trail::new(path, &entry);
    let linked = Program::link(entry, |from, req| {
        let answer = host.import(from, req);
        trail.import(from, req, &answer);
        answer
    });
    match linked {
        Ok(program) => {
            host.verify_link(&program)?;
            Ok(Some((host, program, trail)))
        }
        Err(e) => {
            eprintln!("{e}");
            Ok(None)
        }
    }
}

pub fn check(
    path: &str,
    analysis: &Analysis,
    json: bool,
    types: bool,
    (warnings, mut errors): (usize, String),
    execution: Execution,
) -> Result<bool, String> {
    let Some((_, program, trail)) = open(path, analysis, false, &execution)? else {
        return Ok(false);
    };
    if json || types {
        return typecheck(&program, json);
    }
    let result = ebo_runtime::static_check::analyze(&program);
    for (_, d) in &result.diagnostics {
        eprintln!("{d}");
        writeln!(errors, "{d}").unwrap();
    }
    let count = |n: usize, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
    let mut text = format!("{path} · ");
    text += &match (result.diagnostics.len(), warnings) {
        (0, 0) => "no problems found".to_owned(),
        (0, w) => count(w, "warning"),
        (e, 0) => count(e, "error"),
        (e, w) => format!("{} · {}", count(e, "error"), count(w, "warning")),
    };
    // Say what this did not decide. --types lists each one.
    if !result.deferred.is_empty() {
        write!(
            text,
            " · {} left until it runs",
            count(result.deferred.len(), "check")
        )
        .unwrap();
    }
    if !result.host_calls.is_empty() {
        write!(
            text,
            " · {} outside the program",
            count(result.host_calls.len(), "call")
        )
        .unwrap();
    }
    text.push('\n');
    write_stdout(&text)?;
    let ok = result.diagnostics.is_empty();
    if !execution.locked {
        trail.keep(&Report { errors, text, ok });
    }
    Ok(ok)
}

pub fn execute(
    command: &str,
    path: &str,
    analysis: &Analysis,
    select: Option<&str>,
    json: bool,
    network: bool,
    execution: Execution,
) -> Result<bool, String> {
    let Some((host, program, _)) = open(path, analysis, network, &execution)? else {
        return Ok(false);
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
    engine.set_fusion(!execution.reference);
    // `--reference` asks for the plain evaluator throughout.
    #[cfg(not(target_family = "wasm"))]
    if !execution.reference {
        engine.enable_jit();
    }
    let explicit = execution.device.is_some();
    let requested = execution.device.unwrap_or(if execution.reference {
        Device::Cpu
    } else {
        Device::Auto
    });
    if execution.reference && requested != Device::Cpu {
        return Err("--reference requires CPU execution".into());
    }
    let tensor_device = execution.model.is_none().then_some(requested);
    let mut selected = Device::Cpu;
    let mut fallback = None;
    if let Some(requested) = tensor_device {
        if explicit
            && select.is_none()
            && ebo_runtime::static_check::analyze(&program)
                .host_calls
                .iter()
                .any(|call| !matches!(call.operation.as_str(), "observe" | "resolveCells"))
        {
            return Err("--device requires --model or --live-ranker for neural host calls".into());
        }
        (selected, fallback) = select_device(requested, || engine.enable_dense_metal())?;
    }
    let device = execution.model.is_some().then(|| Runner::new(requested));
    if let Some(runner) = &device {
        engine = engine
            .with_device(runner.clone())
            .map_err(|e| e.to_string())?;
    }
    if let Some(config) = execution.model {
        let model = crate::neural::model(&config)?;
        let grant = execution
            .backward
            .map(ebo_runtime::neural::Grant::for_route);
        engine = if execution.live {
            let ranker =
                ebo_runtime::interactive::LiveRanker::new(model).map_err(|e| e.to_string())?;
            engine.with_live_ranker(ranker)
        } else {
            engine.with_scorer(model, grant)
        }
        .map_err(|e| e.to_string())?;
    }
    match if execution.strict {
        engine.run_checked(select)
    } else {
        engine.run(select)
    } {
        Ok(report) => {
            for warning in &report.warnings {
                eprintln!("{warning}");
            }
            let receipts = device.as_ref().map(Runner::take_receipts).or_else(|| {
                tensor_device.and_then(|requested| {
                    let mut work = engine.differentiation_report();
                    // Keep ordinary scalar text output unchanged; JSON always
                    // exposes the device policy, even when no tensors run.
                    if !explicit
                        && !json
                        && work["cpuProducts"] == 0
                        && work["metalProducts"] == 0
                        && engine.dense_plans().is_empty()
                    {
                        return None;
                    }
                    work["requested"] = json!(requested);
                    work["selected"] = json!(selected);
                    work["fallback"] = json!(fallback);
                    Some(vec![work])
                })
            });
            if let Some(runner) = &device {
                runner.check().map_err(|e| e.to_string())?;
            }
            results::emit(&program, &report, json, receipts.as_deref(), execution.full)
        }
        Err(e) => {
            eprintln!("{e}");
            Ok(false)
        }
    }
}

pub(crate) fn typecheck(program: &Program, json: bool) -> Result<bool, String> {
    let result = ebo_runtime::static_check::analyze_types(program);
    let mut text = String::new();
    let site = |s: &ebo_modules::Site| program.module(s.module).source.site(s.range);
    let ok = result.diagnostics.is_empty();
    if json {
        let types: Vec<_> = result
            .bindings
            .iter()
            .map(|(id, sort)| {
                let mut value =
                    json!({"site":program.site(*id),"binding":program.signature(*id),"type":sort});
                match result.schemes.get(id) {
                    Some(Ok(signature)) => value["inferred"] = json!(signature),
                    Some(Err(reason)) => {
                        // Static diagnostics already carry a machine-readable
                        // record. Pure type unification failures carry text.
                        value["inferenceError"] = serde_json::from_str(reason)
                            .unwrap_or_else(|_| json!({"message":reason}));
                    }
                    None => {}
                }
                value
            })
            .collect();
        let deferred: Vec<_> = result
            .deferred
            .iter()
            .map(|(s, m)| json!({"site":site(s),"message":m}))
            .collect();
        let diagnostics: Vec<_> = result
            .diagnostics
            .iter()
            .map(|(_, d)| {
                // The flag is set, so this is the whole record.
                let mut record: Value = serde_json::from_str(&d.to_string()).unwrap_or_default();
                record["site"] = json!(d.site);
                record
            })
            .collect();
        let mut report =
            json!({"ok":ok,"bindings":types,"deferred":deferred,"diagnostics":diagnostics});
        if !result.host_calls.is_empty() {
            report["hostCalls"] = Value::Array(result.host_calls.iter().map(|call|
                json!({"site":site(&call.site),"operation":call.operation,"backward":call.backward,
                       "requirement":call.requirement()})
            ).collect());
        }
        writeln!(text, "{report}").unwrap();
    } else {
        for (id, sort) in &result.bindings {
            let ty = result
                .schemes
                .get(id)
                .and_then(|s| s.as_deref().ok())
                .unwrap_or(sort);
            writeln!(text, "{} · {ty}", program.signature(*id)).unwrap();
        }
        for (s, msg) in &result.deferred {
            writeln!(text, "{} · deferred · {msg}", site(s)).unwrap();
        }
        for call in &result.host_calls {
            writeln!(
                text,
                "{} · {} {}",
                site(&call.site),
                call.operation,
                call.requirement()
            )
            .unwrap();
        }
        for (_, diag) in &result.diagnostics {
            eprintln!("{diag}")
        }
        writeln!(
            text,
            "{} errors · {} checks left until it runs",
            result.diagnostics.len(),
            result.deferred.len()
        )
        .unwrap();
    }
    write_stdout(&text)?;
    Ok(ok)
}

fn category(program: &Program, id: BindingId) -> &'static str {
    match program.binding(id).kind {
        KindOfBinding::Rdf => "rdf",
        KindOfBinding::Vocabulary => "vocabulary",
        KindOfBinding::Module(_) => "module",
        KindOfBinding::Selective(_) | KindOfBinding::Member => "import",
        KindOfBinding::Function => "function",
        KindOfBinding::Value if program.alias_targets(id).is_some() => "alias",
        KindOfBinding::Value => "value",
    }
}

fn summary(program: &Program) -> Vec<Value> {
    program.modules().iter().enumerate().filter(|(_,m)|m.parent.is_none()).map(|(i,module)| {
        let mut exports=serde_json::Map::new();
        for name in module.exports() {
            let choices=program.candidates(i,name);
            let status=match choices.as_slice() {
                [] => "ungrounded",
                [_] if module.explicit() => "unique",
                _ if module.explicit() => "ambiguous",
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
    for (i, module) in program
        .modules()
        .iter()
        .enumerate()
        .filter(|(_, m)| m.parent.is_none())
    {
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

#[cfg(test)]
mod device_policy_tests {
    use super::*;
    #[test]
    fn device_policy_only_auto_can_fallback() {
        assert_eq!(
            select_device(Device::Cpu, || panic!("CPU must not probe Metal")),
            Ok((Device::Cpu, None))
        );
        assert_eq!(
            select_device(Device::Auto, || Ok(())),
            Ok((Device::Metal, None))
        );
        assert_eq!(
            select_device(Device::Metal, || Ok(())),
            Ok((Device::Metal, None))
        );
        assert_eq!(
            select_device(Device::Auto, || Err("no GPU".into())),
            Ok((Device::Cpu, Some("no GPU".into())))
        );
        assert_eq!(
            select_device(Device::Metal, || Err("no GPU".into())),
            Err("no GPU".into())
        );
    }
}
