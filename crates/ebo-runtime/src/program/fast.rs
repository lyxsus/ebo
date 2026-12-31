//! Functions in a compact form. Names become numbered places once, before the
//! function runs, so a call neither walks the source nor looks up a name.
//!
//! A run hands the engine any expression, value or call that needs the source,
//! such as a query, and stops at the first problem.
use super::{
    Demand, Engine, Env, Instance, Value,
    calls::Args,
    names::same,
    stack,
    text::Text,
    values::{Fields, Items, Near},
};
use crate::tensor::Precision;
use crate::{
    exact::{Atom, Number, Op},
    types::Type,
};
use ebo_modules::{
    BindingId, KindOfBinding, ModuleId, Problem, Program, Target, standard::Native as Standard,
};
use ebo_syntax::{Kind, Node};
use rustc_hash::FxHashMap;
use std::{
    cell::{Cell, OnceCell, RefCell},
    cmp::Ordering,
    collections::{BTreeMap, HashMap, HashSet},
    rc::{Rc, Weak},
};

#[cfg(all(feature = "jit", not(target_family = "wasm")))]
mod emit;
mod image;
mod observation;

/// A place in the source, for the evaluator.
type At = Rc<(ModuleId, Node)>;

enum Code {
    Constant(Value),
    /// A parameter or loop variable, `up` frames out.
    Read(usize, usize),
    /// A block definition. Its code runs once, when something first reads it.
    Demand(usize, usize, Rc<Definition>),
    /// A module definition, kept between calls.
    Global(usize),
    /// A function as a value, with the frame `up` levels out.
    Closure(usize, usize),
    Call(Callee, Vec<Code>, At),
    /// A call of a small function, whose code stands in the caller's.
    Inline(Box<Inline>),
    Iterate(Callee, Box<[Code; 2]>, At),
    Native(Native, Vec<Code>, At),
    /// A list with these items at its end.
    Append(Box<Code>, Vec<Code>, At),
    /// A value with a declared type.
    Typed(Box<Code>, Box<Check>, ModuleId),
    /// A function called for each item of a list, and the call as the code of
    /// a loop in a frame with the function and the item.
    Map(Box<[Code; 2]>, Box<Hot>, At),
    /// An operator that only the evaluator knows, on operands from here.
    Combine(Box<[Code; 2]>, At),
    /// Code for the evaluator, with the names that it reads from here.
    Outside(Vec<(Rc<str>, Code)>, At),
    /// A name such as `sh::path`, kept once it gave an IRI.
    Name(OnceCell<Value>, At),
    /// A condition with its two arms, and the place of the condition.
    If(Box<[Code; 3]>, At),
    /// Forget what these definitions answered when this place ran before.
    Fresh(Vec<usize>, Box<Code>),
    List(Vec<Code>),
    Tuple(Vec<Code>),
    Record(Rc<Vec<String>>, Vec<Code>),
    /// The fields of records with some more.
    Extend(Vec<Code>, Rc<Vec<String>>, Vec<Code>),
    Member(Box<Code>, String, Rc<Near>, At),
    /// A value and a key, with the place of the key.
    Index(Box<[Code; 2]>, At),
    /// A value with several keys, which feature cells need all at once.
    Keys(Box<Code>, Vec<(Code, At)>, At),
    Not(Box<Code>, At),
    Negative(Box<Code>, At),
    Positive(Box<Code>, At),
    /// Both operands, with the answer that the left one alone can decide.
    Gate(bool, Box<[Code; 2]>, At),
    Equal(bool, Box<[Code; 2]>, At),
    Order(Than, Box<[Code; 2]>, At),
    Arithmetic(Math, Box<[Code; 2]>, At),
    /// The whole part of a quotient, with the places of the division and the call.
    Floor(Box<[Code; 2]>, At, At),
    /// Whether the right operand holds whenever the left one does.
    Implies(Box<[Code; 2]>, At),
    /// A matrix product. The names are those that the right operand reads,
    /// because a product with a transposed matrix is one step.
    Product(Box<[Code; 2]>, Vec<(Rc<str>, Code)>, At),
    /// Nested arithmetic, with those of its innermost operands that are names.
    /// Tensors go through all of its steps at once.
    Nested(Box<Code>, Vec<Code>, At),
    Within(Box<[Code; 2]>, At),
    /// Loop variables and guards from left to right, then the element.
    Collect(Vec<Clause>, Box<Hot>),
    /// A loop that calls a body for each item and joins the lists it gives.
    Steps(Box<Code>, usize, At),
}

#[derive(Clone, Copy)]
enum Math {
    Add,
    Subtract,
    Multiply,
    Divide,
}

impl Code {
    fn map(parts: Box<[Self; 2]>, at: At) -> Self {
        let callee = Callee::Value(Box::new(Self::Read(0, 0)));
        let call = Self::Call(callee, vec![Self::Read(0, 1)], at.clone());
        Self::Map(parts, Box::new(call.into()), at)
    }
}

impl Math {
    fn op(self) -> Op {
        match self {
            Self::Add => Op::Add,
            Self::Subtract => Op::Sub,
            Self::Multiply => Op::Mul,
            Self::Divide => Op::Div,
        }
    }

    fn apply(self, a: i64, b: i64) -> Option<i64> {
        match self {
            Self::Add => a.checked_add(b),
            Self::Subtract => a.checked_sub(b),
            Self::Multiply => a.checked_mul(b),
            // Other quotients are fractions.
            Self::Divide if a.checked_rem(b) == Some(0) => Some(a / b),
            Self::Divide => None,
        }
    }
}

/// The largest whole number that is not above `a / b`.
fn floor(a: i64, b: i64) -> Option<i64> {
    let below = a.checked_rem(b)? != 0 && (a < 0) != (b < 0);
    Some(a / b - i64::from(below))
}

#[derive(Clone, Copy)]
enum Than {
    Less,
    AtMost,
    More,
    AtLeast,
}

impl Than {
    fn holds<T: PartialOrd>(self, a: T, b: T) -> bool {
        match self {
            Self::Less => a < b,
            Self::AtMost => a <= b,
            Self::More => a > b,
            Self::AtLeast => a >= b,
        }
    }
}

struct Inline {
    /// The function, for the report of a failure.
    callee: Callee,
    args: Vec<Code>,
    at: At,
    /// Where each argument goes. The code reads the others where they are.
    places: Vec<Option<usize>>,
    code: Code,
}

/// Code that may run often without being a function of its own.
struct Hot {
    code: Code,
    #[cfg(all(feature = "jit", not(target_family = "wasm")))]
    machine: emit::Slot,
    #[cfg(all(feature = "jit", not(target_family = "wasm")))]
    typed: emit::typed::Slot,
}

impl From<Code> for Hot {
    fn from(code: Code) -> Self {
        Self {
            code,
            #[cfg(all(feature = "jit", not(target_family = "wasm")))]
            machine: emit::Slot::default(),
            #[cfg(all(feature = "jit", not(target_family = "wasm")))]
            typed: emit::typed::Slot::default(),
        }
    }
}

struct Definition {
    id: BindingId,
    /// How many definitions can wait for one another below it.
    height: usize,
    code: Hot,
    at: At,
}

enum Clause {
    Each(usize, Code, At),
    Guard(Hot, At),
}

enum Callee {
    /// A function of a module.
    Routine(usize),
    /// A function of a block, `up` frames out.
    Local(usize, usize),
    /// A function that only the evaluator can call.
    Foreign(BindingId),
    Value(Box<Code>),
}

#[derive(Clone, Copy)]
enum Native {
    Count,
    Concat,
    Take,
    Sum,
    Most(Ordering),
    Best(Ordering),
    Arange,
    Format,
    Portable(&'static str),
    /// Rounds a quotient of names down. Of other quotients it is `Code::Floor`.
    Floor,
    /// `Float32(x)` and `Float64(x)`.
    Float(Precision),
    Other,
}

/// A function body. The first places of its frame hold the arguments.
#[derive(Default)]
struct Body {
    /// The module function that it comes from. A block's functions have none.
    id: Option<BindingId>,
    parameters: usize,
    /// The types that a module function declares.
    declared: Option<Declared>,
    places: Cell<usize>,
    /// Runs until the function is lowered again, with the small functions that
    /// it calls in its code. Most functions of a short program never get there.
    plain: Cell<u32>,
    /// Where the saved code of a shipped program has this function.
    saved: Option<image::Part>,
    /// Nothing until the first run, then `None` if lowering refused.
    code: OnceCell<Option<Code>>,
    #[cfg(all(feature = "jit", not(target_family = "wasm")))]
    machine: emit::Slot,
    #[cfg(all(feature = "jit", not(target_family = "wasm")))]
    typed: emit::typed::Slot,
}

/// Declared types that are plain names such as `Int`. The evaluator checks
/// them, because the report lists each check.
#[derive(Default)]
struct Declared {
    parameters: Vec<(usize, Check)>,
    result: Option<Check>,
    /// Whether machine code could take these arguments.
    numeric: bool,
}

/// A check of one variable against its declared type.
struct Check {
    ty: Type,
    name: String,
    annotation: Node,
    /// The place that the report gives.
    site: OnceCell<String>,
    full: super::checks::Full,
}

impl Check {
    fn source(&self) -> Node {
        self.annotation.first_child().expect("a type")
    }

    /// Whether the report lists no more successes of this check. Not known
    /// until the evaluator made one.
    fn unreported(&self, checks: &super::checks::Checks) -> bool {
        let site = self.site.get();
        site.is_some_and(|site| checks.full(site, &self.name, &self.full))
    }

    /// Whether a value certainly has the declared type.
    fn holds(&self, v: &Value) -> bool {
        matches!(
            (&self.ty, v),
            (Type::Primitive("Int"), Value::Integer(_))
                | (Type::Primitive("Bool"), Value::Bool(_))
                | (Type::Primitive("String"), Value::String(_))
        )
    }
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
    home: Home,
}

/// The block whose definitions the code of a run reads, with its instance.
type Home = Option<(ModuleId, Instance)>;

impl Closure {
    pub fn arity(&self) -> usize {
        self.body.parameters
    }

    /// The definition that it comes from, unless it is a lambda.
    pub fn binding(&self) -> Option<BindingId> {
        self.body.id
    }
}

/// Frames that function values keep. A frame can hold such a value itself,
/// so dropping these empties them.
#[derive(Default)]
pub(super) struct Frames(Vec<Weak<Frame>>);

impl Frames {
    /// Take over the frames of functions that outlive their run.
    fn keep(&mut self, mut more: Self) {
        if self.0.len() >= 1024 && self.0.len().is_power_of_two() {
            self.0.retain(|f| f.strong_count() != 0);
        }
        self.0.append(&mut more.0);
    }
}

impl Drop for Frames {
    fn drop(&mut self) {
        for frame in self.0.iter().filter_map(Weak::upgrade) {
            let places = std::mem::take(&mut *frame.places.borrow_mut());
            drop(places);
        }
    }
}

/// A module definition. A program without an evaluator keeps its value here.
struct Global {
    id: BindingId,
    body: Rc<Body>,
    place: RefCell<Place>,
}

/// The functions of one program that were lowered so far.
#[derive(Default)]
pub(super) struct Pool {
    /// Whether an evaluator stands by for everything else.
    hosted: bool,
    /// Whether the program passed the checks before its first call. Later
    /// calls also skip the calls that warm a function up.
    pub checked: Cell<bool>,
    bodies: RefCell<Vec<Rc<Body>>>,
    known: RefCell<HashMap<BindingId, usize>>,
    globals: RefCell<Vec<Rc<Global>>>,
    global: RefCell<HashMap<BindingId, usize>>,
    /// Expressions that the evaluator reached, by their local names.
    snippets: RefCell<HashMap<(ModuleId, Node), Vec<Snippet>>>,
    /// Equal constants share their characters, so comparing them is quick.
    texts: RefCell<HashMap<String, Text>>,
    /// Functions that no caller gains from copying in.
    apart: RefCell<HashSet<BindingId>>,
    /// Whether functions are lowered once, with all that a second time adds.
    whole: bool,
    /// The code of a shipped program, lowered when Ebo was built.
    saved: Option<image::Saved>,
}

/// An expression as the body of a function of the names that it can read.
struct Snippet {
    names: Vec<Rc<str>>,
    /// Nothing if the evaluator has to take it.
    body: Option<Rc<Body>>,
}

/// Runs that are worth lowering a function twice.
const AGAIN: u32 = 200;

/// Calls that a problem names.
const NAMED: usize = 16;

impl Pool {
    pub fn hosted() -> Self {
        Self {
            hosted: true,
            ..Self::default()
        }
    }

    fn add(&self, body: Body) -> usize {
        let mut bodies = self.bodies.borrow_mut();
        bodies.push(Rc::new(body));
        bodies.len() - 1
    }

    fn body(&self, at: usize) -> Rc<Body> {
        self.bodies.borrow()[at].clone()
    }

    fn routine(&self, program: &Program, id: BindingId) -> Option<usize> {
        if let Some(&known) = self.known.borrow().get(&id) {
            return Some(known);
        }
        if program.binding(id).kind != KindOfBinding::Function {
            return None;
        }
        let at = self.add(Body {
            id: Some(id),
            parameters: parameters(program, id)?.len(),
            declared: declared(program, id),
            plain: Cell::new(if self.whole { 0 } else { AGAIN }),
            ..Body::default()
        });
        self.known.borrow_mut().insert(id, at);
        Some(at)
    }

    /// Later calls get a new body. Those that run now keep this one.
    #[cold]
    fn renew(&self, program: &Program, body: &Body) {
        if let Some(id) = body.id
            && let Some(&at) = self.known.borrow().get(&id)
        {
            self.bodies.borrow_mut()[at] = Rc::new(Body {
                id: body.id,
                parameters: body.parameters,
                declared: declared(program, id),
                ..Body::default()
            });
        }
    }

    fn global(&self, id: BindingId) -> usize {
        if let Some(&known) = self.global.borrow().get(&id) {
            return known;
        }
        let mut globals = self.globals.borrow_mut();
        globals.push(Rc::new(Global {
            id,
            body: Rc::new(Body {
                id: Some(id),
                ..Body::default()
            }),
            place: RefCell::new(Place::Empty),
        }));
        self.global.borrow_mut().insert(id, globals.len() - 1);
        globals.len() - 1
    }
}

impl Body {
    fn code(&self, program: Linked, pool: &Pool) -> Option<&Code> {
        self.code
            .get_or_init(|| match (&pool.saved, &self.saved) {
                (Some(saved), Some(part)) => saved.code(part),
                _ => lower(&program, pool, self),
            })
            .as_ref()
    }
}

/// The program of a run. A shipped one is linked only if its saved code cannot
/// give the answer.
#[derive(Clone, Copy)]
enum Linked<'r> {
    Now(&'r Program),
    Later(&'r Shipped),
}

impl std::ops::Deref for Linked<'_> {
    type Target = Program;
    fn deref(&self) -> &Program {
        match self {
            Self::Now(program) => program,
            Self::Later(shipped) => shipped.program(),
        }
    }
}

// ---- Lowering ----

/// One level of names, innermost last.
struct Scope {
    names: FxHashMap<String, usize>,
    /// The module or block whose definitions are visible here.
    module: Option<ModuleId>,
    /// Places of the definitions of a block.
    definitions: HashMap<BindingId, usize>,
    /// The frame that holds the places of this level.
    frame: usize,
    /// What the names stand for, if that is known already.
    constant: Option<Value>,
}

struct Lowering<'p> {
    program: &'p Program,
    pool: &'p Pool,
    scopes: Vec<Scope>,
    /// Places used in each open frame.
    frames: Vec<usize>,
    /// Bodies of local functions, which may call themselves.
    local: HashMap<BindingId, usize>,
    values: HashMap<BindingId, Rc<Definition>>,
    open: Vec<BindingId>,
    /// Functions whose code is being put into their caller's.
    inlined: Vec<BindingId>,
    /// Loops and functions around this code, and one more if it runs often. Other
    /// code only calls functions, which is faster to prepare.
    often: usize,
    /// Syntax nodes that this added.
    growth: usize,
    /// Whether the code works on more than numbers.
    shaped: bool,
    /// The largest height of the definitions that were read.
    height: usize,
}

/// The names of the parameters of a function that takes one group of them.
fn parameters(program: &Program, id: BindingId) -> Option<Vec<String>> {
    let b = program.binding(id);
    let mut groups = b
        .statement
        .children()
        .filter(|n| n.kind() == Kind::Parameters);
    let group = groups.next()?;
    if groups.next().is_some() {
        return None;
    }
    group
        .children()
        .map(|p| Some(p.first_token()?.text().to_owned()))
        .collect()
}

/// Whether a declaration states a type, which the evaluator has to check.
fn annotated(program: &Program, id: BindingId) -> bool {
    let b = program.binding(id);
    b.annotation().is_some()
        || b.statement
            .children()
            .filter(|n| n.kind() == Kind::Parameters)
            .any(|n| n.descendants().any(|n| n.kind() == Kind::Annotation))
}

/// The check that an annotation asks for, if its type is a plain name.
fn check(program: &Program, owner: ModuleId, annotation: Node, name: &str) -> Option<Check> {
    let source = annotation.first_child()?;
    if source.kind() != Kind::Reference {
        return None;
    }
    let ty = Type::primitive(&program.native(owner, &source)?)?;
    (ty != Type::Primitive("Type")).then(|| Check {
        ty,
        name: name.to_owned(),
        annotation,
        site: OnceCell::new(),
        full: Default::default(),
    })
}

/// The declared types of a module function, if all are plain names.
fn declared(program: &Program, id: BindingId) -> Option<Declared> {
    let b = program.binding(id);
    let names = parameters(program, id)?;
    // A parameter may hide the name of a type.
    let typed = |annotation: Node, name: &str| {
        check(program, b.owner, annotation, name)
            .filter(|c| !names.iter().any(|n| *n == c.source().text().to_string()))
    };
    let mut found = Declared {
        numeric: true,
        ..Declared::default()
    };
    let group = b
        .statement
        .children()
        .find(|n| n.kind() == Kind::Parameters)?;
    for (i, parameter) in group.children().enumerate() {
        if let Some(annotation) = parameter.first_child() {
            let check = typed(annotation, &names[i])?;
            found.numeric &= matches!(
                check.ty,
                Type::Primitive("Int" | "Bool" | "Float32" | "Float64")
            );
            found.parameters.push((i, check));
        }
    }
    if let Some(annotation) = b.annotation() {
        found.result = Some(typed(annotation, b.name.text())?);
    }
    Some(found)
}

/// Lower an expression of a module that reads some local names.
fn snippet(
    program: &Program,
    pool: &Pool,
    owner: ModuleId,
    node: &Node,
    names: &[Rc<str>],
) -> Option<Rc<Body>> {
    let names: Vec<_> = names.iter().map(|n| n.to_string()).collect();
    let parameters = names.len();
    let (code, places) = Lowering::new(program, pool, owner).function(names, node)?;
    // The evaluator would hand such code straight back.
    if let Code::Outside(_, at) | Code::Name(_, at) = &code
        && at.1 == *node
    {
        return None;
    }
    Some(Rc::new(Body {
        parameters,
        places: Cell::new(places),
        code: OnceCell::from(Some(code)),
        ..Body::default()
    }))
}

/// Lower a definition of a module, which sees nothing but its module.
fn lower(program: &Program, pool: &Pool, body: &Body) -> Option<Code> {
    let id = body.id?;
    let b = program.binding(id);
    if !pool.hosted && annotated(program, id) {
        return None;
    }
    let mut lowering = Lowering::new(program, pool, b.owner);
    lowering.often = usize::from(body.plain.get() == 0);
    let names = match b.kind {
        KindOfBinding::Function => parameters(program, id)?,
        KindOfBinding::Value => vec![],
        _ => return None,
    };
    let (code, places) = lowering.function(names, &b.body()?)?;
    body.places.set(places);
    Some(code)
}

impl<'p> Lowering<'p> {
    fn new(program: &'p Program, pool: &'p Pool, owner: ModuleId) -> Self {
        Self {
            program,
            pool,
            scopes: vec![Scope {
                names: FxHashMap::default(),
                module: Some(owner),
                definitions: HashMap::new(),
                frame: 0,
                constant: None,
            }],
            frames: vec![],
            local: HashMap::new(),
            values: HashMap::new(),
            open: vec![],
            inlined: vec![],
            often: 1,
            growth: 0,
            shaped: false,
            height: 0,
        }
    }

    fn at(&self, node: &Node) -> At {
        let owner = self.scopes[0].module.expect("a module");
        Rc::new((owner, node.clone()))
    }

    fn function(&mut self, names: Vec<String>, source: &Node) -> Option<(Code, usize)> {
        self.function_with(names, |l| l.code(source))
    }

    /// A function in a function, which is often there for a loop.
    fn inner_function(&mut self, names: Vec<String>, source: &Node) -> Option<(Code, usize)> {
        self.often += 1;
        let found = self.function(names, source);
        self.often -= 1;
        found
    }

    fn function_with(
        &mut self,
        names: Vec<String>,
        body: impl FnOnce(&mut Self) -> Option<Code>,
    ) -> Option<(Code, usize)> {
        self.frames.push(names.len());
        self.scopes.push(Scope {
            names: names.into_iter().enumerate().map(|(i, n)| (n, i)).collect(),
            module: None,
            definitions: HashMap::new(),
            frame: self.frames.len(),
            constant: None,
        });
        let code = body(self)?;
        self.scopes.pop();
        Some((code, self.frames.pop()?))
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
        stack::roomy(|| {
            let depth = (self.scopes.len(), self.frames.len(), self.open.len());
            let code = self.expression(node);
            if code.is_none() {
                self.scopes.truncate(depth.0);
                self.frames.truncate(depth.1);
                self.open.truncate(depth.2);
                return self.outside(node);
            }
            code
        })
    }

    /// Leave an expression to the evaluator. The names that it reads from this
    /// function become its local names.
    fn outside(&mut self, node: &Node) -> Option<Code> {
        let inner = self.scopes.iter().rev().find_map(|s| s.module)?;
        let blocks = || node.descendants().any(|n| n.kind() == Kind::Block);
        if !self.pool.hosted || Some(inner) != self.scopes[0].module && blocks() {
            return None;
        }
        // Such code may skip a definition, which could then run forever.
        let certain = !node.descendants().any(|n| match n.kind() {
            Kind::Choice | Kind::Lambda | Kind::Generator | Kind::Block => true,
            Kind::Call => n
                .first_child()
                .is_some_and(|head| self.native(&head).as_deref() == Some("if")),
            Kind::Binary => matches!(
                super::expr::infix(&n).kind(),
                Kind::Amp | Kind::Pipe | Kind::Implies
            ),
            _ => false,
        });
        let mut names: Vec<(Rc<str>, Code)> = vec![];
        let tokens = node.descendants_with_tokens();
        for token in tokens.filter_map(|n| n.into_token()) {
            if !matches!(token.kind(), Kind::Name | Kind::Path | Kind::Capture) {
                continue;
            }
            let parent = token.parent()?;
            if parent.kind() == Kind::NamedArgument {
                continue;
            }
            let text = token.text();
            let base = text.strip_prefix('$').unwrap_or(text);
            let base = ebo_syntax::first_part(base);
            if base.is_empty() || names.iter().any(|(known, _)| **known == *base) {
                continue;
            }
            let code = match self.target(&parent, base) {
                Some(Found::Place(frame, at)) => Code::Read(self.up(frame), at),
                Some(Found::Constant(v)) => Code::Constant(v),
                Some(Found::Definition(id)) => {
                    let b = self.program.binding(id);
                    let calls = |n: Node| {
                        n.kind() == Kind::Call && self.native(&n.first_child().unwrap()).is_none()
                    };
                    if b.kind == KindOfBinding::Function
                        || !certain && b.body()?.descendants().any(calls)
                    {
                        return None;
                    }
                    self.definition(id)?
                }
                _ => continue,
            };
            names.push((base.into(), code));
        }
        if names.is_empty() && node.kind() == Kind::Reference && !self.inner(inner) {
            return Some(Code::Name(OnceCell::new(), self.at(node)));
        }
        Some(Code::Outside(names, self.at(node)))
    }

    fn expression(&mut self, node: &Node) -> Option<Code> {
        self.shaped |= matches!(
            node.kind(),
            Kind::Select | Kind::Record | Kind::List | Kind::Tuple | Kind::Index
        ) || node.kind() == Kind::Literal
            && node.first_token()?.kind() == Kind::StringLit;
        Some(match node.kind() {
            Kind::Group => self.code(&node.first_child()?)?,
            Kind::Literal if node.first_child().is_none() => {
                let token = node.first_token()?;
                Code::Constant(match token.kind() {
                    Kind::Bool => Value::Bool(token.text() == "true"),
                    Kind::Number => match token.text().parse() {
                        Ok(n) => Value::Integer(n),
                        Err(_) => Value::from_atom(crate::exact::parse_number(token.text()).ok()?),
                    },
                    Kind::StringLit => {
                        let text = ebo_modules::string(node)?;
                        let mut texts = self.pool.texts.borrow_mut();
                        let known = texts.entry(text);
                        let shared = known.or_insert_with_key(|text| text.as_str().into());
                        Value::String(shared.clone())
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
                    code = Code::Member(Box::new(code), part.into(), Rc::default(), self.at(node));
                }
                code
            }
            Kind::Index if !super::features::optional(node) => {
                let mut parts = node.children();
                let head = parts.next()?;
                // Another name for a type builds a tensor too.
                if self.native(&head).is_some() || self.by_name(&head) {
                    return None;
                }
                let base = self.code(&head)?;
                let mut keys = vec![];
                for key in parts {
                    keys.push((self.code(&key)?, self.at(&key)));
                }
                if keys.len() == 1 {
                    let (key, at) = keys.pop()?;
                    Code::Index(Box::new([base, key]), at)
                } else {
                    Code::Keys(Box::new(base), keys, self.at(node))
                }
            }
            Kind::List if node.children().any(|n| n.kind() == Kind::Generator) => {
                self.collect(node)?
            }
            Kind::List => {
                let items = self.all(node.children())?;
                if items.is_empty() && !self.pool.hosted {
                    Code::Constant(Value::List(vec![].into()))
                } else {
                    Code::List(items)
                }
            }
            Kind::Tuple if node.children().all(|n| n.kind() != Kind::Spread) => {
                Code::Tuple(self.all(node.children())?)
            }
            Kind::Record => {
                let (mut fields, mut spreads) = (vec![], vec![]);
                for child in node.children() {
                    if child.kind() == Kind::Spread && !self.pool.hosted {
                        spreads.push(self.code(&child.first_child()?)?);
                        continue;
                    }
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
                let names = super::values::shared(&names);
                match spreads.is_empty() {
                    true => Code::Record(names, codes),
                    false => Code::Extend(spreads, names, codes),
                }
            }
            Kind::Choice => self.choice(node.children())?,
            Kind::Lambda => {
                let name = node.first_token()?.text().to_owned();
                let (code, places) = self.inner_function(vec![name], &node.first_child()?)?;
                Code::Closure(
                    0,
                    self.pool.add(Body {
                        parameters: 1,
                        places: Cell::new(places),
                        code: OnceCell::from(Some(code)),
                        ..Body::default()
                    }),
                )
            }
            Kind::Unary => {
                let value = Box::new(self.code(&node.first_child()?)?);
                match node.first_token()?.kind() {
                    Kind::Bang => Code::Not(value, self.at(node)),
                    Kind::Minus => Code::Negative(value, self.at(node)),
                    _ if self.pool.hosted => Code::Positive(value, self.at(node)),
                    _ => return None,
                }
            }
            Kind::Binary => {
                let code = self.binary(node)?;
                match super::fuse::operands(node) {
                    Some(leaves) if self.pool.hosted => {
                        let names = leaves
                            .into_iter()
                            .filter(|n| matches!(n.kind(), Kind::Reference | Kind::Select));
                        let mut names = self.all(names)?;
                        names.retain(readable);
                        if names.is_empty() {
                            code
                        } else {
                            Code::Nested(Box::new(code), names, self.at(node))
                        }
                    }
                    _ => code,
                }
            }
            Kind::Block => self.block(node)?,
            Kind::Call => self.call(node)?,
            _ => return None,
        })
    }

    fn binary(&mut self, node: &Node) -> Option<Code> {
        let op = super::expr::infix(node);
        // Types combine without becoming values.
        if matches!(op.kind(), Kind::Amp | Kind::Pipe)
            && node.children().any(|part| {
                let native = self.native(&part);
                native.is_some_and(|name| Type::primitive(&name).is_some())
            })
        {
            return None;
        }
        let pair = self.pair(node)?;
        let at = self.at(node);
        Some(match (op.kind(), op.text()) {
            (Kind::Amp, _) => Code::Gate(false, pair, at),
            (Kind::Pipe, _) => Code::Gate(true, pair, at),
            (Kind::Implies, _) if self.pool.hosted => Code::Implies(pair, at),
            (Kind::At, _) if self.pool.hosted => {
                let right = node.last_child()?;
                let head = right.first_child();
                let transposed = right.kind() == Kind::Call
                    && head.and_then(|h| self.native(&h)).as_deref() == Some("transpose");
                match transposed.then(|| self.outside(&right)) {
                    None => Code::Combine(pair, at),
                    Some(Some(Code::Outside(names, _))) => Code::Product(pair, names, at),
                    Some(_) => return None,
                }
            }
            (Kind::Plus, _) => Code::Arithmetic(Math::Add, pair, at),
            (Kind::Minus, _) => Code::Arithmetic(Math::Subtract, pair, at),
            (Kind::Star, _) => Code::Arithmetic(Math::Multiply, pair, at),
            (Kind::Slash, _) => Code::Arithmetic(Math::Divide, pair, at),
            (Kind::Caret | Kind::Range, _) => Code::Combine(pair, at),
            (Kind::In, _) => {
                let mut pair = pair;
                let domain = self.native(&node.last_child()?);
                if let Some(d) = domain.and_then(|name| crate::exact::Domain::named(&name)) {
                    let domain = crate::exact::Atom::Domain(d);
                    pair[1] = Code::Constant(Value::Exact(Box::new(domain)));
                } else if let Code::List(items) = &pair[1]
                    && let Some(items) = constants(items)
                {
                    pair[1] = Code::Constant(Value::List(items.into()));
                }
                Code::Within(pair, at)
            }
            (Kind::Compare, "==") => Code::Equal(true, pair, at),
            (Kind::Compare, "!=") => Code::Equal(false, pair, at),
            (Kind::Compare, "<") => Code::Order(Than::Less, pair, at),
            (Kind::Compare, "<=") => Code::Order(Than::AtMost, pair, at),
            (Kind::Compare, ">") => Code::Order(Than::More, pair, at),
            (Kind::Compare, ">=") => Code::Order(Than::AtLeast, pair, at),
            _ => return None,
        })
    }

    fn choice(&mut self, mut arms: impl Iterator<Item = Node>) -> Option<Code> {
        let parts = [arms.next()?, arms.next()?, arms.next()?];
        if arms.next().is_some() {
            return None;
        }
        Some(Code::If(
            Box::new([
                self.code(&parts[0])?,
                self.code(&parts[1])?,
                self.code(&parts[2])?,
            ]),
            self.at(&parts[0]),
        ))
    }

    fn block(&mut self, node: &Node) -> Option<Code> {
        let owner = self.scopes.iter().rev().find_map(|s| s.module)?;
        let child = *self.program.module(owner).blocks.get(&node.text_range())?;
        let mut result = None;
        let mut scope = Scope {
            names: FxHashMap::default(),
            module: Some(child),
            definitions: HashMap::new(),
            frame: self.frames.len(),
            constant: None,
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
            if b.owner != child {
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
        self.often += 1;
        let code = self.each(node);
        self.often -= 1;
        code
    }

    fn each(&mut self, node: &Node) -> Option<Code> {
        let mut parts = node.children();
        let element = parts.next()?;
        // A function made in the loop keeps the variables of its own step.
        if node
            .descendants()
            .any(|n| matches!(n.kind(), Kind::Lambda | Kind::Parameters))
        {
            let clauses: Vec<_> = parts.collect();
            return self.stepwise(&element, &clauses);
        }
        let mut clauses = vec![];
        let depth = self.scopes.len();
        for clause in parts {
            let value = self.code(&clause.first_child()?)?;
            if clause.kind() == Kind::Guard {
                clauses.push(Clause::Guard(value.into(), self.at(&clause)));
                continue;
            }
            let name = loop_variable(clause.clone())?;
            let at = self.place();
            clauses.push(Clause::Each(at, value, self.at(&clause)));
            self.scopes.push(Scope {
                names: FxHashMap::from_iter([(name, at)]),
                module: None,
                definitions: HashMap::new(),
                frame: self.frames.len(),
                constant: None,
            });
        }
        let element = self.code(&element)?;
        self.scopes.truncate(depth);
        Some(Code::Collect(clauses, Box::new(element.into())))
    }

    /// A loop whose every step has a frame of its own.
    fn stepwise(&mut self, element: &Node, clauses: &[Node]) -> Option<Code> {
        let Some((clause, rest)) = clauses.split_first() else {
            return Some(Code::List(vec![self.code(element)?]));
        };
        let value = self.code(&clause.first_child()?)?;
        if clause.kind() == Kind::Guard {
            let inner = self.stepwise(element, rest)?;
            return Some(Code::If(
                Box::new([value, inner, Code::List(vec![])]),
                self.at(clause),
            ));
        }
        let name = loop_variable(clause.clone())?;
        let (code, places) = self.function_with(vec![name], |l| l.stepwise(element, rest))?;
        let body = self.pool.add(Body {
            parameters: 1,
            places: Cell::new(places),
            code: OnceCell::from(Some(code)),
            ..Body::default()
        });
        Some(Code::Steps(Box::new(value), body, self.at(clause)))
    }

    /// Whether a module is a block of another.
    fn inner(&self, module: ModuleId) -> bool {
        self.program.module(module).parent.is_some()
    }

    /// What a name means here.
    fn target(&self, node: &Node, path: &str) -> Option<Found> {
        // Most paths are one name, and a character is found faster than a text.
        let base = match path.find(':') {
            Some(_) => ebo_syntax::first_part(path),
            None => path,
        };
        if base.is_empty() || base.starts_with(['$', '<', '?', '_']) && !ebo_name(base) {
            return None;
        }
        let whole = base.len() == path.len();
        for scope in self.scopes.iter().rev() {
            if let Some(&at) = scope.names.get(base) {
                if let Some(v) = &scope.constant {
                    return Some(Found::Constant(v.clone()));
                }
                return Some(Found::Place(scope.frame, at));
            }
            let Some(m) = scope.module else { continue };
            let module = self.program.module(m);
            if !module.locals.contains_key(base) && !module.opens.contains_key(base) {
                continue;
            }
            let id = self.program.lexical(m, base, node).ok()??;
            let b = self.program.binding(id);
            if m == self.scopes[0].module? && self.inner(m) {
                break;
            }
            if b.owner == m && module.parent.is_some() {
                return Some(Found::Definition(id));
            }
            if whole && b.owner == m && b.body().is_some() {
                return Some(Found::Module(id));
            }
            break;
        }
        let owner = self.scopes.first()?.module?;
        if node.kind() == Kind::Reference
            && node.first_token()?.text() == path
            && let Some((id, names)) = self.program.field(owner, node)
        {
            return Some(Found::Field(id, names));
        }
        match self.program.resolve_name(owner, path, node).ok()? {
            // Each instance of a block has definitions of its own.
            Target::Declaration(id) if self.inner(self.program.binding(id).owner) => {
                let b = self.program.binding(id);
                let calls = b.kind == KindOfBinding::Function && b.owner == owner;
                calls.then_some(Found::Module(id))
            }
            Target::Declaration(id) => Some(Found::Module(id)),
            Target::Standard(Standard::Declaration(name)) => Some(Found::Native(*name)),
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
            Found::Field(id, names) => {
                let b = self.program.binding(id);
                if self.inner(b.owner) || !self.pool.hosted && b.kind != KindOfBinding::Value {
                    return None;
                }
                let mut code = Code::Global(self.pool.global(id));
                self.shaped = true;
                for part in names.split("::").filter(|part| !part.is_empty()) {
                    code = Code::Member(Box::new(code), part.into(), Rc::default(), self.at(node));
                }
                return Some(code);
            }
            Found::Place(frame, at) => (Code::Read(self.up(frame), at), true),
            Found::Constant(v) => (Code::Constant(v), true),
            Found::Definition(id) => (self.definition(id)?, true),
            Found::Module(id) => (
                match self.program.binding(id).kind {
                    KindOfBinding::Function if self.inner(self.program.binding(id).owner) => {
                        return None;
                    }
                    KindOfBinding::Function => {
                        Code::Constant(Value::Function(self.program.binding(id).owner, id))
                    }
                    KindOfBinding::Value => Code::Global(self.pool.global(id)),
                    _ if self.pool.hosted => Code::Global(self.pool.global(id)),
                    _ => return None,
                },
                false,
            ),
            Found::Native(_) => return None,
        };
        if members {
            self.shaped |= path.contains("::");
            for part in path.split("::").skip(1) {
                code = Code::Member(Box::new(code), part.into(), Rc::default(), self.at(node));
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
            self.height = self.height.max(code.height);
            return Some(Code::Demand(up, at, code.clone()));
        }
        if self.open.contains(&id) {
            return None;
        }
        self.open.push(id);
        let source = self.program.binding(id).body()?;
        let others = std::mem::take(&mut self.height);
        let mut code = self.inside(id, |l| l.code(&source))?;
        let height = self.height + 1;
        self.height = height.max(others);
        self.open.pop();
        if let Some(annotation) = self.program.binding(id).annotation() {
            let name = self.program.binding(id).name.text();
            let check = check(self.program, owner, annotation, name)?;
            let ty = check.source();
            self.inside(id, |l| l.native(&ty))?;
            if !self.pool.hosted {
                return None;
            }
            code = Code::Typed(Box::new(code), Box::new(check), self.scopes[0].module?);
        }
        let at_source = self.at(&source);
        let code = Rc::new(Definition {
            id,
            height,
            code: code.into(),
            at: at_source,
        });
        self.values.insert(id, code.clone());
        Some(Code::Demand(up, at, code))
    }

    fn local_function(&mut self, id: BindingId) -> Option<usize> {
        if let Some(&body) = self.local.get(&id) {
            return Some(body);
        }
        let mut types = None;
        if annotated(self.program, id) {
            let mut found = declared(self.program, id).filter(|_| self.pool.hosted)?;
            found.numeric = false;
            let checks = found.parameters.iter().map(|(_, c)| c);
            for check in checks.chain(&found.result) {
                let ty = check.source();
                self.inside(id, |l| l.native(&ty))?;
            }
            types = Some(found);
        }
        let names = parameters(self.program, id)?;
        let at = self.pool.add(Body {
            id: Some(id),
            parameters: names.len(),
            declared: types,
            ..Body::default()
        });
        self.local.insert(id, at);
        let source = self.program.binding(id).body()?;
        let Some((code, places)) = self.inside(id, |l| l.inner_function(names, &source)) else {
            self.local.remove(&id);
            return None;
        };
        let body = self.pool.body(at);
        body.places.set(places);
        body.code.set(Some(code)).ok()?;
        Some(at)
    }

    fn callee(&mut self, head: &Node, arguments: usize) -> Option<Callee> {
        if head.kind() == Kind::Reference
            && let token = head.first_token()?
            && let Some(found) = self.target(head, token.text())
        {
            match found {
                Found::Module(id) if self.program.binding(id).kind == KindOfBinding::Function => {
                    if let Some(at) = self.pool.routine(self.program, id)
                        && let body = self.pool.body(at)
                        && body.parameters == arguments
                        && (!annotated(self.program, id)
                            || self.pool.hosted && body.declared.is_some())
                    {
                        return Some(Callee::Routine(at));
                    }
                    return self.pool.hosted.then_some(Callee::Foreign(id));
                }
                Found::Definition(id)
                    if self.program.binding(id).kind == KindOfBinding::Function
                        && !token.text().contains("::") =>
                {
                    let body = self.local_function(id)?;
                    let up = self.home(id)?;
                    return (self.pool.body(body).parameters == arguments)
                        .then_some(Callee::Local(up, body));
                }
                _ => {}
            }
        }
        Some(Callee::Value(Box::new(self.code(head)?)))
    }

    fn names_type(&self, node: &Node) -> bool {
        node.descendants().any(|n| {
            let native = self.native(&n);
            native.is_some_and(|name| Type::primitive(&name).is_some())
        })
    }

    /// Whether a call reads its arguments as syntax: that of a function with a
    /// `Type` parameter, and that of another name for a standard function.
    fn by_name(&self, head: &Node) -> bool {
        let mut head = head.clone();
        let mut owner = None;
        for _ in 0..32 {
            if head.kind() != Kind::Reference {
                return false;
            }
            let Some(token) = head.first_token() else {
                return false;
            };
            let found = match owner {
                None => self.target(&head, token.text()),
                Some(m) => match self.program.resolve_name(m, token.text(), &head) {
                    Ok(Target::Declaration(id)) => Some(Found::Module(id)),
                    Ok(Target::Standard(_)) => return true,
                    _ => None,
                },
            };
            let id = match found {
                Some(Found::Module(id) | Found::Definition(id)) => id,
                // The type of the record does not say how it reads arguments.
                Some(Found::Field(..)) => return true,
                _ => return false,
            };
            let b = self.program.binding(id);
            if b.kind == KindOfBinding::Function {
                let groups = b.statement.children();
                return groups
                    .filter(|n| n.kind() == Kind::Parameters)
                    .flat_map(|n| n.children().collect::<Vec<_>>())
                    .filter_map(|p| p.first_child()?.first_child())
                    .any(|ty| {
                        let native = self.program.native(b.owner, &ty);
                        native.as_deref() == Some("Type")
                    });
            }
            let Some(body) = b.body() else {
                return false;
            };
            head = body;
            owner = Some(b.owner);
        }
        false
    }

    /// The code of a small module function on these arguments, with the places
    /// for those that it cannot read where they are. A numeric function stays a
    /// call, which can run as machine code.
    fn inline(&mut self, routine: usize, args: &[Code]) -> Option<(Vec<Option<usize>>, Code)> {
        const NODES: usize = 60;
        const DEPTH: usize = 8;
        const GROWTH: usize = 4000;
        if self.often == 0 {
            return None;
        }
        let id = self.pool.body(routine).id?;
        let b = self.program.binding(id);
        let source = b.body()?;
        if self.inlined.len() == DEPTH
            || self.inlined.contains(&id)
            || self.pool.apart.borrow().contains(&id)
            || annotated(self.program, id)
            || self.program.module(b.owner).parent.is_some()
        {
            return None;
        }
        let mut nodes = 0;
        for n in source.descendants() {
            nodes += 1;
            if nodes > NODES || matches!(n.kind(), Kind::Lambda | Kind::Block | Kind::Generator) {
                self.pool.apart.borrow_mut().insert(id);
                return None;
            }
        }
        if self.growth + nodes > GROWTH {
            return None;
        }
        self.growth += nodes;
        let names = parameters(self.program, id)?;
        let here = self.frames.len();
        let mut scopes = vec![Scope {
            names: FxHashMap::default(),
            module: Some(b.owner),
            definitions: HashMap::new(),
            frame: 0,
            constant: None,
        }];
        let mut places = vec![];
        for (name, arg) in names.into_iter().zip(args) {
            let (frame, at, constant, place) = match arg {
                Code::Read(up, at) => (here - up, *at, None, None),
                Code::Constant(v) => (here, 0, Some(v.clone()), None),
                _ => {
                    let at = self.place();
                    (here, at, None, Some(at))
                }
            };
            places.push(place);
            scopes.push(Scope {
                names: FxHashMap::from_iter([(name, at)]),
                module: None,
                definitions: HashMap::new(),
                frame,
                constant,
            });
        }
        let scopes = std::mem::replace(&mut self.scopes, scopes);
        let shaped = std::mem::replace(&mut self.shaped, false);
        self.inlined.push(id);
        let code = self.code(&source);
        self.inlined.pop();
        let useful = self.shaped;
        self.shaped |= shaped;
        self.scopes = scopes;
        if code.is_some() && !useful {
            self.pool.apart.borrow_mut().insert(id);
        }
        Some((places, code.filter(|_| useful)?))
    }

    fn call(&mut self, node: &Node) -> Option<Code> {
        let mut parts = node.children();
        let head = parts.next()?;
        let mut args: Vec<_> = parts.collect();
        if args.iter().any(|n| n.kind() == Kind::NamedArgument)
            && let Some(Found::Module(id)) = self.target(&head, head.first_token()?.text())
            && head.kind() == Kind::Reference
            && let Some(names) = parameters(self.program, id)
        {
            args = in_order(&names, args)?;
        }
        if args
            .iter()
            .any(|n| matches!(n.kind(), Kind::NamedArgument | Kind::Spread))
        {
            return None;
        }
        let Some(name) = self.native(&head) else {
            if self.by_name(&head) {
                return None;
            }
            let callee = self.callee(&head, args.len())?;
            // A name such as `Int` is a type only where a type is expected.
            if matches!(callee, Callee::Value(_)) && args.iter().any(|n| self.names_type(n)) {
                return None;
            }
            let args = self.all(args.into_iter())?;
            let at = self.at(node);
            if let Callee::Routine(i) = callee
                && let Some((places, code)) = self.inline(i, &args)
            {
                return Some(Code::Inline(Box::new(Inline {
                    callee,
                    args,
                    at,
                    places,
                    code,
                })));
            }
            return Some(Code::Call(callee, args, at));
        };
        let native = match (name.as_str(), args.len()) {
            ("if", 3) => return self.choice(args.into_iter()),
            ("iterate", 3) => {
                let start = self.code(&args[0])?;
                let steps = self.code(&args[1])?;
                let callee = self.callee(&args[2], 2)?;
                // One run of a loop keeps the body that it starts with.
                if let Callee::Routine(i) = callee {
                    let body = self.pool.body(i);
                    if body.plain.replace(0) != 0 && body.code.get().is_some() {
                        self.pool.renew(self.program, &body);
                    }
                }
                return Some(Code::Iterate(
                    callee,
                    Box::new([start, steps]),
                    self.at(node),
                ));
            }
            ("map", 2) => {
                let parts = [self.code(&args[0])?, self.code(&args[1])?];
                return Some(Code::map(Box::new(parts), self.at(node)));
            }
            ("count", 1) => Native::Count,
            ("concat", _) => Native::Concat,
            ("take", 2) => Native::Take,
            ("sum", 1) => Native::Sum,
            ("max", 2) => Native::Most(Ordering::Greater),
            ("min", 2) => Native::Most(Ordering::Less),
            ("max", 1) => Native::Best(Ordering::Greater),
            ("min", 1) => Native::Best(Ordering::Less),
            ("arange", 1 | 3) => Native::Arange,
            ("format", _) => Native::Format,
            ("Float32", 1) if self.pool.hosted => Native::Float(Precision::Float32),
            ("Float64", 1) if self.pool.hosted => Native::Float(Precision::Float64),
            (name, n) => {
                let known = PORTABLE.iter().find(|p| **p == name);
                match known {
                    Some(known) if super::portable::signature(name)?.0 == n => {
                        Native::Portable(known)
                    }
                    _ if self.pool.hosted && eager(name, n) => Native::Other,
                    _ => return None,
                }
            }
        };
        let mut args = self.all(args.into_iter())?;
        if name == "floor" && matches!(args[..], [Code::Arithmetic(Math::Divide, ..)]) {
            let Some(Code::Arithmetic(_, parts, division)) = args.pop() else {
                unreachable!("just matched");
            };
            return Some(Code::Floor(parts, division, self.at(node)));
        }
        let quotient = |code: &Code| matches!(code, Code::Arithmetic(Math::Divide, ..));
        let native = match &args[..] {
            [Code::Nested(inner, ..)] if name == "floor" && quotient(inner) => Native::Floor,
            _ => native,
        };
        if let (Native::Concat, [_, Code::List(_)]) = (&native, &args[..])
            && let (Some(Code::List(items)), Some(list)) = (args.pop(), args.pop())
        {
            return Some(Code::Append(Box::new(list), items, self.at(node)));
        }
        Some(Code::Native(native, args, self.at(node)))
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
    "fromUtf8",
    "gcd",
    "get",
    "isNull",
    "join",
    "jsonKind",
    "lcm",
    "lexRegex",
    "lines",
    "lower",
    "matchesRegex",
    "null",
    "parseFloat",
    "parseInt",
    "parseJson",
    "put",
    "replace",
    "replaceRegex",
    "sha256",
    "sortOrder",
    "split",
    "termInfo",
    "toJson",
    "toUtf8",
    "trim",
    "uniqueKeys",
    "upper",
    "words",
];

/// The values of code that has nothing left to compute.
fn constants(codes: &[Code]) -> Option<Vec<Value>> {
    let known = codes.iter().map(|code| match code {
        Code::Constant(v) => Some(v.clone()),
        _ => None,
    });
    known.collect()
}

/// Whether code ends in something other than a call.
fn simple(code: &Code) -> bool {
    match code {
        Code::Call(..) => false,
        Code::If(parts, _) => simple(&parts[1]) && simple(&parts[2]),
        Code::Fresh(_, inner) => simple(inner),
        Code::Inline(call) => simple(&call.code),
        _ => true,
    }
}

/// Code that finds a value without computing it.
fn readable(code: &Code) -> bool {
    match code {
        Code::Read(..) | Code::Global(_) => true,
        Code::Member(base, ..) => readable(base),
        _ => false,
    }
}

fn loop_variable(clause: Node) -> Option<String> {
    let mut names = clause
        .children_with_tokens()
        .filter_map(|n| n.into_token())
        .filter(|t| t.kind() == Kind::Name);
    Some(names.nth(1)?.text().to_owned())
}

/// Whether a standard function reads its arguments as values, in order.
fn eager(name: &str, arguments: usize) -> bool {
    // Its argument can name a class, which belongs to the module that says so.
    // A request must happen once, and compiled code may run a call again.
    if name == "shapeOf" || name == "httpRequest" {
        return false;
    }
    super::portable::signature(name)
        .or_else(|| super::columns::signature(name))
        .or_else(|| super::binary::signature(name, arguments))
        .or_else(|| super::ordered::signature(name, arguments))
        .is_some_and(|(n, _)| n == arguments)
}

/// The arguments of a call in the order of the parameters.
fn in_order(names: &[String], args: Vec<Node>) -> Option<Vec<Node>> {
    let mut ordered = vec![None; names.len()];
    for (i, arg) in args.into_iter().enumerate() {
        let (at, value) = match arg.kind() {
            Kind::NamedArgument => {
                let label = arg.first_token()?;
                let at = names.iter().position(|n| n == label.text())?;
                (at, arg.first_child()?)
            }
            Kind::Spread => return None,
            _ => (i, arg),
        };
        if ordered.get_mut(at)?.replace(value).is_some() {
            return None;
        }
    }
    ordered.into_iter().collect()
}

enum Found {
    Constant(Value),
    Place(usize, usize),
    Definition(BindingId),
    Module(BindingId),
    /// Fields of a definition whose other fields can fail.
    Field(BindingId, String),
    Native(String),
}

fn ebo_name(text: &str) -> bool {
    text.starts_with('_') && !text.starts_with("_:")
}

// ---- Running ----

struct Run<'r, 'p> {
    program: Linked<'r>,
    pool: &'r Pool,
    host: Option<&'r mut Engine<'p>>,
    /// Values of module definitions, asked from the evaluator once a run.
    globals: Vec<Option<Value>>,
    /// The block definitions that are being computed.
    defining: Vec<BindingId>,
    /// Whether `why` wants each arithmetic step, so none may be skipped.
    traced: bool,
    /// Whether a debugger follows the calls of this run.
    watched: bool,
    observe_calls: bool,
    home: Home,
    /// Why the evaluator failed inside this run.
    problem: Option<Problem>,
    /// The function to name in the problem, called from outside this run.
    blamed: Option<BindingId>,
    /// Steps that one loop may take.
    limit: usize,
    fixed: usize,
    depth: usize,
    stack: usize,
    steps: u32,
    /// The host limits the work and the size of values. Such a run stays
    /// interpreted, since machine code counts nothing.
    metered: bool,
    /// Frames that a function value may keep. A frame can hold that value,
    /// so the end of the run empties them.
    kept: Vec<Weak<Frame>>,
    prune: usize,
    /// Finished frames, to use again.
    spare: Vec<Rc<Frame>>,
    /// The call that ends the machine code that just ran.
    #[cfg(all(feature = "jit", not(target_family = "wasm")))]
    next: Option<Step>,
}

enum Step {
    Done(Value),
    /// A call to run, with the place that makes it.
    Jump(Rc<Body>, Rc<Frame>, At),
}

impl<'r, 'p> Run<'r, 'p> {
    fn new(program: Linked<'r>, pool: &'r Pool, host: Option<&'r mut Engine<'p>>) -> Self {
        let (limit, fixed, depth, stack) = match &host {
            Some(h) => (h.loop_limit, h.unmeasured, h.depth, h.stack),
            None => (usize::MAX, stack::TRUSTED, 0, 0),
        };
        let watched = host.as_ref().is_some_and(|h| h.watched());
        let observe_calls = host.as_ref().and_then(|h| h.execution.as_ref())
            .is_some_and(|c| c.journal.lowered_calls());
        let traced = host.as_ref().is_some_and(|h| h.demand == Demand::Trace);
        let metered = host.as_ref().is_some_and(|h| h.graph_fuel.is_some());
        Self {
            program,
            pool,
            host,
            globals: vec![],
            defining: vec![],
            traced,
            watched,
            observe_calls,
            home: None,
            problem: None,
            blamed: None,
            limit,
            fixed,
            depth,
            stack,
            steps: 0,
            metered,
            kept: vec![],
            prune: 1024,
            spare: vec![],
            #[cfg(all(feature = "jit", not(target_family = "wasm")))]
            next: None,
        }
    }

    /// The answer, or `None` to ask the evaluator instead.
    fn start(&mut self, body: &Rc<Body>, arguments: Vec<Value>) -> Option<Value> {
        if body.parameters != arguments.len() {
            return None;
        }
        body.code(self.program, self.pool)?;
        let frame = self.given(body, None, arguments);
        let answer = self.run(body, frame, None, false);
        self.close(answer)
    }

    /// Empty the frames of this run, unless its answer needs them.
    fn close(&mut self, answer: Option<Value>) -> Option<Value> {
        let kept = Frames(std::mem::take(&mut self.kept));
        // Going through a large answer costs far more than asking the frames.
        let alive = kept.0.iter().any(|frame| frame.strong_count() != 0);
        let escapes = alive && answer.as_ref().is_some_and(|v| !plain(v));
        match &mut self.host {
            Some(host) if escapes => host.frames.keep(kept),
            // Without an evaluator, nothing outlives a run.
            None if escapes => return None,
            _ => {}
        }
        answer
    }

    /// The instance whose definitions code of a module reads.
    fn instance(&self, module: ModuleId) -> Instance {
        match self.home {
            Some((block, instance)) if block == module => instance,
            _ => module,
        }
    }

    /// Let the evaluator work in the scope of a module.
    fn ask(
        &mut self,
        module: ModuleId,
        work: impl FnOnce(&mut Engine<'p>, &mut Env) -> ebo_modules::Result<Value>,
    ) -> Option<Value> {
        let instance = self.instance(module);
        let host = self.host.as_mut()?;
        let before = (host.depth, host.stack);
        (host.depth, host.stack) = (self.depth, self.stack);
        let mut env = Env {
            instance,
            ..Env::default()
        };
        let answer = work(host, &mut env);
        (host.depth, host.stack) = before;
        match answer {
            Ok(v) => Some(v),
            Err(e) => {
                self.problem = Some(e);
                None
            }
        }
    }

    fn foreign(&mut self, target: Value, values: Vec<Value>, at: &At) -> Option<Value> {
        self.ask(at.0, |host, env| {
            let args = Args {
                positional: vec![at.1.clone(); values.len()],
                named: BTreeMap::new(),
            };
            host.invoke(env, &at.1, target, &args, Some(values))
        })
    }

    fn standard(&mut self, values: Vec<Value>, at: &At) -> Option<Value> {
        let head = at.1.first_child()?;
        self.ask(at.0, |host, env| {
            let name = host.native_name(env, &head).unwrap_or_default();
            let args = Args {
                positional: (0..values.len()).map(ebo_syntax::argument_slot).collect(),
                named: BTreeMap::new(),
            };
            env.slots = values;
            host.native_call(env, &at.1, &name, &args)
        })
    }

    fn combine(&mut self, a: Value, b: Value, at: &At) -> Option<Value> {
        self.ask(at.0, |host, env| host.combine(env, &at.1, a, b))
    }
}

/// A number of any size.
fn whole(v: &Value) -> Option<Number> {
    match v {
        Value::Integer(n) => Some(Number::from_integer((*n).into())),
        Value::Exact(a) => match a.as_ref() {
            Atom::Num(n) => Some(n.clone()),
            _ => None,
        },
        _ => None,
    }
}

/// Whether a value holds no function of this module.
fn plain(v: &Value) -> bool {
    // Large values remember that they hold none.
    if v.reach(&mut vec![]).is_some() {
        return true;
    }
    stack::roomy(|| match v {
        Value::Compiled(_) => false,
        Value::List(xs) | Value::Tuple(xs) => xs.iter().all(plain),
        Value::Record(fields) => fields.values().all(plain),
        Value::Map(m) => m.iter().all(|(_, v)| plain(v)),
        _ => true,
    })
}

fn result(body: &Body) -> Option<&Check> {
    body.declared.as_ref()?.result.as_ref()
}

fn outward(mut frame: &Rc<Frame>, up: usize) -> Option<&Rc<Frame>> {
    for _ in 0..up {
        frame = frame.outer.as_ref()?;
    }
    Some(frame)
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

impl Run<'_, '_> {
    fn body(&mut self, body: &Rc<Body>, frame: Rc<Frame>, at: Option<At>) -> Option<Value> {
        self.run(body, frame, at, true)
    }

    /// Say in the problem which calls led to it. A call that ends a function
    /// of the same module took the place of its caller.
    fn trace(&mut self, body: &Body, at: Option<At>, earlier: Vec<(Rc<Body>, Option<At>)>) {
        if self.problem.is_none() {
            return;
        }
        self.name(body, at);
        for (body, at) in earlier.into_iter().rev() {
            self.name(&body, at);
        }
    }

    fn name(&mut self, body: &Body, at: Option<At>) {
        let (Some(id), Some(host), Some(problem)) = (body.id, &self.host, &mut self.problem) else {
            return;
        };
        let b = self.program.binding(id);
        if b.kind != KindOfBinding::Function || b.body().is_some_and(|n| host.jumps(b.owner, &n)) {
            return;
        }
        match at {
            Some(at) => {
                let env = Env {
                    instance: at.0,
                    ..Env::default()
                };
                host.called(problem, id, &env, &at.1);
            }
            None => self.blamed = Some(id),
        }
    }

    /// Whether a call from one function to another can replace its caller.
    fn replaces(&self, from: &Body, to: &Body) -> bool {
        let owner = |b: &Body| b.id.map(|id| self.program.binding(id).owner);
        owner(from) == owner(to) && result(from).map(|r| &r.ty) == result(to).map(|r| &r.ty)
    }

    /// `checks` is false where the caller checks the declared result itself.
    fn run(
        &mut self,
        body: &Rc<Body>,
        mut frame: Rc<Frame>,
        mut at: Option<At>,
        checks: bool,
    ) -> Option<Value> {
        self.steps += 1;
        // A prepared call can finish entirely in compiled code.
        if (self.steps == 1 || self.steps.is_multiple_of(1024))
            && let Some(message) = crate::memory::exceeded()
        {
            return self.stop(body, &at, "M009", message);
        }
        if self.depth >= self.limit {
            return self.stop(body, &at, "M008", stack::TOO_DEEP);
        }
        if self.metered && self.depth >= super::graph_program::DEPTH {
            return self.stop(body, &at, "M008", "graph program recursion limit");
        }
        let Some(room) = stack::Room::check(self.depth, &mut self.stack, self.fixed) else {
            return self.stop(body, &at, "M008", stack::TOO_DEEP);
        };
        self.depth += 1;
        let mut first = None;
        // Most calls return at once, and nothing is left to check then.
        if room == stack::Room::Enough {
            let reply = if self.observe_calls && let Some(site) = at.as_ref() {
                self.observed_act(body, &frame, site)
            } else {
                self.act(body, &frame)
            };
            match reply {
                Some(Some(Step::Done(v))) if !matches!(v, Value::Pattern(_)) => {
                    self.reuse(frame);
                    let answer = match result(body).filter(|_| checks) {
                        Some(check) => {
                            let owner = self.owner(body);
                            let checked = owner.and_then(|owner| self.enforce(owner, v, check));
                            if checked.is_none() {
                                self.trace(body, at, vec![]);
                            }
                            checked
                        }
                        None => Some(v),
                    };
                    self.depth -= 1;
                    return answer;
                }
                step => first = Some(step),
            }
        }
        let answer = room.run(|| {
            let mut body = body.clone();
            let mut jumps = 0;
            let mut tail_site = None;
            let mut earlier = vec![];
            // Functions whose declared result is still to be checked. A chain
            // of calls with one type is checked once, for the last of them.
            let mut ends: Vec<Rc<Body>> = vec![];
            if checks && result(&body).is_some() {
                ends.push(body.clone());
            }
            let mut kind = result(&body).map(|r| r.ty.clone());
            loop {
                let step = match first.take() {
                    Some(step) => step?,
                    None if self.observe_calls && tail_site.as_ref().or(at.as_ref()).is_some() => {
                        self.observed_act(&body, &frame, tail_site.as_ref().or(at.as_ref())?)?
                    }
                    None => self.act(&body, &frame)?,
                };
                let (next, inner) = match step {
                    None => {
                        self.trace(&body, at, earlier);
                        return None;
                    }
                    Some(Step::Done(mut v)) => {
                        self.reuse(frame);
                        if let Some(id) = body.id {
                            v = self.named(v, id);
                        }
                        while let Some(last) = ends.pop() {
                            let checked = self.enforce(self.owner(&last)?, v, result(&last)?);
                            let Some(checked) = checked else {
                                self.trace(&body, at, earlier);
                                return None;
                            };
                            v = checked;
                        }
                        return Some(v);
                    }
                    Some(Step::Jump(next, inner, site)) => {
                        if self.observe_calls {
                            tail_site = Some(site.clone());
                        }
                        if self.host.is_some() && !self.replaces(&body, &next) {
                            earlier.push((body.clone(), at.replace(site)));
                            // A problem names no more calls than this.
                            if earlier.len() > 2 * NAMED {
                                earlier.drain(..NAMED);
                            }
                        }
                        (next, inner)
                    }
                };
                if jumps == self.limit {
                    return self.stop(&body, &at, "M008", "tail call budget exhausted");
                }
                jumps += 1;
                self.steps += 1;
                if self.steps.is_multiple_of(1024)
                    && let Some(message) = crate::memory::exceeded()
                {
                    return self.stop(&body, &at, "M009", message);
                }
                let before = std::mem::replace(&mut kind, result(&next).map(|r| r.ty.clone()));
                if let Some(declared) = result(&next) {
                    if before.as_ref() == Some(&declared.ty) {
                        if let Some(last) = ends.last_mut() {
                            *last = next.clone();
                        }
                    } else {
                        ends.push(next.clone());
                    }
                }
                body = next;
                self.reuse(std::mem::replace(&mut frame, inner));
            }
        });
        self.depth -= 1;
        self.stack -= room.bytes();
        answer
    }

    /// Run the code of a function, as machine code once it ran often.
    fn act(&mut self, body: &Rc<Body>, frame: &Rc<Frame>) -> Option<Option<Step>> {
        let code = body.code(self.program, self.pool)?;
        if let Some(left) = body.plain.get().checked_sub(1) {
            body.plain.set(left);
            if left == 0 {
                self.pool.renew(&self.program, body);
            }
        }
        #[cfg(all(feature = "jit", not(target_family = "wasm")))]
        if !self.traced
            && !self.watched
            && !self.metered
            && let Some(v) = body.typed.call(self, emit::typed::Root::Body(body), frame)
        {
            return Some(Some(Step::Done(v)));
        }
        #[cfg(all(feature = "jit", not(target_family = "wasm")))]
        if !self.traced
            && !self.watched
            && !self.metered
            && let Some(machine) = body.machine.get(code)
        {
            return Some(match machine.run(self, frame) {
                emit::Outcome::Failed => None,
                emit::Outcome::Done(v) => Some(Step::Done(v)),
                emit::Outcome::Rest(code) => self.step(code, frame),
                emit::Outcome::Jump(step) => Some(step),
            });
        }
        Some(self.step(code, frame))
    }

    /// The value of code that may run often.
    fn hot(&mut self, hot: &Hot, frame: &Rc<Frame>) -> Option<Value> {
        #[cfg(all(feature = "jit", not(target_family = "wasm")))]
        if !self.traced
            && !self.watched
            && !self.metered
            && let Some(machine) = hot.machine.get(&hot.code)
        {
            return match machine.run(self, frame) {
                emit::Outcome::Failed => None,
                emit::Outcome::Done(v) => Some(v),
                emit::Outcome::Rest(code) => self.value(code, frame),
                emit::Outcome::Jump(step) => self.finish(step),
            };
        }
        self.value(&hot.code, frame)
    }

    /// Run code that ends a function. A call there replaces the frame.
    fn step(&mut self, mut code: &Code, frame: &Rc<Frame>) -> Option<Step> {
        loop {
            match code {
                Code::If(parts, at) => match self.truth(&parts[0], frame)? {
                    Ok(yes) => code = &parts[if yes { 1 } else { 2 }],
                    Err(guard) => return self.open(guard, parts, frame, at).map(Step::Done),
                },
                Code::Fresh(places, inner) => {
                    clear(frame, places);
                    code = inner;
                }
                Code::Call(callee, args, at) => return self.enter(callee, frame, args, at),
                // A call at its end could go on for ever.
                Code::Inline(call) if !simple(&call.code) => {
                    return self.enter(&call.callee, frame, &call.args, &call.at);
                }
                _ => return self.value(code, frame).map(Step::Done),
            }
        }
    }

    fn enter(&mut self, callee: &Callee, from: &Rc<Frame>, args: &[Code], at: &At) -> Option<Step> {
        Some(match callee {
            Callee::Routine(i) => {
                let body = self.pool.body(*i);
                if self.watched || body.code(self.program, self.pool).is_none() {
                    let values = self.values(args, from)?;
                    return self
                        .foreign(self.function(body.id?), values, at)
                        .map(Step::Done);
                }
                let frame = self.fill(&body, None, args, from)?;
                return self.begin(body, frame, at, true);
            }
            Callee::Local(up, i) => {
                let body = self.pool.body(*i);
                let frame = self.fill(&body, Some(outward(from, *up)?), args, from)?;
                return self.begin(body, frame, at, false);
            }
            Callee::Foreign(id) => {
                let values = self.values(args, from)?;
                Step::Done(self.foreign(self.function(*id), values, at)?)
            }
            Callee::Value(code) => match self.value(code, from)? {
                Value::Compiled(f) => {
                    if f.arity() != args.len() {
                        return self.miscounted(&f, args.len(), at);
                    }
                    let frame = self.fill(&f.body, f.frame.as_ref(), args, from)?;
                    if f.home.is_some() && f.home != self.home {
                        let home = std::mem::replace(&mut self.home, f.home);
                        let answer = self.check(&f.body, &frame, at);
                        let answer =
                            answer.and_then(|()| self.body(&f.body, frame, Some(at.clone())));
                        self.home = home;
                        Step::Done(answer?)
                    } else {
                        self.check(&f.body, &frame, at)?;
                        self.proceed(f.body.clone(), frame, at)?
                    }
                }
                other => {
                    let values = self.values(args, from)?;
                    self.apply(other, values, at)?
                }
            },
        })
    }

    /// Start a function whose arguments are in its frame.
    fn begin(&mut self, body: Rc<Body>, frame: Rc<Frame>, at: &At, module: bool) -> Option<Step> {
        self.check(&body, &frame, at)?;
        if module && let Some(v) = self.machine(&body, &frame) {
            self.reuse(frame);
            return Some(Step::Done(v));
        }
        self.proceed(body, frame, at)
    }

    /// The same with values that machine code computed.
    #[cfg(all(feature = "jit", not(target_family = "wasm")))]
    fn enter_with(
        &mut self,
        callee: &Callee,
        from: &Rc<Frame>,
        values: impl ExactSizeIterator<Item = Value>,
        at: &At,
    ) -> Option<Step> {
        let (body, outer) = match callee {
            Callee::Routine(i) => (self.pool.body(*i), None),
            Callee::Local(up, i) => (self.pool.body(*i), Some(outward(from, *up)?)),
            _ => unreachable!("only a known function takes values"),
        };
        if outer.is_none() && body.code(self.program, self.pool).is_none() {
            let values = values.collect();
            let f = self.function(body.id?);
            return self.foreign(f, values, at).map(Step::Done);
        }
        let frame = self.frame(&body, outer);
        for (place, v) in frame.places.borrow_mut().iter_mut().zip(values) {
            *place = Place::Full(v);
        }
        self.begin(body, frame, at, outer.is_none())
    }

    fn inline(&mut self, call: &Inline, frame: &Rc<Frame>) -> Option<Value> {
        if self.observe_calls && !self.traced && !self.watched
            && let Some(span) = self.observe_call(&call.at)
        {
            let result = self.inline_inner(call, frame);
            let phase = result.is_some().then_some(super::execution::Phase::Completed);
            self.finish_call(span, phase);
            return result;
        }
        self.inline_inner(call, frame)
    }

    fn inline_inner(&mut self, call: &Inline, frame: &Rc<Frame>) -> Option<Value> {
        let Inline {
            callee, args, at, ..
        } = call;
        if self.traced
            || self.watched
            || (self.metered && self.host.as_ref().is_some_and(|h| h.scope_calls.is_some()))
        {
            let step = self.enter(callee, frame, args, at)?;
            return self.finish(step);
        }
        let mut unknown = false;
        for (arg, place) in args.iter().zip(&call.places) {
            match (arg, place) {
                (_, Some(place)) => {
                    let v = self.value(arg, frame)?;
                    unknown |= matches!(v, Value::Residual(_));
                    frame.places.borrow_mut()[*place] = Place::Full(v);
                }
                (Code::Read(up, i), None) => {
                    let places = outward(frame, *up)?.places.borrow();
                    unknown |= matches!(places[*i], Place::Full(Value::Residual(_)));
                }
                _ => {}
            }
        }
        let Callee::Routine(i) = callee else {
            return None;
        };
        let answer = if unknown {
            let body = self.pool.body(*i);
            let mut values = vec![];
            for (arg, place) in args.iter().zip(&call.places) {
                values.push(match place {
                    Some(place) => self.value(&Code::Read(0, *place), frame)?,
                    None => self.value(arg, frame)?,
                });
            }
            let inner = self.given(&body, None, values);
            let step = self.proceed(body, inner, at)?;
            self.finish(step)
        } else {
            match self.value(&call.code, frame) {
                Some(v @ Value::Pattern(_)) => {
                    let id = self.pool.body(*i).id?;
                    Some(self.named(v, id))
                }
                None if self.problem.is_some() => {
                    let body = self.pool.body(*i);
                    self.name(&body, Some(at.clone()));
                    None
                }
                answer => answer,
            }
        };
        let mut places = frame.places.borrow_mut();
        for place in call.places.iter().flatten() {
            places[*place] = Place::Empty;
        }
        answer
    }

    /// A pattern takes the name of the definition that made it.
    fn named(&self, v: Value, id: BindingId) -> Value {
        match v {
            Value::Pattern(_) => v.label(self.program.binding(id).key()),
            v => v,
        }
    }

    /// Go on with a call whose arguments were checked. One about an unknown
    /// also promises that the unknown has its declared type.
    fn proceed(&mut self, body: Rc<Body>, frame: Rc<Frame>, at: &At) -> Option<Step> {
        let unknown = |p: &Place| matches!(p, Place::Full(Value::Residual(_)));
        if self.host.is_none() || !frame.places.borrow()[..body.parameters].iter().any(unknown) {
            return Some(Step::Jump(body, frame, at.clone()));
        }
        let mut locals = super::values::Locals::default();
        for (i, place) in frame.places.borrow().iter().enumerate() {
            if let Place::Full(v @ Value::Residual(_)) = place {
                locals.insert(i.to_string(), v.clone());
            }
        }
        let source = body.id.and_then(|id| self.program.binding(id).body());
        let v = self.body(&body, frame, Some(at.clone()))?;
        let Some(source) = source else {
            return Some(Step::Done(v));
        };
        let v = self.ask(at.0, |host, env| {
            env.locals = locals;
            host.preserve_contracts(env, &source, v)
        })?;
        Some(Step::Done(v))
    }

    fn miscounted<T>(&mut self, f: &Closure, given: usize, at: &At) -> Option<T> {
        let expected = f.arity();
        let message = format!("expected {expected} positional arguments, got {given}");
        self.fail(at, "P001", message)
    }

    fn function(&self, id: BindingId) -> Value {
        Value::Function(self.instance(self.program.binding(id).owner), id)
    }

    /// The answer of machine code for a typed function, if there is any. The
    /// arguments in the frame were checked.
    fn machine(&mut self, body: &Body, frame: &Frame) -> Option<Value> {
        if self.metered {
            return None;
        }
        #[cfg(all(feature = "jit", not(target_family = "wasm")))]
        {
            self.host.as_ref()?;
            let declared = body.declared.as_ref().filter(|d| d.numeric)?;
            let id = body.id?;
            let traced = self.traced;
            let host = self.host.as_mut();
            let host = host.filter(|h| h.inputs.is_empty() && !traced && !h.watched())?;
            let alone = host.vm.is_none();
            let jit = host.jit.as_mut().filter(|jit| !jit.refuses(id))?;
            let places = frame.places.borrow();
            let arguments = places[..body.parameters].iter().filter_map(|p| match p {
                Place::Full(v) => Some(v),
                _ => None,
            });
            // Without declared types, the arguments say if it can be numeric.
            if declared.parameters.is_empty()
                && declared.result.is_none()
                && !(arguments.clone()).all(|v| matches!(v, Value::Integer(_) | Value::Float(_)))
            {
                return None;
            }
            let value = jit.call(&self.program, id, arguments, alone, host.execution.as_deref())?;
            match &declared.result {
                Some(check) if alone => self.enforce(self.owner(body)?, value, check),
                _ => Some(value),
            }
        }
        #[cfg(not(all(feature = "jit", not(target_family = "wasm"))))]
        {
            let _ = (body, frame);
            None
        }
    }

    fn owner(&self, body: &Body) -> Option<ModuleId> {
        let mut owner = self.program.binding(body.id?).owner;
        while let Some(parent) = self.program.module(owner).parent {
            owner = parent;
        }
        Some(owner)
    }

    /// Check a value against a declared type.
    fn enforce(&mut self, owner: ModuleId, value: Value, check: &Check) -> Option<Value> {
        if check.holds(&value) {
            let host = self.host.as_mut()?;
            check.site.get_or_init(|| {
                let source = &host.program.module(owner).source;
                source.site(check.source().text_range())
            });
            if check.unreported(&host.evidence.checks) {
                host.next_check += 1;
                return Some(value);
            }
        }
        self.ask(owner, |host, env| {
            let mut value = value;
            host.enforce(env, &check.annotation, &mut value, &check.name)?;
            Ok(value)
        })
    }

    /// Check the arguments in a new frame.
    fn check(&mut self, body: &Body, frame: &Frame, at: &At) -> Option<()> {
        if self.metered
            && let Some(binding) = body.id
            && let Some(host) = self.host.as_mut()
        {
            host.count_scope_call(binding);
        }
        if let Some(binding) = body.id
            && self
                .host
                .as_ref()
                .is_some_and(|host| host.semantic_trace.is_some())
        {
            let target = self.function(binding);
            let caller = self.instance(at.0);
            if let Some(trace) = self.host.as_mut().and_then(|h| h.semantic_trace.as_mut()) {
                trace.dispatch(&at.1, caller, &target);
            }
        }
        let Some(declared) = &body.declared else {
            return Some(());
        };
        for (i, check) in &declared.parameters {
            let place = std::mem::replace(&mut frame.places.borrow_mut()[*i], Place::Empty);
            let Place::Full(value) = place else {
                return None;
            };
            let Some(value) = self.enforce(self.owner(body)?, value, check) else {
                self.point(*i, check, at);
                return None;
            };
            frame.places.borrow_mut()[*i] = Place::Full(value);
        }
        Some(())
    }

    /// Say in the problem where a refused argument stands.
    fn point(&mut self, i: usize, check: &Check, at: &At) {
        let (Some(host), Some(problem)) = (&self.host, &mut self.problem) else {
            return;
        };
        let mut parts = at.1.children();
        let head = parts.next();
        let native = head.and_then(|head| self.program.native(at.0, &head));
        let args: Vec<_> = parts.collect();
        let labeled = args.iter().find(|n| {
            n.kind() == Kind::NamedArgument
                && n.first_token().is_some_and(|t| t.text() == check.name)
        });
        let arg = match native.as_deref() {
            Some("map") => None,
            _ => labeled
                .and_then(|n| n.first_child())
                .or_else(|| args.get(i).cloned()),
        };
        let env = Env {
            instance: at.0,
            ..Env::default()
        };
        let site = host.site(&env, arg.as_ref().unwrap_or(&at.1));
        problem.notes.push(format!("argument at {site}"));
    }

    /// Call a function value of the evaluator.
    fn apply(&mut self, target: Value, values: Vec<Value>, at: &At) -> Option<Step> {
        if let Value::Function(instance, id) = &target
            && let Some(body) = self.direct(*instance, *id)
            && body.parameters == values.len()
            && body.code(self.program, self.pool).is_some()
        {
            let frame = self.given(&body, None, values);
            self.check(&body, &frame, at)?;
            if let Some(v) = self.machine(&body, &frame) {
                self.reuse(frame);
                return Some(Step::Done(v));
            }
            return self.proceed(body, frame, at);
        }
        self.foreign(target, values, at).map(Step::Done)
    }

    /// The code of a module function that a value names.
    fn direct(&self, instance: Instance, id: BindingId) -> Option<Rc<Body>> {
        self.routine(instance, id).map(|i| self.pool.body(i))
    }

    fn routine(&self, instance: Instance, id: BindingId) -> Option<usize> {
        if let Some(saved) = &self.pool.saved {
            return saved.routine(self.pool, id);
        }
        if instance != self.program.binding(id).owner
            || self.program.module(instance).parent.is_some()
        {
            return None;
        }
        let at = self.pool.routine(&self.program, id)?;
        self.pool.body(at).declared.is_some().then_some(at)
    }

    fn finish(&mut self, step: Step) -> Option<Value> {
        match step {
            Step::Done(v) => Some(v),
            Step::Jump(body, frame, at) => self.body(&body, frame, Some(at)),
        }
    }

    /// The frame of a call whose arguments are known.
    fn given(&mut self, body: &Body, outer: Option<&Rc<Frame>>, values: Vec<Value>) -> Rc<Frame> {
        let frame = self.frame(body, outer);
        let places = values.into_iter().map(Place::Full);
        frame.places.borrow_mut().splice(..body.parameters, places);
        frame
    }

    /// A frame without places, to use again or new.
    fn blank(&mut self) -> Rc<Frame> {
        self.spare.pop().unwrap_or_else(|| {
            Rc::new(Frame {
                outer: None,
                places: RefCell::default(),
                kept: Cell::new(false),
            })
        })
    }

    /// A frame with nothing in it.
    fn frame(&mut self, body: &Body, outer: Option<&Rc<Frame>>) -> Rc<Frame> {
        let mut frame = self.blank();
        // Lowering decides how many places the code needs.
        body.code(self.program, self.pool);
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
        let mut frame = self.blank();
        let fresh = Rc::get_mut(&mut frame).expect("a spare frame has one owner");
        fresh.outer = outer.cloned();
        let places = fresh.places.get_mut();
        for code in args {
            places.push(Place::Full(self.value(code, at)?));
        }
        // Lowering decides how many places the code needs.
        body.code(self.program, self.pool);
        places.resize_with(body.places.get(), || Place::Empty);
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

    /// The elements of a list as written, which has few.
    fn some(&mut self, codes: &[Code], frame: &Rc<Frame>) -> Option<Items> {
        Items::made(codes.len(), |i| self.value(&codes[i], frame))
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

    /// The value of code. Most code only reads a place.
    #[inline(always)]
    fn value(&mut self, code: &Code, frame: &Rc<Frame>) -> Option<Value> {
        if self.metered {
            return self.counted(code, frame);
        }
        self.uncounted(code, frame)
    }

    /// Take one step of fuel, and refuse a value that grew too large.
    #[inline(never)]
    fn counted(&mut self, code: &Code, frame: &Rc<Frame>) -> Option<Value> {
        self.charge()?;
        let value = self.uncounted(code, frame)?;
        if let Err(e) = super::graph_program::shallow_bound(&value) {
            return self.refuse("M009", e);
        }
        Some(value)
    }

    fn charge(&mut self) -> Option<()> {
        let left = self.host.as_mut()?.graph_fuel.as_mut()?;
        match left.checked_sub(1) {
            Some(rest) => {
                *left = rest;
                Some(())
            }
            None => self.refuse("M008", "graph program fuel exhausted".into()),
        }
    }

    fn refuse<T>(&mut self, code: &'static str, message: String) -> Option<T> {
        let site = self.program.module(0).parse.root();
        self.problem = Some(self.program.error(0, &site, code, message));
        None
    }

    #[inline(always)]
    fn uncounted(&mut self, code: &Code, frame: &Rc<Frame>) -> Option<Value> {
        match code {
            Code::Constant(v) => Some(v.clone()),
            Code::Read(0, at) => match &frame.places.borrow()[*at] {
                Place::Full(v) => Some(v.clone()),
                _ => None,
            },
            Code::Member(..) | Code::Index(..) => self.part(code, frame),
            _ => self.common(code, frame),
        }
    }

    /// A field or an item, which most code reads where it is.
    #[inline(never)]
    fn part(&mut self, code: &Code, frame: &Rc<Frame>) -> Option<Value> {
        // SAFETY: a copy of the value runs no code that could change the frame.
        match unsafe { reach(code, frame) } {
            Some(v) => Some(v.clone()),
            None => self.made_part(code, frame),
        }
    }

    /// The same for a part of a value that is not there yet. This needs much
    /// more room on the stack.
    #[inline(never)]
    fn made_part(&mut self, code: &Code, frame: &Rc<Frame>) -> Option<Value> {
        match code {
            Code::Member(base, name, hint, at) => self.member(base, name, hint, at, frame),
            Code::Index(parts, at) => self.index(parts, at, frame),
            _ => unreachable!("neither a field nor an item"),
        }
    }

    /// The common steps stand here, away from the others, which need more room
    /// on the stack.
    fn common(&mut self, mut code: &Code, frame: &Rc<Frame>) -> Option<Value> {
        loop {
            return match code {
                Code::Constant(v) => Some(v.clone()),
                Code::Read(up, at) => match &outward(frame, *up)?.places.borrow()[*at] {
                    Place::Full(v) => Some(v.clone()),
                    _ => None,
                },
                Code::If(parts, at) => {
                    match self.truth(&parts[0], frame)? {
                        Ok(yes) => code = &parts[if yes { 1 } else { 2 }],
                        Err(guard) => return self.open(guard, parts, frame, at),
                    }
                    continue;
                }
                Code::Fresh(places, inner) => {
                    clear(frame, places);
                    code = inner;
                    continue;
                }
                Code::Equal(..) | Code::Gate(..) | Code::Not(..) | Code::Within(..) => {
                    match self.truth(code, frame)? {
                        Ok(yes) => Some(Value::Bool(yes)),
                        Err(v) => Some(v),
                    }
                }
                Code::Call(callee, args, at) => {
                    let step = self.enter(callee, frame, args, at)?;
                    self.finish(step)
                }
                Code::Inline(call) => self.inline(call, frame),
                Code::Record(names, codes) => {
                    let fields = Fields::made(names.clone(), |i| self.value(&codes[i], frame))?;
                    Some(Value::Record(fields))
                }
                Code::List(codes) => Some(Value::List(self.some(codes, frame)?)),
                Code::Append(list, items, at) => self.append(list, items, at, frame),
                Code::Member(..) | Code::Index(..) => self.part(code, frame),
                Code::Arithmetic(op, parts, at) => {
                    let (a, b) = (self.value(&parts[0], frame)?, self.value(&parts[1], frame)?);
                    if let (Value::Integer(a), Value::Integer(b)) = (&a, &b)
                        && !self.traced
                        && let Some(n) = op.apply(*a, *b)
                    {
                        return Some(Value::Integer(n));
                    }
                    if !self.traced
                        && let Some(n) = super::computation::fraction(&op.op(), &a, &b)
                    {
                        return Some(n);
                    }
                    self.combine(a, b, at)
                }
                _ => self.other(code, frame),
            };
        }
    }

    /// Whether a condition holds, or else its value, which is not a Boolean.
    #[inline]
    fn truth(&mut self, code: &Code, frame: &Rc<Frame>) -> Option<Result<bool, Value>> {
        match plain_truth(code, frame) {
            Some(yes) => Some(Ok(yes)),
            None => self.computed_truth(code, frame),
        }
    }

    #[inline(never)]
    fn computed_truth(&mut self, code: &Code, frame: &Rc<Frame>) -> Option<Result<bool, Value>> {
        let v = match code {
            Code::Equal(expected, parts, at) => {
                let test = |a: &Value, b: &Value| {
                    let equal = match (a, b) {
                        (Value::String(a), Value::String(b)) => a == b,
                        (Value::Integer(a), Value::Integer(b)) => a == b,
                        _ if data(a) && data(b) => same(a, b),
                        _ => return None,
                    };
                    Some(equal == *expected)
                };
                let a = if let Code::Constant(b) = &parts[1] {
                    match self.find(&parts[0], frame, |a| test(a, b))? {
                        Ok(yes) => return Some(Ok(yes)),
                        Err(a) => a,
                    }
                } else {
                    self.value(&parts[0], frame)?
                };
                match self.find(&parts[1], frame, |b| test(&a, b))? {
                    Ok(yes) => return Some(Ok(yes)),
                    Err(b) => self.combine(a, b, at)?,
                }
            }
            Code::Not(code, at) => match self.truth(code, frame)? {
                Ok(yes) => return Some(Ok(!yes)),
                Err(v) => self.unary(Op::Not, v, at)?,
            },
            Code::Gate(decided, parts, at) => match self.truth(&parts[0], frame)? {
                Ok(yes) if yes == *decided => return Some(Ok(yes)),
                Ok(yes) => match self.truth(&parts[1], frame)? {
                    Ok(yes) => return Some(Ok(yes)),
                    Err(b) => self.combine(Value::Bool(yes), b, at)?,
                },
                Err(a) => {
                    let b = match a {
                        Value::Residual(_) => {
                            self.branch(&parts[1], frame, at.0, &at.1.last_child()?)?
                        }
                        _ => self.value(&parts[1], frame)?,
                    };
                    self.combine(a, b, at)?
                }
            },
            Code::Within(parts, at) => {
                let item = self.value(&parts[0], frame)?;
                match self.find(&parts[1], frame, |list| contains(list, &item))? {
                    Ok(yes) => return Some(Ok(yes)),
                    Err(list) => self.combine(item, list, at)?,
                }
            }
            Code::Order(test, parts, at) => {
                match (self.value(&parts[0], frame)?, self.value(&parts[1], frame)?) {
                    (Value::Integer(a), Value::Integer(b)) => return Some(Ok(test.holds(a, b))),
                    // The evaluator would have to link a shipped program first.
                    (a, b) if self.host.is_none() => {
                        return Some(Ok(test.holds(whole(&a)?, whole(&b)?)));
                    }
                    (a, b) => self.combine(a, b, at)?,
                }
            }
            _ => self.value(code, frame)?,
        };
        Some(match v {
            Value::Bool(yes) => Ok(yes),
            v => Err(v),
        })
    }

    /// A condition that is not a Boolean.
    #[inline(never)]
    fn open(
        &mut self,
        guard: Value,
        parts: &[Code; 3],
        frame: &Rc<Frame>,
        at: &At,
    ) -> Option<Value> {
        if matches!(guard, Value::Residual(_)) && at.1.kind() != Kind::Guard {
            return self.either(guard, parts, frame, at);
        }
        self.decided(guard, at)?;
        None
    }

    fn append(&mut self, list: &Code, items: &[Code], at: &At, frame: &Rc<Frame>) -> Option<Value> {
        match self.value(list, frame)? {
            Value::List(mut all)
                if !self.traced && all.len() + items.len() <= super::LIST_LIMIT =>
            {
                for item in items {
                    let v = self.value(item, frame)?;
                    all.push(v);
                }
                Some(Value::List(all))
            }
            list => {
                let items = Value::List(self.values(items, frame)?.into());
                let run = |run: &mut Self| run.standard(vec![list, items], at);
                if self.traced {
                    self.quietly(run)
                } else {
                    run(self)
                }
            }
        }
    }

    fn member(
        &mut self,
        base: &Code,
        name: &str,
        hint: &Near,
        at: &At,
        frame: &Rc<Frame>,
    ) -> Option<Value> {
        let base = match self.find(base, frame, |v| match v {
            Value::Record(fields) => fields.near(name, hint).cloned(),
            _ => None,
        })? {
            Ok(v) => return Some(v),
            Err(base) => base,
        };
        self.ask(at.0, |host, env| host.member(env, &at.1, base, name))
    }

    fn index(&mut self, parts: &[Code; 2], at: &At, frame: &Rc<Frame>) -> Option<Value> {
        let key = self.value(&parts[1], frame)?;
        let i = match key {
            Value::Integer(i) => usize::try_from(i).ok(),
            _ => None,
        };
        match self.find(&parts[0], frame, |base| match (base, i) {
            (Value::List(xs) | Value::Tuple(xs), Some(i)) => xs.get(i).cloned(),
            _ => None,
        })? {
            Ok(v) => Some(v),
            Err(base) => self.indexed(base, key, at),
        }
    }

    #[inline(never)]
    fn other(&mut self, code: &Code, frame: &Rc<Frame>) -> Option<Value> {
        Some(match code {
            Code::Constant(_)
            | Code::Read(..)
            | Code::If(..)
            | Code::Fresh(..)
            | Code::Equal(..)
            | Code::Gate(..)
            | Code::Not(..)
            | Code::Within(..)
            | Code::Call(..)
            | Code::Inline(_)
            | Code::Record(..)
            | Code::List(_)
            | Code::Append(..)
            | Code::Member(..)
            | Code::Index(..)
            | Code::Arithmetic(..) => unreachable!("a common step"),
            Code::Order(..) => match self.truth(code, frame)? {
                Ok(yes) => Value::Bool(yes),
                Err(v) => v,
            },
            Code::Demand(up, at, code) => {
                let home = outward(frame, *up)?;
                {
                    let mut places = home.places.borrow_mut();
                    match &mut places[*at] {
                        Place::Full(v) => return Some(v.clone()),
                        Place::Running => {
                            drop(places);
                            return self.cycle(code.id);
                        }
                        place => *place = Place::Running,
                    }
                }
                // `why` does not look into definitions.
                self.defining.push(code.id);
                let v = if self.traced {
                    self.quietly(|run| run.nested(&code.code.code, home, &code.at))?
                } else if code.height.is_multiple_of(64) {
                    self.nested(&code.code.code, home, &code.at)?
                } else {
                    self.hot(&code.code, home)?
                };
                self.defining.pop();
                let v = self.named(v, code.id);
                home.places.borrow_mut()[*at] = Place::Full(v.clone());
                v
            }
            Code::Global(i) if self.host.is_some() => {
                if let Some(Some(known)) = self.globals.get(*i) {
                    return Some(known.clone());
                }
                let id = self.pool.globals.borrow()[*i].id;
                let owner = self.program.binding(id).owner;
                let v = self.ask(owner, |host, _| host.force(owner, id))?;
                if self.globals.len() <= *i {
                    self.globals.resize(*i + 1, None);
                }
                self.globals[*i] = Some(v.clone());
                v
            }
            Code::Global(i) => {
                let global = self.pool.globals.borrow()[*i].clone();
                let (place, body) = (&global.place, &global.body);
                match &*place.borrow() {
                    Place::Full(v) => return Some(v.clone()),
                    Place::Running => return None,
                    Place::Empty => {}
                }
                *place.borrow_mut() = Place::Running;
                let inner = self.frame(body, None);
                let answer = self.body(body, inner, None);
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
                    home: self.home,
                    body: self.pool.body(*body),
                    frame: Some(home.clone()),
                }))
            }
            Code::Name(known, at) => {
                if let Some(v) = known.get() {
                    return Some(v.clone());
                }
                let v = self.ask(at.0, |host, env| host.direct(env, &at.1))?;
                if matches!(v, Value::Iri(_)) {
                    let _ = known.set(v.clone());
                }
                v
            }
            Code::Outside(names, at) => {
                let locals = self.locals(names, frame)?;
                self.ask(at.0, |host, env| {
                    env.locals = locals;
                    host.direct(env, &at.1)
                })?
            }
            Code::Iterate(..) | Code::Map(..) if self.traced => {
                self.quietly(|run| run.value(code, frame))?
            }
            Code::Iterate(callee, parts, at) => {
                let mut state = self.value(&parts[0], frame)?;
                let steps = match self.value(&parts[1], frame)? {
                    Value::Integer(steps) if steps >= 0 => steps,
                    // An optimizer steps through a list. The rest is an error.
                    steps => {
                        let f = match callee {
                            Callee::Routine(i) => self.function(self.pool.body(*i).id?),
                            Callee::Foreign(id) => self.function(*id),
                            Callee::Local(up, i) => self.value(&Code::Closure(*up, *i), frame)?,
                            Callee::Value(code) => self.value(code, frame)?,
                        };
                        return self.standard(vec![state, steps, f], at);
                    }
                };
                if usize::try_from(steps).is_ok_and(|n| n > self.limit) {
                    let message = format!("this host limits iterate to {} steps", self.limit);
                    return self.fail(at, "M008", message);
                }
                let held;
                let (body, outer) = match callee {
                    Callee::Routine(i) => {
                        held = self.pool.body(*i);
                        (&held, None)
                    }
                    Callee::Local(up, i) => {
                        held = self.pool.body(*i);
                        (&held, Some(outward(frame, *up)?.clone()))
                    }
                    Callee::Foreign(id) => {
                        let f = self.function(*id);
                        for i in 0..steps {
                            self.follow(&state);
                            state = self.foreign(f.clone(), vec![state, Value::Integer(i)], at)?;
                        }
                        return Some(state);
                    }
                    Callee::Value(code) => match self.value(code, frame)? {
                        Value::Compiled(f)
                            if f.body.parameters == 2
                                && (f.home.is_none() || f.home == self.home) =>
                        {
                            held = f.body.clone();
                            (&held, f.frame.clone())
                        }
                        Value::Compiled(f) if f.arity() != 2 && f.body.id.is_some() => {
                            return self.miscounted(&f, 2, at);
                        }
                        Value::Compiled(f) if f.arity() != 2 => {
                            return self.fail(at, "B002", "iterate needs a binary function");
                        }
                        f if !matches!(
                            f,
                            Value::Function(..)
                                | Value::Partial(_)
                                | Value::Remembered(_)
                                | Value::Compiled(_)
                        ) =>
                        {
                            return self.fail(at, "B002", "iterate needs a binary function");
                        }
                        f => {
                            for i in 0..steps {
                                self.follow(&state);
                                let step =
                                    self.apply(f.clone(), vec![state, Value::Integer(i)], at)?;
                                state = self.finish(step)?;
                            }
                            return Some(state);
                        }
                    },
                };
                if self.watched && body.id.is_some() && outer.is_none()
                    || body.code(self.program, self.pool).is_none()
                {
                    let f = self.function(body.id?);
                    for i in 0..steps {
                        self.follow(&state);
                        state = self.foreign(f.clone(), vec![state, Value::Integer(i)], at)?;
                    }
                    return Some(state);
                }
                let mut i = 0;
                while i < steps {
                    #[cfg(all(feature = "jit", not(target_family = "wasm")))]
                    if !self.watched && self.unfollowed() {
                        i = match body.typed.iterate(
                            self,
                            (body, outer.as_ref()),
                            &mut state,
                            i,
                            steps,
                        ) {
                            Ok(next) => next,
                            Err(message) => return self.fail(at, "M009", message),
                        };
                        if i == steps {
                            break;
                        }
                    }
                    self.follow(&state);
                    let inner = self.frame(body, outer.as_ref());
                    {
                        let mut places = inner.places.borrow_mut();
                        places[0] = Place::Full(state);
                        places[1] = Place::Full(Value::Integer(i));
                    }
                    self.check(body, &inner, at)?;
                    state = match self.machine(body, &inner) {
                        Some(v) => v,
                        None => self.body(body, inner, Some(at.clone()))?,
                    };
                    i += 1;
                }
                state
            }
            // The evaluator applies the capability list and the budgets.
            Code::Native(_, args, at) if self.metered => {
                let args = self.values(args, frame)?;
                self.standard(args, at)?
            }
            Code::Native(native, args, at) if self.traced => {
                let traces = match native {
                    Native::Most(_) | Native::Best(_) => true,
                    Native::Other => {
                        let head = at.1.first_child()?;
                        let owner = self.host.as_ref()?;
                        let env = Env {
                            instance: self.instance(at.0),
                            ..Env::default()
                        };
                        let name = owner.native_name(&env, &head);
                        matches!(name.as_deref(), Some("at" | "signbit"))
                    }
                    _ => false,
                };
                let run = |run: &mut Self| {
                    let args = run.values(args, frame)?;
                    run.standard(args, at)
                };
                if traces {
                    run(self)?
                } else {
                    self.quietly(run)?
                }
            }
            Code::Native(native, args, at) => {
                let mut args = if matches!(native, Native::Count) {
                    match self.find(&args[0], frame, |v| match v {
                        Value::List(xs) => Some(xs.len()),
                        _ => None,
                    })? {
                        Ok(n) => return Some(Value::Integer(n as i64)),
                        Err(v) => vec![v],
                    }
                } else {
                    self.values(args, frame)?
                };
                match native.apply(&mut args) {
                    Some(v) => v,
                    None => self.standard(args, at)?,
                }
            }
            Code::Floor(parts, division, at) => {
                let run = |run: &mut Self| {
                    let (a, b) = (run.value(&parts[0], frame)?, run.value(&parts[1], frame)?);
                    if let (Value::Integer(a), Value::Integer(b)) = (&a, &b)
                        && let Some(n) = floor(*a, *b)
                    {
                        return Some(Value::Integer(n));
                    }
                    let quotient = run.combine(a, b, division)?;
                    run.standard(vec![quotient], at)
                };
                if self.traced {
                    self.quietly(run)?
                } else {
                    run(self)?
                }
            }
            Code::Tuple(codes) => Value::Tuple(self.some(codes, frame)?),
            Code::Extend(spreads, names, codes) => {
                let mut fields = Vec::with_capacity(names.len() + 8);
                for spread in spreads {
                    let Value::Record(more) = self.value(spread, frame)? else {
                        return None;
                    };
                    fields.extend(more);
                }
                for (name, code) in names.iter().zip(codes) {
                    fields.push((name.clone(), self.value(code, frame)?));
                }
                fields.sort_unstable_by(|a, b| a.0.cmp(&b.0));
                if fields.windows(2).any(|w| w[0].0 == w[1].0) {
                    return None;
                }
                let (names, values): (Vec<_>, Vec<_>) = fields.into_iter().unzip();
                let names = super::values::shared(&names);
                Value::Record(Fields::shaped(names, values.into_iter()))
            }
            Code::Keys(base, keys, at) => {
                let mut value = self.value(base, frame)?;
                if let Value::Cells(cells) = &value {
                    let mut known = vec![];
                    for (key, _) in keys {
                        known.push(self.value(key, frame)?);
                    }
                    return match cells.index(&known) {
                        Ok(v) => Some(v),
                        Err(e) => self.fail(at, "F001", e),
                    };
                }
                for (key, at) in keys {
                    let key = self.value(key, frame)?;
                    value = self.indexed(value, key, at)?;
                }
                value
            }
            Code::Negative(code, at) => match self.value(code, frame)? {
                Value::Integer(n) if n != i64::MIN && !self.traced => Value::Integer(-n),
                v => self.unary(Op::Neg, v, at)?,
            },
            Code::Positive(code, at) => {
                let v = self.value(code, frame)?;
                self.unary(Op::Pos, v, at)?
            }
            Code::Typed(code, check, owner) => {
                let v = self.value(code, frame)?;
                self.enforce(*owner, v, check)?
            }
            Code::Map(parts, call, at) => {
                let target = self.value(&parts[0], frame)?;
                let items = match self.value(&parts[1], frame)? {
                    Value::List(items) => items,
                    other => return self.standard(vec![target, other], at),
                };
                if let Some(host) = &self.host {
                    match host.mapping_remaining.get().checked_sub(items.len()) {
                        Some(left) => host.mapping_remaining.set(left),
                        None => {
                            let message = "map and expectation call budget exceeded";
                            return self.fail(at, "N001", message);
                        }
                    }
                }
                let mut remaining = super::neural::LIMIT;
                let mut out = Vec::with_capacity(items.len());
                #[cfg(not(all(feature = "jit", not(target_family = "wasm"))))]
                let _ = call;
                #[cfg(all(feature = "jit", not(target_family = "wasm")))]
                let quick = !self.traced && !self.watched && !self.metered;
                #[cfg(all(feature = "jit", not(target_family = "wasm")))]
                let start = (quick && items.len() >= 8 && !call.typed.hurried())
                    .then(std::time::Instant::now);
                #[cfg(all(feature = "jit", not(target_family = "wasm")))]
                let inner = (quick && items.len() >= 8).then(|| {
                    Rc::new(Frame {
                        outer: None,
                        places: vec![Place::Full(target.clone()), Place::Empty].into(),
                        kept: Cell::new(false),
                    })
                });
                let mut task = self.host.as_ref()
                    .and_then(|host| host.map_task(at.0, &at.1, items.len()));
                let saved = if self.observe_calls && let Some(map) = &task {
                    self.host.as_mut().and_then(|h| h.execution.as_mut())
                        .map(|c| std::mem::replace(&mut c.parent, map.id()))
                } else {
                    None
                };
                let answer = (|| {
                    for (i, item) in items.iter().enumerate() {
                        #[cfg(all(feature = "jit", not(target_family = "wasm")))]
                        if let Some(inner) = &inner {
                            let root = emit::typed::Root::Loop(1, &[], &call.code);
                            let map = if self.observe_calls { task.as_ref() } else { None };
                            let more = (call.typed).items(self, root, inner, &items[i..], 0, map);
                            if let Some(mut more) = more {
                                if !more.iter().all(|v| super::neural::fits(v, &mut remaining)) {
                                    return self.fail(at, "N001", "map exceeds element budget");
                                }
                                out.append(&mut more);
                                if let Some(task) = &mut task {
                                    task.mapped(out.len(), items.len());
                                }
                                break;
                            }
                            if let Some(start) = start
                                && i.is_power_of_two()
                            {
                                call.typed.hurry(start.elapsed(), i, items.len());
                            }
                        }
                        #[cfg(not(all(feature = "jit", not(target_family = "wasm"))))]
                        let _ = i;
                        let step = match &target {
                            Value::Compiled(f)
                                if f.body.parameters == 1
                                    && (f.home.is_none() || f.home == self.home) =>
                            {
                                let inner = self.given(&f.body, f.frame.as_ref(), vec![item.clone()]);
                                self.check(&f.body, &inner, at)?;
                                Step::Jump(f.body.clone(), inner, at.clone())
                            }
                            Value::Compiled(f) if f.arity() != 1 => {
                                return self.miscounted(f, 1, at);
                            }
                            other => self.apply(other.clone(), vec![item.clone()], at)?,
                        };
                        let v = self.finish(step)?;
                        if !super::neural::fits(&v, &mut remaining) {
                            return self.fail(at, "N001", "map exceeds element budget");
                        }
                        out.push(v);
                        if let Some(task) = &mut task {
                            task.mapped(out.len(), items.len());
                        }
                    }
                    Some(Value::List(out.into()))
                })();
                if let Some(parent) = saved
                    && let Some(context) = self.host.as_mut().and_then(|h| h.execution.as_mut())
                {
                    context.parent = parent;
                }
                if let Some(task) = task {
                    use super::execution::{Phase, cancelled};
                    task.end(if answer.is_some() {
                        Phase::Completed
                    } else if self.problem.as_ref().is_some_and(cancelled) {
                        Phase::Cancelled
                    } else {
                        Phase::Failed
                    });
                }
                answer?
            }
            Code::Combine(parts, at) => {
                let (a, b) = (self.value(&parts[0], frame)?, self.value(&parts[1], frame)?);
                self.combine(a, b, at)?
            }
            Code::Implies(parts, at) => {
                let law = self.host.as_ref()?.demand == Demand::Law;
                match self.value(&parts[0], frame)? {
                    Value::Bool(false) if !law => Value::Bool(true),
                    a @ Value::Residual(_) => {
                        let b = self.branch(&parts[1], frame, at.0, &at.1.last_child()?)?;
                        self.combine(a, b, at)?
                    }
                    a => {
                        let b = self.value(&parts[1], frame)?;
                        self.combine(a, b, at)?
                    }
                }
            }
            Code::Product(parts, names, at) => {
                let a = self.value(&parts[0], frame)?;
                if self.host.as_ref()?.tape.is_none()
                    && matches!(&a, Value::Dense(t) if t.shape().len() >= 2 && t.dtype().bits() <= 32)
                {
                    let locals = self.locals(names, frame)?;
                    let right = at.1.last_child()?;
                    let mut found = None;
                    self.ask(at.0, |host, env| {
                        env.locals = locals;
                        found = host.project_transposed(env, &right, &a)?;
                        Ok(Value::Null)
                    })?;
                    if found.is_some() {
                        return found;
                    }
                }
                let b = self.value(&parts[1], frame)?;
                self.combine(a, b, at)?
            }
            Code::Nested(code, names, at) => {
                let mut tensor = false;
                for name in names {
                    tensor |= self.peek(name, frame, |v| matches!(v, Value::Dense(_)))?;
                }
                if !tensor || self.traced || self.host.as_ref().is_none_or(|h| !h.fusion) {
                    return self.value(code, frame);
                }
                let mut values = vec![];
                if self.innermost(code, frame, &mut values).is_none() {
                    // An earlier step may fail first, so take them one by one.
                    self.problem = None;
                    return self.value(code, frame);
                }
                self.ask(at.0, |host, env| host.fuse_ready(env, &at.1, values))?
            }
            Code::Steps(source, body, at) => {
                let items = self.items(source, frame, at)?;
                let body = self.pool.body(*body);
                let mut out = vec![];
                for item in &items {
                    let inner = self.given(&body, Some(frame), vec![item.clone()]);
                    let Value::List(found) = self.body(&body, inner, None)? else {
                        return None;
                    };
                    out.extend(found.iter().cloned());
                    if out.len() > super::LIST_LIMIT {
                        return self.fail(at, "P001", "generator budget exceeded");
                    }
                }
                Value::List(out.into())
            }
            Code::Collect(clauses, element) => {
                Value::List(self.gather(clauses, element, frame)?.into())
            }
        })
    }

    fn indexed(&mut self, base: Value, key: Value, at: &At) -> Option<Value> {
        if let Value::Cells(cells) = &base {
            return match cells.index(std::slice::from_ref(&key)) {
                Ok(v) => Some(v),
                Err(e) => {
                    let node = at.1.parent().expect("an indexed value");
                    self.fail(&Rc::new((at.0, node)), "F001", e)
                }
            };
        }
        if matches!(
            base,
            Value::Snapshot(_) | Value::Module(_) | Value::Graph(_) | Value::Question(_)
        ) {
            return self.ask(at.0, |host, env| {
                let node = at.1.parent().expect("an indexed value");
                host.at_key(env, &node, &at.1, base, key)
            });
        }
        match super::binary::index(&base, &key) {
            Ok(v) => Some(v),
            Err(e) => self.fail(at, "B001", e),
        }
    }

    fn locals(
        &mut self,
        names: &[(Rc<str>, Code)],
        frame: &Rc<Frame>,
    ) -> Option<super::values::Locals> {
        let mut locals = super::values::Locals::default();
        for (name, code) in names {
            let v = self.value(code, frame)?;
            locals.insert(name.clone(), v);
        }
        Some(locals)
    }

    /// The operands of nested arithmetic, from left to right.
    fn innermost(&mut self, code: &Code, frame: &Rc<Frame>, out: &mut Vec<Value>) -> Option<()> {
        let parts = match code {
            Code::Arithmetic(_, parts, at) | Code::Combine(parts, at)
                if super::fuse::joins(&at.1) =>
            {
                &parts[..]
            }
            Code::Negative(part, _) => std::slice::from_ref(&**part),
            leaf => {
                out.push(self.value(leaf, frame)?);
                return Some(());
            }
        };
        parts
            .iter()
            .try_for_each(|part| self.innermost(part, frame, out))
    }

    fn items(&mut self, source: &Code, frame: &Rc<Frame>, at: &At) -> Option<Items> {
        match self.value(source, frame)? {
            Value::List(items) => Some(items),
            other
                if self.metered
                    && super::ordered::count(&other)
                        .is_ok_and(|n| n > super::graph_program::ITEMS) =>
            {
                self.fail(at, "P001", "graph program generator budget exceeded")
            }
            other => match super::expr::elements(other) {
                Ok(items) => Some(items),
                Err(e) => self.fail(at, "P001", e),
            },
        }
    }

    #[cfg(all(feature = "jit", not(target_family = "wasm")))]
    fn unfollowed(&self) -> bool {
        (self.host.as_ref()).is_none_or(|host| host.fold_trace.is_none())
    }

    /// Keep the state of a loop for a caller that wants to see each.
    fn follow(&mut self, state: &Value) {
        if let Some(host) = &mut self.host
            && let Some(trace) = &mut host.fold_trace
            && let Value::Dense(t) = state
        {
            trace.push(*t.clone());
        }
    }

    /// A definition reads itself before it has a value.
    fn cycle<T>(&mut self, id: BindingId) -> Option<T> {
        self.host.as_ref()?;
        let b = self.program.binding(id);
        let message = format!("strict initialization cycle for {}", b.key());
        let mut problem = self.program.error(b.owner, &b.statement, "M006", message);
        let start = self.defining.iter().position(|d| *d == id).unwrap_or(0);
        for &d in &self.defining[start..] {
            problem.notes.push(format!(
                "{} at {}",
                self.program.binding(d).name.text(),
                self.program.site(d)
            ));
        }
        self.problem = Some(problem);
        None
    }

    /// The answer of a condition or of a loop's guard.
    fn decided(&mut self, answer: Value, at: &At) -> Option<bool> {
        match answer {
            Value::Bool(b) => Some(b),
            _ if at.1.kind() == Kind::Guard => self.fail(at, "P001", "expected Boolean guard"),
            _ => self.fail(at, "K001", "a condition must be a Boolean"),
        }
    }

    /// Both arms of a condition that is not known yet.
    fn either(
        &mut self,
        guard: Value,
        parts: &[Code; 3],
        frame: &Rc<Frame>,
        at: &At,
    ) -> Option<Value> {
        let node = at.1.parent()?;
        let skip = node.children().count().checked_sub(2)?;
        let mut arms = node.children().skip(skip);
        let (then, other) = (arms.next()?, arms.next()?);
        let host = self.host.as_mut()?;
        let demand = std::mem::replace(&mut host.demand, Demand::Trace);
        let traced = std::mem::replace(&mut self.traced, true);
        let a = self.branch(&parts[1], frame, at.0, &then);
        let b = a
            .is_some()
            .then(|| self.branch(&parts[2], frame, at.0, &other));
        self.host.as_mut()?.demand = demand;
        self.traced = traced;
        let values = [guard, a?, b??];
        self.ask(at.0, |host, env| host.math_op(env, &node, Op::If, &values))
    }

    /// Code that may not run, because a condition before it is not known.
    fn branch(
        &mut self,
        code: &Code,
        frame: &Rc<Frame>,
        owner: ModuleId,
        node: &Node,
    ) -> Option<Value> {
        let host = self.host.as_mut()?;
        let saved = std::mem::take(&mut host.evidence);
        host.suspended += 1;
        let answer = self.value(code, frame);
        let host = self.host.as_mut()?;
        host.suspended -= 1;
        let result = match (answer, self.problem.take()) {
            (Some(v), _) => Ok(v),
            (None, Some(problem)) => Err(problem),
            (None, None) => {
                host.evidence = saved;
                return None;
            }
        };
        self.ask(owner, |host, env| host.unresolved(env, node, saved, result))
    }

    /// Run the inputs of a standard function, which `why` does not trace.
    fn quietly<T>(&mut self, work: impl FnOnce(&mut Self) -> Option<T>) -> Option<T> {
        if !self.traced {
            return work(self);
        }
        self.traced = false;
        self.host.as_mut()?.demand = Demand::Value;
        let answer = work(self);
        self.traced = true;
        self.host.as_mut()?.demand = Demand::Trace;
        answer
    }

    /// Give up a call that used too much of something.
    fn stop<T>(
        &mut self,
        body: &Body,
        at: &Option<At>,
        code: &'static str,
        message: impl Into<String>,
    ) -> Option<T> {
        self.host.as_ref()?;
        let at = match at {
            Some(at) => at.clone(),
            None => Rc::new((self.owner(body)?, self.program.binding(body.id?).body()?)),
        };
        self.fail(&at, code, message)
    }

    /// Give up with a problem at a place in the source.
    fn fail<T>(&mut self, at: &At, code: &'static str, message: impl Into<String>) -> Option<T> {
        // Without an evaluator, one runs the call again and finds the problem.
        self.host.as_ref()?;
        self.problem = Some(self.program.error(at.0, &at.1, code, message));
        None
    }

    fn unary(&mut self, op: Op, v: Value, at: &At) -> Option<Value> {
        self.ask(at.0, |host, env| host.math_op(env, &at.1, op, &[v]))
    }

    /// What `look` finds in a value, or else the value, which is computed once.
    fn find<R>(
        &mut self,
        code: &Code,
        frame: &Rc<Frame>,
        look: impl FnOnce(&Value) -> Option<R>,
    ) -> Option<Result<R, Value>> {
        self.peek(code, frame, |v| look(v).ok_or_else(|| v.clone()))
    }

    /// Look at a value where it is, instead of copying it first.
    fn peek<R>(
        &mut self,
        code: &Code,
        frame: &Rc<Frame>,
        look: impl FnOnce(&Value) -> R,
    ) -> Option<R> {
        // SAFETY: `look` only reads the value. It has no way to run code.
        if let Some(v) = unsafe { reach(code, frame) } {
            return Some(look(v));
        }
        Some(look(&self.value(code, frame)?))
    }

    /// Definitions can read one another to any depth.
    fn nested(&mut self, code: &Code, frame: &Rc<Frame>, at: &At) -> Option<Value> {
        let Some(room) = stack::Room::check(self.depth, &mut self.stack, self.fixed) else {
            return self.fail(at, "M008", stack::TOO_DEEP);
        };
        self.depth += 1;
        let answer = room.run(|| self.value(code, frame));
        self.depth -= 1;
        self.stack -= room.bytes();
        answer
    }

    fn gather(
        &mut self,
        clauses: &[Clause],
        element: &Hot,
        frame: &Rc<Frame>,
    ) -> Option<Vec<Value>> {
        let mut out = vec![];
        let mut budget = match self.metered {
            true => super::graph_program::ITEMS,
            false => super::LIST_LIMIT,
        };
        let Some((Clause::Each(at, source, site), rest)) = clauses.split_first() else {
            self.collect(clauses, element, frame, &mut out, &mut budget)?;
            return Some(out);
        };
        let items = self.items(source, frame, site)?;
        let Some(left) = budget.checked_sub(items.len()) else {
            return self.fail(site, "P001", "generator budget exceeded");
        };
        budget = left;
        // Most lists are short, and a look at the clock is not free.
        #[cfg(all(feature = "jit", not(target_family = "wasm")))]
        let start = (items.len() >= 8 && !element.typed.hurried()).then(std::time::Instant::now);
        #[cfg_attr(
            not(all(feature = "jit", not(target_family = "wasm"))),
            expect(unused_variables)
        )]
        for (i, item) in items.iter().enumerate() {
            #[cfg(all(feature = "jit", not(target_family = "wasm")))]
            if !self.traced && !self.watched && !self.metered {
                let root = emit::typed::Root::Loop(*at, rest, &element.code);
                let more = (element.typed).items(self, root, frame, &items[i..], budget, None);
                if let Some(mut more) = more {
                    if out.is_empty() {
                        return Some(more);
                    }
                    out.append(&mut more);
                    return Some(out);
                }
            }
            frame.places.borrow_mut()[*at] = Place::Full(item.clone());
            self.collect(rest, element, frame, &mut out, &mut budget)?;
            // A few slow items are worth compiling for as well as many.
            #[cfg(all(feature = "jit", not(target_family = "wasm")))]
            if let Some(start) = start
                && (i + 1).is_power_of_two()
            {
                element.typed.hurry(start.elapsed(), i + 1, items.len());
            }
        }
        Some(out)
    }

    fn collect(
        &mut self,
        clauses: &[Clause],
        element: &Hot,
        frame: &Rc<Frame>,
        out: &mut Vec<Value>,
        budget: &mut usize,
    ) -> Option<()> {
        let Some((clause, rest)) = clauses.split_first() else {
            out.push(self.hot(element, frame)?);
            return Some(());
        };
        match clause {
            Clause::Guard(test, site) => {
                let answer = self.hot(test, frame)?;
                if self.decided(answer, site)? {
                    self.collect(rest, element, frame, out, budget)?;
                }
            }
            Clause::Each(at, source, site) => {
                let items = self.items(source, frame, site)?;
                let Some(left) = budget.checked_sub(items.len()) else {
                    return self.fail(site, "P001", "generator budget exceeded");
                };
                *budget = left;
                for item in &items {
                    frame.places.borrow_mut()[*at] = Place::Full(item.clone());
                    self.collect(rest, element, frame, out, budget)?;
                }
            }
        }
        Some(())
    }
}

/// Whether a list holds an item, if all are plain values of one kind.
fn contains(list: &Value, item: &Value) -> Option<bool> {
    let Value::List(xs) = list else {
        return None;
    };
    for x in xs {
        let equal = match (x, item) {
            (Value::String(a), Value::String(b)) => a == b,
            (Value::Integer(a), Value::Integer(b)) => a == b,
            (Value::Bool(a), Value::Bool(b)) => a == b,
            _ => return None,
        };
        if equal {
            return Some(true);
        }
    }
    Some(false)
}

/// The value of code that only reads, if it is there already. It may be a
/// field or an item of a value in a frame.
///
/// # Safety
///
/// Nothing may write to a place of these frames while the answer is in use.
unsafe fn reach<'v>(code: &'v Code, frame: &'v Rc<Frame>) -> Option<&'v Value> {
    match code {
        Code::Constant(v) => Some(v),
        // SAFETY: the caller promises that nothing writes to the places.
        Code::Read(up, at) | Code::Demand(up, at, _) => unsafe { placed(frame, *up, *at) },
        Code::Member(base, name, hint, _) => {
            let base = match &**base {
                // SAFETY: as above.
                Code::Read(up, at) => unsafe { placed(frame, *up, *at) },
                // SAFETY: as above.
                base => unsafe { reach(base, frame) },
            };
            match base? {
                Value::Record(fields) => fields.near(name, hint),
                _ => None,
            }
        }
        Code::Index(parts, _) => {
            // SAFETY: as above.
            let (base, key) = unsafe { (reach(&parts[0], frame)?, reach(&parts[1], frame)?) };
            match (base, key) {
                (Value::List(xs) | Value::Tuple(xs), Value::Integer(i)) => {
                    xs.get(usize::try_from(*i).ok()?)
                }
                _ => None,
            }
        }
        _ => None,
    }
}

/// The value in a place, if there is one already.
///
/// # Safety
///
/// Nothing may write to a place of these frames while the answer is in use.
#[inline(always)]
unsafe fn placed(frame: &Rc<Frame>, up: usize, at: usize) -> Option<&Value> {
    let home = outward(frame, up)?;
    // SAFETY: the caller promises that nothing writes to the places.
    match unsafe { home.places.try_borrow_unguarded() }
        .ok()?
        .get(at)?
    {
        Place::Full(v) => Some(v),
        _ => None,
    }
}

/// Most conditions compare a value that is there with a text or a number.
#[inline]
fn plain_truth(code: &Code, frame: &Rc<Frame>) -> Option<bool> {
    let Code::Equal(expected, parts, _) = code else {
        return None;
    };
    let Code::Constant(b) = &parts[1] else {
        return None;
    };
    // SAFETY: a comparison runs no code that could change the frame.
    let equal = match (unsafe { reach(&parts[0], frame) }?, b) {
        (Value::String(a), Value::String(b)) => a == b,
        (Value::Integer(a), Value::Integer(b)) => a == b,
        _ => return None,
    };
    Some(equal == *expected)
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
    /// Whether it only reads its arguments, and its answer has no part of them.
    #[cfg(all(feature = "jit", not(target_family = "wasm")))]
    fn reads(&self) -> bool {
        match self {
            Self::Sum | Self::Most(_) | Self::Best(_) | Self::Format => true,
            Self::Portable(name) => matches!(
                *name,
                "codepoints"
                    | "extension"
                    | "fileName"
                    | "findRegex"
                    | "lexRegex"
                    | "gcd"
                    | "isNull"
                    | "join"
                    | "jsonKind"
                    | "lcm"
                    | "lines"
                    | "lower"
                    | "matchesRegex"
                    | "parseFloat"
                    | "parseInt"
                    | "parseJson"
                    | "replace"
                    | "replaceRegex"
                    | "sortOrder"
                    | "split"
                    | "toJson"
                    | "trim"
                    | "upper"
                    | "words"
            ),
            _ => false,
        }
    }

    fn apply(&self, args: &mut [Value]) -> Option<Value> {
        Some(match (self, args) {
            // Compiled calls can pass a computed list here, without the
            // interpreter's shortcut for counting a list in place.
            (Self::Count, [Value::List(items)]) => Value::Integer(items.len() as i64),
            // The host reports what does not convert.
            (Self::Float(p), [x @ (Value::Float(_) | Value::Integer(_))]) => {
                Value::Float(super::tensor::cast(x, *p).ok()?)
            }
            (Self::Concat, all @ [Value::List(_), ..]) => {
                let mut total = 0;
                for part in all.iter() {
                    let Value::List(xs) = part else {
                        return None;
                    };
                    total += xs.len();
                }
                if total > super::LIST_LIMIT {
                    return None;
                }
                let (Value::List(first), rest) = all.split_first_mut()? else {
                    return None;
                };
                let lists: Vec<_> = rest
                    .iter()
                    .filter_map(|v| match v {
                        Value::List(xs) => Some(xs),
                        _ => None,
                    })
                    .collect();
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
                super::ordered::window(&Value::List(xs.clone()), 0, n)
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
                Value::Integer(if (*a).cmp(b) == *wanted { *a } else { *b })
            }
            (Self::Best(wanted), [Value::List(xs)]) => {
                let mut best = None;
                for x in xs.iter() {
                    let Value::Integer(n) = x else { return None };
                    if best.is_none_or(|b| n.cmp(&b) == *wanted) {
                        best = Some(*n);
                    }
                }
                Value::Integer(best?)
            }
            (Self::Format, args) => {
                use std::fmt::Write;
                let mut text = String::new();
                for part in args {
                    match part {
                        Value::String(s) => text.push_str(s),
                        Value::Integer(i) => write!(text, "{i}").ok()?,
                        _ => return None,
                    }
                }
                Value::String(text.into())
            }
            (Self::Arange, args) => super::transformer::arange(args).ok()?,
            (Self::Portable(name), args) => super::portable::apply(name, args).ok()?,
            _ => return None,
        })
    }
}

/// What a call from the evaluator came to.
pub(super) enum Quick {
    Answer(Value),
    /// What went wrong, and the function that this call reached, if the
    /// caller is to name it.
    Fails(Problem, Option<BindingId>),
    Unknown,
}

/// A run gave up without saying why.
fn lost(program: &Program, node: &Node) -> Problem {
    program.error(0, node, "M008", "this expression could not be evaluated")
}

impl Engine<'_> {
    /// Evaluate an expression in the compact form, if it has one.
    pub(super) fn compact(&mut self, env: &Env, node: &Node) -> Option<ebo_modules::Result<Value>> {
        let program = self.program;
        if !matches!(
            node.kind(),
            Kind::Binary
                | Kind::Block
                | Kind::Call
                | Kind::Choice
                | Kind::Group
                | Kind::Index
                | Kind::Lambda
                | Kind::List
                | Kind::Record
                | Kind::Select
                | Kind::Tuple
                | Kind::Unary
        ) {
            return None;
        }
        let pool = self.shared_pool();
        let owner = self.module_of(env.instance);
        let key = (owner, node.clone());
        let fits = |s: &&Snippet| s.names.iter().eq(env.locals.names());
        let known = pool.snippets.borrow().get(&key).map(|all| {
            let found = all.iter().find(fits);
            found.map(|s| s.body.clone())
        });
        let body = match known.flatten() {
            Some(body) => body?,
            None => {
                let names: Vec<_> = env.locals.names().cloned().collect();
                let body = snippet(program, &pool, owner, node, &names);
                let mut snippets = pool.snippets.borrow_mut();
                let all = snippets.entry(key).or_default();
                all.push(Snippet {
                    names,
                    body: body.clone(),
                });
                body?
            }
        };
        let values = env.locals.values().cloned().collect();
        let home = self.home(env.instance);
        Some(self.attempt(node, |run| {
            run.home = home;
            run.start(&body, values)
        }))
    }

    /// The block that an instance belongs to, if it is one.
    fn home(&self, instance: Instance) -> Home {
        let module = self.module_of(instance);
        let inner = self.program.module(module).parent.is_some();
        inner.then_some((module, instance))
    }

    /// Run code of the compact form for an expression in the source.
    fn attempt(
        &mut self,
        node: &Node,
        work: impl FnOnce(&mut Run) -> Option<Value>,
    ) -> ebo_modules::Result<Value> {
        let pool = self.shared_pool();
        let program = self.program;
        let mut run = Run::new(Linked::Now(program), &pool, Some(self));
        let answer = work(&mut run);
        let problem = run.problem.take();
        answer.ok_or_else(|| problem.unwrap_or_else(|| lost(program, node)))
    }

    /// Call a function value that the compact form made.
    pub(super) fn closure(
        &mut self,
        env: &Env,
        node: &Node,
        f: &Closure,
        values: Vec<Value>,
    ) -> ebo_modules::Result<Value> {
        let at: At = Rc::new((self.module_of(env.instance), node.clone()));
        self.attempt(node, |run| {
            run.home = f.home;
            let frame = run.given(&f.body, f.frame.as_ref(), values);
            let answer = run.check(&f.body, &frame, &at);
            let answer = answer.and_then(|()| run.body(&f.body, frame, Some(at)));
            run.close(answer)
        })
    }

    fn shared_pool(&mut self) -> Rc<Pool> {
        self.pool
            .get_or_insert_with(|| Rc::new(Pool::hosted()))
            .clone()
    }

    /// Answer a call to a module function. Its arguments already satisfy the
    /// parameter types.
    pub(super) fn quick(&mut self, frame: &Env, id: BindingId, params: &Node) -> Quick {
        let program = self.program;
        // The debugger follows each step of a body.
        if self.watched() {
            return Quick::Unknown;
        }
        // Calls of a graph program go through the metered evaluator.
        if self.graph_fuel.is_some() {
            return Quick::Unknown;
        }
        let pool = self.shared_pool();
        let Some(at) = pool.routine(program, id) else {
            return Quick::Unknown;
        };
        let body = pool.body(at);
        if body.code(Linked::Now(program), &pool).is_none() {
            return Quick::Unknown;
        }
        let arguments: Option<Vec<_>> = params
            .children()
            .map(|p| frame.locals.get(p.first_token()?.text()).cloned())
            .collect();
        let Some(arguments) = arguments else {
            return Quick::Unknown;
        };
        let home = self.home(frame.instance);
        let mut run = Run::new(Linked::Now(program), &pool, Some(self));
        run.home = home;
        let answer = run.start(&body, arguments);
        let (problem, blamed) = (run.problem.take(), run.blamed);
        match answer {
            Some(v) => Quick::Answer(v),
            None => Quick::Fails(problem.unwrap_or_else(|| lost(program, params)), blamed),
        }
    }

    /// How many functions and expressions have a compact form so far.
    pub(super) fn lowered(&self) -> usize {
        let count = |pool: &Rc<Pool>| pool.bodies.borrow().len() + pool.snippets.borrow().len();
        self.pool.as_ref().map_or(0, count)
    }

    pub(super) fn watched(&self) -> bool {
        self.vm.as_ref().is_some_and(|vm| vm.watched())
    }
}

/// A program that ships with Ebo. Its code was lowered when Ebo was built, or
/// else is lowered on first use.
pub(crate) struct Shipped {
    program: OnceCell<Program>,
    link: fn() -> Program,
    pool: Pool,
    /// Functions lowered for an evaluator to run.
    shared: Rc<Pool>,
}

impl Shipped {
    pub fn new(program: Program) -> Self {
        Self {
            program: OnceCell::from(program),
            link: || unreachable!("a program that is linked already"),
            pool: Pool::default(),
            // The program ships with Ebo, so a run does not check it again.
            shared: Rc::new(Pool {
                hosted: true,
                checked: Cell::new(true),
                ..Pool::default()
            }),
        }
    }

    /// A program with the code that `prepared` gave for it.
    pub fn saved(code: &'static [u8], link: fn() -> Program) -> Self {
        let Some(pool) = image::load(code) else {
            return Self::new(link());
        };
        Self {
            program: OnceCell::new(),
            link,
            pool,
            ..Self::new(Program::default())
        }
    }

    fn program(&self) -> &Program {
        self.program.get_or_init(self.link)
    }

    /// Call a function in an evaluator, which starts with the functions that
    /// earlier calls lowered.
    pub fn evaluate(&self, name: &str, values: Vec<Value>) -> ebo_modules::Result<Value> {
        super::call_within(
            stack::TRUSTED,
            self.program(),
            Some(self.shared.clone()),
            name,
            values,
            None,
        )
    }

    pub fn call(&self, name: &'static str, values: Vec<Value>) -> ebo_modules::Result<Value> {
        match self.quick(name, values.clone()) {
            Some(answer) => Ok(answer),
            None => self.evaluate(name, values),
        }
    }

    pub fn quick(&self, name: &str, values: Vec<Value>) -> Option<Value> {
        let at = match &self.pool.saved {
            Some(saved) => saved.entry(name)?,
            None => {
                let id = *self.program().module(0).locals.get(name)?;
                self.pool.routine(self.program(), id)?
            }
        };
        let body = self.pool.body(at);
        Run::new(Linked::Later(self), &self.pool, None).start(&body, values)
    }

    /// The evaluator's answer, to compare with.
    #[cfg(test)]
    pub fn reference(&self, name: &str, values: Vec<Value>) -> ebo_modules::Result<Value> {
        super::call_within(stack::TRUSTED, self.program(), None, name, values, None)
    }
}

/// The code of a program that ships with Ebo, for `Shipped::saved`.
pub(crate) fn prepared(program: &Program) -> Option<Vec<u8>> {
    image::save(program)
}

#[cfg(test)]
pub(crate) fn equal(a: &Value, b: &Value) -> bool {
    same(a, b)
}
