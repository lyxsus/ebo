//! Execution is separate from archive verification. Use the existing strict
//! Ebo evaluator with no graph, network, model, or execution grants.
use crate::program::{Engine, Value};
use ebo_binary::Scalar;
use ebo_modules::Program;
use ebo_skill::{Bank, Bound, Domain, Input, Package, Step, Table};
use serde::Serialize;

type Result<T> = std::result::Result<T, String>;
type Turn = (Vec<usize>, Vec<i64>);

fn session<T>(program: &Program, mut run: impl FnMut(&mut Engine<'_>) -> Result<T>) -> Result<T> {
    let mut deny = |_: &str, _: &str| Err("a packaged skill cannot load graphs".into());
    let mut engine = Engine::new(program, &mut deny);
    engine.prepare_skill().map_err(|e| e.to_string())?;
    run(&mut engine)
}

fn index(v: &Value) -> Result<usize> {
    let Value::Integer(i) = v else {
        return Err("expected a native integer".into());
    };
    usize::try_from(*i).map_err(|_| "expected a nonnegative integer".into())
}
fn ints(v: &Value) -> Result<Vec<i64>> {
    match v {
        Value::List(list) => list
            .iter()
            .map(|v| match v {
                Value::Integer(i) => Ok(*i),
                _ => Err("expected a sequence of signed 64-bit integers".into()),
            })
            .collect(),
        Value::Dense(t) if t.shape().len() == 1 && t.len() <= 65536 => (0..t.len())
            .map(|i| {
                if let Scalar::Int(n) = t.get(i)?
                    && let Ok(n) = i64::try_from(n)
                {
                    return Ok(n);
                }
                Err("expected integer tensor elements within Int64".into())
            })
            .collect(),
        _ => Err("expected a list or integer vector".into()),
    }
}
fn axes(v: &Value) -> Result<Vec<usize>> {
    ints(v)?
        .into_iter()
        .map(|n| usize::try_from(n).map_err(|_| "expected natural indices".into()))
        .collect()
}
fn list(xs: &[usize]) -> Value {
    Value::List(xs.iter().map(|&n| Value::Integer(n as i64)).collect())
}
fn pair(v: &Value) -> Result<(&Value, &Value)> {
    if let Value::List(items) = v
        && let [left, right] = items.as_slice()
    {
        return Ok((left, right));
    }
    Err("controller must return a pair".into())
}
fn kernel(engine: &mut Engine<'_>, s: &[usize], event: usize) -> Result<Step> {
    let result = engine
        .skill_call("kernel", vec![list(s), Value::Integer(event as i64)])
        .map_err(|e| e.to_string())?;
    let (next, order) = pair(&result)?;
    Ok(Step {
        next: axes(next)?,
        actions: axes(order)?,
    })
}

fn record(engine: &mut Engine<'_>, source_sha256: &str) -> Result<Table> {
    let mut get = |name: &str| engine.select(name).map_err(|e| e.to_string());
    let mut states = axes(&get("shape")?)?;
    let events = states
        .pop()
        .ok_or("expected state sizes followed by event count")?;
    let identifiers: Vec<u16> = ints(&get("identifiers")?)?
        .into_iter()
        .map(|i| u16::try_from(i).map_err(|_| "invalid operation identifier"))
        .collect::<std::result::Result<_, _>>()?;
    let probe_seed = index(&get("probeSeed")?)? as u64;
    let probe_count = index(&get("probeCount")?)?;
    let mut domain = Domain {
        states,
        events,
        actions: 1,
    };
    let count = domain.size()?;
    let mut rows = Vec::with_capacity(count);
    for i in 0..count {
        let (state, event) = domain.coords(i)?;
        let step = kernel(engine, &state, event)
            .map_err(|e| format!("kernel {state:?} event {event}: {e}"))?;
        if i == 0 {
            domain.actions = step.actions.len()
        }
        domain.check(&step, identifiers.len())?;
        rows.push(step)
    }
    let result = Table {
        format: "ebo-trace/1".into(),
        source_sha256: source_sha256.to_string(),
        domain,
        identifiers,
        probe_seed,
        probe_count,
        rows,
    };
    result.validate()?;
    Ok(result)
}

pub fn witness(program: &Program) -> Result<Table> {
    session(program, |engine| record(engine, &program.module(0).digest))
}

fn turn(
    engine: &mut Engine<'_>,
    bank: &Value,
    state: &[usize],
    payload: &[i64],
    event: usize,
) -> Result<Turn> {
    let z = Value::List(
        vec![
            list(state),
            Value::List(payload.iter().copied().map(Value::Integer).collect()),
        ]
        .into(),
    );
    let value = engine
        .skill_call("turn", vec![bank.clone(), z, Value::Integer(event as i64)])
        .map_err(|e| e.to_string())?;
    let (next, out) = pair(&value)?;
    Ok((axes(next)?, ints(out)?))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Replay {
    pub package: String,
    pub bank: String,
    pub source: String,
    pub entry: String,
    pub kernel_cases: usize,
    pub tagged_turns: usize,
    pub steps: Vec<Turn>,
    pub final_state: Vec<usize>,
    pub final_payload: Vec<i64>,
}

fn evaluate(program: &Program, table: &Table, bank: &Bound, input: &Input) -> Result<Vec<Turn>> {
    session(program, |engine| {
        let observed = record(engine, &program.module(0).digest)?;
        if observed.domain != table.domain
            || observed.identifiers != table.identifiers
            || observed.probe_seed != table.probe_seed
            || observed.probe_count != table.probe_count
        {
            return Err("source metadata mismatch with portable evidence".into());
        }
        let operations = Value::List(bank.rows().iter().map(|r| list(r)).collect());
        let tagged = (0..bank.contract().width as i64).collect::<Vec<_>>();
        for (i, (step, actual)) in table.rows.iter().zip(&observed.rows).enumerate() {
            let (s, e) = table.domain.coords(i)?;
            if step != actual {
                return Err(format!(
                    "kernel mismatch at state {s:?} event {e}, expected {step:?}, got {actual:?}"
                ));
            }
            let expected = (
                step.next.clone(),
                bank.apply(tagged.clone(), &step.actions)?,
            );
            if turn(engine, &operations, &s, &tagged, e)? != expected {
                return Err(format!("tagged turn mismatch at state {s:?} event {e}"));
            }
        }
        // Passing tags does not imply arbitrary-payload equivalence. Recheck
        // the requested stream, including state feedback, before releasing it.
        let (mut state, mut payload) = (input.state.clone(), input.payload.clone());
        let mut steps = Vec::with_capacity(input.events.len());
        for (i, &event) in input.events.iter().enumerate() {
            let step = table.step(&state, event)?;
            let actual = turn(engine, &operations, &state, &payload, event)?;
            let expected = bank.apply(payload, &step.actions)?;
            if actual.0 != step.next || actual.1 != expected {
                return Err(format!("payload or state mismatch at requested step {i}"));
            }
            state = actual.0.clone();
            payload = actual.1.clone();
            steps.push(actual)
        }
        Ok(steps)
    })
}

/// Check the caller's pin before any evaluation. All externally visible
/// results use a handler-supplied bank. A package cannot grant itself one.
pub fn replay(package: &Package, pin: &str, bank: &Bank, input: &Input) -> Result<Replay> {
    if pin != package.id() {
        return Err("skill package digest differs from expected pin".into());
    }
    let bound = package.spec().bank.bind(bank)?;
    input.validate(package.spec())?;
    let table = package.table();
    let oracle =
        evaluate(package.reference(), table, &bound, input).map_err(|e| format!("origin: {e}"))?;
    let steps =
        evaluate(package.program(), table, &bound, input).map_err(|e| format!("entry: {e}"))?;
    if steps != oracle {
        return Err("entry and reference diverged".into());
    }
    let (final_state, final_payload) = steps
        .last()
        .cloned()
        .unwrap_or_else(|| (input.state.clone(), input.payload.clone()));
    Ok(Replay {
        package: pin.into(),
        bank: bound.contract().digest(),
        source: table.source_sha256.clone(),
        entry: package.program().module(0).digest.clone(),
        kernel_cases: table.rows.len(),
        tagged_turns: table.rows.len(),
        steps,
        final_state,
        final_payload,
    })
}
