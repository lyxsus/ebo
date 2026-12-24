//! Pure functions in a compact form. Names become numbered places once, before
//! the function runs, so a call neither walks the source nor looks up a name.
//!
//! The evaluator stays the reference. Lowering refuses a function that uses
//! anything outside this subset, and a run gives up on any value or failure
//! that it does not know. Nothing here has an effect, so the caller then asks
//! the evaluator, which also explains the failure.
use super::{Value, names::same, stack, text::Text, values::Fields};
use ebo_modules::{
    BindingId, KindOfBinding, ModuleId, Program, Target, standard::Native as Standard,
};
use ebo_syntax::{Kind, Node};
use std::{
    cell::{Cell, OnceCell, RefCell},
    cmp::Ordering,
    collections::HashMap,
    rc::{Rc, Weak},
};

enum Code {
    Constant(Value),
    /// A parameter or loop variable, `up` frames out.
    Read(usize, usize),
    /// A block definition. Its code runs once, when something first reads it.
    Demand(usize, usize, Rc<Code>),
    /// A module definition, kept between calls.
    Global(usize),
    /// A function as a value, with the frame `up` levels out.
    Closure(usize, Rc<Body>),
    Routine(usize),
    Call(Callee, Vec<Code>),
    Iterate(Callee, Box<[Code; 2]>),
    Native(Native, Vec<Code>),
    If(Box<[Code; 3]>),
    /// Forget what these definitions answered when this place ran before.
    Fresh(Vec<usize>, Box<Code>),
    List(Vec<Code>),
    Tuple(Vec<Code>),
    Record(Rc<Vec<String>>, Vec<Code>),
    Member(Box<Code>, String, Cell<usize>),
    Index(Box<[Code; 2]>),
    Not(Box<Code>),
    Negative(Box<Code>),
    /// Both operands, with the answer that the left one alone can decide.
    Gate(bool, Box<[Code; 2]>),
    Equal(bool, Box<[Code; 2]>),
    Order(fn(Ordering) -> bool, Box<[Code; 2]>),
    Arithmetic(fn(i64, i64) -> Option<i64>, Box<[Code; 2]>),
    Within(Box<[Code; 2]>),
    /// Loop variables and guards from left to right, then the element.
    Collect(Vec<Clause>, Box<Code>),
}

enum Clause {
    Each(usize, Code),
    Guard(Code),
}

enum Callee {
    /// A function of a module.
    Routine(usize),
    /// A function of a block, `up` frames out.
    Local(usize, Rc<Body>),
    Value(Box<Code>),
}

#[derive(Clone, Copy)]
enum Native {
    Count,
    Concat,
    Take,
    Sum,
    Most(Ordering),
    Arange,
    Portable(&'static str),
}

/// A function body. The first places of its frame hold the arguments.
#[derive(Default)]
struct Body {
    parameters: usize,
    places: Cell<usize>,
    code: OnceCell<Code>,
}

enum Place {
    Empty,
    Running,
    Full(Value),
}

struct Frame {
    outer: Option<Rc<Frame>>,
    places: RefCell<Vec<Place>>,
    kept: Cell<bool>,
}

/// A function value made by this module. It never leaves a run.
pub struct Closure {
    body: Rc<Body>,
    frame: Option<Rc<Frame>>,
}

/// A lowered function of a program with everything that it can call.
pub(crate) struct Unit {
    entry: usize,
    routines: Vec<Rc<Body>>,
    globals: Vec<(RefCell<Place>, Rc<Body>)>,
}

// ---- Lowering ----

/// One level of names, innermost last.
struct Scope {
    names: HashMap<String, usize>,
    /// The module or block whose definitions are visible here.
    module: Option<ModuleId>,
    /// Places of the definitions of a block.
    definitions: HashMap<BindingId, usize>,
    /// The frame that holds the places of this level.
    frame: usize,
}

struct Lowering<'p> {
    program: &'p Program,
    scopes: Vec<Scope>,
    /// Places used in each open frame.
    frames: Vec<usize>,
    known: HashMap<BindingId, usize>,
    routines: Vec<Rc<Body>>,
    global: HashMap<BindingId, usize>,
    globals: Vec<Rc<Body>>,
    /// Bodies of local functions, which may call themselves.
    local: HashMap<BindingId, Rc<Body>>,
    values: HashMap<BindingId, Rc<Code>>,
    open: Vec<BindingId>,
    /// Equal constants share their characters, so comparing them is quick.
    texts: HashMap<String, Text>,
    waiting: Vec<(BindingId, Rc<Body>)>,
}

pub(crate) fn lower(program: &Program, name: &str) -> Option<Unit> {
    let id = *program.module(0).locals.get(name)?;
    let mut lowering = Lowering {
        program,
        scopes: vec![],
        frames: vec![],
        known: HashMap::new(),
        routines: vec![],
        global: HashMap::new(),
        globals: vec![],
        local: HashMap::new(),
        values: HashMap::new(),
        open: vec![],
        texts: HashMap::new(),
        waiting: vec![],
    };
    let entry = lowering.routine(id)?;
    while let Some((id, body)) = lowering.waiting.pop() {
        lowering.module_body(id, &body)?;
    }
    Some(Unit {
        entry,
        routines: lowering.routines,
        globals: lowering
            .globals
            .into_iter()
            .map(|body| (RefCell::new(Place::Empty), body))
            .collect(),
    })
}

impl Lowering<'_> {
    fn parameters(&self, id: BindingId) -> Option<Vec<String>> {
        let b = self.program.binding(id);
        let mut groups = b
            .statement
            .children()
            .filter(|n| n.kind() == Kind::Parameters);
        let group = groups.next()?;
        if groups.next().is_some() || group.descendants().any(|n| n.kind() == Kind::Annotation) {
            return None;
        }
        group
            .children()
            .map(|p| Some(p.first_token()?.text().to_owned()))
            .collect()
    }

    fn routine(&mut self, id: BindingId) -> Option<usize> {
        if let Some(&known) = self.known.get(&id) {
            return Some(known);
        }
        let b = self.program.binding(id);
        if b.kind != KindOfBinding::Function || b.annotation().is_some() {
            return None;
        }
        let body = Rc::new(Body {
            parameters: self.parameters(id)?.len(),
            ..Body::default()
        });
        let at = self.routines.len();
        self.known.insert(id, at);
        self.routines.push(body.clone());
        self.waiting.push((id, body));
        Some(at)
    }

    fn global(&mut self, id: BindingId) -> Option<usize> {
        if let Some(&known) = self.global.get(&id) {
            return Some(known);
        }
        if self.program.binding(id).annotation().is_some() {
            return None;
        }
        let body = Rc::new(Body::default());
        let at = self.globals.len();
        self.global.insert(id, at);
        self.globals.push(body.clone());
        self.waiting.push((id, body));
        Some(at)
    }

    /// Lower a definition of a module, which sees nothing but its module.
    fn module_body(&mut self, id: BindingId, body: &Body) -> Option<()> {
        let b = self.program.binding(id);
        self.scopes = vec![Scope {
            names: HashMap::new(),
            module: Some(b.owner),
            definitions: HashMap::new(),
            frame: 0,
        }];
        self.frames.clear();
        let names = if b.kind == KindOfBinding::Function {
            self.parameters(id)?
        } else {
            vec![]
        };
        self.function(names, &b.body()?, body)
    }

    fn function(&mut self, names: Vec<String>, source: &Node, body: &Body) -> Option<()> {
        self.frames.push(names.len());
        self.scopes.push(Scope {
            names: names.into_iter().enumerate().map(|(i, n)| (n, i)).collect(),
            module: None,
            definitions: HashMap::new(),
            frame: self.frames.len(),
        });
        let code = self.code(source)?;
        self.scopes.pop();
        body.places.set(self.frames.pop()?);
        body.code.set(code).ok()
    }

    fn place(&mut self) -> usize {
        let places = self.frames.last_mut().expect("an open frame");
        *places += 1;
        *places - 1
    }

    fn up(&self, frame: usize) -> usize {
        self.frames.len() - frame
    }

    fn all(&mut self, nodes: impl Iterator<Item = Node>) -> Option<Vec<Code>> {
        nodes.map(|n| self.code(&n)).collect()
    }

    fn pair(&mut self, node: &Node) -> Option<Box<[Code; 2]>> {
        Some(Box::new([
            self.code(&node.first_child()?)?,
            self.code(&node.last_child()?)?,
        ]))
    }

    fn code(&mut self, node: &Node) -> Option<Code> {
        stack::roomy(|| self.expression(node))
    }

    fn expression(&mut self, node: &Node) -> Option<Code> {
        Some(match node.kind() {
            Kind::Group => self.code(&node.first_child()?)?,
            Kind::Literal if node.first_child().is_none() => {
                let token = node.first_token()?;
                Code::Constant(match token.kind() {
                    Kind::Bool => Value::Bool(token.text() == "true"),
                    Kind::Number => Value::Integer(token.text().parse().ok()?),
                    Kind::StringLit => {
                        let text = ebo_modules::string(node)?;
                        let known = self.texts.entry(text);
                        Value::String(
                            known
                                .or_insert_with_key(|text| text.as_str().into())
                                .clone(),
                        )
                    }
                    _ => return None,
                })
            }
            Kind::Reference => self.reference(node)?,
            Kind::Select => {
                if node.children().count() != 1 {
                    return None;
                }
                let mut code = self.code(&node.first_child()?)?;
                for part in node.last_token()?.text().split("::").skip(1) {
                    code = Code::Member(Box::new(code), part.into(), Cell::new(0));
                }
                code
            }
            Kind::Index if !super::features::optional(node) => {
                let mut parts = node.children();
                let head = parts.next()?;
                if self.native(&head).is_some() {
                    return None;
                }
                let mut code = self.code(&head)?;
                for key in parts {
                    code = Code::Index(Box::new([code, self.code(&key)?]));
                }
                code
            }
            Kind::List if node.children().any(|n| n.kind() == Kind::Generator) => {
                self.collect(node)?
            }
            Kind::List => Code::List(self.all(node.children())?),
            Kind::Tuple if node.children().all(|n| n.kind() != Kind::Spread) => {
                Code::Tuple(self.all(node.children())?)
            }
            Kind::Record => {
                let mut fields = vec![];
                for child in node.children() {
                    if child.kind() != Kind::NamedArgument {
                        return None;
                    }
                    let name = child.first_token()?.text().to_owned();
                    fields.push((name, self.code(&child.first_child()?)?));
                }
                fields.sort_by(|a, b| a.0.cmp(&b.0));
                if fields.windows(2).any(|w| w[0].0 == w[1].0) {
                    return None;
                }
                let (names, codes): (Vec<_>, _) = fields.into_iter().unzip();
                Code::Record(Rc::new(names), codes)
            }
            Kind::Choice => self.choice(node.children())?,
            Kind::Lambda => {
                let name = node.first_token()?.text().to_owned();
                let body = Rc::new(Body {
                    parameters: 1,
                    ..Body::default()
                });
                self.function(vec![name], &node.first_child()?, &body)?;
                Code::Closure(0, body)
            }
            Kind::Unary => {
                let value = Box::new(self.code(&node.first_child()?)?);
                match node.first_token()?.kind() {
                    Kind::Bang => Code::Not(value),
                    Kind::Minus => Code::Negative(value),
                    _ => return None,
                }
            }
            Kind::Binary => self.binary(node)?,
            Kind::Block => self.block(node)?,
            Kind::Call => self.call(node)?,
            _ => return None,
        })
    }

    fn binary(&mut self, node: &Node) -> Option<Code> {
        let op = super::expr::infix(node);
        let pair = self.pair(node)?;
        Some(match (op.kind(), op.text()) {
            (Kind::Amp, _) => Code::Gate(false, pair),
            (Kind::Pipe, _) => Code::Gate(true, pair),
            (Kind::Plus, _) => Code::Arithmetic(i64::checked_add, pair),
            (Kind::Minus, _) => Code::Arithmetic(i64::checked_sub, pair),
            (Kind::Star, _) => Code::Arithmetic(i64::checked_mul, pair),
            (Kind::In, _) => Code::Within(pair),
            (Kind::Compare, "==") => Code::Equal(true, pair),
            (Kind::Compare, "!=") => Code::Equal(false, pair),
            (Kind::Compare, "<") => Code::Order(Ordering::is_lt, pair),
            (Kind::Compare, "<=") => Code::Order(Ordering::is_le, pair),
            (Kind::Compare, ">") => Code::Order(Ordering::is_gt, pair),
            (Kind::Compare, ">=") => Code::Order(Ordering::is_ge, pair),
            _ => return None,
        })
    }

    fn choice(&mut self, mut arms: impl Iterator<Item = Node>) -> Option<Code> {
        let parts = [arms.next()?, arms.next()?, arms.next()?];
        if arms.next().is_some() {
            return None;
        }
        Some(Code::If(Box::new([
            self.code(&parts[0])?,
            self.code(&parts[1])?,
            self.code(&parts[2])?,
        ])))
    }

    fn block(&mut self, node: &Node) -> Option<Code> {
        let owner = self.scopes.iter().rev().find_map(|s| s.module)?;
        let child = *self.program.module(owner).blocks.get(&node.text_range())?;
        let mut result = None;
        let mut scope = Scope {
            names: HashMap::new(),
            module: Some(child),
            definitions: HashMap::new(),
            frame: self.frames.len(),
        };
        for statement in &self.program.module(child).statements {
            if statement.kind() != Kind::ResultExpr || result.is_some() {
                return None;
            }
            result = statement.first_child();
        }
        let mut fresh = vec![];
        for &id in self.program.module(child).locals.values() {
            let b = self.program.binding(id);
            if b.owner != child || b.annotation().is_some() {
                return None;
            }
            match b.kind {
                KindOfBinding::Function => {}
                KindOfBinding::Value => {
                    let at = self.place();
                    fresh.push(at);
                    scope.definitions.insert(id, at);
                }
                _ => return None,
            }
        }
        self.scopes.push(scope);
        let code = self.code(&result?)?;
        self.scopes.pop();
        Some(Code::Fresh(fresh, Box::new(code)))
    }

    fn collect(&mut self, node: &Node) -> Option<Code> {
        let mut parts = node.children();
        let element = parts.next()?;
        // A function made in the loop keeps the variables of its own step.
        if node
            .descendants()
            .any(|n| matches!(n.kind(), Kind::Lambda | Kind::Parameters))
        {
            return None;
        }
        let mut clauses = vec![];
        let depth = self.scopes.len();
        for clause in parts {
            let value = self.code(&clause.first_child()?)?;
            if clause.kind() == Kind::Guard {
                clauses.push(Clause::Guard(value));
                continue;
            }
            let name = clause
                .children_with_tokens()
                .filter_map(|n| n.into_token())
                .filter(|t| t.kind() == Kind::Name)
                .nth(1)?
                .text()
                .to_owned();
            let at = self.place();
            clauses.push(Clause::Each(at, value));
            self.scopes.push(Scope {
                names: HashMap::from([(name, at)]),
                module: None,
                definitions: HashMap::new(),
                frame: self.frames.len(),
            });
        }
        let element = self.code(&element)?;
        self.scopes.truncate(depth);
        Some(Code::Collect(clauses, Box::new(element)))
    }

    /// What a name means here.
    fn target(&self, node: &Node, path: &str) -> Option<Found> {
        let base = path.split("::").next()?;
        if base.is_empty() || base.starts_with(['$', '<', '?', '_']) && !ebo_name(base) {
            return None;
        }
        let whole = base.len() == path.len();
        for scope in self.scopes.iter().rev() {
            if let Some(&at) = scope.names.get(base) {
                return Some(Found::Place(scope.frame, at));
            }
            let Some(m) = scope.module else { continue };
            let module = self.program.module(m);
            if !module.locals.contains_key(base) && !module.opens.contains_key(base) {
                continue;
            }
            let id = self.program.lexical(m, base, node).ok()??;
            let b = self.program.binding(id);
            if b.owner == m && module.parent.is_some() {
                return Some(Found::Definition(id));
            }
            if whole && b.owner == m && b.body().is_some() {
                return Some(Found::Module(id));
            }
            break;
        }
        let owner = self.scopes.first()?.module?;
        match self.program.resolve_name(owner, path, node).ok()? {
            Target::Declaration(id) => Some(Found::Module(id)),
            Target::Standard(Standard::Declaration(name)) => Some(Found::Native(name)),
            _ => None,
        }
    }

    fn native(&self, head: &Node) -> Option<String> {
        if head.kind() != Kind::Reference {
            return None;
        }
        match self.target(head, head.first_token()?.text())? {
            Found::Native(name) => Some(name),
            _ => None,
        }
    }

    fn reference(&mut self, node: &Node) -> Option<Code> {
        let token = node.first_token()?;
        let path = token.text();
        let (mut code, members) = match self.target(node, path)? {
            Found::Place(frame, at) => (Code::Read(self.up(frame), at), true),
            Found::Definition(id) => (self.definition(id)?, true),
            Found::Module(id) => (
                match self.program.binding(id).kind {
                    KindOfBinding::Function => Code::Routine(self.routine(id)?),
                    KindOfBinding::Value => Code::Global(self.global(id)?),
                    _ => return None,
                },
                false,
            ),
            Found::Native(_) => return None,
        };
        if members {
            for part in path.split("::").skip(1) {
                code = Code::Member(Box::new(code), part.into(), Cell::new(0));
            }
        }
        Some(code)
    }

    /// The scopes that a block definition was written in.
    fn inside<T>(&mut self, id: BindingId, run: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        let owner = self.program.binding(id).owner;
        let at = self.scopes.iter().position(|s| s.module == Some(owner))?;
        let frame = self.scopes[at].frame;
        let scopes = self.scopes.split_off(at + 1);
        let frames = self.frames.split_off(frame);
        let answer = run(self);
        self.scopes.truncate(at + 1);
        self.scopes.extend(scopes);
        self.frames.truncate(frame);
        self.frames.extend(frames);
        answer
    }

    fn home(&self, id: BindingId) -> Option<usize> {
        let owner = self.program.binding(id).owner;
        let scope = self.scopes.iter().find(|s| s.module == Some(owner))?;
        Some(self.up(scope.frame))
    }

    fn definition(&mut self, id: BindingId) -> Option<Code> {
        let up = self.home(id)?;
        if self.program.binding(id).kind == KindOfBinding::Function {
            return Some(Code::Closure(up, self.local_function(id)?));
        }
        let owner = self.program.binding(id).owner;
        let scope = self.scopes.iter().find(|s| s.module == Some(owner))?;
        let at = *scope.definitions.get(&id)?;
        if let Some(code) = self.values.get(&id) {
            return Some(Code::Demand(up, at, code.clone()));
        }
        if self.open.contains(&id) {
            return None;
        }
        self.open.push(id);
        let source = self.program.binding(id).body()?;
        let code = Rc::new(self.inside(id, |l| l.code(&source))?);
        self.open.pop();
        self.values.insert(id, code.clone());
        Some(Code::Demand(up, at, code))
    }

    fn local_function(&mut self, id: BindingId) -> Option<Rc<Body>> {
        if let Some(body) = self.local.get(&id) {
            return Some(body.clone());
        }
        let names = self.parameters(id)?;
        let body = Rc::new(Body {
            parameters: names.len(),
            ..Body::default()
        });
        self.local.insert(id, body.clone());
        let source = self.program.binding(id).body()?;
        self.inside(id, |l| l.function(names, &source, &body))?;
        Some(body)
    }

    fn callee(&mut self, head: &Node, arguments: usize) -> Option<Callee> {
        if head.kind() == Kind::Reference
            && let token = head.first_token()?
            && let Some(found) = self.target(head, token.text())
        {
            match found {
                Found::Module(id) if self.program.binding(id).kind == KindOfBinding::Function => {
                    let at = self.routine(id)?;
                    return (self.routines[at].parameters == arguments)
                        .then_some(Callee::Routine(at));
                }
                Found::Definition(id)
                    if self.program.binding(id).kind == KindOfBinding::Function
                        && !token.text().contains("::") =>
                {
                    let body = self.local_function(id)?;
                    let up = self.home(id)?;
                    return (body.parameters == arguments).then_some(Callee::Local(up, body));
                }
                _ => {}
            }
        }
        Some(Callee::Value(Box::new(self.code(head)?)))
    }

    fn call(&mut self, node: &Node) -> Option<Code> {
        let mut parts = node.children();
        let head = parts.next()?;
        let args: Vec<_> = parts.collect();
        if args
            .iter()
            .any(|n| matches!(n.kind(), Kind::NamedArgument | Kind::Spread))
        {
            return None;
        }
        let Some(name) = self.native(&head) else {
            let callee = self.callee(&head, args.len())?;
            return Some(Code::Call(callee, self.all(args.into_iter())?));
        };
        let native = match (name.as_str(), args.len()) {
            ("if", 3) => return self.choice(args.into_iter()),
            ("iterate", 3) => {
                let start = self.code(&args[0])?;
                let steps = self.code(&args[1])?;
                let callee = self.callee(&args[2], 2)?;
                return Some(Code::Iterate(callee, Box::new([start, steps])));
            }
            ("count", 1) => Native::Count,
            ("concat", _) => Native::Concat,
            ("take", 2) => Native::Take,
            ("sum", 1) => Native::Sum,
            ("max", 2) => Native::Most(Ordering::Greater),
            ("min", 2) => Native::Most(Ordering::Less),
            ("arange", 1 | 3) => Native::Arange,
            (name, n) => {
                let known = PORTABLE.iter().find(|p| **p == name)?;
                if super::portable::signature(name)?.0 != n {
                    return None;
                }
                Native::Portable(known)
            }
        };
        Some(Code::Native(native, self.all(args.into_iter())?))
    }
}

/// Operations of `portable::apply` on plain data.
const PORTABLE: &[&str] = &[
    "codepoints",
    "drop",
    "emptyMap",
    "entries",
    "extension",
    "fileName",
    "findRegex",
    "gcd",
    "get",
    "isNull",
    "join",
    "jsonKind",
    "lcm",
    "lines",
    "lower",
    "matchesRegex",
    "null",
    "parseInt",
    "parseJson",
    "put",
    "replace",
    "replaceRegex",
    "sortOrder",
    "split",
    "termInfo",
    "toJson",
    "trim",
    "upper",
    "words",
];

enum Found {
    Place(usize, usize),
    Definition(BindingId),
    Module(BindingId),
    Native(String),
}

fn ebo_name(text: &str) -> bool {
    text.starts_with('_') && !text.starts_with("_:")
}

// ---- Running ----

struct Run<'u> {
    unit: &'u Unit,
    depth: usize,
    stack: usize,
    steps: u32,
    /// Frames that a function value may keep. A frame can hold that value,
    /// so the end of the run empties them.
    kept: Vec<Weak<Frame>>,
    prune: usize,
    /// Finished frames, to use again.
    spare: Vec<Rc<Frame>>,
}

enum Step<'c> {
    Done(Value),
    Jump(&'c Rc<Body>, Rc<Frame>),
    Enter(Rc<Closure>, Rc<Frame>),
}

impl Unit {
    /// The answer, or `None` to ask the evaluator instead.
    pub fn call(&self, arguments: Vec<Value>) -> Option<Value> {
        let body = &self.routines[self.entry];
        if body.parameters != arguments.len() {
            return None;
        }
        let mut run = Run {
            unit: self,
            depth: 0,
            stack: 0,
            steps: 0,
            kept: vec![],
            prune: 1024,
            spare: vec![],
        };
        let frame = run.frame(body, None);
        frame
            .places
            .borrow_mut()
            .splice(..arguments.len(), arguments.into_iter().map(Place::Full));
        let answer = run.body(body, frame);
        let made = !run.kept.is_empty();
        for frame in run.kept.iter().filter_map(Weak::upgrade) {
            let places = std::mem::take(&mut *frame.places.borrow_mut());
            drop(places);
        }
        answer.filter(|v| !made || plain(v))
    }
}

/// Whether a value holds no function of this module.
fn plain(v: &Value) -> bool {
    stack::roomy(|| match v {
        Value::Compiled(_) => false,
        Value::List(xs) | Value::Tuple(xs) => xs.iter().all(plain),
        Value::Record(fields) => fields.values().all(plain),
        Value::Map(m) => m.values().all(|(_, v)| plain(v)),
        _ => true,
    })
}

fn outward(mut frame: &Rc<Frame>, up: usize) -> Option<&Rc<Frame>> {
    for _ in 0..up {
        frame = frame.outer.as_ref()?;
    }
    Some(frame)
}

fn truth(v: Value) -> Option<bool> {
    match v {
        Value::Bool(b) => Some(b),
        _ => None,
    }
}

/// Values that compare by their contents.
fn data(v: &Value) -> bool {
    matches!(
        v,
        Value::String(_)
            | Value::Integer(_)
            | Value::Bool(_)
            | Value::Null
            | Value::List(_)
            | Value::Tuple(_)
            | Value::Record(_)
            | Value::Map(_)
    )
}

impl<'u> Run<'u> {
    fn body(&mut self, body: &Rc<Body>, mut frame: Rc<Frame>) -> Option<Value> {
        self.steps += 1;
        if self.steps.is_multiple_of(1024) && crate::memory::exceeded().is_some() {
            return None;
        }
        let room = stack::Room::check(self.depth, &mut self.stack, stack::TRUSTED)?;
        self.depth += 1;
        let answer = room.run(|| {
            let mut body = body.clone();
            loop {
                let (next, inner) = match self.step(body.code.get()?, &frame)? {
                    Step::Done(v) => {
                        self.reuse(frame);
                        return Some(v);
                    }
                    Step::Jump(next, inner) => (next.clone(), inner),
                    Step::Enter(closure, inner) => (closure.body.clone(), inner),
                };
                body = next;
                self.reuse(std::mem::replace(&mut frame, inner));
            }
        });
        self.depth -= 1;
        self.stack -= room.bytes();
        answer
    }

    /// Run code that ends a function. A call there replaces the frame.
    fn step<'c>(&mut self, mut code: &'c Code, frame: &Rc<Frame>) -> Option<Step<'c>>
    where
        'u: 'c,
    {
        loop {
            match code {
                Code::If(parts) => {
                    let yes = truth(self.value(&parts[0], frame)?)?;
                    code = &parts[if yes { 1 } else { 2 }];
                }
                Code::Fresh(places, inner) => {
                    clear(frame, places);
                    code = inner;
                }
                Code::Call(callee, args) => return self.enter(callee, frame, args),
                _ => return self.value(code, frame).map(Step::Done),
            }
        }
    }

    fn enter<'c>(&mut self, callee: &'c Callee, at: &Rc<Frame>, args: &[Code]) -> Option<Step<'c>>
    where
        'u: 'c,
    {
        Some(match callee {
            Callee::Routine(i) => {
                let unit: &'u Unit = self.unit;
                let body = &unit.routines[*i];
                Step::Jump(body, self.fill(body, None, args, at)?)
            }
            Callee::Local(up, body) => {
                let outer = outward(at, *up)?;
                Step::Jump(body, self.fill(body, Some(outer), args, at)?)
            }
            Callee::Value(code) => {
                let f = self.function(code, at, args.len())?;
                let inner = self.fill(&f.body, f.frame.as_ref(), args, at)?;
                Step::Enter(f, inner)
            }
        })
    }

    fn call(&mut self, callee: &Callee, at: &Rc<Frame>, args: &[Code]) -> Option<Value> {
        match self.enter(callee, at, args)? {
            Step::Done(v) => Some(v),
            Step::Jump(body, frame) => self.body(body, frame),
            Step::Enter(f, frame) => self.body(&f.body, frame),
        }
    }

    fn function(&mut self, code: &Code, at: &Rc<Frame>, arguments: usize) -> Option<Rc<Closure>> {
        match self.value(code, at)? {
            Value::Compiled(f) if f.body.parameters == arguments => Some(f),
            _ => None,
        }
    }

    /// A frame with nothing in it.
    fn frame(&mut self, body: &Body, outer: Option<&Rc<Frame>>) -> Rc<Frame> {
        let mut frame = self.spare.pop().unwrap_or_else(|| {
            Rc::new(Frame {
                outer: None,
                places: RefCell::default(),
                kept: Cell::new(false),
            })
        });
        let fresh = Rc::get_mut(&mut frame).expect("a spare frame has one owner");
        fresh.outer = outer.cloned();
        let places = fresh.places.get_mut();
        places.resize_with(body.places.get(), || Place::Empty);
        frame
    }

    /// The frame of a call, with its arguments read from the caller's frame.
    fn fill(
        &mut self,
        body: &Body,
        outer: Option<&Rc<Frame>>,
        args: &[Code],
        at: &Rc<Frame>,
    ) -> Option<Rc<Frame>> {
        let frame = self.frame(body, outer);
        for (i, code) in args.iter().enumerate() {
            let v = self.value(code, at)?;
            frame.places.borrow_mut()[i] = Place::Full(v);
        }
        Some(frame)
    }

    fn reuse(&mut self, mut frame: Rc<Frame>) {
        if self.spare.len() < 256
            && let Some(done) = Rc::get_mut(&mut frame)
        {
            done.outer = None;
            done.places.get_mut().clear();
            self.spare.push(frame);
        }
    }

    fn values(&mut self, codes: &[Code], frame: &Rc<Frame>) -> Option<Vec<Value>> {
        let mut out = Vec::with_capacity(codes.len());
        for code in codes {
            out.push(self.value(code, frame)?);
        }
        Some(out)
    }

    fn keep(&mut self, frame: &Rc<Frame>) {
        if frame.kept.replace(true) {
            return;
        }
        if self.kept.len() >= self.prune {
            self.kept.retain(|f| f.strong_count() != 0);
            self.prune = (2 * self.kept.len()).max(1024);
        }
        self.kept.push(Rc::downgrade(frame));
    }

    fn value(&mut self, code: &Code, frame: &Rc<Frame>) -> Option<Value> {
        Some(match code {
            Code::Constant(v) => v.clone(),
            Code::Read(up, at) => match &outward(frame, *up)?.places.borrow()[*at] {
                Place::Full(v) => v.clone(),
                _ => return None,
            },
            Code::Demand(up, at, code) => {
                let home = outward(frame, *up)?;
                {
                    let mut places = home.places.borrow_mut();
                    match &mut places[*at] {
                        Place::Full(v) => return Some(v.clone()),
                        Place::Running => return None,
                        place => *place = Place::Running,
                    }
                }
                let v = self.nested(code, home)?;
                home.places.borrow_mut()[*at] = Place::Full(v.clone());
                v
            }
            Code::Global(i) => {
                let unit = self.unit;
                let (place, body) = &unit.globals[*i];
                match &*place.borrow() {
                    Place::Full(v) => return Some(v.clone()),
                    Place::Running => return None,
                    Place::Empty => {}
                }
                *place.borrow_mut() = Place::Running;
                let inner = self.frame(body, None);
                let answer = self.body(body, inner);
                // A function here would outlive the run that made it.
                let answer = answer.filter(plain);
                *place.borrow_mut() = match &answer {
                    Some(v) => Place::Full(v.clone()),
                    None => Place::Empty,
                };
                answer?
            }
            Code::Closure(up, body) => {
                let home = outward(frame, *up)?;
                self.keep(home);
                Value::Compiled(Rc::new(Closure {
                    body: body.clone(),
                    frame: Some(home.clone()),
                }))
            }
            Code::Routine(i) => {
                if self.kept.is_empty() {
                    // Mark that a function value exists.
                    self.kept.push(Weak::new());
                }
                Value::Compiled(Rc::new(Closure {
                    body: self.unit.routines[*i].clone(),
                    frame: None,
                }))
            }
            Code::Call(callee, args) => self.call(callee, frame, args)?,
            Code::Iterate(callee, parts) => {
                let mut state = self.value(&parts[0], frame)?;
                let Value::Integer(steps) = self.value(&parts[1], frame)? else {
                    return None;
                };
                if steps < 0 {
                    return None;
                }
                let held;
                let (body, outer) = match callee {
                    Callee::Routine(i) => (&self.unit.routines[*i], None),
                    Callee::Local(up, body) => (body, Some(outward(frame, *up)?)),
                    Callee::Value(code) => {
                        held = self.function(code, frame, 2)?;
                        (&held.body, held.frame.as_ref())
                    }
                };
                for i in 0..steps {
                    let inner = self.frame(body, outer);
                    {
                        let mut places = inner.places.borrow_mut();
                        places[0] = Place::Full(state);
                        places[1] = Place::Full(Value::Integer(i));
                    }
                    state = self.body(body, inner)?;
                }
                state
            }
            Code::Native(Native::Count, args) => self.peek(&args[0], frame, |v| match v {
                Value::List(xs) => Some(Value::Integer(xs.len() as i64)),
                _ => None,
            })??,
            Code::Native(native, args) => {
                let args = self.values(args, frame)?;
                native.apply(args)?
            }
            Code::If(parts) => {
                let yes = truth(self.value(&parts[0], frame)?)?;
                self.value(&parts[if yes { 1 } else { 2 }], frame)?
            }
            Code::Fresh(places, inner) => {
                clear(frame, places);
                self.value(inner, frame)?
            }
            Code::List(items) => Value::List(self.values(items, frame)?.into()),
            Code::Tuple(items) => Value::Tuple(self.values(items, frame)?.into()),
            Code::Record(names, codes) => {
                Value::Record(Fields::shaped(names.clone(), self.values(codes, frame)?))
            }
            Code::Member(..) => self.peek(code, frame, Value::clone)?,
            Code::Index(parts) => {
                let i = usize::try_from(self.integer(&parts[1], frame)?).ok()?;
                self.peek(&parts[0], frame, |base| match base {
                    Value::List(xs) | Value::Tuple(xs) => xs.get(i).cloned(),
                    _ => None,
                })??
            }
            Code::Not(code) => Value::Bool(!truth(self.value(code, frame)?)?),
            Code::Negative(code) => match self.value(code, frame)? {
                Value::Integer(n) => Value::Integer(n.checked_neg()?),
                _ => return None,
            },
            Code::Gate(decided, parts) => {
                if truth(self.value(&parts[0], frame)?)? == *decided {
                    Value::Bool(*decided)
                } else {
                    Value::Bool(truth(self.value(&parts[1], frame)?)?)
                }
            }
            Code::Equal(expected, parts) => {
                let test = |a: &Value, b: &Value| {
                    let equal = match (a, b) {
                        (Value::String(a), Value::String(b)) => a == b,
                        (Value::Integer(a), Value::Integer(b)) => a == b,
                        _ if data(a) && data(b) => same(a, b),
                        _ => return None,
                    };
                    Some(Value::Bool(equal == *expected))
                };
                if let Code::Constant(b) = &parts[1] {
                    self.peek(&parts[0], frame, |a| test(a, b))??
                } else {
                    let a = self.value(&parts[0], frame)?;
                    self.peek(&parts[1], frame, |b| test(&a, b))??
                }
            }
            Code::Order(test, parts) => {
                let a = self.integer(&parts[0], frame)?;
                Value::Bool(test(a.cmp(&self.integer(&parts[1], frame)?)))
            }
            Code::Arithmetic(op, parts) => {
                let a = self.integer(&parts[0], frame)?;
                Value::Integer(op(a, self.integer(&parts[1], frame)?)?)
            }
            Code::Within(parts) => {
                let item = self.value(&parts[0], frame)?;
                self.peek(&parts[1], frame, |list| {
                    let Value::List(xs) = list else {
                        return None;
                    };
                    let mut found = false;
                    for x in xs {
                        found |= match (x, &item) {
                            (Value::String(a), Value::String(b)) => a == b,
                            (Value::Integer(a), Value::Integer(b)) => a == b,
                            (Value::Bool(a), Value::Bool(b)) => a == b,
                            _ => return None,
                        }
                    }
                    Some(Value::Bool(found))
                })??
            }
            Code::Collect(clauses, element) => {
                let mut out = vec![];
                let mut budget = super::LIST_LIMIT;
                self.collect(clauses, element, frame, &mut out, &mut budget)?;
                Value::List(out.into())
            }
        })
    }

    fn integer(&mut self, code: &Code, frame: &Rc<Frame>) -> Option<i64> {
        self.peek(code, frame, |v| match v {
            Value::Integer(n) => Some(*n),
            _ => None,
        })?
    }

    /// Look at a value where it is, instead of copying it first.
    fn peek<R>(
        &mut self,
        code: &Code,
        frame: &Rc<Frame>,
        look: impl FnOnce(&Value) -> R,
    ) -> Option<R> {
        let mut root = code;
        while let Code::Member(base, ..) = root {
            root = base;
        }
        match root {
            Code::Constant(v) => dig(code, v).map(look),
            Code::Read(up, at) | Code::Demand(up, at, _) => {
                let home = outward(frame, *up)?;
                if let Code::Demand(..) = root
                    && !matches!(home.places.borrow()[*at], Place::Full(_))
                {
                    self.value(root, frame)?;
                }
                match &home.places.borrow()[*at] {
                    Place::Full(v) => dig(code, v).map(look),
                    _ => None,
                }
            }
            _ => dig(code, &self.value(root, frame)?).map(look),
        }
    }

    /// Definitions can read one another to any depth.
    fn nested(&mut self, code: &Code, frame: &Rc<Frame>) -> Option<Value> {
        let room = stack::Room::check(self.depth, &mut self.stack, stack::TRUSTED)?;
        self.depth += 1;
        let answer = room.run(|| self.value(code, frame));
        self.depth -= 1;
        self.stack -= room.bytes();
        answer
    }

    fn collect(
        &mut self,
        clauses: &[Clause],
        element: &Code,
        frame: &Rc<Frame>,
        out: &mut Vec<Value>,
        budget: &mut usize,
    ) -> Option<()> {
        let Some((clause, rest)) = clauses.split_first() else {
            out.push(self.value(element, frame)?);
            return Some(());
        };
        match clause {
            Clause::Guard(test) => {
                if truth(self.value(test, frame)?)? {
                    self.collect(rest, element, frame, out, budget)?;
                }
            }
            Clause::Each(at, source) => {
                let Value::List(items) = self.value(source, frame)? else {
                    return None;
                };
                *budget = budget.checked_sub(items.len())?;
                for item in &items {
                    frame.places.borrow_mut()[*at] = Place::Full(item.clone());
                    self.collect(rest, element, frame, out, budget)?;
                }
            }
        }
        Some(())
    }
}

/// The field that a chain of members names, inside the value at its root.
fn dig<'v>(code: &Code, v: &'v Value) -> Option<&'v Value> {
    let Code::Member(base, name, hint) = code else {
        return Some(v);
    };
    match dig(base, v)? {
        Value::Record(fields) => fields.near(name, hint),
        _ => None,
    }
}

fn clear(frame: &Frame, places: &[usize]) {
    let mut all = frame.places.borrow_mut();
    for &at in places {
        if !matches!(all[at], Place::Empty) {
            all[at] = Place::Empty;
        }
    }
}

impl Native {
    fn apply(self, mut args: Vec<Value>) -> Option<Value> {
        Some(match (self, args.as_mut_slice()) {
            (Self::Concat, [Value::List(first), rest @ ..]) => {
                let mut lists = Vec::with_capacity(rest.len());
                let mut total = first.len();
                for part in rest.iter() {
                    let Value::List(xs) = part else {
                        return None;
                    };
                    total += xs.len();
                    lists.push(xs);
                }
                if total > super::LIST_LIMIT {
                    return None;
                }
                Value::List(std::mem::take(first).followed_by(&lists))
            }
            (Self::Concat, parts @ [Value::String(_), ..]) => {
                let mut text = String::new();
                for part in parts {
                    let Value::String(s) = part else {
                        return None;
                    };
                    text.push_str(s);
                }
                Value::String(text.into())
            }
            (Self::Take, [Value::List(xs), Value::Integer(n)]) => {
                let n = usize::try_from(*n).ok()?.min(xs.len());
                super::ordered::window(&Value::List(std::mem::take(xs)), 0, n)
                    .ok()
                    .map(|items| Value::List(items.into()))?
            }
            (Self::Sum, [Value::List(xs)]) => {
                let mut sum = 0i64;
                for x in xs.iter() {
                    let Value::Integer(n) = x else {
                        return None;
                    };
                    sum = sum.checked_add(*n)?;
                }
                Value::Integer(sum)
            }
            (Self::Most(wanted), [Value::Integer(a), Value::Integer(b)]) => {
                Value::Integer(if (*a).cmp(b) == wanted { *a } else { *b })
            }
            (Self::Arange, args) => super::transformer::arange(args).ok()?,
            (Self::Portable(name), args) => super::portable::apply(name, args).ok()?,
            _ => return None,
        })
    }
}

/// A program that ships with Ebo, with its functions lowered on first use.
pub(crate) struct Shipped {
    program: Program,
    units: RefCell<HashMap<&'static str, Option<Rc<Unit>>>>,
}

impl Shipped {
    pub fn new(program: Program) -> Self {
        Self {
            program,
            units: RefCell::default(),
        }
    }

    pub fn call(&self, name: &'static str, values: Vec<Value>) -> ebo_modules::Result<Value> {
        let known = self.units.borrow().get(name).cloned();
        let unit = known.unwrap_or_else(|| {
            let unit = lower(&self.program, name).map(Rc::new);
            self.units.borrow_mut().insert(name, unit.clone());
            unit
        });
        if let Some(answer) = unit.and_then(|u| u.call(values.clone())) {
            return Ok(answer);
        }
        super::trusted_call(&self.program, name, values)
    }

    /// The evaluator's answer, to compare with.
    #[cfg(test)]
    pub fn reference(&self, name: &str, values: Vec<Value>) -> ebo_modules::Result<Value> {
        super::trusted_call(&self.program, name, values)
    }

    #[cfg(test)]
    pub fn quick(&self, name: &str, values: Vec<Value>) -> Option<Value> {
        lower(&self.program, name)?.call(values)
    }
}

#[cfg(test)]
pub(crate) fn equal(a: &Value, b: &Value) -> bool {
    same(a, b)
}
