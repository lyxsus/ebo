//! Specialize the linked, first-order tensor subset once per checkpoint.
//! Calls inline by slot, so a parameter used twice still shares its computation.
use super::{Result, err};
use ebo_modules::Program;
use ebo_syntax::{Kind, Node};
use serde_json::{Value as Json, json};
use std::collections::HashMap;

#[derive(Clone)]
enum Expr {
    Text(String),
    Number(Json),
    Slot(usize),
}

type Env = HashMap<String, Expr>;

struct Definition {
    args: Vec<String>,
    body: Node,
}

struct Compiler<'a> {
    config: &'a Json,
    definitions: HashMap<String, Definition>,
    globals: Env,
    code: Vec<Json>,
    budget: usize,
}

pub(super) fn graph(program: &Program, config: &Json) -> Result<Json> {
    let mut c = Compiler {
        config,
        definitions: HashMap::new(),
        globals: Env::new(),
        code: vec![],
        budget: 100_000,
    };
    for node in program.module(0).root.children() {
        if node.kind() != Kind::Definition {
            return Err(format!("MLX expected definition: {node}"));
        }
        let name = node.first_token().ok_or("missing name")?.text().to_string();
        let mut args = vec![];
        if let Some(params) = node.children().find(|n| n.kind() == Kind::Parameters) {
            for p in params.children() {
                if p.kind() != Kind::Parameter || p.children().next().is_some() {
                    return Err(format!("unsupported MLX parameter {p}"));
                }
                let arg = p.text().to_string();
                if args.contains(&arg) || matches!(arg.as_str(), "config" | "weights") {
                    return Err(format!("ambiguous MLX parameter {arg}"));
                }
                args.push(arg);
            }
        }
        let body = node.last_child().ok_or("missing body")?;
        if c.definitions
            .insert(name.clone(), Definition { args, body })
            .is_some()
        {
            return Err(format!("duplicate MLX definition {name}"));
        }
    }
    for name in ["tokens", "position", "config", "weights"] {
        if c.definitions.contains_key(name) {
            return Err(format!("MLX input {name} is shadowed"));
        }
    }
    for name in ["tokens", "position"] {
        let slot = c.emit(name, &[], Json::Null);
        c.globals.insert(name.into(), slot);
    }
    let logits = c.call("logits", vec![], 0)?;
    let output = c.slot(logits)?;
    Ok(json!({"code":c.code,"output":output}))
}

impl Compiler<'_> {
    fn emit(&mut self, op: &str, args: &[usize], data: Json) -> Expr {
        let id = self.code.len();
        self.code.push(json!([op, args, data]));
        Expr::Slot(id)
    }
    fn slot(&mut self, x: Expr) -> Result<usize> {
        match x {
            Expr::Slot(i) => Ok(i),
            Expr::Number(n) => {
                let i = self.code.len();
                self.emit("number", &[], n);
                Ok(i)
            }
            Expr::Text(_) => Err("MLX expected a numeric expression".into()),
        }
    }
    fn lookup(&mut self, base: &str, key: &str) -> Result<Expr> {
        match base {
            "weights" => Ok(self.emit("weight", &[], json!(key))),
            "config" if self.config[key].is_number() => Ok(Expr::Number(self.config[key].clone())),
            _ => Err(format!("unsupported or missing MLX lookup {base}::{key}")),
        }
    }
    fn call(&mut self, name: &str, args: Vec<Expr>, depth: usize) -> Result<Expr> {
        if let Some(d) = self.definitions.get(name) {
            if d.args.len() != args.len() {
                return Err(format!("MLX arity mismatch for {name}"));
            }
            let global = args.is_empty();
            if global && let Some(x) = self.globals.get(name) {
                return Ok(x.clone());
            }
            let env = d.args.iter().cloned().zip(args).collect();
            let x = self.expr(&d.body.clone(), &env, depth + 1)?;
            if global {
                self.globals.insert(name.into(), x.clone());
            }
            return Ok(x);
        }
        if name == "format" {
            let mut text = String::new();
            for arg in args {
                match arg {
                    Expr::Text(s) => text.push_str(&s),
                    Expr::Number(n) if n.is_i64() => text.push_str(&n.to_string()),
                    _ => return Err("MLX weight names require static strings or integers".into()),
                }
                if text.len() > 4096 {
                    return Err("MLX key too long".into());
                }
            }
            return Ok(Expr::Text(text));
        }
        if matches!(name, "shape" | "index" | "neg") {
            return Err(format!("unsupported MLX call {name}"));
        }
        self.operation(name, args)
    }

    fn operation(&mut self, name: &str, args: Vec<Expr>) -> Result<Expr> {
        if name == "quantizedWeight" && !matches!(args.get(3),Some(Expr::Number(n)) if n==64) {
            return Err("MLX affine 4-bit weights require a static groupSize of 64".into());
        }
        let arity = match name {
            "count" | "toFloat32" | "meanLast" | "rsqrt" | "sqrt" | "sin" | "cos" | "silu"
            | "geluNew" | "softmax" | "causalMask" | "neg" | "exp" | "tanh" | "sigmoid" => 1,
            "+" | "-" | "*" | "/" | "@" | "^" | "index" | "gather" | "reshape" | "chunk"
            | "concatLast" | "linear" => 2,
            "addmm" | "transpose" | "repeatAxis" => 3,
            "layerNorm" | "cachedAttention" | "quantizedWeight" => 4,
            "shape" => args.len(),
            "arange" if matches!(args.len(), 1 | 3) => args.len(),
            _ => return Err(format!("unsupported MLX operation or reference {name}")),
        };
        if arity != args.len() {
            return Err(format!("MLX arity mismatch for {name}"));
        }
        let slots = args
            .into_iter()
            .map(|v| self.slot(v))
            .collect::<Result<Vec<_>>>()?;
        Ok(self.emit(name, &slots, Json::Null))
    }
    fn expr(&mut self, node: &Node, env: &Env, depth: usize) -> Result<Expr> {
        if depth > 128 || self.budget == 0 {
            return Err("MLX graph too deep, recursive or too large".into());
        }
        self.budget -= 1;
        let mut nodes: Vec<_> = node.children().collect();
        let text = || node.text().to_string();
        let op = match node.kind() {
            Kind::Literal => {
                return match serde_json::from_str(&text()).map_err(err)? {
                    Json::String(s) => Ok(Expr::Text(s)),
                    n @ Json::Number(_) => Ok(Expr::Number(n)),
                    _ => Err(format!("unsupported MLX literal {node}")),
                };
            }
            Kind::Reference => {
                let name = text();
                if let Some(x) = env.get(&name).or_else(|| self.globals.get(&name)) {
                    return Ok(x.clone());
                }
                if let Some((base, key)) = name.split_once("::") {
                    return self.lookup(base, key);
                }
                return self.call(&name, vec![], depth);
            }
            Kind::Lookup if nodes.len() == 1 => {
                let Expr::Text(key) = self.expr(&nodes[0], env, depth + 1)? else {
                    return Err("MLX requires a static lookup key".into());
                };
                return self.lookup(
                    node.first_token().ok_or("missing lookup base")?.text(),
                    &key,
                );
            }
            Kind::Group if nodes.len() == 1 => return self.expr(&nodes[0], env, depth + 1),
            Kind::List => "shape".into(),
            Kind::Index => "index".into(),
            Kind::Unary if text().starts_with('-') => "neg".into(),
            Kind::Binary => node
                .children_with_tokens()
                .filter_map(|e| e.into_token())
                .find(|t| !matches!(t.kind(), Kind::Space | Kind::Comment))
                .ok_or("missing operator")?
                .text()
                .to_owned(),
            Kind::Call if nodes.first().is_some_and(|n| n.kind() == Kind::Reference) => {
                let name = nodes.remove(0).text().to_string();
                if env.contains_key(&name) {
                    return Err(format!("unsupported dynamic MLX call {name}"));
                }
                if name == "quantizedWeight" && !self.definitions.contains_key(&name) {
                    if nodes.len() != 4
                        || nodes[..2].iter().any(|n| n.kind() == Kind::NamedArgument)
                    {
                        return Err("MLX requires quantizedWeight(codes, scales, offsets: ..., groupSize: 64)".into());
                    }
                    let mut named = HashMap::new();
                    for n in nodes.drain(2..) {
                        if n.kind() != Kind::NamedArgument {
                            return Err("expected named offsets and groupSize".into());
                        }
                        named.insert(
                            n.first_token()
                                .ok_or("missing argument name")?
                                .text()
                                .to_owned(),
                            n.first_child().ok_or("missing argument value")?,
                        );
                    }
                    for key in ["offsets", "groupSize"] {
                        nodes.push(
                            named
                                .remove(key)
                                .ok_or_else(|| format!("missing quantizedWeight {key}"))?,
                        );
                    }
                }
                if name == "iterate"
                    && !self.definitions.contains_key(&name)
                    && nodes.len() == 3
                    && nodes[2].kind() == Kind::Reference
                {
                    let mut state = self.expr(&nodes[0], env, depth + 1)?;
                    let Expr::Number(count) = self.expr(&nodes[1], env, depth + 1)? else {
                        return Err("MLX iterate requires a static count".into());
                    };
                    let count = count
                        .as_u64()
                        .filter(|n| *n <= 4096)
                        .ok_or("invalid MLX iteration count")?;
                    let step = nodes[2].text().to_string();
                    if env.contains_key(&step) || !self.definitions.contains_key(&step) {
                        return Err("expected local MLX step function".into());
                    }
                    for i in 0..count {
                        state = self.call(&step, vec![state, Expr::Number(json!(i))], depth + 1)?;
                    }
                    return Ok(state);
                }
                name
            }
            _ => return Err(format!("unsupported MLX expression {node}")),
        };
        let args = nodes
            .iter()
            .map(|n| self.expr(n, env, depth + 1))
            .collect::<Result<Vec<_>>>()?;
        if node.kind() == Kind::Call {
            self.call(&op, args, depth)
        } else {
            self.operation(&op, args)
        }
    }
}
