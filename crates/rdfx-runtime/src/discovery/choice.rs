//! The source consumer determines how often the same finite function is
//! applied. There is a single draw axis, retained through every use.
use super::{
    Result, residual,
    span::{Row, Span, dot, matrix, reconstruct, strings},
};
use crate::exact::{Number, integer};
use num_traits::{One, Signed, Zero};
use serde_json::{Value as Json, json};

pub fn choice(n: usize, uses: usize, limit: usize) -> Result<Json> {
    if !(2..=4).contains(&n) || !(1..=16).contains(&uses) {
        return Err("expected 2..4 symbols and 1..16 shared calls".into());
    }
    let count = n.pow(n as u32);
    if count > limit {
        return Ok(residual("shared choice", limit, "functions"));
    }
    let functions: Vec<Vec<_>> = (0..count)
        .map(|code| (0..n).rev().map(|i| code / n.pow(i as u32) % n).collect())
        .collect();
    let mut span = Span::default();
    span.extend(vec![Number::one(); count]);
    let mut target = vec![];
    let mut observations = vec![];
    let mut origins = vec![None];
    let mut before = 0;
    let mut collision = None;
    for calls in [1, uses] {
        for x in 0..n {
            for y in 1..n {
                let row: Row = functions
                    .iter()
                    .map(|f| integer(u8::from((0..calls).fold(x, |v, _| f[v]) == y)))
                    .collect();
                let label = json!({"uses":calls,"input":x,"output":y});
                if before > 0 && collision.is_none() && span.coordinates(&row).is_none() {
                    // A null direction of the old encoder supplies two
                    // indistinguishable normalized mixtures. Keep only support.
                    if let Some(v) = span.kernel(count).find(|v| !dot(v, &row).is_zero()) {
                        let total: Number = v.iter().filter(|k| k.is_positive()).sum();
                        let mixture = |positive: bool| -> Vec<_> {
                            v.iter()
                                .enumerate()
                                .filter(|(_, w)| !w.is_zero() && w.is_positive() == positive)
                                .map(|(id, w)| json!([id, (w.abs() / &total).to_string()]))
                                .collect()
                        };
                        collision = Some(json!({"left":mixture(true),"right":mixture(false),
                            "observation":label,"delta":(dot(&v,&row)/total).to_string()}));
                    }
                }
                if span.extend(row.clone()) {
                    origins.push(Some(label.clone()));
                }
                observations.push(label);
                target.push(row);
            }
        }
        if before == 0 {
            before = span.rows.len() - 1;
        }
    }
    let decoder = target
        .iter()
        .map(|r| span.coordinates(r).ok_or("missing direction"))
        .collect::<std::result::Result<Vec<_>, _>>()?;
    if !target
        .iter()
        .zip(&decoder)
        .all(|(r, k)| reconstruct(k, &span.rows, r))
    {
        return Err("decoder failed multiplication check".into());
    }
    Ok(
        json!({"domain":"shared choice","status":"verified","authority":"none","realization":"exact decoder over the supplied function order","scope":"normalized mixtures of finite deterministic endofunctions, one draw reused",
        "fallback":"evaluate the consumer on each function before averaging",
        "grammar":"extend the constant and one-call indicators by consumer output indicators, output zero by normalization",
        "functionBudget":limit,"functions":functions,"calls":uses,"singleDimensions":before,"dimensions":span.rows.len()-1,
        "newCoordinates":span.rows[before+1..].iter().map(|r|strings(r)).collect::<Vec<_>>(),
        "basis":matrix(&span.rows),"origins":origins,"minor":span.minor(),"decoder":matrix(&decoder),
        "observations":observations,"collision":collision}),
    )
}
