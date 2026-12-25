//! Lower one pure numeric function to a small typed program that several
//! machine backends share. The virtual machine stays the reference. A construct
//! whose meaning could differ in machine code is refused here with a reason.
//!
//! Exact arithmetic on constants happens now, in the exact kernel. Values that
//! depend on an input are Float32, Float64, Bool or whole numbers. A whole number
//! that outgrows the machine is a failure of the backend, never a wrong answer.
pub mod gpu;
#[cfg(all(feature = "jit", not(target_family = "wasm")))]
pub mod jit;
mod msl;
mod rust;
#[cfg(all(feature = "webgpu", not(target_family = "wasm")))]
pub mod webgpu;
#[cfg(all(not(feature = "webgpu"), not(target_family = "wasm")))]
#[path = "webgpu_unavailable.rs"]
pub mod webgpu;
mod wgsl;

use super::{Value, expr::infix, tensor::cast, vm::Prepared};
use crate::{
    exact::{Atom, Expr, Op, binary, parse_number},
    tensor::{Float, Precision},
};
use ebo_modules::{BindingId, KindOfBinding, ModuleId, Problem, Program, Target, standard::Native};
use ebo_syntax::{Kind, Node};
use std::collections::{BTreeMap, HashMap};

type Result<T> = std::result::Result<T, Problem>;

/// Whether Cranelift checks the code it is given. Its check takes a tenth of
/// the time of an uncached `ebo check`, so only tests ask for it.
#[cfg(all(feature = "jit", not(target_family = "wasm")))]
pub(super) fn verifies() -> &'static str {
    if std::env::var_os("EBO_VERIFY_CODE").is_some() {
        "true"
    } else {
        "false"
    }
}

/// Syntax nodes lowered for one function, counting each specialization.
const MAX_NODES: usize = 16_384;
/// Nested expressions and calls. The generated source nests as deeply.
const MAX_DEPTH: usize = 128;
/// The message of the one failure that the virtual machine does not share.
pub const RANGE: &str = "integer needs more than 128 bits. Use the virtual machine";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Type {
    Float32,
    Float64,
    Int,
    Bool,
}
impl Type {
    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "Float32" => Self::Float32,
            "Float64" => Self::Float64,
            "Int" => Self::Int,
            "Bool" => Self::Bool,
            _ => return None,
        })
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Float32 => "Float32",
            Self::Float64 => "Float64",
            Self::Int => "Int",
            Self::Bool => "Bool",
        }
    }
    fn precision(self) -> Option<Precision> {
        match self {
            Self::Float32 => Some(Precision::Float32),
            Self::Float64 => Some(Precision::Float64),
            _ => None,
        }
    }
}

/// One argument of the compiled function.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Input {
    Float32(f32),
    Float64(f64),
    Int(i64),
    Bool(bool),
}
impl Input {
    pub fn ty(self) -> Type {
        match self {
            Self::Float32(_) => Type::Float32,
            Self::Float64(_) => Type::Float64,
            Self::Int(_) => Type::Int,
            Self::Bool(_) => Type::Bool,
        }
    }
    /// Read a value the way the compiled program does.
    pub fn parse(ty: Type, text: &str) -> Option<Self> {
        Some(match ty {
            Type::Float32 => Self::Float32(text.parse().ok().filter(|x: &f32| x.is_finite())?),
            Type::Float64 => Self::Float64(text.parse().ok().filter(|x: &f64| x.is_finite())?),
            Type::Int => Self::Int(text.parse().ok()?),
            Type::Bool => Self::Bool(text.parse().ok()?),
        })
    }
    fn value(self) -> std::result::Result<Value, String> {
        Ok(match self {
            Self::Float32(x) => {
                Value::Float(Float::new(Precision::Float32, x.into()).map_err(|e| e.message)?)
            }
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
            Self::Float32(x) => write!(f, "{x:?}"),
            Self::Float64(x) => write!(f, "{x:?}"),
            Self::Int(n) => write!(f, "{n}"),
            Self::Bool(b) => write!(f, "{b}"),
        }
    }
}

/// An expression over machine values. Operands run from left to right.
#[derive(Clone, Debug)]
enum Ir {
    /// A constant of a floating type, already rounded to it.
    Float(Type, f64),
    Int(i128),
    Bool(bool),
    Param(usize),
    /// A block definition. Its body runs once, when something first reads it.
    Local(usize),
    /// A module definition that depends on no input. It also runs once.
    Global(usize),
    Call(usize, Vec<Ir>),
    If(Box<[Ir; 3]>),
    Unary(Unary, Box<Ir>, usize),
    Binary(Op, Type, Box<[Ir; 2]>, usize),
}
#[derive(Clone, Copy, Debug, PartialEq)]
enum Unary {
    /// From a whole number or one floating type to another.
    Convert(Type, Type),
    Not,
    Negative(Type),
    Sign(Type),
    Exp(Type),
    Log(Type),
    Minus,
    Power(u32),
}

/// A function or module definition after lowering.
struct Routine {
    name: String,
    parameters: Vec<Type>,
    result: Type,
    /// Each one reads only those before it.
    locals: Vec<(Type, Ir)>,
    body: Ir,
}

/// A lowered function with everything that it calls.
pub struct Function {
    pub name: String,
    pub parameters: Vec<(String, Type)>,
    pub result: Type,
    /// Numbers written in the function. Its branches usually turn on them.
    pub constants: Vec<f64>,
    /// Callees come first.
    routines: Vec<Routine>,
    globals: Vec<Routine>,
    entry: usize,
    /// Places in the source that a failure can name.
    sites: Vec<String>,
}
impl Function {
    /// Whether the evaluator would record nothing while running the body: no
    /// calls to other functions, no module definitions and no annotations.
    pub(super) fn records_nothing(&self, program: &Program, id: BindingId) -> bool {
        self.routines.len() == 1
            && self.globals.is_empty()
            && program
                .binding(id)
                .body()
                .is_some_and(|body| !body.descendants().any(|n| n.kind() == Kind::Annotation))
    }

    /// A complete Rust program that reads the inputs when it runs.
    pub fn rust(&self) -> String {
        rust::emit(self)
    }
    /// A Metal kernel over many rows, or why Metal cannot run the function.
    pub fn metal(&self) -> std::result::Result<String, String> {
        msl::emit(self)
    }
    /// A WebGPU shader over many rows, or why WebGPU cannot run the function.
    pub fn wgsl(&self) -> std::result::Result<String, String> {
        wgsl::emit(self)
    }

    /// What no GPU shader can compute with the virtual machine's results.
    fn gpu_refusal(&self) -> Option<Refusal> {
        fn visit(code: &Ir) -> Option<Refusal> {
            match code {
                Ir::Float(Type::Float64, _) => Some(Refusal::Float64),
                Ir::Int(n) if i64::try_from(*n).is_err() => Some(Refusal::WideConstant),
                Ir::Float(..) | Ir::Int(_) | Ir::Bool(_) | Ir::Param(_) => None,
                Ir::Local(_) | Ir::Global(_) => None,
                Ir::Call(_, args) => args.iter().find_map(visit),
                Ir::If(parts) => parts.iter().find_map(visit),
                Ir::Unary(Unary::Exp(_) | Unary::Log(_), ..) => Some(Refusal::Transcendental),
                Ir::Unary(_, x, _) => visit(x),
                Ir::Binary(Op::Pow, Type::Float32 | Type::Float64, ..) => Some(Refusal::Power),
                Ir::Binary(_, Type::Float64, ..) => Some(Refusal::Float64),
                Ir::Binary(_, _, operands, _) => operands.iter().find_map(visit),
            }
        }
        let routines = || self.routines.iter().chain(&self.globals);
        let mut types = routines().flat_map(|r| {
            r.parameters
                .iter()
                .chain([&r.result])
                .chain(r.locals.iter().map(|(t, _)| t))
        });
        if types.any(|t| *t == Type::Float64) {
            return Some(Refusal::Float64);
        }
        routines()
            .flat_map(|r| r.locals.iter().map(|(_, c)| c).chain([&r.body]))
            .find_map(visit)
    }
}

/// Why a function has no GPU shader.
#[derive(Clone, Copy)]
enum Refusal {
    Float64,
    WideConstant,
    Transcendental,
    Power,
}

/// The machine type written for each parameter of a function of the entry
/// module, where it has one.
pub fn written_types(program: &Program, name: &str) -> Option<Vec<(String, Option<Type>)>> {
    let id = *program.module(0).locals.get(name)?;
    let b = program.binding(id);
    if b.kind != KindOfBinding::Function {
        return None;
    }
    let parameters = b
        .statement
        .children()
        .find(|n| n.kind() == Kind::Parameters)?;
    Some(
        parameters
            .children()
            .map(|p| {
                let ty = p
                    .first_child()
                    .and_then(|a| a.first_child())
                    .and_then(|t| program.native(b.owner, &t).as_deref().and_then(Type::named));
                (p.first_token().unwrap().text().to_owned(), ty)
            })
            .collect(),
    )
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
        Ok((Value::Float(x), _)) => Ok(match x.precision() {
            Precision::Float32 => format!("{:?}", x.value() as f32),
            Precision::Float64 => format!("{:?}", x.value()),
        }),
        Ok((Value::Integer(n), _)) => Ok(n.to_string()),
        Ok((Value::Bool(b), _)) => Ok(b.to_string()),
        Ok((Value::Exact(ref atom), _)) if let Atom::Num(n) = &**atom => Ok(n.to_string()),
        Ok((other, _)) => Err(format!("unexpected {} result", other.kind())),
        Err(e) => Err(format!("{} [{}] {}", e.site, e.code, e.message)),
    }
}

/// A lowered expression.
#[derive(Clone)]
enum Code {
    /// Known now. It keeps its exact value until an operation rounds it.
    Exact(Atom),
    /// Computed when the program runs.
    Run(Type, Ir),
    /// Arms of different kinds. Only an operation that converts its operands
    /// to Float64 can use one, because that converts whichever arm ran.
    Either(Ir, Box<Code>, Box<Code>),
}

/// Names visible at one level: a function body or a block inside it.
struct Frame {
    module: ModuleId,
    names: HashMap<String, Code>,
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
    functions: HashMap<(BindingId, Vec<Argument>), (Type, usize)>,
    globals: HashMap<BindingId, Code>,
    /// The records whose fields run at the start.
    records: Vec<BindingId>,
    active: Vec<BindingId>,
    /// Block definitions of the routine being lowered.
    locals: Vec<(Type, Ir)>,
    routines: Vec<Routine>,
    module_values: Vec<Routine>,
    sites: Vec<String>,
    constants: Vec<f64>,
    nodes: usize,
    depth: usize,
}

/// Lower a function of the entry module by name.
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
    lower_binding(program, id, None)
}

/// `types` gives the argument types of one call. Parameters without an
/// annotation take them, and annotated ones have to agree.
fn lower_binding(program: &Program, id: BindingId, types: Option<&[Type]>) -> Result<Function> {
    let b = program.binding(id);
    if program.module(b.owner).parent.is_some() {
        return Err(program.error(
            b.owner,
            &b.statement,
            "C001",
            "cannot compile natively: a function defined inside a block",
        ));
    }
    let mut lowering = Lowering {
        program,
        frames: vec![],
        functions: HashMap::new(),
        globals: HashMap::new(),
        records: vec![],
        active: vec![],
        locals: vec![],
        routines: vec![],
        module_values: vec![],
        sites: vec![],
        constants: vec![],
        nodes: 0,
        depth: 0,
    };
    let mut parameters = vec![];
    for (i, p) in lowering.parameters(id)?.iter().enumerate() {
        let label = p.first_token().unwrap().text().to_owned();
        let given = types.and_then(|t| t.get(i)).copied();
        let written = lowering.annotation(b.owner, p.first_child().as_ref())?;
        let fail = |message| Err(program.error(b.owner, p, "C001", message));
        let ty = match (written, given) {
            (Some(a), Some(b)) if a != b => {
                return fail(format!("{label} needs {}, not {}", a.name(), b.name()));
            }
            (Some(ty), _) | (None, Some(ty)) => ty,
            (None, None) => {
                return fail(format!(
                    "{label} needs a Float32, Float64, Int or Bool annotation"
                ));
            }
        };
        parameters.push((label, ty));
    }
    let arguments = parameters
        .iter()
        .map(|(_, t)| Argument::Input(*t))
        .collect();
    let (result, entry) = lowering.function(id, arguments, &b.statement)?;
    lowering.constants.sort_by(f64::total_cmp);
    lowering
        .constants
        .dedup_by(|a, b| a.to_bits() == b.to_bits());
    Ok(Function {
        name: b.name.text().into(),
        parameters,
        result,
        constants: lowering.constants,
        routines: lowering.routines,
        globals: lowering.module_values,
        entry,
        sites: lowering.sites,
    })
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
    fn site(&mut self, node: &Node) -> usize {
        let m = self.program.module(self.module());
        let site = m.source.site(node.text_range());
        if self.sites.last() != Some(&site) {
            self.sites.push(site);
        }
        self.sites.len() - 1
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
                    "cannot compile natively: type {}. Use Float32, Float64, Int or Bool",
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
    ) -> Result<(Type, usize)> {
        let key = (id, args);
        if let Some(done) = self.functions.get(&key) {
            return Ok(*done);
        }
        let program = self.program;
        let b = program.binding(id);
        if self.active.contains(&id) {
            return self.refuse(call, format!("recursive function {}", b.name.text()));
        }
        let mut names = HashMap::new();
        let mut signature = vec![];
        for (param, arg) in self.parameters(id)?.iter().zip(&key.1) {
            let code = match arg {
                Argument::Known(atom) => Code::Exact(atom.clone()),
                Argument::Input(ty) => {
                    signature.push(*ty);
                    Code::Run(*ty, Ir::Param(signature.len() - 1))
                }
            };
            names.insert(param.first_token().unwrap().text().to_owned(), code);
        }
        let frame = Frame {
            module: b.owner,
            names,
            open: vec![],
        };
        let outer = std::mem::replace(&mut self.frames, vec![frame]);
        let locals = std::mem::take(&mut self.locals);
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
        let locals = std::mem::replace(&mut self.locals, locals);
        self.routines.push(Routine {
            name: b.name.text().into(),
            parameters: signature,
            result: ty,
            locals,
            body: code,
        });
        let index = self.routines.len() - 1;
        self.functions.insert(key, (ty, index));
        Ok((ty, index))
    }

    /// Give a value one machine type.
    fn settle(&self, node: &Node, code: Code) -> Result<(Type, Ir)> {
        match code {
            Code::Run(ty, code) => Ok((ty, code)),
            Code::Exact(Atom::Bool(b)) => Ok((Type::Bool, Ir::Bool(b))),
            Code::Exact(Atom::Num(n)) if n.is_integer() => match i128::try_from(n.numer()) {
                // The most negative value has no literal of its own.
                Ok(n) if n > i128::MIN => Ok((Type::Int, Ir::Int(n))),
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

    /// An operand of a floating operation. A whole number or an exact value
    /// rounds to the operation's type. Another floating type does not.
    fn rounded(&mut self, node: &Node, code: Code, to: Type) -> Result<Ir> {
        self.converted(node, code, to, false)
    }

    /// `explicit` is a written conversion, which may change floating types.
    fn converted(&mut self, node: &Node, code: Code, to: Type, explicit: bool) -> Result<Ir> {
        let precision = to.precision().expect("a floating type");
        let site = self.site(node);
        Ok(match code {
            Code::Run(from, code) if from == to => code,
            Code::Run(from @ Type::Int, code) => {
                Ir::Unary(Unary::Convert(from, to), code.into(), site)
            }
            Code::Run(from @ (Type::Float32 | Type::Float64), code) if explicit => {
                Ir::Unary(Unary::Convert(from, to), code.into(), site)
            }
            Code::Run(Type::Bool, _) | Code::Exact(Atom::Bool(_)) => {
                return self.refuse(node, "a Boolean used as a number");
            }
            Code::Run(..) => {
                return self.refuse(
                    node,
                    "Float32 and Float64 in one operation. Convert one side explicitly",
                );
            }
            Code::Exact(a) => match cast(&Value::from_atom(a), precision) {
                Ok(x) => {
                    self.constants.push(x.value());
                    Ir::Float(to, x.value())
                }
                Err(e) => return self.refuse(node, e.message),
            },
            Code::Either(test, a, b) => {
                let a = self.converted(node, *a, to, explicit)?;
                let b = self.converted(node, *b, to, explicit)?;
                Ir::If([test, a, b].into())
            }
        })
    }

    fn boolean(&self, node: &Node, code: Code) -> Result<Ir> {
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
        self.record(self.module(), node)?;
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
                self.locals.push((ty, text));
                code = Code::Run(ty, Ir::Local(self.locals.len() - 1));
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
        self.active.push(id);
        let annotation = b.annotation();
        let code = self.module_value(b.owner, name, &b.body().unwrap(), annotation.as_ref())?;
        self.active.pop();
        self.globals.insert(id, code.clone());
        Ok(code)
    }

    /// A field of a record needs the whole record. The fields that can fail
    /// run too, before the function does.
    fn record(&mut self, owner: ModuleId, node: &Node) -> Result<()> {
        let program = self.program;
        let Some((id, _)) = program.field(owner, node) else {
            return Ok(());
        };
        if self.records.contains(&id) {
            return Ok(());
        }
        let b = program.binding(id);
        let Some(body) = b
            .body()
            .filter(|_| program.module(b.owner).parent.is_none())
        else {
            return self.refuse(node, format!("{}, a field of a record", node.text()));
        };
        self.records.push(id);
        self.record(b.owner, &body)?;
        match program.declaration_target(id)? {
            Target::Record(owner, record) => self.fields(owner, &record),
            _ => Ok(()),
        }
    }

    fn fields(&mut self, owner: ModuleId, record: &Node) -> Result<()> {
        for field in record.children() {
            let value = match field.kind() {
                Kind::NamedArgument => field.first_child().unwrap(),
                Kind::Spread => return self.refuse(&field, "a spread in a record"),
                _ => field,
            };
            if self.program.plain(owner, &value) {
                continue;
            }
            if value.kind() == Kind::Record {
                self.fields(owner, &value)?;
            } else {
                self.module_value(owner, "field", &value, None)?;
            }
        }
        Ok(())
    }

    fn module_value(
        &mut self,
        owner: ModuleId,
        name: &str,
        body: &Node,
        annotation: Option<&Node>,
    ) -> Result<Code> {
        let frame = Frame {
            module: owner,
            names: HashMap::new(),
            open: vec![],
        };
        let outer = std::mem::replace(&mut self.frames, vec![frame]);
        let locals = std::mem::take(&mut self.locals);
        let mut code = self.expression(body)?;
        let mut body_code = None;
        let want = self.annotation(owner, annotation)?;
        if !matches!(code, Code::Exact(_)) || want.is_some() {
            let (ty, text) = self.settle(body, code.clone())?;
            if want.is_some_and(|w| w != ty) {
                return self.refuse(body, format!("{name} is {}", ty.name()));
            }
            if !matches!(code, Code::Exact(_)) {
                body_code = Some((ty, text));
                code = Code::Run(ty, Ir::Global(self.module_values.len()));
            }
        }
        self.frames = outer;
        let locals = std::mem::replace(&mut self.locals, locals);
        if let Some((result, body)) = body_code {
            self.module_values.push(Routine {
                name: name.into(),
                parameters: vec![],
                result,
                locals,
                body,
            });
        }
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
            open: vec![],
        });
        let code = self.expression(&result)?;
        if let Code::Exact(_) = code {
            self.frames.pop();
            return Ok(code);
        }
        let (ty, text) = self.settle(&result, code)?;
        self.frames.pop();
        Ok(Code::Run(ty, text))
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
            Ir::If(if decisive {
                [left, Ir::Bool(answer), right].into()
            } else {
                [left, right, Ir::Bool(answer)].into()
            }),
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
                Ok(Code::Run(ty, Ir::If([test, a, b].into())))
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
        self.record(self.module(), &head)?;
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
        Ok(Code::Run(ty, Ir::Call(label, texts)))
    }

    fn builtin(&mut self, node: &Node, name: &str, args: &[Node]) -> Result<Code> {
        if name == "if" && args.len() == 3 {
            return self.choose(args);
        }
        let op = match (name, args.len()) {
            ("Float32" | "Float64" | "exp" | "log", 1) => None,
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
        if let Some(to) = Type::named(name) {
            return Ok(Code::Run(to, self.converted(&arg, code, to, true)?));
        }
        // Like the evaluator, anything that is not already Float32 is Float64.
        let ty = match code {
            Code::Run(Type::Float32, _) => Type::Float32,
            _ => Type::Float64,
        };
        let x = self.rounded(&arg, code, ty)?;
        let site = self.site(node);
        let op = if name == "exp" {
            Unary::Exp(ty)
        } else {
            Unary::Log(ty)
        };
        Ok(Code::Run(ty, Ir::Unary(op, x.into(), site)))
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
        if args.iter().any(is(Type::Float32)) {
            return self.floating(node, op, args, Type::Float32);
        }
        if args.iter().any(is(Type::Float64)) {
            return self.floating(node, op, args, Type::Float64);
        }
        if let [(n, code)] = &args[..]
            && *op == Op::Not
        {
            return Ok(Code::Run(
                Type::Bool,
                Ir::Unary(Unary::Not, self.boolean(n, code.clone())?.into(), 0),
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
        let compare = matches!(op, Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge);
        if types.iter().any(|t| *t != types[0]) {
            return self.refuse(node, "an operation on a number and a Boolean");
        }
        let ty = types[0];
        let site = self.site(node);
        if compare && (ty == Type::Int || matches!(op, Op::Eq | Op::Ne)) {
            return Ok(Code::Run(Type::Bool, pair(op, ty, texts, site)));
        }
        if ty == Type::Bool {
            return self.refuse(node, format!("{} on Booleans", op.label()));
        }
        let code = match op {
            Op::Pos => texts.remove(0),
            Op::Neg => Ir::Unary(Unary::Minus, texts.remove(0).into(), site),
            Op::Pow => Ir::Unary(Unary::Power(power.unwrap()), texts.remove(0).into(), site),
            Op::Add | Op::Sub | Op::Mul | Op::Max | Op::Min => pair(op, ty, texts, site),
            Op::Div => {
                return self.refuse(
                    node,
                    "integer division, which gives an exact fraction. Convert one side with Float64",
                );
            }
            _ => return self.refuse(node, format!("{} on integers", op.label())),
        };
        Ok(Code::Run(Type::Int, code))
    }

    /// One floating operand makes the operation floating. The others round first.
    fn floating(
        &mut self,
        node: &Node,
        op: &Op,
        args: Vec<(Node, Code)>,
        ty: Type,
    ) -> Result<Code> {
        let mut x = vec![];
        for (n, code) in args {
            x.push(self.rounded(&n, code, ty)?);
        }
        let site = self.site(node);
        let (result, code) = match op {
            Op::Pos => (ty, x.remove(0)),
            Op::Neg => (ty, Ir::Unary(Unary::Negative(ty), x.remove(0).into(), site)),
            Op::Sign => (
                Type::Bool,
                Ir::Unary(Unary::Sign(ty), x.remove(0).into(), site),
            ),
            Op::Eq | Op::Ne | Op::Lt | Op::Le | Op::Gt | Op::Ge => {
                (Type::Bool, pair(op, ty, x, site))
            }
            Op::Add | Op::Sub | Op::Mul | Op::Div | Op::Pow | Op::Max | Op::Min => {
                (ty, pair(op, ty, x, site))
            }
            _ => return self.refuse(node, format!("{} on {}", op.label(), ty.name())),
        };
        Ok(Code::Run(result, code))
    }
}

/// `ty` is the type of both operands.
fn pair(op: &Op, ty: Type, operands: Vec<Ir>, site: usize) -> Ir {
    let operands: Box<[Ir; 2]> = operands.try_into().expect("two operands");
    Ir::Binary(op.clone(), ty, operands, site)
}

/// Whether a function of the entry module lowers under some choice of scalar
/// types for its parameters. Functions of more than six are not tried.
pub fn lowers_for_some_types(program: &Program, name: &str) -> bool {
    const TYPES: [Type; 4] = [Type::Float64, Type::Int, Type::Bool, Type::Float32];
    let Some(&id) = program.module(0).locals.get(name) else {
        return false;
    };
    let arity = program.binding(id).parameters().len();
    program.binding(id).kind == KindOfBinding::Function
        && arity <= 6
        && (0..4_usize.pow(arity as u32)).any(|choice| {
            let types = (0..arity)
                .map(|i| TYPES[(choice >> (2 * i)) & 3])
                .collect::<Vec<_>>();
            lower_binding(program, id, Some(&types)).is_ok()
        })
}
