//! Replay closed equations against freshly resolved source, never claimed edges.
//! Both artifacts additionally have to pass the independent ebo-code checker.
use super::resolve::Row;
use ebo_code::source::{Form, Syntax};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Certificate {
    pub source: String,
    pub selected: String,
    pub proof: Proof,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Proof {
    steps: Vec<Step>,
    original: String,
    optimized: String,
    before: String,
    after: String,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Step {
    law: String,
    value: i64,
}
pub fn check(src: &str, target: &str, rows: &[Row], cert: &Certificate) -> Result<Value, String> {
    let p = &cert.proof;
    if cert.source != ebo_modules::content_id(src.as_bytes())
        || cert.selected != target
        || p.steps.len() != rows.len()
    {
        return Err("source, target or coverage mismatch".into());
    }
    let t = Syntax::parse(&p.original)?;
    let reg = |i: usize| {
        t.bindings()
            .get(&format!("v{i}"))
            .copied()
            .ok_or("missing register")
    };
    let reads = |k: usize, i: usize| reg(i).is_ok_and(|v| t.nodes()[k].form == Form::Reference(v));
    let last = rows.len() - 1;
    if t.bindings().len() != rows.len() || !reads(t.root(), last) {
        return Err("invalid result wiring".into());
    }
    for (i, (n, s)) in rows.iter().zip(&p.steps).enumerate() {
        let f = &t.nodes()[reg(i)?].form;
        let x = || p.steps[n.left].value;
        let y = || p.steps[n.right].value;
        let expected = match (n.op, s.law.as_str(), f) {
            ("literal", "literal", Form::Integer(v)) if *v == n.number => Some(n.number),
            ("reference" | "parameter" | "inline", law, Form::Reference(v))
                if law == n.op && *v == reg(n.left)? =>
            {
                Some(x())
            }
            ("add", law, Form::Add(a, b)) if reads(*a, n.left) && reads(*b, n.right) => match law {
                "addZero" if y() == 0 => Some(x()),
                "sum" => x().checked_add(y()),
                _ => None,
            },
            ("mul", law, Form::Multiply(a, b)) if reads(*a, n.left) && reads(*b, n.right) => {
                match law {
                    "mulOne" if y() == 1 => Some(x()),
                    "product" => x().checked_mul(y()),
                    _ => None,
                }
            }
            _ => None,
        };
        if expected != Some(s.value) {
            return Err(format!("invalid reduction at node {i}, byte {}", n.start));
        }
    }
    let value = p.steps[last].value;
    if p.optimized != format!("{value}.") {
        return Err("expected exact reduced literal".into());
    }
    let before = ebo_code::verify(&p.original, p.before.as_bytes())?;
    let after = ebo_code::verify(&p.optimized, p.after.as_bytes())?;
    if before.execute()? != json!(value) || after.execute()? != json!(value) {
        return Err("execution mismatch".into());
    }
    Ok(
        json!({"verified":true,"selected":target,"value":value,"nodes":rows,"before":before.receipt(),"after":after.receipt()}),
    )
}
