//! Machine code for function bodies that run often.
//!
//! Conditions, field reads, list elements, comparisons and whole numbers run
//! as machine code. Every other step calls the evaluator with its `Code`, and
//! so does a step that meets a value it does not expect: reading a value has
//! no effect, so starting that step again gives the evaluator's own answer.
use super::{
    super::{
        text::Text,
        values::{Offsets, address, shared_at, vector_at},
    },
    Callee, Code, Frame, Inline, Math, Native, Place, Run, Step, Than, Value, data, same, simple,
};
use cranelift::{
    codegen::{
        CodegenError, Context,
        cursor::{Cursor, FuncCursor},
        ir::{BlockArg, StackSlot, StackSlotData, StackSlotKind},
        isa::{OwnedTargetIsa, TargetIsa},
    },
    prelude::{
        AbiParam, Block, Configurable, FunctionBuilder, FunctionBuilderContext, InstBuilder, IntCC,
        MemFlagsData, Signature, Value as Ssa, settings, types,
    },
};
use cranelift_jit::{JITBuilder, JITModule};
use cranelift_module::{Module, default_libcall_names};
use std::{
    cell::{Cell, OnceCell, RefCell},
    ffi::c_void,
    mem::MaybeUninit,
    rc::Rc,
    sync::mpsc::{Receiver, Sender, TryRecvError, channel},
};

pub(super) mod typed;

/// Runs before code is worth compiling, which takes about a millisecond.
const WARM: u32 = 8000;
/// Steps of code in one function. Longer ones take too long to compile.
const LARGEST: usize = 1500;
const VALUE: i32 = size_of::<Value>() as i32;
/// Every payload that this code reads starts at a whole word.
const PAYLOAD: i32 = 8;

const NULL: i64 = 0;
const BOOL: i64 = 1;
const INTEGER: i64 = 2;
const STRING: i64 = 3;
const LIST: i64 = 4;
const TUPLE: i64 = 5;
const RECORD: i64 = 6;
const RESIDUAL: i64 = 7;
const PATTERN: i64 = 8;

/// How often code ran, then its machine code if it has any.
#[derive(Default)]
pub(super) struct Slot {
    runs: Cell<u32>,
    /// The machine code met a value that it cannot handle, after it computed
    /// something. Starting again each time could take twice as long at every
    /// level of a recursion.
    given_up: Cell<bool>,
    waiting: RefCell<Option<Waiting>>,
    /// Most code never gets one, and it is large.
    machine: OnceCell<Option<Box<Machine>>>,
}

impl Slot {
    #[inline]
    pub(super) fn get(&self, code: &Code) -> Option<&Machine> {
        let runs = self.runs.get();
        if runs < WARM {
            self.runs.set(runs + 1);
            return None;
        }
        if self.given_up.get() {
            return None;
        }
        match self.machine.get() {
            Some(machine) => machine.as_deref(),
            None => self.prepare(code),
        }
    }

    /// Hand the code to the compiler, or ask whether it is done. The evaluator
    /// runs the function until then.
    #[cold]
    fn prepare(&self, code: &Code) -> Option<&Machine> {
        let mut waiting = self.waiting.borrow_mut();
        let machine = match &*waiting {
            None => {
                *waiting = start(code, self);
                if waiting.is_some() {
                    return None;
                }
                None
            }
            Some(at) => match at.answer.try_recv() {
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => None,
                Ok(compiled) => {
                    let first = compiled.first();
                    first.and_then(|code| Machine::new(code, waiting.take()?))
                }
            },
        };
        *waiting = None;
        self.machine
            .get_or_init(|| machine.map(Box::new))
            .as_deref()
    }
}

type Entry = unsafe extern "C" fn(*mut c_void, *const Rc<Frame>, *mut Place, *mut Value) -> usize;

const FAILED: i64 = 0;
const DONE: i64 = 1;
const JUMP: i64 = 2;

pub(super) struct Machine {
    entry: Entry,
    module: Option<JITModule>,
    /// The code compares record names by address, so they stay alive.
    _names: Vec<Rc<Vec<String>>>,
}

pub(super) enum Outcome<'c> {
    Failed,
    Done(Value),
    /// The evaluator goes on with this code, which ends the function.
    Rest(&'c Code),
    /// A call ends the function.
    Jump(Step),
}

impl Drop for Machine {
    fn drop(&mut self) {
        if let Some(module) = self.module.take() {
            // SAFETY: only `run` calls into this code, and it borrows `self`.
            unsafe { module.free_memory() }
        }
    }
}

impl Machine {
    #[inline]
    pub(super) fn run<'c>(&'c self, run: &mut Run<'_, '_>, frame: &Rc<Frame>) -> Outcome<'c> {
        let mut out = MaybeUninit::<Value>::uninit();
        // SAFETY: the vector of places keeps its length and so its address
        // while the function runs. The code was made for this body, whose
        // frames have a place for each index in it. It writes `out` before it
        // returns DONE, and otherwise returns the address of a part of the
        // body's code, which lives as long as `self`.
        unsafe {
            let places = (*frame.places.as_ptr()).as_mut_ptr();
            let host = std::ptr::from_mut(run).cast();
            let status = (self.entry)(host, frame, places, out.as_mut_ptr());
            match status as i64 {
                FAILED => Outcome::Failed,
                DONE => Outcome::Done(out.assume_init()),
                JUMP => Outcome::Jump(run.next.take().expect("a call to run")),
                code => Outcome::Rest(&*(code as *const Code)),
            }
        }
    }

    fn new(compiled: &Compiled, waiting: Waiting) -> Option<Self> {
        let isa = HOST.with(|host| Some(host.as_ref()?.isa.clone()))?;
        let mut module = JITModule::new(JITBuilder::with_isa(isa, default_libcall_names()));
        let Some(entry) = load(&mut module, compiled) else {
            // SAFETY: no pointer into this module was ever taken.
            unsafe { module.free_memory() }
            return None;
        };
        Some(Self {
            entry,
            module: Some(module),
            _names: waiting.names,
        })
    }
}

fn load(module: &mut JITModule, compiled: &Compiled) -> Option<Entry> {
    let signature = convention(module.isa());
    let id = module.declare_anonymous_function(&signature).ok()?;
    module
        .define_function_bytes(id, compiled.alignment, &compiled.code, &[])
        .ok()?;
    module.finalize_definitions().ok()?;
    let entry = module.get_finalized_function(id);
    // SAFETY: the function was compiled with this signature and convention.
    Some(unsafe { std::mem::transmute::<*const u8, Entry>(entry) })
}

/// The signature of `Entry`.
fn convention(isa: &dyn TargetIsa) -> Signature {
    let word = AbiParam::new(types::I64);
    let mut signature = Signature::new(isa.default_call_conv());
    signature.params = vec![word; 4];
    signature.returns = vec![word];
    signature
}

// ---- The compiler's own thread ----

/// A function that the compiler works on.
struct Waiting {
    answer: Receiver<Vec<Compiled>>,
    names: Vec<Rc<Vec<String>>>,
}

struct Compiled {
    code: Vec<u8>,
    alignment: u64,
}

struct Job {
    contexts: Vec<Context>,
    isa: OwnedTargetIsa,
    answer: Sender<Vec<Compiled>>,
}

struct Host {
    isa: OwnedTargetIsa,
    /// The same machine, for code that is worth optimizing.
    quick: OwnedTargetIsa,
    layout: Layout,
    compiler: RefCell<Option<Sender<Job>>>,
}

thread_local! {
    static HOST: Option<Host> = host();
}

/// Translate code here, because its values belong to this thread, and leave
/// the rest to the compiler.
fn start(code: &Code, slot: &Slot) -> Option<Waiting> {
    if size(code) > LARGEST {
        return None;
    }
    HOST.with(|host| {
        let host = host.as_ref()?;
        let (context, names) = emit(&*host.isa, &host.layout, code, slot)?;
        let (sender, answer) = channel();
        let job = Job {
            contexts: vec![context],
            isa: host.isa.clone(),
            answer: sender,
        };
        host.send(job)?;
        Some(Waiting { answer, names })
    })
}

impl Host {
    /// The compiler ends if it fails on a function. The next one gets another.
    fn send(&self, mut job: Job) -> Option<()> {
        let mut compiler = self.compiler.borrow_mut();
        if let Some(running) = &*compiler {
            match running.send(job) {
                Ok(()) => return Some(()),
                Err(refused) => job = refused.0,
            }
        }
        let (sender, jobs) = channel::<Job>();
        std::thread::Builder::new()
            .name("ebo compiler".into())
            .spawn(move || {
                for job in jobs {
                    let all = job.contexts.into_iter().map(|c| compile(c, &*job.isa));
                    if let Some(compiled) = all.collect() {
                        // Nobody waits any more if the program is over.
                        let _ = job.answer.send(compiled);
                    }
                }
            })
            .ok()?;
        sender.send(job).ok()?;
        *compiler = Some(sender);
        Some(())
    }
}

fn compile(mut context: Context, isa: &dyn TargetIsa) -> Option<Compiled> {
    let made = match context.compile(isa, &mut Default::default()) {
        Ok(made) => made,
        // Only tests verify, and one must fail then: the evaluator would hide it.
        Err(e) if matches!(e.inner, CodegenError::Verifier(_)) => {
            eprintln!("invalid machine code: {:?}\n{}", e.inner, e.func.display());
            std::process::abort();
        }
        Err(_) => return None,
    };
    // Everything that the code calls stands in it as an address.
    made.buffer.relocs().is_empty().then(|| Compiled {
        code: made.code_buffer().to_vec(),
        alignment: u64::from(made.buffer.min_alignment)
            .max(isa.function_alignment().minimum.into())
            .max(isa.symbol_alignment()),
    })
}

fn target(effort: &str) -> Option<OwnedTargetIsa> {
    let mut flags = settings::builder();
    for (name, value) in [
        ("use_colocated_libcalls", "false"),
        ("is_pic", "false"),
        ("opt_level", effort),
        ("enable_verifier", super::super::native::verifies()),
    ] {
        flags.set(name, value).ok()?;
    }
    let isa = cranelift_native::builder().ok()?;
    isa.finish(settings::Flags::new(flags)).ok()
}

fn host() -> Option<Host> {
    Some(Host {
        // Such code mostly calls and branches, so optimizing it costs more
        // time than it saves.
        isa: target("none")?,
        quick: target("speed")?,
        layout: Layout::measure()?,
        compiler: RefCell::default(),
    })
}

/// Where the parts of values and frames are, in bytes.
struct Layout {
    values: Offsets,
    /// The kinds of a place without a value. Larger than any kind of value.
    empty: i64,
    /// From the start of a shared text to its characters.
    characters: i32,
    /// From the address of a frame: its outer frame, and its first place.
    outer: i32,
    places: i32,
}

fn kind<T>(v: &T) -> i64 {
    // SAFETY: callers pass a `Value` or a `Place`, whose first byte is the kind.
    unsafe { *std::ptr::from_ref(v).cast::<u8>() }.into()
}

impl Layout {
    /// `None` if this build lays anything out in another way than this module
    /// expects.
    fn measure() -> Option<Self> {
        let word = |v: &Value, at: i32| {
            // SAFETY: within the value, and only for words that it wrote.
            unsafe {
                *std::ptr::from_ref(v)
                    .cast::<u8>()
                    .offset(at as isize)
                    .cast::<usize>()
            }
        };
        let values = Offsets::measure()?;
        let text: Rc<str> = "ab".into();
        let string = Value::String(Text::from("ab"));
        let start = word(&string, PAYLOAD);
        let characters = match &string {
            Value::String(t) => t.as_str().as_ptr() as usize - start,
            _ => return None,
        };
        let list = Value::List(vec![Value::Null; 3].into());
        let frame = Rc::new(Frame {
            outer: None,
            places: vec![Place::Empty].into(),
            kept: Cell::new(false),
        });
        let inside = shared_at(&frame)?;
        // SAFETY: only the address is taken.
        let vector = frame.places.as_ptr() as usize - Rc::as_ptr(&frame) as usize;
        let elements = vector_at(&[0_usize])?;
        let first = unsafe { *((address(&frame) + inside + vector + elements) as *const usize) };
        let full = Place::Full(Value::Integer(7));
        let seven = match &full {
            Place::Full(v) => std::ptr::eq(std::ptr::from_ref(v).cast(), &full),
            _ => false,
        };
        let empty = kind(&Place::Empty);
        let sound = size_of::<Place>() == size_of::<Value>()
            && size_of::<Option<Rc<Frame>>>() == size_of::<usize>()
            && seven
            && kind(&full) == INTEGER
            && word(&Value::Integer(7), PAYLOAD) == 7
            && kind(&Value::Null) == NULL
            && kind(&Value::Bool(true)) == BOOL
            && kind(&string) == STRING
            && word(&string, 2 * PAYLOAD) == text.len()
            && word(&Value::String(Text::default()), PAYLOAD) == 0
            && kind(&list) == LIST
            && values.buffer == 0
            && word(&list, PAYLOAD + values.len) == 3
            && kind(&Value::Tuple(vec![].into())) == TUPLE
            && kind(&Value::Record(Default::default())) == RECORD
            && kind(&Place::Running) == empty + 1
            && first == frame.places.borrow().as_ptr() as usize;
        sound.then(|| {
            Some(Self {
                values,
                empty,
                characters: i32::try_from(characters).ok()?,
                outer: i32::try_from(inside + std::mem::offset_of!(Frame, outer)).ok()?,
                places: i32::try_from(inside + vector + elements).ok()?,
            })
        })?
    }
}

fn size(code: &Code) -> usize {
    let all = |codes: &[Code]| codes.iter().map(size).sum::<usize>();
    1 + match code {
        Code::If(parts, _) => all(&parts[..]),
        Code::Fresh(_, inner) | Code::Member(inner, ..) | Code::Not(inner, _) => size(inner),
        Code::Record(_, items)
        | Code::List(items)
        | Code::Tuple(items)
        | Code::Native(_, items, _)
        | Code::Call(_, items, _) => all(items),
        Code::Append(list, items, _) => size(list) + all(items),
        Code::Index(parts, _)
        | Code::Gate(_, parts, _)
        | Code::Equal(_, parts, _)
        | Code::Order(_, parts, _)
        | Code::Arithmetic(_, parts, _)
        | Code::Floor(parts, ..)
        | Code::Within(parts, _) => all(&parts[..]),
        Code::Map(parts, ..) => all(&parts[..]),
        Code::Nested(inner, ..) => size(inner),
        Code::Inline(call) => all(&call.args) + size(&call.code),
        _ => 0,
    }
}

// ---- What the code calls ----

/// SAFETY of every function below: the machine code passes the run and the
/// frame that `Machine::run` gave it, parts of the body's own code, and the
/// addresses of values or of room for one. The run is not borrowed while the
/// machine code runs.
macro_rules! run {
    ($run:ident) => {
        &mut *$run.cast::<Run<'_, '_>>()
    };
}

unsafe extern "C" fn value(
    run: *mut c_void,
    frame: *const Rc<Frame>,
    code: *const Code,
    out: *mut Value,
) -> i64 {
    unsafe {
        match run!(run).value(&*code, &*frame) {
            Some(v) => {
                out.write(v);
                1
            }
            None => 0,
        }
    }
}

const NO: i64 = 1;
const YES: i64 = 2;

/// Whether a condition holds, or 3 if it is not a Boolean.
unsafe extern "C" fn truth(run: *mut c_void, frame: *const Rc<Frame>, code: *const Code) -> i64 {
    match unsafe { run!(run).truth(&*code, &*frame) } {
        None => 0,
        Some(Ok(false)) => NO,
        Some(Ok(true)) => YES,
        Some(Err(_)) => 3,
    }
}

/// Compute a definition that nothing has read yet.
unsafe extern "C" fn demand(run: *mut c_void, frame: *const Rc<Frame>, code: *const Code) -> i64 {
    unsafe { run!(run).value(&*code, &*frame) }.is_some().into()
}

unsafe extern "C" fn copy(from: *const Value, to: *mut Value) {
    unsafe { to.write((*from).clone()) }
}

unsafe extern "C" fn discard(v: *mut Value) {
    unsafe { v.drop_in_place() }
}

unsafe extern "C" fn clear(place: *mut Place) {
    unsafe { *place = Place::Empty }
}

unsafe extern "C" fn put(place: *mut Place, v: *const Value) {
    unsafe { *place = Place::Full(v.read()) }
}

/// The field that a member names, or null.
unsafe extern "C" fn field(code: *const Code, base: *const Value) -> *const Value {
    match unsafe { (&*code, &*base) } {
        (Code::Member(_, name, hint, _), Value::Record(fields)) => fields
            .near(name, hint)
            .map_or(std::ptr::null(), std::ptr::from_ref),
        _ => std::ptr::null(),
    }
}

/// Members and elements that are not in a record or a list.
unsafe extern "C" fn member(
    run: *mut c_void,
    out: *mut Value,
    code: *const Code,
    base: *const Value,
) -> i64 {
    unsafe {
        let Code::Member(_, name, _, at) = &*code else {
            unreachable!("a member")
        };
        let base = (*base).clone();
        match run!(run).ask(at.0, |host, env| host.member(env, &at.1, base, name)) {
            Some(v) => {
                out.write(v);
                1
            }
            None => 0,
        }
    }
}

unsafe extern "C" fn element(
    run: *mut c_void,
    out: *mut Value,
    code: *const Code,
    base: *const Value,
    key: *const Value,
) -> i64 {
    unsafe {
        let Code::Index(_, at) = &*code else {
            unreachable!("an element")
        };
        match run!(run).indexed((*base).clone(), (*key).clone(), at) {
            Some(v) => {
                out.write(v);
                1
            }
            None => 0,
        }
    }
}

unsafe extern "C" fn alike(a: *const u8, b: *const u8, len: usize) -> i64 {
    let bytes = |p| unsafe { std::slice::from_raw_parts(p, len) };
    (bytes(a) == bytes(b)).into()
}

/// Whether two values are the same, or 0 if the evaluator has to say.
unsafe extern "C" fn equal(a: *const Value, b: *const Value) -> i64 {
    let (a, b) = unsafe { (&*a, &*b) };
    match (a, b) {
        (Value::String(a), Value::String(b)) => 1 + i64::from(a == b),
        (Value::Integer(a), Value::Integer(b)) => 1 + i64::from(a == b),
        _ if data(a) && data(b) => 1 + i64::from(same(a, b)),
        _ => 0,
    }
}

unsafe extern "C" fn within(item: *const Value, list: *const Value) -> i64 {
    match super::contains(unsafe { &*list }, unsafe { &*item }) {
        None => 0,
        Some(found) => 1 + i64::from(found),
    }
}

/// Let the evaluator combine two values: 0 for a failure, 3 for an answer that
/// is not a Boolean.
unsafe extern "C" fn compare(
    run: *mut c_void,
    code: *const Code,
    a: *const Value,
    b: *const Value,
) -> i64 {
    let mut out = MaybeUninit::uninit();
    unsafe {
        if combine(run, code, a, b, out.as_mut_ptr()) == 0 {
            return 0;
        }
        match out.assume_init() {
            Value::Bool(false) => NO,
            Value::Bool(true) => YES,
            _ => 3,
        }
    }
}

unsafe extern "C" fn combine(
    run: *mut c_void,
    code: *const Code,
    a: *const Value,
    b: *const Value,
    out: *mut Value,
) -> i64 {
    unsafe {
        let (Code::Arithmetic(_, _, at) | Code::Equal(_, _, at) | Code::Order(_, _, at)) = &*code
        else {
            unreachable!("an operator on two values")
        };
        if let Code::Arithmetic(op, ..) = &*code
            && let Some(n) = super::super::computation::fraction(&op.op(), &*a, &*b)
        {
            out.write(n);
            return 1;
        }
        match run!(run).combine((*a).clone(), (*b).clone(), at) {
            Some(v) => {
                out.write(v);
                1
            }
            None => 0,
        }
    }
}

unsafe extern "C" fn give_up(slot: *const Slot) {
    unsafe { (*slot).given_up.set(true) }
}

/// Call a function, or a built-in one, on values that move into it. A call
/// that ends the code waits in the run instead, if `last` is set.
unsafe extern "C" fn call(
    run: *mut c_void,
    frame: *const Rc<Frame>,
    code: *const Code,
    values: *mut Value,
    out: *mut Value,
    last: i64,
) -> i64 {
    let run = unsafe { run!(run) };
    let take = |n: usize| (0..n).map(|i| unsafe { values.add(i).read() });
    let answer = match unsafe { &*code } {
        Code::Call(callee, args, at) => {
            let step = run.enter_with(callee, unsafe { &*frame }, take(args.len()), at);
            match step {
                Some(Step::Done(v)) => Some(v),
                Some(step) if last == 1 => {
                    run.next = Some(step);
                    return JUMP;
                }
                Some(step) => run.finish(step),
                None => None,
            }
        }
        Code::Native(native, args, at) => {
            let mut args = take(args.len()).collect::<Vec<_>>();
            match native.apply(&mut args) {
                Some(v) => Some(v),
                None => run.standard(args, at),
            }
        }
        Code::Append(_, items, at) => {
            let mut values = take(items.len() + 1);
            match values.next() {
                Some(Value::List(mut all))
                    if all.len() + items.len() <= super::super::LIST_LIMIT =>
                {
                    values.for_each(|v| all.push(v));
                    Some(Value::List(all))
                }
                Some(list) => {
                    let items = Value::List(values.collect::<Vec<_>>().into());
                    run.standard(vec![list, items], at)
                }
                None => None,
            }
        }
        _ => unreachable!("not a call"),
    };
    match answer {
        Some(v) => {
            unsafe { out.write(v) }
            DONE
        }
        None => FAILED,
    }
}

/// Make a record or a list of values, which move into it.
unsafe extern "C" fn build(code: *const Code, values: *mut Value, out: *mut Value) {
    let take = |n: usize| (0..n).map(|i| unsafe { values.add(i).read() });
    unsafe {
        out.write(match &*code {
            Code::Record(names, codes) => {
                Value::Record(super::Fields::shaped(names.clone(), take(codes.len())))
            }
            Code::List(codes) => Value::List(super::Items::few(take(codes.len()))),
            Code::Tuple(codes) => Value::Tuple(super::Items::few(take(codes.len()))),
            _ => unreachable!("only a record or a list is built"),
        });
    }
}

/// Name the function of an inlined call in the report of a failure.
unsafe extern "C" fn blame(run: *mut c_void, code: *const Code) {
    let run = unsafe { run!(run) };
    if let Code::Inline(call) = unsafe { &*code }
        && let Callee::Routine(i) = call.callee
        && run.problem.is_some()
    {
        let body = run.pool.body(i);
        run.name(&body, Some(call.at.clone()));
    }
}

/// A pattern takes the name of the function that made it.
unsafe extern "C" fn rename(run: *mut c_void, code: *const Code, v: *mut Value) {
    let run = unsafe { run!(run) };
    if let Code::Inline(call) = unsafe { &*code }
        && let Callee::Routine(i) = call.callee
        && let Some(id) = run.pool.body(i).id
    {
        unsafe { v.write(run.named(v.read(), id)) }
    }
}

// ---- Emitting ----

fn emit(
    isa: &dyn TargetIsa,
    layout: &Layout,
    code: &Code,
    slot: *const Slot,
) -> Option<(Context, Vec<Rc<Vec<String>>>)> {
    if isa.pointer_type() != types::I64 {
        return None;
    }
    let mut context = Context::new();
    context.func.signature = convention(isa);
    let mut scratch = FunctionBuilderContext::new();
    let mut b = FunctionBuilder::new(&mut context.func, &mut scratch);
    let start = b.create_block();
    b.append_block_params_for_function_params(start);
    b.switch_to_block(start);
    let [run, frame, places, out] = b.block_params(start)[..] else {
        return None;
    };
    let call = Signature::new(isa.default_call_conv());
    let mut e = Emitter {
        b,
        layout,
        call,
        run,
        frame,
        places,
        live: vec![],
        names: vec![],
        temporary: vec![],
        slot,
    };
    e.tail(code, out);
    let temporary = std::mem::take(&mut e.temporary);
    let names = e.names;
    e.b.seal_all_blocks();
    e.b.finalize(isa.frontend_config());
    // Every path can discard a temporary value, also one that it never made.
    let mut top = FuncCursor::new(&mut context.func).at_first_insertion_point(start);
    let nothing = top.ins().iconst(types::I64, NULL);
    for slot in temporary {
        let v = top.ins().stack_addr(types::I64, slot, 0);
        top.ins().store(TRUSTED(), nothing, v, 0);
    }
    Some((context, names))
}

/// What a failure has to undo, innermost last.
#[derive(Clone, Copy)]
enum Live {
    /// A value that nothing owns yet.
    Value(StackSlot, i32),
    /// An inlined call that the report names.
    Call(*const Code),
}

struct Emitter<'a> {
    b: FunctionBuilder<'a>,
    layout: &'a Layout,
    call: Signature,
    run: Ssa,
    frame: Ssa,
    places: Ssa,
    live: Vec<Live>,
    names: Vec<Rc<Vec<String>>>,
    /// Room for operands that no place holds.
    temporary: Vec<StackSlot>,
    slot: *const Slot,
}

const TRUSTED: fn() -> MemFlagsData = MemFlagsData::trusted;

impl Emitter<'_> {
    fn constant(&mut self, n: i64) -> Ssa {
        self.b.ins().iconst(types::I64, n)
    }
    fn pointer<T>(&mut self, p: *const T) -> Ssa {
        self.constant(p as i64)
    }
    fn load(&mut self, from: Ssa, at: i32) -> Ssa {
        self.b.ins().load(types::I64, TRUSTED(), from, at)
    }
    fn store(&mut self, v: Ssa, to: Ssa, at: i32) {
        self.b.ins().store(TRUSTED(), v, to, at);
    }
    fn kind(&mut self, v: Ssa) -> Ssa {
        self.b.ins().uload8(types::I64, TRUSTED(), v, 0)
    }
    fn is(&mut self, x: Ssa, n: i64) -> Ssa {
        self.b.ins().icmp_imm_u(IntCC::Equal, x, n)
    }
    /// Go to `other` unless `ok` holds.
    fn require(&mut self, ok: Ssa, other: Block) {
        let next = self.b.create_block();
        self.b.ins().brif(ok, next, &[], other, &[]);
        self.b.switch_to_block(next);
    }
    fn go(&mut self, to: Block) {
        self.b.ins().jump(to, &[]);
    }
    fn cold(&mut self) -> Block {
        let block = self.b.create_block();
        self.b.set_cold_block(block);
        block
    }
    fn invoke(&mut self, f: *const c_void, args: &[Ssa]) -> cranelift::codegen::ir::Inst {
        let mut signature = self.call.clone();
        signature.params = vec![AbiParam::new(types::I64); args.len()];
        signature.returns = vec![AbiParam::new(types::I64)];
        let signature = self.b.import_signature(signature);
        let f = self.pointer(f);
        self.b.ins().call_indirect(signature, f, args)
    }
    fn answer(&mut self, f: *const c_void, args: &[Ssa]) -> Ssa {
        let call = self.invoke(f, args);
        self.b.inst_results(call)[0]
    }
    fn perform(&mut self, f: *const c_void, args: &[Ssa]) {
        let mut signature = self.call.clone();
        signature.params = vec![AbiParam::new(types::I64); args.len()];
        let signature = self.b.import_signature(signature);
        let f = self.pointer(f);
        self.b.ins().call_indirect(signature, f, args);
    }

    /// Leave the function with a failure if `ok` is zero.
    fn check(&mut self, ok: Ssa) {
        let failed = self.cold();
        self.require(ok, failed);
        let next = self.b.current_block().expect("an open block");
        self.b.switch_to_block(failed);
        for i in (0..self.live.len()).rev() {
            match self.live[i] {
                Live::Value(slot, at) => {
                    let v = self.b.ins().stack_addr(types::I64, slot, at);
                    self.perform(discard as *const c_void, &[v]);
                }
                Live::Call(code) => {
                    let code = self.pointer(code);
                    self.perform(blame as *const c_void, &[self.run, code]);
                }
            }
        }
        let status = self.constant(FAILED);
        self.b.ins().return_(&[status]);
        self.b.switch_to_block(next);
    }

    fn room(&mut self, values: usize) -> StackSlot {
        self.b.create_sized_stack_slot(StackSlotData::new(
            StackSlotKind::ExplicitSlot,
            VALUE as u32 * values as u32,
            3,
        ))
    }

    /// The code that ends the function.
    fn tail(&mut self, code: &Code, out: Ssa) {
        match code {
            Code::If(parts, _) => {
                let (yes, no, miss) = (self.b.create_block(), self.b.create_block(), self.cold());
                self.condition(&parts[0], yes, no, miss);
                self.b.switch_to_block(yes);
                self.tail(&parts[1], out);
                self.b.switch_to_block(no);
                self.tail(&parts[2], out);
                self.b.switch_to_block(miss);
                self.repeat(code);
                self.rest(code);
            }
            Code::Fresh(places, inner) => {
                self.empty(places.iter().copied());
                self.tail(inner, out);
            }
            Code::Call(Callee::Routine(_) | Callee::Local(..), args, _) => {
                let status = self.call(code, args.iter(), out, 1);
                self.b.ins().return_(&[status]);
            }
            Code::Call(..) => self.rest(code),
            Code::Inline(call) if !simple(&call.code) => self.rest(code),
            _ if self.native(code) => {
                self.value(code, out);
                let status = self.constant(DONE);
                self.b.ins().return_(&[status]);
            }
            _ => self.rest(code),
        }
    }

    fn rest(&mut self, code: &Code) {
        let code = self.pointer(code);
        self.b.ins().return_(&[code]);
    }

    /// Whether `value` does more than call the evaluator.
    fn native(&self, code: &Code) -> bool {
        matches!(
            code,
            Code::Constant(_)
                | Code::Read(..)
                | Code::Demand(..)
                | Code::Member(..)
                | Code::Index(..)
                | Code::If(..)
                | Code::Fresh(..)
                | Code::Inline(_)
                | Code::Record(..)
                | Code::List(_)
                | Code::Tuple(_)
                | Code::Append(..)
                | Code::Arithmetic(..)
                | Code::Floor(..)
                | Code::Nested(..)
                | Code::Native(..)
                | Code::Equal(..)
                | Code::Order(..)
                | Code::Gate(..)
                | Code::Not(..)
                | Code::Within(..)
        )
    }

    fn evaluate(&mut self, code: &Code, out: Ssa) {
        let code = self.pointer(code);
        let ok = self.answer(value as *const c_void, &[self.run, self.frame, code, out]);
        self.check(ok);
    }

    /// Write the value of `code` to `out`, or fail.
    fn value(&mut self, code: &Code, out: Ssa) {
        let done = self.b.create_block();
        match code {
            Code::If(parts, _) => {
                let (yes, no, miss) = (self.b.create_block(), self.b.create_block(), self.cold());
                self.condition(&parts[0], yes, no, miss);
                self.b.switch_to_block(yes);
                self.value(&parts[1], out);
                self.go(done);
                self.b.switch_to_block(no);
                self.value(&parts[2], out);
                self.go(done);
                self.b.switch_to_block(miss);
                self.repeat(code);
                self.evaluate(code, out);
            }
            Code::Fresh(places, inner) => {
                self.empty(places.iter().copied());
                self.value(inner, out);
            }
            Code::Inline(call) => {
                let miss = self.cold();
                self.enter(code, call, miss);
                self.value(&call.code, out);
                let kind = self.kind(out);
                let pattern = self.is(kind, PATTERN);
                let (named, next) = (self.cold(), self.b.create_block());
                self.b.ins().brif(pattern, named, &[], next, &[]);
                self.b.switch_to_block(named);
                let place = self.pointer(code);
                self.perform(rename as *const c_void, &[self.run, place, out]);
                self.go(next);
                self.b.switch_to_block(next);
                self.leave(call);
                self.go(done);
                self.b.switch_to_block(miss);
                self.repeat(code);
                self.evaluate(code, out);
            }
            Code::Record(_, items) | Code::List(items) | Code::Tuple(items) => {
                let from = self.items(items.iter());
                let code = self.pointer(code);
                self.perform(build as *const c_void, &[code, from, out]);
            }
            Code::Call(Callee::Routine(_) | Callee::Local(..), args, _) => {
                self.call(code, args.iter(), out, 0);
            }
            Code::Append(list, items, _) => {
                self.call(code, std::iter::once(&**list).chain(items), out, 0);
            }
            Code::Arithmetic(..)
            | Code::Floor(..)
            | Code::Nested(..)
            | Code::Native(Native::Count, ..)
                if self.whole(code) =>
            {
                let miss = self.cold();
                let n = self.integer(code, miss);
                let kind = self.constant(INTEGER);
                self.store(kind, out, 0);
                self.store(n, out, PAYLOAD);
                self.go(done);
                self.b.switch_to_block(miss);
                self.repeat(code);
                self.evaluate(code, out);
            }
            Code::Native(_, args, _) => {
                self.call(code, args.iter(), out, 0);
            }
            Code::Arithmetic(op, parts, _) => {
                let (live, miss) = (self.live.len(), self.cold());
                let (a, b) = (self.address(&parts[0], miss), self.address(&parts[1], miss));
                self.full(a, miss);
                self.full(b, miss);
                let slow = self.cold();
                for v in [a, b] {
                    let kind = self.kind(v);
                    let ok = self.is(kind, INTEGER);
                    self.require(ok, slow);
                }
                let (x, y) = (self.load(a, PAYLOAD), self.load(b, PAYLOAD));
                let n = self.compute(*op, x, y, slow);
                let kind = self.constant(INTEGER);
                self.store(kind, out, 0);
                self.store(n, out, PAYLOAD);
                let end = self.b.create_block();
                self.go(end);
                self.b.switch_to_block(slow);
                let place = self.pointer(code);
                let ok = self.answer(combine as *const c_void, &[self.run, place, a, b, out]);
                self.check(ok);
                self.go(end);
                self.release(live, &[(end, done)]);
                self.missed(code, live, miss, out);
            }
            Code::Equal(..)
            | Code::Order(..)
            | Code::Gate(..)
            | Code::Not(..)
            | Code::Within(..) => {
                let (yes, no, miss) = (self.b.create_block(), self.b.create_block(), self.cold());
                self.condition(code, yes, no, miss);
                for (block, answer) in [(yes, 1), (no, 0)] {
                    self.b.switch_to_block(block);
                    // The answer is the byte after the kind.
                    let v = self.constant(BOOL | answer << 8);
                    self.store(v, out, 0);
                    self.go(done);
                }
                self.b.switch_to_block(miss);
                self.repeat(code);
                self.evaluate(code, out);
            }
            Code::Constant(_)
            | Code::Read(..)
            | Code::Demand(..)
            | Code::Member(..)
            | Code::Index(..) => {
                let (live, miss, end) = (self.live.len(), self.cold(), self.b.create_block());
                let from = self.address(code, miss);
                self.copy(from, out, miss);
                self.go(end);
                self.release(live, &[(end, done)]);
                self.missed(code, live, miss, out);
            }
            _ => self.evaluate(code, out),
        }
        self.go(done);
        self.b.switch_to_block(done);
    }

    /// The step that did not find what it expected. The evaluator starts it
    /// again.
    fn missed(&mut self, code: &Code, live: usize, miss: Block, out: Ssa) {
        let again = self.cold();
        self.release(live, &[(miss, again)]);
        self.live.truncate(live);
        self.b.switch_to_block(again);
        self.repeat(code);
        self.evaluate(code, out);
    }

    /// Do not run this machine code again if the evaluator repeats much.
    fn repeat(&mut self, code: &Code) {
        if !self.whole(code) && !self.cheap(code) {
            let slot = self.pointer(self.slot);
            self.perform(give_up as *const c_void, &[slot]);
        }
    }

    /// Whether code only reads and compares what is there.
    fn cheap(&self, code: &Code) -> bool {
        match code {
            Code::Equal(_, parts, _) | Code::Gate(_, parts, _) | Code::Within(parts, _) => {
                parts.iter().all(|p| self.cheap(p))
            }
            Code::Order(_, parts, _) => parts.iter().all(|p| self.whole(p)),
            Code::If(parts, _) => self.cheap(&parts[0]),
            Code::Not(inner, _) => self.cheap(inner),
            _ => self.whole(code),
        }
    }

    /// Discard the operands made since `live` on the way from each block to
    /// the next.
    fn release(&mut self, live: usize, ways: &[(Block, Block)]) {
        for &(from, to) in ways {
            self.b.switch_to_block(from);
            for i in live..self.live.len() {
                let Live::Value(slot, at) = self.live[i] else {
                    continue;
                };
                let v = self.b.ins().stack_addr(types::I64, slot, at);
                let kind = self.kind(v);
                let owned = self
                    .b
                    .ins()
                    .icmp_imm_u(IntCC::UnsignedGreaterThan, kind, INTEGER);
                let (held, next) = (self.b.create_block(), self.b.create_block());
                self.b.ins().brif(owned, held, &[], next, &[]);
                self.b.switch_to_block(held);
                self.perform(discard as *const c_void, &[v]);
                self.go(next);
                self.b.switch_to_block(next);
            }
            self.go(to);
        }
    }

    /// Compute values next to one another, for a function that takes them.
    fn items<'c>(&mut self, codes: impl ExactSizeIterator<Item = &'c Code>) -> Ssa {
        let room = self.room(codes.len().max(1));
        let live = self.live.len();
        for (i, item) in codes.enumerate() {
            let at = i as i32 * VALUE;
            let to = self.b.ins().stack_addr(types::I64, room, at);
            self.value(item, to);
            self.live.push(Live::Value(room, at));
        }
        self.live.truncate(live);
        self.b.ins().stack_addr(types::I64, room, 0)
    }

    fn call<'c>(
        &mut self,
        code: &Code,
        args: impl Iterator<Item = &'c Code>,
        out: Ssa,
        last: i64,
    ) -> Ssa {
        let args: Vec<_> = args.collect();
        let values = self.items(args.into_iter());
        let (code, last) = (self.pointer(code), self.constant(last));
        let status = self.answer(
            call as *const c_void,
            &[self.run, self.frame, code, values, out, last],
        );
        self.check(status);
        status
    }

    /// Copy the value at `from`, which may be a place without one.
    fn copy(&mut self, from: Ssa, to: Ssa, miss: Block) {
        let kind = self.kind(from);
        let (counted, plain, done, other) = (
            self.b.create_block(),
            self.b.create_block(),
            self.b.create_block(),
            self.b.create_block(),
        );
        let words = self
            .b
            .ins()
            .icmp_imm_u(IntCC::UnsignedLessThanOrEqual, kind, INTEGER);
        let next = self.b.create_block();
        self.b.ins().brif(words, plain, &[], next, &[]);
        self.b.switch_to_block(next);
        let known = self
            .b
            .ins()
            .icmp_imm_u(IntCC::UnsignedLessThanOrEqual, kind, RECORD);
        self.b.ins().brif(known, counted, &[], other, &[]);

        // The first word points to the count of owners. Empty text has none.
        self.b.switch_to_block(counted);
        let shared = self.load(from, PAYLOAD);
        let count = self.b.create_block();
        self.b.ins().brif(shared, count, &[], plain, &[]);
        self.b.switch_to_block(count);
        let owners = self.load(shared, 0);
        let owners = self.b.ins().iadd_imm_u(owners, 1);
        self.store(owners, shared, 0);
        self.go(plain);

        self.b.switch_to_block(plain);
        for at in [0, PAYLOAD, 2 * PAYLOAD] {
            let word = self.load(from, at);
            self.store(word, to, at);
        }
        self.go(done);

        self.b.switch_to_block(other);
        let full = self
            .b
            .ins()
            .icmp_imm_u(IntCC::UnsignedLessThan, kind, self.layout.empty);
        self.require(full, miss);
        self.perform(copy as *const c_void, &[from, to]);
        self.go(done);
        self.b.switch_to_block(done);
    }

    fn place(&mut self, up: usize, at: usize) -> Ssa {
        let mut places = self.places;
        if up > 0 {
            let mut frame = self.load(self.frame, 0);
            for _ in 0..up {
                frame = self.load(frame, self.layout.outer);
            }
            places = self.load(frame, self.layout.places);
        }
        self.b
            .ins()
            .iadd_imm_u(places, at as i64 * i64::from(VALUE))
    }

    /// Forget the values of places in this frame.
    fn empty(&mut self, places: impl Iterator<Item = usize>) {
        for at in places {
            let place = self.place(0, at);
            let kind = self.kind(place);
            let (owned, plain, done) = (
                self.b.create_block(),
                self.b.create_block(),
                self.b.create_block(),
            );
            let words = self
                .b
                .ins()
                .icmp_imm_u(IntCC::UnsignedLessThanOrEqual, kind, INTEGER);
            self.b.ins().brif(words, plain, &[], owned, &[]);
            self.b.switch_to_block(owned);
            let empty = self.is(kind, self.layout.empty);
            let held = self.b.create_block();
            self.b.ins().brif(empty, done, &[], held, &[]);
            self.b.switch_to_block(held);
            self.perform(clear as *const c_void, &[place]);
            self.go(done);
            self.b.switch_to_block(plain);
            let kind = self.b.ins().iconst(types::I8, self.layout.empty);
            self.store(kind, place, 0);
            self.go(done);
            self.b.switch_to_block(done);
        }
    }

    /// Put the arguments of an inlined call where its code reads them.
    fn enter(&mut self, code: &Code, call: &Inline, miss: Block) {
        for (arg, place) in call.args.iter().zip(&call.places) {
            let kind = match (arg, place) {
                (_, Some(at)) => {
                    let room = self.room(1);
                    let v = self.b.ins().stack_addr(types::I64, room, 0);
                    self.value(arg, v);
                    let kind = self.kind(v);
                    let place = self.place(0, *at);
                    let before = self.kind(place);
                    let (free, held, next) =
                        (self.b.create_block(), self.cold(), self.b.create_block());
                    let empty = self.is(before, self.layout.empty);
                    self.b.ins().brif(empty, free, &[], held, &[]);
                    self.b.switch_to_block(free);
                    for at in [0, PAYLOAD, 2 * PAYLOAD] {
                        let word = self.load(v, at);
                        self.store(word, place, at);
                    }
                    self.go(next);
                    self.b.switch_to_block(held);
                    self.perform(put as *const c_void, &[place, v]);
                    self.go(next);
                    self.b.switch_to_block(next);
                    kind
                }
                (Code::Read(up, at), None) => {
                    let place = self.place(*up, *at);
                    self.kind(place)
                }
                _ => continue,
            };
            // Only the evaluator passes unknowns to a function.
            let known = self.b.ins().icmp_imm_u(IntCC::NotEqual, kind, RESIDUAL);
            self.require(known, miss);
        }
        self.live.push(Live::Call(code));
    }

    fn leave(&mut self, call: &Inline) {
        self.live.pop();
        self.empty(call.places.iter().flatten().copied());
    }

    /// Whether `address` can find this value without computing it.
    fn readable(&self, code: &Code) -> bool {
        match code {
            Code::Constant(_) | Code::Read(..) | Code::Demand(..) => true,
            Code::Member(base, ..) => self.readable(base),
            Code::Index(parts, _) => self.readable(&parts[0]) && self.whole(&parts[1]),
            _ => false,
        }
    }

    /// The address of a value that something else owns. Goes to `miss` if it
    /// is not there. A place without a value counts as a value of no kind.
    fn address(&mut self, code: &Code, miss: Block) -> Ssa {
        match code {
            Code::Constant(v) => self.pointer(v),
            Code::Read(up, at) => self.place(*up, *at),
            Code::Demand(up, at, _) => {
                let place = self.place(*up, *at);
                let kind = self.kind(place);
                let full =
                    self.b
                        .ins()
                        .icmp_imm_u(IntCC::UnsignedLessThan, kind, self.layout.empty);
                let (first, next) = (self.b.create_block(), self.b.create_block());
                self.b.ins().brif(full, next, &[], first, &[]);
                self.b.switch_to_block(first);
                let code = self.pointer(code);
                let ok = self.answer(demand as *const c_void, &[self.run, self.frame, code]);
                self.check(ok);
                self.go(next);
                self.b.switch_to_block(next);
                place
            }
            Code::Member(inner, _, hint, _) => {
                let base = self.address(inner, miss);
                let miss = if self.readable(inner) {
                    miss
                } else {
                    self.full(base, miss);
                    self.cold()
                };
                let known = self.readable(inner);
                let kind = self.kind(base);
                let record = self.is(kind, RECORD);
                self.require(record, miss);
                let done = self.b.create_block();
                self.b.append_block_param(done, types::I64);
                if let Some((names, at)) = hint.known() {
                    let body = self.load(base, PAYLOAD);
                    let found = self.load(body, self.layout.values.names);
                    let expected = self.constant(address(&names) as i64);
                    self.names.push(names);
                    let same = self.b.ins().icmp(IntCC::Equal, found, expected);
                    let (near, far) = (self.b.create_block(), self.b.create_block());
                    self.b.ins().brif(same, near, &[], far, &[]);
                    self.b.switch_to_block(near);
                    let fields = self.load(body, self.layout.values.fields);
                    let v = self
                        .b
                        .ins()
                        .iadd_imm_u(fields, at as i64 * i64::from(VALUE));
                    self.b.ins().jump(done, &[BlockArg::Value(v)]);
                    self.b.switch_to_block(far);
                }
                let place = self.pointer(code);
                let v = self.answer(field as *const c_void, &[place, base]);
                self.require(v, miss);
                self.b.ins().jump(done, &[BlockArg::Value(v)]);
                if !known {
                    self.b.switch_to_block(miss);
                    let place = self.pointer(code);
                    self.look_up(member as *const c_void, &[place, base], done);
                }
                self.b.switch_to_block(done);
                self.b.block_params(done)[0]
            }
            Code::Index(parts, _) => {
                let known = self.readable(code);
                let done = self.b.create_block();
                self.b.append_block_param(done, types::I64);
                let place = self.pointer(code);
                let (i, base, miss, key) = if known {
                    let i = self.integer(&parts[1], miss);
                    let base = self.address(&parts[0], miss);
                    (i, base, miss, i)
                } else {
                    let key = self.address(&parts[1], miss);
                    self.full(key, miss);
                    let base = self.address(&parts[0], miss);
                    self.full(base, miss);
                    let miss = self.cold();
                    let kind = self.kind(key);
                    let ok = self.is(kind, INTEGER);
                    self.require(ok, miss);
                    (self.load(key, PAYLOAD), base, miss, key)
                };
                let kind = self.kind(base);
                // A list or a tuple.
                let kind = self.b.ins().iadd_imm_s(kind, -LIST);
                let ok =
                    self.b
                        .ins()
                        .icmp_imm_u(IntCC::UnsignedLessThanOrEqual, kind, TUPLE - LIST);
                self.require(ok, miss);
                let len = self.load(base, PAYLOAD + self.layout.values.len);
                let ok = self.b.ins().icmp(IntCC::UnsignedLessThan, i, len);
                self.require(ok, miss);
                let buffer = self.load(base, PAYLOAD + self.layout.values.buffer);
                let items = self.load(buffer, self.layout.values.elements);
                let at = self.b.ins().imul_imm_u(i, i64::from(VALUE));
                let v = self.b.ins().iadd(items, at);
                self.b.ins().jump(done, &[BlockArg::Value(v)]);
                if !known {
                    self.b.switch_to_block(miss);
                    self.look_up(element as *const c_void, &[place, base, key], done);
                }
                self.b.switch_to_block(done);
                self.b.block_params(done)[0]
            }
            _ => {
                let slot = self.room(1);
                self.temporary.push(slot);
                let v = self.b.ins().stack_addr(types::I64, slot, 0);
                self.value(code, v);
                self.live.push(Live::Value(slot, 0));
                v
            }
        }
    }

    /// Let the evaluator find a part of a value that is known.
    fn look_up(&mut self, f: *const c_void, args: &[Ssa], done: Block) {
        let slot = self.room(1);
        self.temporary.push(slot);
        let v = self.b.ins().stack_addr(types::I64, slot, 0);
        let mut all = vec![self.run, v];
        all.extend(args);
        let ok = self.answer(f, &all);
        self.check(ok);
        self.live.push(Live::Value(slot, 0));
        self.b.ins().jump(done, &[BlockArg::Value(v)]);
    }

    /// Whether `integer` can compute this code.
    fn whole(&self, code: &Code) -> bool {
        match code {
            Code::Constant(v) => matches!(v, Value::Integer(_)),
            // A quotient is often a fraction, which the evaluator would repeat.
            Code::Arithmetic(Math::Divide, ..) => false,
            Code::Arithmetic(_, parts, _) | Code::Floor(parts, ..) => {
                parts.iter().all(|p| self.whole(p))
            }
            Code::Nested(inner, ..) => self.whole(inner),
            Code::Native(Native::Count, args, _) => self.readable(&args[0]),
            _ => self.readable(code),
        }
    }

    fn integer(&mut self, code: &Code, miss: Block) -> Ssa {
        match code {
            Code::Constant(Value::Integer(n)) => self.constant(*n),
            Code::Arithmetic(op, parts, _) => {
                let (a, b) = (self.integer(&parts[0], miss), self.integer(&parts[1], miss));
                self.compute(*op, a, b, miss)
            }
            Code::Floor(parts, ..) => {
                let (a, b) = (self.integer(&parts[0], miss), self.integer(&parts[1], miss));
                self.divisor(b, miss);
                let n = self.b.ins().sdiv(a, b);
                let rest = self.b.ins().srem(a, b);
                // Division drops the fraction, which rounds up below zero.
                let signs = self.b.ins().bxor(rest, b);
                let apart = self.b.ins().icmp_imm_s(IntCC::SignedLessThan, signs, 0);
                let uneven = self.b.ins().icmp_imm_s(IntCC::NotEqual, rest, 0);
                let below = self.b.ins().band(apart, uneven);
                let below = self.b.ins().uextend(types::I64, below);
                self.b.ins().isub(n, below)
            }
            Code::Nested(inner, ..) => self.integer(inner, miss),
            Code::Native(Native::Count, args, _) => {
                let list = self.address(&args[0], miss);
                let kind = self.kind(list);
                let ok = self.is(kind, LIST);
                self.require(ok, miss);
                self.load(list, PAYLOAD + self.layout.values.len)
            }
            _ => {
                let v = self.address(code, miss);
                let kind = self.kind(v);
                let ok = self.is(kind, INTEGER);
                self.require(ok, miss);
                self.load(v, PAYLOAD)
            }
        }
    }

    /// Leave zero, and -1 with its overflow, to the evaluator.
    fn divisor(&mut self, b: Ssa, miss: Block) {
        let next = self.b.ins().iadd_imm_s(b, 1);
        let fits = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThan, next, 1);
        self.require(fits, miss);
    }

    fn compute(&mut self, op: Math, a: Ssa, b: Ssa, miss: Block) -> Ssa {
        let (n, over) = match op {
            Math::Add => self.b.ins().sadd_overflow(a, b),
            Math::Subtract => self.b.ins().ssub_overflow(a, b),
            Math::Multiply => self.b.ins().smul_overflow(a, b),
            Math::Divide => {
                self.divisor(b, miss);
                (self.b.ins().sdiv(a, b), self.b.ins().srem(a, b))
            }
        };
        let fits = self.is(over, 0);
        self.require(fits, miss);
        n
    }

    /// Go to `yes` or `no`. A condition that this code cannot decide goes to
    /// `miss`, where the evaluator starts again.
    fn condition(&mut self, code: &Code, yes: Block, no: Block, miss: Block) {
        let live = self.live.len();
        let ends = [yes, no, miss].map(|to| (self.b.create_block(), to));
        self.decision(code, ends[0].0, ends[1].0, ends[2].0);
        self.release(live, &ends);
        self.live.truncate(live);
    }

    fn decision(&mut self, code: &Code, yes: Block, no: Block, miss: Block) {
        match code {
            Code::Constant(Value::Bool(b)) => self.go(if *b { yes } else { no }),
            Code::Not(inner, _) => self.condition(inner, no, yes, miss),
            Code::Gate(decided, parts, _) => {
                let next = self.b.create_block();
                let (first_yes, first_no) = if *decided { (yes, next) } else { (next, no) };
                self.condition(&parts[0], first_yes, first_no, miss);
                self.b.switch_to_block(next);
                self.condition(&parts[1], yes, no, miss);
            }
            Code::If(parts, _) => {
                let (then, other) = (self.b.create_block(), self.b.create_block());
                self.condition(&parts[0], then, other, miss);
                self.b.switch_to_block(then);
                self.condition(&parts[1], yes, no, miss);
                self.b.switch_to_block(other);
                self.condition(&parts[2], yes, no, miss);
            }
            Code::Fresh(places, inner) => {
                self.empty(places.iter().copied());
                self.condition(inner, yes, no, miss);
            }
            Code::Inline(call) => {
                let ends = [yes, no, miss].map(|to| (self.b.create_block(), to));
                self.enter(code, call, ends[2].0);
                self.condition(&call.code, ends[0].0, ends[1].0, ends[2].0);
                self.live.pop();
                for (from, to) in ends {
                    self.b.switch_to_block(from);
                    self.empty(call.places.iter().flatten().copied());
                    self.go(to);
                }
            }
            Code::Equal(expected, parts, _) => {
                let (yes, no) = if *expected { (yes, no) } else { (no, yes) };
                self.equality(code, &parts[0], &parts[1], [yes, no, miss], *expected);
            }
            Code::Order(than, parts, _) => {
                let (a, b) = if parts.iter().all(|p| self.whole(p)) {
                    (self.integer(&parts[0], miss), self.integer(&parts[1], miss))
                } else {
                    let (a, b) = (self.address(&parts[0], miss), self.address(&parts[1], miss));
                    self.full(a, miss);
                    self.full(b, miss);
                    let (slow, next) = (self.cold(), self.b.create_block());
                    for v in [a, b] {
                        let kind = self.kind(v);
                        let ok = self.is(kind, INTEGER);
                        self.require(ok, slow);
                    }
                    self.go(next);
                    self.b.switch_to_block(slow);
                    self.combined(code, a, b, [yes, no, miss]);
                    self.b.switch_to_block(next);
                    (self.load(a, PAYLOAD), self.load(b, PAYLOAD))
                };
                let than = match than {
                    Than::Less => IntCC::SignedLessThan,
                    Than::AtMost => IntCC::SignedLessThanOrEqual,
                    Than::More => IntCC::SignedGreaterThan,
                    Than::AtLeast => IntCC::SignedGreaterThanOrEqual,
                };
                let ok = self.b.ins().icmp(than, a, b);
                self.b.ins().brif(ok, yes, &[], no, &[]);
            }
            Code::Within(parts, _) => {
                let (item, list) = (self.address(&parts[0], miss), self.address(&parts[1], miss));
                self.full(item, miss);
                self.full(list, miss);
                let answer = self.answer(within as *const c_void, &[item, list]);
                self.decide(answer, yes, no, miss);
            }
            Code::Constant(_)
            | Code::Read(..)
            | Code::Demand(..)
            | Code::Member(..)
            | Code::Index(..)
            | Code::Call(..)
            | Code::Native(..) => {
                let v = self.address(code, miss);
                let kind = self.kind(v);
                let ok = self.is(kind, BOOL);
                self.require(ok, miss);
                let answer = self.b.ins().uload8(types::I64, TRUSTED(), v, 1);
                self.b.ins().brif(answer, yes, &[], no, &[]);
            }
            _ => self.ask(code, yes, no, miss),
        }
    }

    fn full(&mut self, place: Ssa, miss: Block) {
        let kind = self.kind(place);
        let full = self
            .b
            .ins()
            .icmp_imm_u(IntCC::UnsignedLessThan, kind, self.layout.empty);
        self.require(full, miss);
    }

    /// Let the evaluator decide a condition.
    fn ask(&mut self, code: &Code, yes: Block, no: Block, miss: Block) {
        let code = self.pointer(code);
        let answer = self.answer(truth as *const c_void, &[self.run, self.frame, code]);
        self.check(answer);
        self.decide(answer, yes, no, miss);
    }

    /// Let the evaluator compare two values that are known.
    fn combined(&mut self, code: &Code, a: Ssa, b: Ssa, [yes, no, miss]: [Block; 3]) {
        let code = self.pointer(code);
        let answer = self.answer(compare as *const c_void, &[self.run, code, a, b]);
        self.check(answer);
        self.decide(answer, yes, no, miss);
    }

    fn decide(&mut self, answer: Ssa, yes: Block, no: Block, miss: Block) {
        let holds = self.is(answer, YES);
        let next = self.b.create_block();
        self.b.ins().brif(holds, yes, &[], next, &[]);
        self.b.switch_to_block(next);
        let fails = self.is(answer, NO);
        self.b.ins().brif(fails, no, &[], miss, &[]);
    }

    fn equality(
        &mut self,
        code: &Code,
        a: &Code,
        b: &Code,
        [yes, no, miss]: [Block; 3],
        expected: bool,
    ) {
        let (first, second) = (a, b);
        let (a, b) = if matches!(a, Code::Constant(_)) {
            (b, a)
        } else {
            (a, b)
        };
        match b {
            Code::Constant(Value::String(text)) => {
                let v = self.address(a, miss);
                let kind = self.kind(v);
                let ok = self.is(kind, STRING);
                let slow = self.cold();
                self.require(ok, slow);
                let next = self.b.current_block().expect("an open block");
                self.b.switch_to_block(slow);
                self.full(v, miss);
                self.compared(code, v, b, second, [yes, no, miss], expected);
                self.b.switch_to_block(next);
                let shared = self.load(v, PAYLOAD);
                if text.is_empty() {
                    self.b.ins().brif(shared, no, &[], yes, &[]);
                    return;
                }
                let Code::Constant(constant) = b else {
                    unreachable!("matched above")
                };
                // SAFETY: a text that is not empty starts with its address.
                let start = unsafe {
                    *std::ptr::from_ref(constant)
                        .cast::<u8>()
                        .offset(PAYLOAD as isize)
                        .cast::<i64>()
                };
                let expected = self.constant(start);
                let same = self.b.ins().icmp(IntCC::Equal, shared, expected);
                let (other, close) = (self.b.create_block(), self.b.create_block());
                self.b.ins().brif(same, yes, &[], other, &[]);
                self.b.switch_to_block(other);
                // Empty text has no address, and any length.
                let some = self.b.create_block();
                self.b.ins().brif(shared, some, &[], no, &[]);
                self.b.switch_to_block(some);
                let len = self.load(v, 2 * PAYLOAD);
                let long = self.is(len, text.len() as i64);
                self.b.ins().brif(long, close, &[], no, &[]);
                self.b.switch_to_block(close);
                let at = i64::from(self.layout.characters);
                let characters = self.b.ins().iadd_imm_u(shared, at);
                let expected = self.pointer(text.as_str().as_ptr());
                let answer = self.answer(alike as *const c_void, &[characters, expected, len]);
                self.b.ins().brif(answer, yes, &[], no, &[]);
            }
            Code::Constant(Value::Integer(n)) => {
                let v = if self.whole(a) {
                    self.integer(a, miss)
                } else {
                    let v = self.address(a, miss);
                    let kind = self.kind(v);
                    let ok = self.is(kind, INTEGER);
                    let slow = self.cold();
                    self.require(ok, slow);
                    let next = self.b.current_block().expect("an open block");
                    self.b.switch_to_block(slow);
                    self.full(v, miss);
                    self.compared(code, v, b, second, [yes, no, miss], expected);
                    self.b.switch_to_block(next);
                    self.load(v, PAYLOAD)
                };
                let n = self.constant(*n);
                let same = self.b.ins().icmp(IntCC::Equal, v, n);
                self.b.ins().brif(same, yes, &[], no, &[]);
            }
            _ => {
                let (a, b) = (self.address(first, miss), self.address(second, miss));
                self.full(a, miss);
                self.full(b, miss);
                let answer = self.answer(equal as *const c_void, &[a, b]);
                let slow = self.cold();
                self.decide(answer, yes, no, slow);
                self.b.switch_to_block(slow);
                let ways = if expected {
                    [yes, no, miss]
                } else {
                    [no, yes, miss]
                };
                self.combined(code, a, b, ways);
            }
        }
    }

    /// Compare a value with a constant, in the order that the source has.
    fn compared(
        &mut self,
        code: &Code,
        v: Ssa,
        constant: &Code,
        second: &Code,
        [yes, no, miss]: [Block; 3],
        expected: bool,
    ) {
        let Code::Constant(c) = constant else {
            unreachable!("a constant")
        };
        let c = self.pointer(c);
        let (a, b) = if std::ptr::eq(constant, second) {
            (v, c)
        } else {
            (c, v)
        };
        let ways = if expected {
            [yes, no, miss]
        } else {
            [no, yes, miss]
        };
        self.combined(code, a, b, ways);
    }
}

#[cfg(all(
    test,
    target_pointer_width = "64",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
fn compiled_count_of_computed_list_needs_no_host() {
    use super::{Linked, Pool, Program};
    use ebo_modules::Source;

    // The formatter counts the matches returned by findRegex. Compile the
    // call directly so the test cannot pass by staying below the warmup limit.
    let source = r#"...std::prelude.
        { findRegex } = std::text.
        pub tally(text) = count(findRegex(text, "x"))."#;
    let program = Program::link(Source::new("count.ebo", source), |_, _| {
        Err("no imports".into())
    })
    .unwrap();
    let pool = Pool::default();
    let id = program.module(0).locals["tally"];
    let body = pool.body(pool.routine(&program, id).unwrap());
    let code = body.code(Linked::Now(&program), &pool).unwrap();
    let waiting = start(code, &body.machine).unwrap();
    let compiled = waiting.answer.recv().unwrap();
    let machine = Machine::new(&compiled[0], waiting).unwrap();
    for (text, expected) in [("", 0), ("abc", 0), ("x", 1), ("xx-x", 3)] {
        let mut run = Run::new(Linked::Now(&program), &pool, None);
        let frame = run.given(&body, None, vec![Value::String(text.into())]);
        assert!(matches!(
            machine.run(&mut run, &frame),
            Outcome::Done(Value::Integer(n)) if n == expected
        ));
    }
}
