use crate::app::{Result, call, link};
use ebo_syntax::{Kind, Node};
use serde_json::{Value, json};
use std::{collections::HashMap, time::Instant};

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Op {
    Arg(usize),
    Const(i64),
    Binary(char, usize, usize),
}
#[derive(Default)]
struct Plan {
    code: Vec<Op>,
    seen: HashMap<Op, usize>,
    shared: usize,
    folds: usize,
}
fn calc(op: char, a: i64, b: i64) -> Option<i64> {
    match op {
        '+' => a.checked_add(b),
        '-' => a.checked_sub(b),
        '*' => a.checked_mul(b),
        _ => None,
    }
}
impl Plan {
    fn lower(&mut self, n: Node, names: &[String]) -> Option<usize> {
        let op = match n.kind() {
            Kind::Group => return self.lower(n.first_child()?, names),
            Kind::Literal => Op::Const(n.text().to_string().parse().ok()?),
            Kind::Reference => Op::Arg(names.iter().position(|s| *s == n.text().to_string())?),
            Kind::Binary => {
                let sign = n
                    .children_with_tokens()
                    .filter_map(|e| e.into_token())
                    .find(|t| !matches!(t.kind(), Kind::Space | Kind::Comment))?;
                let op = match sign.text() {
                    "+" => '+',
                    "-" => '-',
                    "*" => '*',
                    _ => return None,
                };
                let a = self.lower(n.first_child()?, names)?;
                let b = self.lower(n.last_child()?, names)?;
                match (self.code[a], self.code[b]) {
                    (Op::Const(x), Op::Const(y)) => {
                        self.folds += 1;
                        Op::Const(calc(op, x, y)?)
                    }
                    _ => Op::Binary(op, a, b),
                }
            }
            _ => return None,
        };
        if let Some(&id) = self.seen.get(&op) {
            self.shared += 1;
            return Some(id);
        }
        let i = self.code.len();
        self.code.push(op);
        self.seen.insert(op, i);
        Some(i)
    }
    fn execute(&self, args: &[Value], out: usize, registers: &mut Vec<i64>) -> Result<i64> {
        registers.clear();
        for op in &self.code {
            registers.push(match *op {
                Op::Arg(i) => args
                    .get(i)
                    .and_then(Value::as_i64)
                    .ok_or("expected integer argument")?,
                Op::Const(x) => x,
                Op::Binary(op, a, b) => {
                    calc(op, registers[a], registers[b]).ok_or("register arithmetic overflow")?
                }
            })
        }
        Ok(registers[out])
    }
}
pub fn run(args: Vec<String>) -> Result<bool> {
    let [path, name, data] = args.as_slice() else {
        return Err(crate::USAGE.into());
    };
    let p = link(path)?;
    let rows: Vec<Vec<Value>> = serde_json::from_str(data).map_err(|e| e.to_string())?;
    let mut plan = Plan::default();
    let out = p.module(0).locals.get(name).and_then(|&id| {
        let b = p.binding(id);
        let names = b
            .parameters()
            .iter()
            .map(|t| t.text().to_string())
            .collect::<Vec<_>>();
        if rows
            .iter()
            .all(|r| r.len() == names.len() && r.iter().all(Value::is_i64))
        {
            plan.lower(b.body()?, &names)
        } else {
            None
        }
    });
    let mut values = vec![];
    let mut ns = 0;
    let mut regs = Vec::with_capacity(plan.code.len());
    for row in rows {
        let reference = call(&p, name, row.clone())?;
        if let Some(id) = out {
            let start = Instant::now();
            let actual = plan.execute(&row, id, &mut regs)?;
            ns += start.elapsed().as_nanos();
            if reference != actual {
                return Err("register result differs from evaluator".into());
            }
        }
        values.push(reference)
    }
    let report = if out.is_some() {
        json!({"backend":"register","executionNs":ns,"shared":plan.shared,"folded":plan.folds,"instructions":plan.code.iter().map(|op|format!("{op:?}")).collect::<Vec<_>>(),"values":values})
    } else {
        json!({"backend":"reference","values":values})
    };
    println!("{report}");
    Ok(true)
}

pub fn vm(args: Vec<String>) -> Result<bool> {
    let [file, f, input, flags @ ..] = args.as_slice() else {
        return Err(crate::USAGE.into());
    };
    if !flags.is_empty() && flags != ["--trace"] && flags != ["--jit"] {
        return Err("expected --trace or --jit".into());
    }
    let p = link(file)?;
    let args: Vec<Value> = serde_json::from_str(input).map_err(|e| e.to_string())?;
    let expected = call(&p, f, args.clone())?;
    if flags == ["--jit"] {
        let mut vm = ebo_runtime::program::vm::Prepared::new(&p);
        vm.enable_jit();
        let args = args.into_iter().map(crate::app::decode);
        let (v, _) = vm
            .call(f, args.collect::<Result<_>>()?)
            .map_err(|e| e.to_string())?;
        let value = crate::app::encode(v)?;
        if value != expected {
            return Err("machine code and evaluator disagree".into());
        }
        println!("{}", json!({"value":value,"jit":vm.jit_report()}));
        return Ok(true);
    }
    let (v, mut stats) = ebo_runtime::program::vm::execute(
        &p,
        f,
        args.into_iter()
            .map(crate::app::decode)
            .collect::<Result<_>>()?,
        !flags.is_empty(),
    )
    .map_err(|e| e.to_string())?;
    let value = crate::app::encode(v)?;
    if value != expected {
        return Err("VM and evaluator disagree".into());
    }
    stats["value"] = value;
    println!("{stats}");
    Ok(true)
}
