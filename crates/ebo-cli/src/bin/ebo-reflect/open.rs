//! Exact interpolation certificate over Z. Every coordinate must have more
//! distinct grid values than its degree in the difference polynomial.
use super::{
    produce, read,
    resolve::{self, Row},
};
use ebo_modules::content_id;
use ebo_runtime::program::Value;
use serde::{Deserialize, Serialize};
use serde_json::json;

type Result<T> = std::result::Result<T, String>;
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Certificate {
    source: String,
    left: String,
    right: String,
    proof: Grid,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Grid {
    degrees: Vec<i64>,
    evaluations: Vec<Sample>,
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Sample {
    point: Vec<i64>,
    lhs: i64,
    rhs: i64,
}

fn replay(rows: &[Row], point: &[i64], axis: Option<usize>) -> Result<i64> {
    let mut v: Vec<i64> = vec![];
    for n in rows {
        let x = || v[n.left];
        let y = || v[n.right];
        let k = n.number as usize;
        let value = match (n.op, axis) {
            ("input", Some(j)) => i64::from(k == j),
            ("input", None) => point[k],
            ("literal", Some(_)) => 0,
            ("literal", None) => n.number,
            ("add", Some(_)) => x().max(y()),
            ("add", None) | ("mul", Some(_)) => {
                x().checked_add(y()).ok_or("integer budget exceeded")?
            }
            ("mul", None) => x().checked_mul(y()).ok_or("integer budget exceeded")?,
            ("parameter" | "reference" | "inline", _) => x(),
            _ => return Err("unsupported open operation".into()),
        };
        v.push(value)
    }
    v.pop().ok_or("missing output".into())
}

/// Accept the grid and give its size, or say what is wrong with it. The Lean
/// model of this function is `check` in `lean/Ebo/Polynomial.lean`.
fn accept(a: &[Row], b: &[Row], count: usize, g: &Grid) -> Result<usize> {
    let mut size = 1;
    for (axis, &d) in g.degrees.iter().enumerate() {
        if !(0..=32).contains(&d)
            || d != replay(a, &[], Some(axis))?.max(replay(b, &[], Some(axis))?)
        {
            return Err("invalid degree bound".into());
        }
        size *= d as usize + 1;
        if size > 256 {
            return Err("grid budget exceeded".into());
        }
    }
    if g.evaluations.len() != size {
        return Err("incomplete grid".into());
    }
    for (mut i, s) in g.evaluations.iter().enumerate() {
        if s.point.len() != count {
            return Err("wrong point dimension".into());
        }
        for (&x, &d) in s.point.iter().zip(&g.degrees) {
            let width = d as usize + 1;
            if x != (i % width) as i64 {
                return Err("missing or duplicate grid point".into());
            }
            i /= width;
        }
        if s.lhs != replay(a, &s.point, None)? || s.rhs != replay(b, &s.point, None)? {
            return Err("incorrect evaluation".into());
        }
        if s.lhs != s.rhs {
            return Err(format!(
                "counterexample {:?}: {} != {}",
                s.point, s.lhs, s.rhs
            ));
        }
    }
    Ok(size)
}

/// The question that `accept` answered, as words for the Lean model.
fn export(a: &[Row], b: &[Row], g: &Grid, accepted: bool) -> String {
    use std::fmt::Write;
    let mut out = String::from("identity certificate\n");
    for rows in [a, b] {
        let _ = write!(out, "{}", rows.len());
        for n in rows {
            let _ = match n.op {
                "input" | "literal" => write!(out, " {} {}", n.op, n.number),
                "add" | "mul" => write!(out, " {} {} {}", n.op, n.left, n.right),
                _ => write!(out, " copy {}", n.left),
            };
        }
        out.push('\n');
    }
    let list = |out: &mut String, items: &[i64]| {
        let _ = write!(out, "{}", items.len());
        for n in items {
            let _ = write!(out, " {n}");
        }
    };
    list(&mut out, &g.degrees);
    let _ = write!(out, "\n{}", g.evaluations.len());
    for s in &g.evaluations {
        out.push(' ');
        list(&mut out, &s.point);
        let _ = write!(out, " {} {}", s.lhs, s.rhs);
    }
    out.push_str(if accepted {
        "\naccepted\n"
    } else {
        "\nrejected\n"
    });
    out
}

pub(super) fn run(
    src: &str,
    left: &str,
    right: &str,
    file: Option<&str>,
    lean: bool,
) -> Result<()> {
    let a = resolve::build(src, left, true)?;
    let b = resolve::build(src, right, true)?;
    let arity = |rs: &[Row]| rs.iter().take_while(|n| n.op == "input").count();
    let count = arity(&a);
    if count != arity(&b) {
        return Err("function arity mismatch".into());
    }
    let cert = if let Some(path) = file {
        serde_json::from_str::<Certificate>(&read(path, 1 << 20)?).map_err(|e| e.to_string())?
    } else {
        let result = produce(
            "proveOpen",
            vec![
                resolve::graph(src, left, &a),
                resolve::graph(src, right, &b),
                Value::Integer(count as i64),
            ],
        )?;
        Certificate {
            source: content_id(src.as_bytes()),
            left: left.into(),
            right: right.into(),
            proof: serde_json::from_str(&result).map_err(|e| e.to_string())?,
        }
    };
    let g = &cert.proof;
    if cert.source != content_id(src.as_bytes())
        || cert.left != left
        || cert.right != right
        || g.degrees.len() != count
    {
        return Err("open certificate context mismatch".into());
    }
    let size = accept(&a, &b, count, g);
    if lean {
        print!("{}", export(&a, &b, g, size.is_ok()));
        return size.map(drop);
    }
    let size = size?;
    if file.is_some() {
        println!(
            "{}",
            json!({"verified":true,"domain":"integer polynomials","left":left,"right":right,"degrees":g.degrees,"points":size})
        );
    } else {
        println!("{}", json!(cert))
    }
    Ok(())
}
