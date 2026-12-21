//! Read-only comparison of an exact forward function against an external
//! transcript. Host-supplied pins constrain inputs. The transcript cannot
//! choose code, read additional resources or enlarge execution authority.
use super::{Atom, Authority, Description, Number, Value, write_stdout};
use rdfx_modules::{Program, Source, content_id};
use rdfx_runtime::{exact::Domain, exchange::Form, program::Engine};
use serde::Deserialize;
use serde_json::json;
use std::{collections::BTreeSet, fs};

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Contract {
    operation: String,
    source_revision: String,
    rdfx_baseline: String,
    expression_sha256: String,
    parameters: Vec<String>,
    unit: String,
    gradient: String,
    minimum: i64,
    maximum: i64,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Case {
    inputs: Vec<i64>,
    output: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Transcript {
    contract: Contract,
    cases: Vec<Case>,
}

fn read(file: &str) -> Result<Vec<u8>, String> {
    use std::io::Read;
    let mut bytes = vec![];
    fs::File::open(file)
        .and_then(|f| f.take(1_048_577).read_to_end(&mut bytes))
        .map_err(|e| format!("{file}: {e}"))?;
    if bytes.len() > 1_048_576 {
        return Err("comparison input exceeds 1 MiB".into());
    }
    Ok(bytes)
}

fn load(path: &str, host: &Contract) -> Result<Description, String> {
    let bytes = read(path)?;
    if content_id(&bytes) != host.expression_sha256 {
        return Err("expression content differs from host pin".into());
    }
    let entry = Source::new(path, String::from_utf8(bytes).map_err(|e| e.to_string())?);
    let program = Program::link(entry, |_, _| Err("comparison forbids imports".into()))
        .map_err(|e| e.to_string())?;
    let mut reader = |_: &str, _: &str| Err("comparison forbids graph reads".into());
    let mut engine = Engine::new(&program, &mut reader);
    let mut report = engine
        .run_checked(Some("portable"))
        .map_err(|e| e.to_string())?;
    let Some((_, Value::Graph(graph))) = report.values.pop() else {
        return Err("expected a portable expression graph".into());
    };
    let d = Description::decode(&graph.dataset)?;
    if d.form() != Form::Function
        || d.parameters().len() != host.parameters.len()
        || !d
            .parameters()
            .iter()
            .zip(&host.parameters)
            .all(|(p, label)| p.label == *label && p.domain == Some(Domain::Int))
    {
        return Err("portable argument order or domain differs from host contract".into());
    }
    Ok(d)
}

pub(super) fn run(pin: &str, transcript: &str, source: &str) -> Result<bool, String> {
    let host: Contract = serde_json::from_slice(&read(pin)?).map_err(|e| e.to_string())?;
    let bytes = read(transcript)?;
    let claims: Transcript = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if host != claims.contract {
        return Err("transcript differs from pinned operation, revisions, units or domain".into());
    }
    let revision = |s: &str| s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit());
    if !revision(&host.source_revision)
        || !revision(&host.rdfx_baseline)
        || host.operation.is_empty()
        || host.unit.is_empty()
        || host.minimum > host.maximum
        || host.gradient != "none"
        || host.parameters.is_empty()
        || !(1..=256).contains(&claims.cases.len())
    {
        return Err("expected a pinned forward-only comparison and 1..256 cases".into());
    }
    let d = load(source, &host)?;
    let mut seen = BTreeSet::new();
    let mut cases = vec![];
    let mut matches = true;
    for case in claims.cases {
        if !seen.insert(case.inputs.clone())
            || case
                .inputs
                .iter()
                .any(|x| !(host.minimum..=host.maximum).contains(x))
        {
            return Err("repeated or out-of-domain comparison input".into());
        }
        let args: Vec<_> = case
            .inputs
            .iter()
            .map(|&x| Atom::Num(Number::from_integer(x.into())))
            .collect();
        let trace = d.invoke(&Authority::exact(), &args)?;
        let Some(Atom::Num(actual)) = trace.result.value() else {
            return Err("expected an exact rational result".into());
        };
        if case.output.len() > 128 {
            return Err("expected a bounded canonical rational".into());
        }
        let expected = case
            .output
            .parse::<Number>()
            .map_err(|_| "invalid rational result")?;
        if expected.to_string() != case.output {
            return Err("comparison requires canonical rationals".into());
        }
        let same = *actual == expected;
        matches &= same;
        let steps = trace
            .steps
            .iter()
            .map(|s| json!([s.operation, s.inputs, s.value]))
            .collect::<Vec<_>>();
        cases.push(json!({"inputs":case.inputs,"reference":case.output,"actual":actual.to_string(),"matches":same,"steps":steps}));
    }
    let report = json!({"matches":matches,"operation":host.operation,"unit":host.unit,"gradient":host.gradient,
        "sourceRevision":host.source_revision,"rdfxBaseline":host.rdfx_baseline,
        "expressionSha256":host.expression_sha256,"transcriptSha256":content_id(&bytes),
        "kernel":d.dependencies(),"cases":cases,"fallback":"retain the original implementation"});
    write_stdout(&format!("{report}\n"))?;
    Ok(matches)
}
