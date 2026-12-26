//! Small offline stage-view adapter for scripts/check_reactive.cjs.
//! Each input line is one complete projection from the fixture's trusted host.
use ebo_modules::{Program, Source};
use ebo_runtime::{
    Ground,
    algebra::Key,
    program::{Engine, Value},
    reactive::Feed,
    reason::Regime,
    view::{Data, View},
};
use oxrdf::GraphName;
use serde::Deserialize;
use serde_json::json;
use std::{
    error::Error,
    io::{self, BufRead},
    rc::Rc,
};
type Result<T> = std::result::Result<T, Box<dyn Error>>;

#[derive(Deserialize)]
struct Input {
    revision: u64,
    data: String,
}
fn rows(keys: &[Key]) -> Result<Vec<[String; 2]>> {
    keys.iter()
        .map(|key| {
            let [Ground::Iri(task), Ground::Other(stage)] = key.as_slice() else {
                return Err("expected a task IRI and a string".into());
            };
            Ok([task.as_str().to_owned(), serde_json::from_str(stage)?])
        })
        .collect()
}

fn main() -> Result<()> {
    let query = "goal = pattern(?task, ?stage) { ?task <urn:ebo:async-projection:stage> ?stage. }.";
    let program = Program::link(Source::new("stage.ebo", query), |_, _| unreachable!())
        .map_err(|e| format!("{e:?}"))?;
    let Value::Pattern(plan) = Engine::new(&program, &mut |_, _| unreachable!())
        .select("goal")
        .map_err(|e| e.to_string())?
    else {
        return Err("invalid stage pattern".into());
    };
    let stdin = io::stdin();
    let mut lines = stdin
        .lock()
        .lines()
        .map(|s| -> Result<Input> { Ok(serde_json::from_str(&s?)?) });
    let initial = lines.next().ok_or("missing initial projection")??;
    if initial.revision != 0 {
        return Err("expected revision zero".into());
    }
    let data = Data::load("stage.ttl", initial.data.as_bytes())?;
    let mut feed = Feed::new(Rc::new(View::tracked(
        data.into(),
        Regime::None,
        GraphName::DefaultGraph,
        Default::default(),
    )?))?;
    let mut sub = feed.subscribe(*plan, &["?task".into()], 1 << 20, 0u64)?;
    loop {
        if let Some(attempt) = sub.try_next()? {
            let batch = attempt.batch();
            let output = json!({"revision":batch.revision,"added":rows(&batch.added)?,"removed":rows(&batch.removed)?});
            sub.settle(&attempt, batch.revision)?;
            println!("{output}");
        }
        let Some(line) = lines.next() else { break };
        let input = line?;
        if feed.revision().checked_add(1) != Some(input.revision) {
            return Err("non-contiguous history".into());
        }
        let data = Data::load("stage.ttl", input.data.as_bytes())?;
        let next = feed.current().revise(data.into())?;
        feed.try_commit(feed.revision(), next.into())?;
    }
    Ok(())
}
