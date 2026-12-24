//! Preserve exact fractions and large integers in JSON. Never pass a
//! certificate or a family coefficient through floating point.
use super::{Json, json_value, trace};
use ebo_runtime::{
    exact::{Atom, Claim, Expr, Family, Number, Reduction, RowOp, Solution},
    program::Value,
};
use serde_json::json;
use std::{collections::BTreeMap, rc::Rc};

pub(super) fn number(q: &Number) -> Json {
    let s = q.to_string();
    match s.parse::<i64>() {
        Ok(i) => json!(i),
        Err(_) => json!(s),
    }
}
fn numbers(xs: &[Number]) -> Json {
    Json::Array(xs.iter().map(number).collect())
}
fn matrix(rows: &[Vec<Number>]) -> Json {
    Json::Array(rows.iter().map(|r| numbers(r)).collect())
}
fn atom(a: &Atom) -> Json {
    match a {
        Atom::Num(n) => number(n),
        Atom::Term(t) => json!(t.text()),
        Atom::Bool(b) => json!(b),
        Atom::List(xs) => Json::Array(xs.iter().map(atom).collect()),
        Atom::Vector(xs) => numbers(xs),
        Atom::ComplexVector(xs) => Json::Array(xs.iter().map(|z| atom(&z.atom())).collect()),
        Atom::ComplexMatrix(m) => {
            json!({"kind":"matrix","domain":"Complex","entries":m.entries().iter().map(|r|r.iter().map(|z|atom(&z.atom())).collect::<Vec<_>>()).collect::<Vec<_>>()})
        }
        Atom::Matrix(m) => json!({"kind":"matrix","entries":matrix(&m.rows),"columns":m.columns,
            "rowKeys":super::key(&m.row_keys),"columnKeys":super::key(&m.column_keys)}),
        Atom::Set(xs) => json!(xs.iter().map(|v| v.text()).collect::<Vec<_>>()),
        Atom::Range(a, b) => json!({"kind":"interval","lower":a.to_string(),"upper":b.to_string()}),
        _ => json!(a.to_string()),
    }
}
fn expr(x: &Expr) -> Json {
    json!({"kind":"residual","expression":x.to_string(),"free":x.variables(),"obligations":x.obligations(),"site":x.site()})
}
fn answer(a: &BTreeMap<String, Atom>) -> Json {
    json!(
        a.iter()
            .map(|(k, v)| (k, atom(v)))
            .collect::<BTreeMap<_, _>>()
    )
}
fn solution(s: &Solution) -> Json {
    let family=s.family.as_ref().map(|f|match f{
        Family::Interval{variable,interval:i}=>{
            let endpoint=|(x,c):&(Number,bool)|json!({"value":number(x),"inclusive":c});
            json!({"kind":"interval","variable":variable,"domain":i.domain.to_string(),
                "lower":i.lower.as_ref().map(endpoint),"upper":i.upper.as_ref().map(endpoint),
                "excluded":i.excluded.iter().map(number).collect::<Vec<_>>(),"expression":i.describe(variable)})
        }
        Family::Linear(f)=>json!({"kind":"linear","domain":if f.integral{"Int"}else{"Rational"},
            "origin":numbers(&f.origin),"basis":matrix(&f.basis),"freeColumns":f.free})
    });
    let certificate=s.linear.as_ref().map(|m|json!({
        "kind":"elimination","variables":m.variables,"vector":m.vector,"rowKeys":super::key(&m.rows),
        "columnKeys":super::key(&m.columns),"original":matrix(&m.original),"reduced":matrix(&m.reduced),
        "operations":m.operations.iter().map(|op|match op{
            RowOp::Swap(i,j)=>json!({"swap":[i,j]}),
            RowOp::Scale(i,k)=>json!({"scale":i,"factor":number(k)}),
            RowOp::Add{source,target,factor}=>json!({"source":source,"target":target,"factor":number(factor)})
        }).collect::<Vec<_>>(),
        "rank":m.pivots.len(),"pivots":m.pivots,"contradictionRow":m.contradiction
    }));
    json!({"kind":"solution","status":s.status.name(),"complete":s.status.complete(),
        "goal":s.goal.to_string(),"site":s.site,"method":s.method,"steps":s.steps,"spent":s.spent,"budget":s.limit,
        "fixed":answer(&s.fixed),"answers":s.answers.iter().map(answer).collect::<Vec<_>>(),"family":family,"certificate":certificate,
        "residual":(!s.status.resolved()).then(||expr(&s.goal))})
}
fn claim(c: &Claim) -> Json {
    json!({"kind":"claim","status":c.verdict.name(),"domain":c.domain.to_string(),
        "binder":c.binder,"body":c.body.to_string(),"obligations":c.body.obligations(),
        "counterexample":c.counterexample.as_ref().map(|x|json!({(c.binder.clone()):number(x)})),
        "steps":c.steps,"site":c.site})
}
pub(super) fn reductions(rs: &[Rc<Reduction>]) -> Json {
    Json::Array(rs.iter().map(|r|json!({
        "input":r.input.to_string(),"site":r.site,"bindings":answer(&r.bindings),"root":r.root,
        "result":r.result.value().map_or_else(||expr(&r.result),atom),
        "steps":r.steps.iter().map(|s|json!({"id":s.id,"operation":s.operation,"site":s.site,
            "inputs":s.inputs,"result":s.value,"reused":s.reused,"alsoAt":s.also_at})).collect::<Vec<_>>()
    })).collect())
}
pub(super) fn json_exact(v: &Value) -> Json {
    match v {
        Value::Exact(a) => atom(a),
        Value::Partial(_) => json!({"kind":"partialFunction"}),
        Value::Residual(e) => expr(e),
        Value::Solution(s) => solution(s),
        Value::Fixed(f) => json!({"kind":"least","body":f.body.to_string(),"stable":true,
            "values":f.values.iter().map(|v|v.text()).collect::<Vec<_>>(),
            "rounds":f.rounds.iter().map(|r|json!({"added":super::key(&r.added),
                "supports":r.supports.iter().map(|(k,path)|json!({"value":k.text(),
                    "path":path.iter().map(|p|json!({"source":p.source,"predicate":p.predicate,
                        "from":p.from.text(),"to":p.to.text(),"evidence":p.evidence.iter().map(trace).collect::<Vec<_>>()
                    })).collect::<Vec<_>>()
                })).collect::<Vec<_>>()
            })).collect::<Vec<_>>()
        }),
        Value::Claim(c) => claim(c),
        Value::Proof(p) => json!({"kind":"proof","law":claim(p.claim())}),
        Value::Rule(r) => {
            json!({"kind":"rule","direction":if r.reverse(){"backward"}else{"forward"},"law":claim(r.proof().claim())})
        }
        Value::Calculation {
            subject,
            reductions: rs,
        } => json!({"kind":"why","subject":json_value(subject),"reductions":reductions(rs)}),
        _ => unreachable!("expected an exact observation"),
    }
}
