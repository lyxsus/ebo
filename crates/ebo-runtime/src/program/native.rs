//! Lower one pure numeric function to Rust source that takes its inputs when
//! it runs. The virtual machine stays the reference. A construct whose meaning
//! could differ in machine code is refused here with a reason.
//!
//! Exact arithmetic on constants happens now, in the exact kernel. Values that
//! depend on an input are Float64, Bool, or an integer kept in 128 bits.
use super::{Value, expr::infix, tensor::cast, vm::Prepared};
use crate::{
    exact::{Atom, Expr, Op, binary, parse_number},
    tensor::{Float, Precision},
};
use ebo_modules::{BindingId, KindOfBinding, ModuleId, Problem, Program, Target, standard::Native};
use ebo_syntax::{Kind, Node};
use std::{
    collections::{BTreeMap, HashMap},
    fmt::Write,
};

type Result<T> = std::result::Result<T, Problem>;

/// Syntax nodes lowered for one function, counting each specialization.
const MAX_NODES: usize = 16_384;
/// Nested expressions and calls. The generated source nests as deeply.
const MAX_DEPTH: usize = 128;
/// The message of the one failure that the virtual machine does not share.
pub const RANGE: &str = "integer needs more than 128 bits. Use the virtual machine";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Type {
    Float64,
    Int,
    Bool,
}
impl Type {
    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "Float64" => Self::Float64,
            "Int" => Self::Int,
            "Bool" => Self::Bool,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Float64 => "Float64",
            Self::Int => "Int",
            Self::Bool => "Bool",
        }
    }
    fn rust(self) -> &'static str {
        match self {
            Self::Float64 => "f64",
            Self::Int => "i128",
            Self::Bool => "bool",
        }
    }
}

/// One argument of the compiled function.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Input {
    Float64(f64),
    Int(i64),
    Bool(bool),
}
impl Input {
    fn value(self) -> std::result::Result<Value, String> {
        Ok(match self {
            Self::Float64(x) => {
                Value::Float(Float::new(Precision::Float64, x).map_err(|e| e.message)?)
            }
            Self::Int(n) => Value::Integer(n),
            Self::Bool(b) => Value::Bool(b),
        })
    }
}
/// The text that the compiled program reads back as the same value.
impl std::fmt::Display for Input {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Float64(x) => write!(f, "{x:?}"),
            Self::Int(n) => write!(f, "{n}"),
            Self::Bool(b) => write!(f, "{b}"),
        }
    }
}

pub struct Function {
    pub name: String,
    pub parameters: Vec<(String, Type)>,
    pub result: Type,
    /// A complete Rust program.
    pub source: String,
    /// Numbers written in the function. Its branches usually turn on them.
    pub constants: Vec<f64>,
}

/// What the virtual machine answers, as the compiled program prints it.
pub fn reference(
    vm: &mut Prepared<'_>,
    name: &str,
    row: &[Input],
) -> std::result::Result<String, String> {
    let values = row
        .iter()
        .map(|x| x.value())
        .collect::<std::result::Result<_, _>>()?;
    match vm.call(name, values) {
        Ok((Value::Float(x), _)) => Ok(format!("{:?}", x.value())),
        Ok((Value::Integer(n), _)) => Ok(n.to_string()),
        Ok((Value::Bool(b), _)) => Ok(b.to_string()),
        Ok((Value::Exact(Atom::Num(n)), _)) => Ok(n.to_string()),
        Ok((other, _)) => Err(format!("unexpected {} result", other.kind())),
        Err(e) => Err(format!("{} [{}] {}", e.site, e.code, e.message)),
    }
}

/// A lowered expression.
#[derive(Clone)]
enum Code {
    /// Known now. It keeps its exact value until an operation rounds it.
    Exact(Atom),
    /// A Rust expression. It may leave the enclosing function with `?`.
    Run(Type, String),
    /// Arms of different kinds. Only an operation that converts its operands
    /// to Float64 can use one, because that converts whichever arm ran.
    Either(String, Box<Code>, Box<Code>),
}

/// Names visible at one level: a function body or a block inside it.
struct Frame {
    module: ModuleId,
    names: HashMap<String, Code>,
    /// Block definitions, each after the ones it needs.
    lets: Vec<String>,
    open: Vec<String>,
}

#[derive(Clone, PartialEq, Eq, Hash)]
enum Argument {
    Known(Atom),
    Input(Type),
}

struct Lowering<'a> {
    program: &'a Program,
    frames: Vec<Frame>,
    functions: HashMap<(BindingId, Vec<Argument>), (Type, String)>,
    globals: HashMap<BindingId, Code>,
    active: Vec<BindingId>,
    items: String,
    constants: Vec<f64>,
    next: usize,
    nodes: usize,
    depth: usize,
}

const PRELUDE: &str = include_str!("native_prelude.rs");

pub fn lower(program: &Program, name: &str) -> Result<Function> {
    let entry = program.module(0);
    let fail = |node: &Node, message: String| program.error(0, node, "C001", message);
    let Some(&id) = entry.locals.get(name) else {
        return Err(fail(&entry.root, format!("no function named {name}")));
    };
    let b = program.binding(id);
    if b.kind != KindOfBinding::Function {
        return Err(fail(&b.statement, format!("{name} is not a function")));
    }
    let mut lowering = Lowering {
        program,
        frames: vec![],
        functions: HashMap::new(),
        globals: HashMap::new(),
        active: vec![],
        items: String::new(),
        constants: vec![],
        next: 0,
        nodes: 0,
        depth: 0,
    };
    let mut parameters = vec![];
    for p in lowering.parameters(id)? {
        let label = p.first_token().unwrap().text().to_owned();
        let ty = lowering
            .annotation(0, p.first_child().as_ref())?
            .ok_or_else(|| {
                fail(
                    &p,
                    format!("{label} needs a Float64, Int or Bool annotation"),
                )
            })?;
        parameters.push((label, ty));
    }
    let arguments = parameters
        .iter()
        .map(|(_, t)| Argument::Input(*t))
        .collect();
    let (result, target) = lowering.function(id, arguments, &b.statement)?;

    let mut source = format!("{PRELUDE}\n{}\nconst USAGE: &str = ", lowering.items);
    let usage = parameters
        .iter()
        .map(|(n, t)| format!("{n}:{}", t.name()))
        .collect::<Vec<_>>();
    writeln!(
        source,
        "{:?};\nconst ARITY: usize = {};",
        format!(
            "{name} takes {}",
            if usage.is_empty() {
                "no arguments".into()
            } else {
                usage.join(" ")
            }
        ),
        parameters.len()
    )
    .unwrap();
    source.push_str("fn row(args: &[&str]) -> Result<String, String> {\n");
    for (i, (label, ty)) in parameters.iter().enumerate() {
        let read = ty.name().to_lowercase();
        writeln!(source, "    let a{i} = read_{read}({label:?}, args[{i}])?;").unwrap();
    }
    let args = (0..parameters.len())
        .map(|i| format!("a{i}"))
        .collect::<Vec<_>>()
        .join(", ");
    writeln!(
        source,
        "    {target}({args}).map(|v| format!(\"{{v:?}}\")).map_err(|e| e.to_string())\n}}"
    )
    .unwrap();
    lowering.constants.sort_by(f64::total_cmp);
    lowering
        .constants
        .dedup_by(|a, b| a.to_bits() == b.to_bits());
    Ok(Function {
        name: name.into(),
        parameters,
        result,
        source,
        constants: lowering.constants,
    })
}

fn float(x: f64) -> String {
    format!("({x:?}f64)")
}

impl Lowering<'_> {
    fn module(&self) -> ModuleId {
        self.frames.last().map_or(0, |f| f.module)
    }
    fn refuse<T>(&self, node: &Node, message: impl Into<String>) -> Result<T> {
        Err(self.program.error(
            self.module(),
            node,
            "C001",
            format!("cannot compile natively: {}", message.into()),
        ))
    }
    /// The place of a run-time failure, written like the evaluator's.
    fn site(&self, node: &Node) -> String {
        let m = self.program.module(self.module());
        format!("{:?}", m.source.site(node.text_range()))
    }
    fn fresh(&mut self, prefix: &str) -> String {
        self.next += 1;
        format!("{prefix}{}", self.next)
    }

    /// The parameters of a function that takes one group of them.
    fn parameters(&self, id: BindingId) -> Result<Vec<Node>> {
        let b = self.program.binding(id);
        let mut groups = b
            .statement
            .children()
            .filter(|n| n.kind() == Kind::Parameters);
        let first = groups.next().expect("a function has parameters");
        if let Some(extra) = groups.next() {
            return self.refuse(&extra, "a function with several groups of parameters");
        }
        Ok(first.children().collect())
    }

    fn annotation(&self, module: ModuleId, node: Option<&Node>) -> Result<Option<Type>> {
        let Some(mut ty) = node.and_then(|n| n.first_child()) else {
            return Ok(None);
        };
        while ty.kind() == Kind::Group {
            ty = ty.first_child().unwrap();
        }
        match self
            .program
            .native(module, &ty)
            .as_deref()
            .and_then(Type::named)
        {
            Some(t) => Ok(Some(t)),
            None => Err(self.program.error(
                module,
                &ty,
                "C001",
                format!(
                    "cannot compile natively: type {}. Use Float64, Int or Bool",
                    ty.text()
                ),
            )),
        }
    }

    /// Emit one function for these arguments, or reuse it.
    fn function(
        &mut self,
        id: BindingId,
        args: Vec<Argument>,
        call: &Node,
    ) -> Result<(Type, String)> {
        let key = (id, args);
        if let Some(done) = self.functions.get(&key) {
            return Ok(done.clone());
        }
        let program = self.program;
        let b = program.binding(id);
        if self.active.contains(&id) {
            return self.refuse(call, format!("recursive function {}", b.name.text()));
        }
        let label = self.fresh("f");
        let mut names = HashMap::new();
        let mut signature = vec![];
        for (i, (param, arg)) in self.parameters(id)?.iter().zip(&key.1).enumerate() {
            let code = match arg {
                Argument::Known(atom) => Code::Exact(atom.clone()),
                Argument::Input(ty) => {
                    signature.push(format!("p{i}: {}", ty.rust()));
                    Code::Run(*ty, format!("p{i}"))
                }
            };
            names.insert(param.first_token().unwrap().text().to_owned(), code);
        }
        let frame = Frame {
            module: b.owner,
            names,
            lets: vec![],
            open: vec![],
        };
        let outer = std::mem::replace(&mut self.frames, vec![frame]);
        self.active.push(id);
        let body = b.body().unwrap();
        let code = self.expression(&body)?;
        let (ty, code) = self.settle(&body, code)?;
        if let Some(want) = self.annotation(b.owner, b.annotation().as_ref())?
            && want != ty
        {
            return self.refuse(
                &body,
                format!(
                    "{} returns {}, not {}",
                    b.name.text(),
                    ty.name(),
                    want.name()
                ),
            );
        }
        self.active.pop();
        self.frames = outer;
        writeln!(
            self.items,
            "/// {}\nfn {label}({}) -> R<{}> {{\n    Ok({code})\n}}",
            b.name.text(),
            signature.join(", "),
            ty.rust()
        )
        .unwrap();
        self.functions.insert(key, (ty, label.clone()));
        Ok((ty, label))
    }

    /// Give a value one machine type.
    fn settle(&self, node: &Node, code: Code) -> Result<(Type, String)> {
        match code {
            Code::Run(ty, code) => Ok((ty, code)),
            Code::Exact(Atom::Bool(b)) => Ok((Type::Bool, b.to_string())),
            Code::Exact(Atom::Num(n)) if n.is_integer() => match i128::try_from(n.numer()) {
                // The most negative value has no literal of its own.
                Ok(n) if n > i128::MIN => Ok((Type::Int, format!("({n}i128)"))),
                _ => self.refuse(node, "an integer outside 128 bits"),
            },
            Code::Exact(a) => self.refuse(
                node,
                format!("an exact {} here. Write Float64({})", a.kind(), node.text()),
            ),
            Code::Either(..) => self.refuse(
                node,
                "branches with different types. Convert each branch with Float64",
            ),
        }
    }

    fn rounded(&mut self, node: &Node, code: Code) -> Result<String> {
        Ok(match code {
            Code::Run(Type::Float64, code) => code,
            Code::Run(Type::Int, code) => format!("({code} as f64)"),
            Code::Run(Type::Bool, _) | Code::Exact(Atom::Bool(_)) => {
                return self.refuse(node, "a Boolean used as a number");
            }
            Code::Exact(a) => match cast(&Value::from_atom(a), Precision::Float64) {
                Ok(x) => {
                    self.constants.push(x.value());
                    float(x.value())
                }
                Err(e) => return self.refuse(node, e.message),
            },
            Code::Either(test, a, b) => {
                let a = self.rounded(node, *a)?;
                let b = self.rounded(node, *b)?;
                format!("(if {test} {{ {a} }} else {{ {b} }})")
            }
        })
    }

    fn boolean(&self, node: &Node, code: Code) -> Result<String> {
        match self.settle(node, code)? {
            (Type::Bool, code) => Ok(code),
            (ty, _) => self.refuse(node, format!("{} used as a condition", ty.name())),
        }
    }

    fn expression(&mut self, node: &Node) -> Result<Code> {
        self.nodes += 1;
        self.depth += 1;
        if self.nodes > MAX_NODES || self.depth > MAX_DEPTH {
            return self.refuse(node, "the function is too large");
        }
        let code = self.lower(node);
        self.depth -= 1;
        code
    }

    fn lower(&mut self, node: &Node) -> Result<Code> {
        let first = node.first_token().unwrap();
        match node.kind() {
            Kind::Group => self.expression(&node.first_child().unwrap()),
            Kind::Literal if first.kind() == Kind::Bool => {
                Ok(Code::Exact(Atom::Bool(first.text() == "true")))
            }
            Kind::Literal if first.kind() == Kind::Number && node.first_child().is_none() => {
                parse_number(first.text())
                    .map(Code::Exact)
                    .or_else(|e| self.refuse(node, e.message))
            }
            Kind::Reference => self.name(node, first.text()),
            Kind::Unary => {
                let operand = node.first_child().unwrap();
                let op = match first.kind() {
                    Kind::Bang => Op::Not,
                    Kind::Minus => Op::Neg,
                    _ => Op::Pos,
                };
                let code = self.expression(&operand)?;
                self.operate(node, &op, vec![(operand, code)])
            }
            Kind::Binary => {
                let a = node.first_child().unwrap();
                let b = node.last_child().unwrap();
                let token = infix(node);
                let Some(op) = binary(token.text()) else {
                    return self.refuse(node, format!("operator {}", token.text()));
                };
                let left = self.expression(&a)?;
                if matches!(op, Op::And | Op::Or | Op::Implies) {
                    return self.gate(&op, (a, left), b);
                }
                let right = self.expression(&b)?;
                self.operate(node, &op, vec![(a, left), (b, right)])
            }
            Kind::Choice => self.choose(&node.children().collect::<Vec<_>>()),
            Kind::Block => self.block(node),
            Kind::Call => self.call(node),
            _ => self.refuse(node, format!("{} is not a scalar expression", node.text())),
        }
    }

    fn name(&mut self, node: &Node, name: &str) -> Result<Code> {
        for level in (0..self.frames.len()).rev() {
            if let Some(code) = self.frames[level].names.get(name) {
                return Ok(code.clone());
            }
            // The lowest frame is the function itself. Its module is resolved
            // below, where imports and aliases can be followed.
            if level > 0 {
                let program = self.program;
                let m = program.module(self.frames[level].module);
                if let Some(&id) = m.locals.get(name) {
                    return self.local(node, level, id);
                }
            }
        }
        match self.program.resolve_expr(self.module(), node)? {
            Target::Declaration(id) if self.program.binding(id).kind == KindOfBinding::Value => {
                self.global(node, id)
            }
            _ => self.refuse(node, format!("{name} is not a number or Boolean")),
        }
    }

    /// A definition inside a block. It runs once, when something needs it.
    fn local(&mut self, node: &Node, level: usize, id: BindingId) -> Result<Code> {
        let program = self.program;
        let b = program.binding(id);
        let name = b.key().to_owned();
        if b.kind != KindOfBinding::Value {
            return self.refuse(node, format!("{name}, which is not a value"));
        }
        if self.frames[level].open.contains(&name) {
            return self.refuse(node, format!("{name} depends on itself"));
        }
        let inner = self.frames.split_off(level + 1);
        self.frames[level].open.push(name.clone());
        let body = b.body().unwrap();
        let mut code = self.expression(&body)?;
        let want = self.annotation(b.owner, b.annotation().as_ref())?;
        if !matches!(code, Code::Exact(_)) || want.is_some() {
            let (ty, text) = self.settle(&body, code.clone())?;
            if want.is_some_and(|w| w != ty) {
                return self.refuse(&body, format!("{name} is {}", ty.name()));
            }
            if !matches!(code, Code::Exact(_)) {
                let label = self.fresh("v");
                self.frames[level].lets.push(format!(
                    "let {label} = Lazy::new(|| -> R<{}> {{ Ok({text}) }});",
                    ty.rust()
                ));
                code = Code::Run(ty, format!("(*{label})?"));
            }
        }
        let frame = &mut self.frames[level];
        frame.open.pop();
        frame.names.insert(name, code.clone());
        self.frames.extend(inner);
        Ok(code)
    }

    /// A definition of a module. It depends on no input.
    fn global(&mut self, node: &Node, id: BindingId) -> Result<Code> {
        if let Some(code) = self.globals.get(&id) {
            return Ok(code.clone());
        }
        let program = self.program;
        let b = program.binding(id);
        let name = b.name.text();
        if program.module(b.owner).parent.is_some() {
            return self.refuse(node, format!("{name}, which belongs to another block"));
        }
        if self.active.contains(&id) {
            return self.refuse(node, format!("{name} depends on itself"));
        }
        let frame = Frame {
            module: b.owner,
            names: HashMap::new(),
            lets: vec![],
            open: vec![],
        };
        let outer = std::mem::replace(&mut self.frames, vec![frame]);
        self.active.push(id);
        let body = b.body().unwrap();
        let mut code = self.expression(&body)?;
        let want = self.annotation(b.owner, b.annotation().as_ref())?;
        if !matches!(code, Code::Exact(_)) || want.is_some() {
            let (ty, text) = self.settle(&body, code.clone())?;
            if want.is_some_and(|w| w != ty) {
                return self.refuse(&body, format!("{name} is {}", ty.name()));
            }
            if !matches!(code, Code::Exact(_)) {
                let label = self.fresh("g");
                writeln!(
                    self.items,
                    "/// {name}\nfn {label}() -> R<{0}> {{\n    static VALUE: Once<R<{0}>> = Once::new();\n    *VALUE.get_or_init(|| Ok({text}))\n}}",
                    ty.rust()
                )
                .unwrap();
                code = Code::Run(ty, format!("{label}()?"));
            }
        }
        self.active.pop();
        self.frames = outer;
        self.globals.insert(id, code.clone());
        Ok(code)
    }

    fn block(&mut self, node: &Node) -> Result<Code> {
        let program = self.program;
        let module = program.module(self.module()).blocks[&node.text_range()];
        let result = program
            .module(module)
            .statements
            .iter()
            .find(|n| n.kind() == Kind::ResultExpr)
            .map(|n| n.first_child().unwrap());
        let Some(result) = result else {
            return self.refuse(node, "a block without a final value");
        };
        self.frames.push(Frame {
            module,
            names: HashMap::new(),
            lets: vec![],
            open: vec![],
        });
        let code = self.expression(&result)?;
        if let Code::Exact(_) = code {
            self.frames.pop();
            return Ok(code);
        }
        let (ty, text) = self.settle(&result, code)?;
        let lets = self.frames.pop().unwrap().lets.join(" ");
        Ok(Code::Run(ty, format!("{{ {lets} {text} }}")))
    }

    /// `&`, `|` and `implies` skip the right side when the left one decides.
    fn gate(&mut self, op: &Op, (a, left): (Node, Code), b: Node) -> Result<Code> {
        let decisive = matches!(op, Op::Or);
        let answer = !matches!(op, Op::And);
        if let Code::Exact(Atom::Bool(known)) = left {
            if known == decisive {
                return Ok(Code::Exact(Atom::Bool(answer)));
            }
            let right = self.expression(&b)?;
            self.boolean(&b, right.clone())?;
            return Ok(right);
        }
        let left = self.boolean(&a, left)?;
        let right = self.expression(&b)?;
        let right = self.boolean(&b, right)?;
        Ok(Code::Run(
            Type::Bool,
            format!("(if {left} == {decisive} {{ {answer} }} else {{ {right} }})"),
        ))
    }

    fn choose(&mut self, parts: &[Node]) -> Result<Code> {
        let [test, yes, no] = parts else {
            return self.refuse(&parts[0], "a choice without three parts");
        };
        let code = self.expression(test)?;
        if let Code::Exact(Atom::Bool(known)) = code {
            return self.expression(if known { yes } else { no });
        }
        let test = self.boolean(test, code)?;
        let a = self.expression(yes)?;
        let b = self.expression(no)?;
        // Keep an exact fraction exact until its use says how to round it.
        let single = |code: &Code| match code {
            Code::Run(ty, _) => Some(*ty),
            Code::Exact(Atom::Bool(_)) => Some(Type::Bool),
            Code::Exact(Atom::Num(n)) if n.is_integer() => Some(Type::Int),
            _ => None,
        };
        match (single(&a), single(&b)) {
            (Some(x), Some(y)) if x == y => {
                let (ty, a) = self.settle(yes, a)?;
                let (_, b) = self.settle(no, b)?;
                Ok(Code::Run(
                    ty,
                    format!("(if {test} {{ {a} }} else {{ {b} }})"),
                ))
            }
            _ => Ok(Code::Either(test, a.into(), b.into())),
        }
    }

    fn call(&mut self, node: &Node) -> Result<Code> {
        let mut parts = node.children();
        let head = parts.next().unwrap();
        let args = parts.collect::<Vec<_>>();
        if head.kind() != Kind::Reference {
            return self.refuse(node, format!("a call to {}", head.text()));
        }
        if let Some(n) = args.iter().find(|n| n.kind() == Kind::Spread) {
            return self.refuse(n, "spread arguments");
        }
        let text = head.first_token().unwrap().text().to_owned();
        let inner = self.frames.iter().enumerate().any(|(level, f)| {
            f.names.contains_key(&text)
                || (level > 0 && self.program.module(f.module).locals.contains_key(&text))
        });
        if inner {
            return self.refuse(
                node,
                format!("a call to {text}, which is defined in this function"),
            );
        }
        match self.program.resolve_expr(self.module(), &head)? {
            Target::Standard(Native::Declaration(name)) => {
                if let Some(n) = args.iter().find(|n| n.kind() == Kind::NamedArgument) {
                    return self.refuse(n, format!("a named argument of {name}"));
                }
                self.builtin(node, &name, &args)
            }
            Target::Declaration(id)
                if self.program.binding(id).kind == KindOfBinding::Function
                    && self
                        .program
                        .module(self.program.binding(id).owner)
                        .parent
                        .is_none() =>
            {
                self.apply(node, id, &args)
            }
            _ => self.refuse(node, format!("a call to {text}")),
        }
    }

    /// Arguments run in parameter order before the body, used or not.
    fn apply(&mut self, node: &Node, id: BindingId, args: &[Node]) -> Result<Code> {
        let b = self.program.binding(id);
        let params = self.parameters(id)?;
        let mut named = BTreeMap::new();
        let mut ordered = vec![];
        for arg in args {
            if arg.kind() == Kind::NamedArgument {
                let label = arg.first_token().unwrap().text().to_owned();
                named.insert(label, arg.first_child().unwrap());
            } else {
                ordered.push(arg.clone());
            }
        }
        for param in params.iter().skip(ordered.len()) {
            ordered.extend(named.remove(param.first_token().unwrap().text()));
        }
        if ordered.len() != params.len() || !named.is_empty() {
            return self.refuse(node, format!("these arguments of {}", b.name.text()));
        }
        let mut key = vec![];
        let mut texts = vec![];
        for (param, arg) in params.iter().zip(&ordered) {
            let want = self.annotation(b.owner, param.first_child().as_ref())?;
            let code = self.expression(arg)?;
            let ty = match code {
                Code::Exact(ref atom) if want.is_none() => {
                    key.push(Argument::Known(atom.clone()));
                    continue;
                }
                code => {
                    let (ty, text) = self.settle(arg, code)?;
                    texts.push(text);
                    ty
                }
            };
            if want.is_some_and(|w| w != ty) {
                return self.refuse(
                    arg,
                    format!(
                        "{} needs {}, not {}",
                        param.first_token().unwrap().text(),
                        want.unwrap().name(),
                        ty.name()
                    ),
                );
            }
            key.push(Argument::Input(ty));
        }
        let (ty, label) = self.function(id, key, node)?;
        Ok(Code::Run(ty, format!("{label}({})?", texts.join(", "))))
    }

    fn builtin(&mut self, node: &Node, name: &str, args: &[Node]) -> Result<Code> {
        if name == "if" && args.len() == 3 {
            return self.choose(args);
        }
        let op = match (name, args.len()) {
            ("Float64", 1) => None,
            ("exp" | "log", 1) => None,
            ("signbit", 1) => Some(Op::Sign),
            ("max", 2) => Some(Op::Max),
            ("min", 2) => Some(Op::Min),
            _ => {
                return self.refuse(
                    node,
                    format!("function {name} with {} arguments", args.len()),
                );
            }
        };
        let codes = args
            .iter()
            .map(|n| Ok((n.clone(), self.expression(n)?)))
            .collect::<Result<Vec<_>>>()?;
        if let Some(op) = op {
            return self.operate(node, &op, codes);
        }
        let (arg, code) = codes.into_iter().next().unwrap();
        let x = self.rounded(&arg, code)?;
        let site = self.site(node);
        Ok(Code::Run(
            Type::Float64,
            match name {
                "exp" | "log" => format!("{name}({x}, {site})?"),
                _ => x,
            },
        ))
    }

    fn operate(&mut self, node: &Node, op: &Op, mut args: Vec<(Node, Code)>) -> Result<Code> {
        if args.iter().all(|(_, c)| matches!(c, Code::Exact(_))) {
            let atoms = args.iter().map(|(_, c)| match c {
                Code::Exact(a) => Expr::constant(a.clone()),
                _ => unreachable!(),
            });
            let folded = Expr::new(op.clone(), atoms.collect(), "").and_then(|e| e.fold());
            return match folded {
                Ok(e) => match e.value() {
                    Some(a @ (Atom::Num(_) | Atom::Decimal(..) | Atom::Bool(_))) => {
                        Ok(Code::Exact(a.clone()))
                    }
                    _ => self.refuse(node, "a constant that is not a real number or Boolean"),
                },
                Err(e) => self.refuse(node, e.message),
            };
        }
        let is = |ty| move |(_, c): &(Node, Code)| matches!(c, Code::Run(t, _) if *t == ty);
        if args.iter().any(is(Type::Float64)) {
            return self.floating(node, op, args);
        }
        if let [(n, code)] = &args[..]
            && *op == Op::Not
        {
            return Ok(Code::Run(
                Type::Bool,
                format!("(!{})", self.boolean(n, code.clone())?),
            ));
        }
        let mut texts = vec![];
        let mut types = vec![];
        let power = match (op, args.last()) {
            (Op::Pow, Some((_, Code::Exact(Atom::Num(n))))) if n.is_integer() => {
                u32::try_from(n.numer()).ok().filter(|n| *n > 0)
            }
            _ => None,
        };
        if *op == Op::Pow {
            if power.is_none() {
                return self.refuse(
                    node,
                    "an integer power whose exponent is not a positive constant. Convert the base with Float64",
                );
            }
            args.truncate(1);
        }
        for (n, code) in args {
            if let Code::Exact(Atom::Num(x)) = &code
                && let Ok(x) = cast(&Value::from_atom(Atom::Num(x.clone())), Precision::Float64)
            {
                self.constants.push(x.value());
            }
            let (ty, text) = self.settle(&n, code)?;
            texts.push(text);
            types.push(ty);
        }
        let compare = match op {
            Op::Eq => "==",
            Op::Ne => "!=",
            Op::Lt => "<",
            Op::Le => "<=",
            Op::Gt => ">",
            Op::Ge => ">=",
            _ => "",
        };
        if types.iter().any(|t| *t != types[0]) {
            return self.refuse(node, "an operation on a number and a Boolean");
        }
        if !compare.is_empty() && (types[0] == Type::Int || matches!(op, Op::Eq | Op::Ne)) {
            let text = format!("({} {compare} {})", texts[0], texts[1]);
            return Ok(Code::Run(Type::Bool, text));
        }
        if types[0] == Type::Bool {
            return self.refuse(node, format!("{} on Booleans", op.label()));
        }
        let site = self.site(node);
        let checked = |call: String| format!("whole({call}, {site})?");
        let text = match op {
            Op::Pos => texts.remove(0),
            Op::Neg => checked(format!("i128::checked_neg({})", texts[0])),
            Op::Add => checked(format!("i128::checked_add({}, {})", texts[0], texts[1])),
            Op::Sub => checked(format!("i128::checked_sub({}, {})", texts[0], texts[1])),
            Op::Mul => checked(format!("i128::checked_mul({}, {})", texts[0], texts[1])),
            Op::Pow => checked(format!(
                "i128::checked_pow({}, {})",
                texts[0],
                power.unwrap()
            )),
            Op::Max => format!("i128::max({}, {})", texts[0], texts[1]),
            Op::Min => format!("i128::min({}, {})", texts[0], texts[1]),
            Op::Div => {
                return self.refuse(
                    node,
                    "integer division, which gives an exact fraction. Convert one side with Float64",
                );
            }
            _ => return self.refuse(node, format!("{} on integers", op.label())),
        };
        Ok(Code::Run(Type::Int, text))
    }

    /// One Float64 operand makes the operation floating. The others round first.
    fn floating(&mut self, node: &Node, op: &Op, args: Vec<(Node, Code)>) -> Result<Code> {
        let mut x = vec![];
        for (n, code) in args {
            x.push(self.rounded(&n, code)?);
        }
        let site = self.site(node);
        let compare = |sign: &str| Ok(Code::Run(Type::Bool, format!("({} {sign} {})", x[0], x[1])));
        let text = match op {
            Op::Pos => x[0].clone(),
            Op::Neg => format!("(-{})", x[0]),
            Op::Sign => {
                return Ok(Code::Run(
                    Type::Bool,
                    format!("f64::is_sign_negative({})", x[0]),
                ));
            }
            Op::Add => format!("finite({} + {}, {site})?", x[0], x[1]),
            Op::Sub => format!("finite({} - {}, {site})?", x[0], x[1]),
            Op::Mul => format!("finite({} * {}, {site})?", x[0], x[1]),
            Op::Div => format!("divide({}, {}, {site})?", x[0], x[1]),
            Op::Pow => format!("power({}, {}, {site})?", x[0], x[1]),
            Op::Max => format!("larger({}, {})", x[0], x[1]),
            Op::Min => format!("smaller({}, {})", x[0], x[1]),
            Op::Eq => return compare("=="),
            Op::Ne => return compare("!="),
            Op::Lt => return compare("<"),
            Op::Le => return compare("<="),
            Op::Gt => return compare(">"),
            Op::Ge => return compare(">="),
            _ => return self.refuse(node, format!("{} on Float64", op.label())),
        };
        Ok(Code::Run(Type::Float64, text))
    }
}
