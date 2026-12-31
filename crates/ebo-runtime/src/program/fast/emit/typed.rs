//! Machine code for whole functions that keeps numbers and Booleans in
//! registers, also from one call to the next.
//!
//! It takes functions that only read their arguments and compute. Such a
//! function has no effects, so whatever this code does not expect, from an
//! overflow to a failure, ends all of it at once, and the evaluator starts the
//! outermost call again.
use super::super::{Body, Check, Clause, Closure, Near, Type, outward, result};
use super::*;
use crate::{
    exact::{Op, word::Packed},
    program::{
        computation::{packed, unpacked},
        execution::{Kind as TaskKind, Phase, Task, Work, WorkUnit},
    },
    tensor::{Float, Precision},
};
use cranelift::prelude::{FloatCC, Variable};
use std::{
    collections::{BTreeSet, HashMap},
    rc::Weak,
    time::Duration,
};

mod captures;
mod crew;
mod ledger;
use captures::{Around, captures};
use ledger::Ledger;

/// The first byte of a float.
fn float_kind() -> u8 {
    let zero = Float::new(Precision::Float64, 0.).map(Value::Float);
    let zero = zero.unwrap_or(Value::Null);
    // SAFETY: a `repr(u8)` enum starts with the byte that names its variant.
    unsafe { *std::ptr::from_ref(&zero).cast::<u8>() }
}

/// Runs before a function is worth compiling.
const WARM: u32 = 2000;
/// Runs before each step in the code has paid for its compilation.
const WORTH: u32 = 60;
/// Time left in a loop that is worth compiling for.
const SLOW: Duration = Duration::from_millis(5);
/// Calls that the evaluator had to repeat before this code is given up.
const MISSES: u32 = 3;
/// Steps in all functions of one unit.
const LARGEST: usize = 4000;
/// Functions as values in one unit.
const TARGETS: usize = 64;
/// Units for one place after the first.
const TURNS: u32 = 2;
/// Functions that one value can be.
const CHOICES: usize = 8;
/// Values of the evaluator to look at for functions.
const LOOKS: usize = 1000;
/// Stack left for what the code calls.
const SPARE: usize = 128 << 10;
/// Values that a function or a step of a loop may leave in the arena.
const MUCH: i64 = 1000;
/// Arguments of one function.
const MOST: usize = 16;
/// No function uses less stack for a call.
const LEAST: usize = 16;

/// How the code holds a value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sort {
    /// Not known yet, while the functions are looked through.
    Never,
    /// The address of a value that something else owns. It may turn out to be
    /// a number, for code that needs one.
    Shared,
    Integer,
    Boolean,
    /// The bits of a binary64 number, rounded to this precision.
    Float(Precision),
    /// A small fraction or decimal, or a whole number, as `Packed`.
    Exact,
    /// The same as `Shared`, where some of the values are no numbers.
    Boxed,
    /// This function out of the plan's targets. The word means nothing.
    Function(usize),
}

impl Sort {
    /// One sort for values from two places.
    fn join(self, other: Self) -> Self {
        match (self, other) {
            (a, b) if a == b => a,
            (Self::Never, x) | (x, Self::Never) => x,
            (Self::Function(_), _) | (_, Self::Function(_)) => Self::Boxed,
            (Self::Shared, x) | (x, Self::Shared) => x,
            (Self::Integer, Self::Exact) | (Self::Exact, Self::Integer) => Self::Exact,
            _ => Self::Boxed,
        }
    }

    fn held(self) -> bool {
        matches!(self, Self::Shared | Self::Boxed)
    }

    fn of(v: &Value) -> Option<Self> {
        match v {
            Value::Integer(_) => Some(Self::Integer),
            Value::Bool(_) => Some(Self::Boolean),
            Value::Float(x) => Some(Self::Float(x.precision())),
            Value::Exact(_) if packed(v) != Packed::NONE => Some(Self::Exact),
            Value::Residual(_) | Value::Pattern(_) => None,
            _ => Some(Self::Boxed),
        }
    }
}

/// Which numbers a unit takes for fractions, where most often they turn out to
/// be integers. Units that came before it say so.
#[derive(Clone, Copy, Default)]
struct Fractions {
    /// Those inside other values.
    held: bool,
    /// A bit for each argument that the evaluator gives.
    arguments: u16,
}

/// How often a function ran, then its unit if it has one.
#[derive(Default)]
pub(in super::super) struct Slot {
    runs: Cell<u32>,
    /// Runs that a large unit takes besides `WARM`.
    more: Cell<u32>,
    misses: Cell<u32>,
    waiting: RefCell<Option<Box<Waiting>>>,
    unit: OnceCell<Option<Box<Unit>>>,
    crew: RefCell<crew::Crew>,
    /// How many slots came before this one, and the next one. A unit that calls
    /// values knows some functions, and new code can bring others.
    turn: u32,
    next: OnceCell<Box<Slot>>,
    fractions: Fractions,
}

/// A function that a name or an argument stands for. What calls it is compiled
/// for this one function, so that the call goes straight to it.
#[derive(Clone)]
struct Target {
    routine: usize,
    home: Home,
    /// The value that names it, for a function of a module.
    value: Option<Value>,
    /// What it reads around it, with the sorts, if the unit makes it.
    captures: Around,
    sorts: Vec<Sort>,
    /// The code, which says whether a value is such a function.
    body: Weak<Body>,
}

impl Target {
    fn reached(&self) -> (usize, Home) {
        (self.routine, self.home)
    }
}

/// The functions that values can be in a run.
struct Known {
    targets: Vec<Target>,
    /// What functions that are values have around them.
    around: RefCell<Vec<Box<[u64]>>>,
}

/// The targets that a call can reach, for `reach`.
struct Reach {
    known: *const Known,
    targets: Vec<usize>,
}

/// Where a function finds the names around it.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Home {
    /// In the evaluator's frames from this level on.
    Level(usize),
    /// In memory whose address is the word of this target. The function takes
    /// the address after its arguments.
    Made(usize),
}

struct Waiting {
    answer: Receiver<Vec<Compiled>>,
    parts: Parts,
}

/// What the code refers to by its address.
struct Parts {
    /// Places of the evaluator's frames that the code reads, and what is there
    /// while it runs. Null stands for a definition that has no value yet.
    outside: Vec<Outside>,
    seen: Box<[Cell<u64>]>,
    parameters: Vec<Sort>,
    answer: Sort,
    known: Box<Known>,
    reaches: Vec<Box<Reach>>,
    functions: Box<[Cell<usize>]>,
    globals: Vec<usize>,
    /// Where the current run keeps these definitions.
    found: Box<[Cell<*const Value>]>,
    limits: Box<Limits>,
    arena: Box<Arena>,
    /// Whether other threads than the evaluator's could run the code.
    apart: bool,
    /// Whether some value was taken for an integer that may be a fraction.
    guessed: bool,
    /// Arguments that were integers at first and later fractions.
    mixed: Cell<u16>,
    _shapes: Vec<Box<Shape>>,
    /// Functions whose declared types the code relies on, and whether that
    /// includes the type of the answer.
    declared: Vec<(Weak<Body>, bool)>,
    /// The checks of a run where the report lists no more of theirs.
    unreported: Cell<u64>,
    _constants: Vec<Box<Value>>,
    _names: Vec<Rc<Vec<String>>>,
    _hints: Vec<Rc<Near>>,
}

#[derive(Default)]
struct Limits {
    /// The lowest address that the stack may reach.
    stack: Cell<usize>,
    jumps: Cell<usize>,
    /// How many items the lists inside a list expression may have.
    budget: Cell<usize>,
    /// How many calls the evaluator still allows `map`.
    mapped: Cell<usize>,
}

/// Values that the code made. They keep their addresses until the code goes
/// back to an earlier length.
#[derive(Default)]
struct Arena {
    len: Cell<usize>,
    /// The items of the lists that went here since it was last shortened. A few
    /// long lists take as much memory as many small values.
    items: Cell<usize>,
    chunks: RefCell<Vec<Vec<Value>>>,
    /// The lists of the loops that run now, the innermost last.
    building: RefCell<Vec<Box<Vec<Value>>>>,
    /// The counts of owners that code for other threads leaves as they are.
    ledger: Option<Ledger>,
}

impl Arena {
    const CHUNK: usize = 256;

    fn push(&self, v: Value) -> *const Value {
        let mut chunks = self.chunks.borrow_mut();
        let len = self.len.get();
        match &v {
            Value::List(xs) => self.items.set(self.items.get() + xs.len()),
            // Each version of a map can have its own copy of a node or two.
            Value::Map(_) => self.items.set(self.items.get() + 16),
            _ => {}
        }
        if len / Self::CHUNK == chunks.len() {
            chunks.push(Vec::with_capacity(Self::CHUNK));
        }
        let chunk = &mut chunks[len / Self::CHUNK];
        chunk.push(v);
        self.len.set(len + 1);
        &chunk[len % Self::CHUNK]
    }

    fn truncate(&self, to: usize) {
        let mut chunks = self.chunks.borrow_mut();
        while self.len.get() > to {
            let last = self.len.get() - 1;
            self.len.set(last);
            let v = chunks[last / Self::CHUNK].pop();
            if let (Some(ledger), Some(v)) = (&self.ledger, v) {
                ledger.release(v);
            }
        }
    }
}

/// A record, list or tuple that the code makes.
struct Shape {
    make: Make,
    items: Vec<Sort>,
}

enum Make {
    Record(Rc<Vec<String>>),
    List,
    Tuple,
    /// The item itself.
    Item,
    /// A function that has the items in these frames and places around it, and
    /// how many frames there are.
    Function(Weak<Body>, Vec<(usize, usize)>, usize),
    /// The first item, a list, with the others added.
    More,
    /// What a function of the language answers for the items.
    Native(Native),
}

impl Make {
    /// Whether the value has no part of the items.
    fn reads(&self) -> bool {
        matches!(self, Self::Native(native) if native.reads())
    }
}

type Start = unsafe extern "C" fn(*const u64, *mut u64) -> u64;

struct Unit {
    start: Start,
    parts: Parts,
    module: Option<JITModule>,
}

impl Drop for Unit {
    fn drop(&mut self) {
        if let Some(module) = self.module.take() {
            // SAFETY: only `call` runs this code, and it borrows `self`.
            unsafe { module.free_memory() }
        }
    }
}

impl Slot {
    /// The answer of a function whose arguments are in its frame, or `None`
    /// to let the evaluator run it.
    #[inline]
    pub(in super::super) fn call(
        &self,
        run: &mut Run<'_, '_>,
        root: Root<'_>,
        frame: &Rc<Frame>,
    ) -> Option<Value> {
        let slot = self.current();
        (slot.ready(run, root, frame)?).call(run, frame, &slot.misses)
    }

    /// The slot whose unit has not been given up, if there can be another.
    #[inline]
    fn current(&self) -> &Self {
        if self.misses.get() < MISSES {
            return self;
        }
        self.latest()
    }

    #[cold]
    fn latest(&self) -> &Self {
        let unit = self.unit.get().and_then(|unit| unit.as_deref());
        let Some(parts) = unit.map(|unit| &unit.parts) else {
            return self;
        };
        let Fractions { held, arguments } = self.fractions;
        // It took all of them for integers, and that was wrong.
        let new = parts.guessed && !held || parts.mixed.get() != 0;
        if self.turn >= TURNS || parts.reaches.is_empty() && !new {
            return self;
        }
        let fractions = Fractions {
            held: held || parts.guessed && parts.mixed.get() == 0,
            arguments: arguments | parts.mixed.get(),
        };
        let next = self.next.get_or_init(|| {
            Box::new(Self {
                runs: Cell::new(u32::MAX),
                turn: self.turn + 1,
                fractions,
                ..Self::default()
            })
        });
        next.current()
    }

    #[inline]
    fn ready(&self, run: &Run<'_, '_>, root: Root<'_>, frame: &Rc<Frame>) -> Option<&Unit> {
        let runs = self.runs.get();
        if runs < WARM + self.more.get() {
            self.runs.set(runs + 1);
            return None;
        }
        let unit = match self.unit.get() {
            Some(unit) => unit.as_deref()?,
            None => self.prepare(run, root, frame)?,
        };
        (self.misses.get() < MISSES).then_some(unit)
    }

    /// Whether many runs or slow ones have led to a unit already.
    pub(in super::super) fn hurried(&self) -> bool {
        self.runs.get() == u32::MAX || self.unit.get().is_some()
    }

    /// Compile a loop before many runs if what is left of it will take long.
    pub(in super::super) fn hurry(&self, spent: Duration, done: usize, all: usize) {
        if spent.as_nanos() / done as u128 * (all - done) as u128 > SLOW.as_nanos() {
            self.runs.set(u32::MAX);
        }
    }

    /// What a list expression makes from the items left in its first list.
    /// `budget` limits the items of the lists that it goes through inside.
    pub(in super::super) fn items(
        &self,
        run: &Run<'_, '_>,
        root: Root<'_>,
        frame: &Rc<Frame>,
        items: &[Value],
        budget: usize,
        map: Option<&Task>,
    ) -> Option<Vec<Value>> {
        let slot = self.current();
        let unit = slot.ready(run, root, frame)?;
        unit.enter(run, Some(frame))?;
        // The warmup threshold depends on elapsed time. Only a kernel
        // actually entered can account for the remaining items. Record
        // one batch, never individual calls inside generated machine code.
        let work = |accepted| Work::Exact {
            unit: WorkUnit::MapItems,
            accepted,
            total: items.len(),
        };
        let mut kernel = map.and_then(|parent| {
            parent
                .journal()
                .task(TaskKind::Native, Some(parent.id()), None, vec![], work(0))
        });
        if let Some(kernel) = &mut kernel {
            kernel.start_backend("cranelift");
        }
        unit.parts.limits.budget.set(budget);
        unit.parts.arena.building.borrow_mut().push(Box::default());
        let done = if unit.parts.apart {
            slot.steps(unit, run, (root, frame), items)
        } else {
            unit.some(run, items, &slot.misses)
        };
        let made = unit.parts.arena.building.take().pop();
        let result = done.and(made).map(|made| *made);
        if let Some(kernel) = kernel {
            let (phase, count) = if result.is_some() {
                (Phase::Completed, items.len())
            } else {
                (Phase::Fallback, 0)
            };
            kernel.finish(phase, Some("cranelift"), work(count));
        }
        result
    }

    /// Run a function on a state and the number of the step, from step `i` on.
    /// Gives the step that the evaluator has to go on with.
    pub(in super::super) fn iterate(
        &self,
        run: &Run<'_, '_>,
        (body, home): (&Body, Option<&Rc<Frame>>),
        state: &mut Value,
        i: i64,
        steps: i64,
    ) -> Result<i64, String> {
        let slot = self.current();
        let Some(Some(unit)) = slot.unit.get() else {
            return Ok(i);
        };
        let ready = slot.misses.get() < MISSES && unit.parts.parameters.len() == 2;
        // The evaluator checks each answer against its declared type.
        let checked = result(body).is_none_or(|check| {
            let checks = run.host.as_ref().map(|host| &host.evidence.checks);
            checks.is_some_and(|checks| check.unreported(checks))
        });
        if !ready || !checked || unit.enter(run, home).is_none() {
            return Ok(i);
        }
        // A number stays a word from one step to the next.
        let mut number = None;
        let finish = |number: Option<u64>, state: &mut Value| {
            if let Some(v) = number.and_then(|n| unit.value(n)) {
                *state = v;
            }
        };
        let kept = !unit.parts.answer.held() && unit.parts.parameters[0] == unit.parts.answer;
        for i in i..steps {
            // The compiled step itself can be too short to reach a checkpoint.
            if i & 1023 == 0
                && let Some(message) = crate::memory::exceeded()
            {
                return Err(message);
            }
            let step = Value::Integer(i);
            let [first, second] = unit.parts.parameters[..] else {
                return Ok(i);
            };
            let words = (
                number.or_else(|| unit.argument(0, first, state, &slot.misses)),
                unit.argument(1, second, &step, &slot.misses),
            );
            let (Some(first), Some(second)) = words else {
                finish(number, state);
                return Ok(i);
            };
            let words = [first, second];
            if kept {
                let Some(next) = unit.start(run, &words, &slot.misses, Some) else {
                    finish(number, state);
                    return Ok(i);
                };
                number = Some(next);
                continue;
            }
            let Some(next) = unit.start(run, &words, &slot.misses, |n| unit.value(n)) else {
                return Ok(i);
            };
            *state = next;
        }
        finish(number, state);
        Ok(steps)
    }

    #[cold]
    fn prepare(&self, run: &Run<'_, '_>, root: Root<'_>, frame: &Rc<Frame>) -> Option<&Unit> {
        let mut waiting = self.waiting.borrow_mut();
        let unit = match &*waiting {
            None => {
                let mut plan = plan(run, root, frame, self.fractions);
                if let Some(plan) = &plan
                    && self.more.get() == 0
                {
                    let worth = plan.steps.saturating_mul(WORTH);
                    self.more.set(worth.saturating_sub(WARM));
                    if worth > WARM {
                        return None;
                    }
                }
                *waiting = plan.as_mut().and_then(begin).map(Box::new);
                if waiting.is_some() {
                    return None;
                }
                None
            }
            Some(at) => match at.answer.try_recv() {
                Err(TryRecvError::Empty) => return None,
                Err(TryRecvError::Disconnected) => None,
                Ok(compiled) => waiting.take().and_then(|at| Unit::new(&compiled, at.parts)),
            },
        };
        *waiting = None;
        self.unit.get_or_init(|| unit.map(Box::new)).as_deref()
    }
}

impl Unit {
    fn new(compiled: &[Compiled], parts: Parts) -> Option<Self> {
        let isa = HOST.with(|host| Some(host.as_ref()?.quick.clone()))?;
        let mut module = JITModule::new(JITBuilder::with_isa(isa, default_libcall_names()));
        let mut load = || {
            let signature = Signature::new(module.isa().default_call_conv());
            let mut ids = vec![];
            for function in compiled {
                let id = module.declare_anonymous_function(&signature).ok()?;
                module
                    .define_function_bytes(id, function.alignment, &function.code, &[])
                    .ok()?;
                ids.push(id);
            }
            module.finalize_definitions().ok()?;
            Some(ids)
        };
        let Some(ids) = load().filter(|ids| ids.len() == parts.functions.len() + 1) else {
            // SAFETY: no pointer into this module was ever taken.
            unsafe { module.free_memory() }
            return None;
        };
        let at = |i: usize| module.get_finalized_function(ids[i]);
        for (i, function) in parts.functions.iter().enumerate() {
            function.set(at(i) as usize);
        }
        // SAFETY: `outer` gives the last function this signature.
        let start = unsafe { std::mem::transmute::<*const u8, Start>(at(ids.len() - 1)) };
        Some(Self {
            start,
            parts,
            module: Some(module),
        })
    }

    fn call(&self, run: &Run<'_, '_>, frame: &Rc<Frame>, misses: &Cell<u32>) -> Option<Value> {
        self.enter(run, frame.outer.as_ref())?;
        self.start(run, &self.words(frame, misses)?, misses, |n| self.value(n))
    }

    /// The arguments that are in a frame.
    fn words(&self, frame: &Rc<Frame>, misses: &Cell<u32>) -> Option<[u64; MOST]> {
        let mut words = [0; MOST];
        // SAFETY: nothing changes a place while the code runs.
        let places = unsafe { &*frame.places.as_ptr() };
        let all = self.parts.parameters.iter().zip(places);
        for (i, ((&sort, place), to)) in all.zip(&mut words).enumerate() {
            let Place::Full(v) = place else {
                return None;
            };
            *to = self.argument(i, sort, v, misses)?;
        }
        Some(words)
    }

    #[inline]
    fn argument(&self, i: usize, sort: Sort, v: &Value, misses: &Cell<u32>) -> Option<u64> {
        let word = self.parts.known.word(sort, v);
        if word.is_none() && sort == Sort::Integer && packed(v) != Packed::NONE {
            // It was an integer when the code was made.
            self.parts.mixed.set(self.parts.mixed.get() | 1 << i);
            misses.set(misses.get() + 1);
        }
        word
    }

    /// Find what the code needs besides its arguments.
    fn enter(&self, run: &Run<'_, '_>, home: Option<&Rc<Frame>>) -> Option<()> {
        if !self.parts.unreported(run) || !run.unfollowed() {
            return None;
        }
        self.parts.known.around.borrow_mut().clear();
        for (i, found) in self.parts.globals.iter().zip(&self.parts.found) {
            // Only the evaluator may compute one, once something needs it.
            found.set(run.globals.get(*i)?.as_ref()?);
        }
        for (outside, seen) in self.parts.outside.iter().zip(&self.parts.seen) {
            // SAFETY: nothing changes a place while the code runs.
            let places = unsafe { &*outward(home?, outside.level)?.places.as_ptr() };
            seen.set(match places.get(outside.at)? {
                Place::Full(v) => self.parts.known.word(outside.sort, v)?,
                _ if outside.sort.held() => 0,
                _ => return None,
            });
        }
        Some(())
    }

    /// Add what a loop makes from some items to the list that is open.
    fn some(&self, run: &Run<'_, '_>, items: &[Value], misses: &Cell<u32>) -> Option<Value> {
        let words = [items.as_ptr() as u64, items.len() as u64];
        self.start(run, &words, misses, |n| self.value(n))
    }

    /// The value of an answer, while the arena still holds it.
    fn value(&self, out: u64) -> Option<Value> {
        Some(match self.parts.answer {
            Sort::Integer => Value::Integer(out as i64),
            Sort::Boolean => Value::Bool(out != 0),
            Sort::Float(p) => float(p, out)?,
            Sort::Exact => unpacked(Packed(out)),
            // SAFETY: the code answers with a value inside one of its
            // arguments, with one of its constants, or with one in the arena.
            _ => unsafe { (*(out as *const Value)).clone() },
        })
    }

    /// Run the code. `take` gets the word that it answers with.
    fn start<T>(
        &self,
        run: &Run<'_, '_>,
        words: &[u64],
        misses: &Cell<u32>,
        take: impl FnOnce(u64) -> Option<T>,
    ) -> Option<T> {
        let left = run.host.as_ref().map(|host| &host.mapping_remaining);
        let mapped = &self.parts.limits.mapped;
        mapped.set(left.map_or(super::super::super::neural::LIMIT, Cell::get));
        let answer = self.run(Depth::of(run), words, take);
        if let Some(left) = left
            && answer.is_some()
        {
            left.set(mapped.get());
        }
        if answer.is_none() {
            misses.set(misses.get() + 1);
        }
        answer
    }

    fn run<T>(
        &self,
        depth: Depth,
        words: &[u64],
        take: impl FnOnce(u64) -> Option<T>,
    ) -> Option<T> {
        let Parts { limits, arena, .. } = &self.parts;
        let mut out = 0;
        let here = std::ptr::from_ref(&out) as usize;
        let left = stacker::remaining_stack().unwrap_or(4 * SPARE);
        let room = left.saturating_sub(SPARE).min(depth.stack);
        limits.stack.set(here - room);
        limits.jumps.set(depth.jumps);
        // SAFETY: the words have the sorts that the code was made for. The
        // values they point to stay where they are until this returns.
        let done = unsafe { (self.start)(words.as_ptr(), &mut out) } != 0;
        let answer = if done { take(out) } else { None };
        arena.truncate(0);
        arena.items.set(0);
        if answer.is_none() {
            let lists = arena.building.take();
            if let Some(ledger) = &arena.ledger {
                (lists.into_iter())
                    .for_each(|list| list.into_iter().for_each(|v| ledger.release(v)));
            }
        }
        answer
    }
}

/// How deep calls may go.
#[derive(Clone, Copy)]
struct Depth {
    /// Bytes of stack that the calls left could take.
    stack: usize,
    jumps: usize,
}

impl Depth {
    fn of(run: &Run<'_, '_>) -> Self {
        Self {
            stack: (run.limit.saturating_sub(run.depth)).saturating_mul(LEAST),
            jumps: run.limit,
        }
    }
}

/// Whether both name the same function of a module.
fn named(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Function(i, f), Value::Function(j, g)) => (i, f) == (j, g),
        _ => false,
    }
}

/// A value as an argument of the code.
#[inline]
fn word(sort: Sort, v: &Value) -> Option<u64> {
    Some(match (sort, v) {
        (Sort::Integer, Value::Integer(n)) => *n as u64,
        (Sort::Boolean, Value::Bool(b)) => (*b).into(),
        (Sort::Float(p), Value::Float(x)) if x.precision() == p => x.value().to_bits(),
        (Sort::Exact, v) => match packed(v) {
            Packed::NONE => return None,
            Packed(n) => n,
        },
        (Sort::Shared | Sort::Boxed, v) if !matches!(v, Value::Residual(_) | Value::Pattern(_)) => {
            std::ptr::from_ref(v) as u64
        }
        _ => return None,
    })
}

impl Known {
    /// The same, if a function is the one that the code was made for.
    #[inline]
    fn word(&self, sort: Sort, v: &Value) -> Option<u64> {
        let Sort::Function(target) = sort else {
            return word(sort, v);
        };
        let target = self.targets.get(target)?;
        let mut words = vec![0; target.sorts.len()].into_boxed_slice();
        self.names(target, v, &mut words)?;
        let at = words.as_ptr() as u64;
        // A loop that meets many of these goes back to the evaluator.
        let mut around = self.around.borrow_mut();
        (around.len() < super::super::super::LIST_LIMIT).then(|| around.push(words))?;
        Some(at)
    }

    /// Find what a value has around it if it is the function of a target.
    fn names(&self, target: &Target, v: &Value, words: &mut [u64]) -> Option<()> {
        let f = match (v, &target.value) {
            (_, Some(known)) => return named(known, v).then_some(()),
            (Value::Compiled(f), None) if matches!(target.home, Home::Made(_)) => f,
            _ => return None,
        };
        if target.body.as_ptr() != Rc::as_ptr(&f.body) {
            return None;
        }
        let names = target.captures.names.iter().zip(&target.sorts);
        for ((capture, &sort), to) in names.zip(words) {
            let frame = outward(f.frame.as_ref()?, capture.up - 1)?;
            // SAFETY: nothing changes a place while the code runs.
            let places = unsafe { &*frame.places.as_ptr() };
            let Place::Full(v) = places.get(capture.at)? else {
                return None;
            };
            *to = self.word(sort, v)?;
        }
        Some(())
    }
}

impl Parts {
    /// Whether the report needs none of the checks that the code leaves out.
    fn unreported(&self, run: &Run<'_, '_>) -> bool {
        if self.declared.is_empty() {
            return true;
        }
        let Some(host) = &run.host else {
            return false;
        };
        let checks = &host.evidence.checks;
        if self.unreported.get() == checks.stamp() {
            return true;
        }
        let done = |(body, answer): &(Weak<Body>, bool)| {
            let body = body.upgrade();
            body.is_some_and(|b| checks_of(&b, *answer).all(|check| check.unreported(checks)))
        };
        let all = self.declared.iter().all(done);
        if all {
            self.unreported.set(checks.stamp());
        }
        all
    }
}

fn checks_of(body: &Body, answer: bool) -> impl Iterator<Item = &Check> {
    let answer = result(body).filter(|_| answer);
    let declared = body.declared.iter();
    let parameters = declared.flat_map(|d| d.parameters.iter().map(|(_, c)| c));
    parameters.chain(answer)
}

/// The two sides of a quotient that some code rounds down.
fn floored(code: &Code) -> Option<&[Code; 2]> {
    match code {
        Code::Floor(parts, ..) => Some(parts),
        Code::Native(Native::Floor, args, _) => match &args[..] {
            [Code::Nested(inner, ..)] => match &**inner {
                Code::Arithmetic(Math::Divide, parts, _) => Some(parts),
                _ => None,
            },
            _ => None,
        },
        _ => None,
    }
}

/// How the code holds values of a declared type, if it can check that.
fn declared(check: &Check) -> Option<Sort> {
    match check.ty {
        Type::Primitive("Int") => Some(Sort::Integer),
        Type::Primitive("Rational") => Some(Sort::Exact),
        Type::Primitive("Bool") => Some(Sort::Boolean),
        Type::Primitive("String") => Some(Sort::Boxed),
        Type::Primitive("Float32") => Some(Sort::Float(Precision::Float32)),
        Type::Primitive("Float64") => Some(Sort::Float(Precision::Float64)),
        _ => None,
    }
}

/// The value of the bits that the code holds.
fn float(p: Precision, bits: u64) -> Option<Value> {
    Float::new(p, f64::from_bits(bits)).ok().map(Value::Float)
}

/// An exact number or a float written in the program, in this precision.
fn literal(code: &Code, p: Precision) -> Option<f64> {
    let Code::Constant(v @ (Value::Integer(_) | Value::Exact(_) | Value::Float(_))) = code else {
        return None;
    };
    if matches!(v, Value::Float(x) if x.precision() != p) {
        return None;
    }
    crate::program::tensor::cast(v, p).ok().map(|x| x.value())
}

/// The precision of arithmetic on two operands, if either is a float. `None`
/// where they do not go together.
fn floating(a: Sort, b: Sort) -> Option<Option<Precision>> {
    match (a, b) {
        (Sort::Float(p), Sort::Float(q)) => (p == q).then_some(Some(p)),
        (Sort::Float(_), Sort::Boolean) | (Sort::Boolean, Sort::Float(_)) => None,
        (Sort::Float(p), _) | (_, Sort::Float(p)) => Some(Some(p)),
        _ => Some(None),
    }
}

/// A place in a frame of the evaluator.
#[derive(Clone, Copy)]
struct Outside {
    /// How far out the frame is from the one that the unit starts in, or from
    /// the one around the function that it starts with.
    level: usize,
    at: usize,
    sort: Sort,
}

/// What a unit starts with.
#[derive(Clone, Copy)]
pub(in super::super) enum Root<'c> {
    /// A function, with its arguments in the first places of its frame.
    Body(&'c Body),
    /// A list expression, after its first clause goes to the given place of
    /// the frame that the rest runs in.
    Loop(usize, &'c [Clause], &'c Code),
}

/// Look through all that a unit needs. Only code that calls the functions it is
/// given is made for them, since other code works with any.
fn plan<'r, 'a, 'p>(
    run: &'r Run<'a, 'p>,
    root: Root<'r>,
    frame: &'r Rc<Frame>,
    fractions: Fractions,
) -> Option<Plan<'r, 'a, 'p>> {
    let plan = |higher| plan_with(run, root, frame, higher, fractions);
    plan(false).or_else(|| plan(true))
}

fn plan_with<'r, 'a, 'p>(
    run: &'r Run<'a, 'p>,
    root: Root<'r>,
    frame: &'r Rc<Frame>,
    higher: bool,
    fractions: Fractions,
) -> Option<Plan<'r, 'a, 'p>> {
    let mut plan = Plan {
        run,
        root,
        home: match root {
            Root::Body(_) => frame.outer.as_ref(),
            Root::Loop(..) => Some(frame),
        },
        outside: vec![],
        computed: BTreeSet::new(),
        functions: vec![],
        known: HashMap::new(),
        higher,
        exact: fractions.held,
        guessed: false,
        targets: vec![],
        captures: HashMap::new(),
        frame,
        loose: BTreeSet::new(),
        open: false,
        looked: 0,
        globals: vec![],
        changed: false,
        builds: false,
        apart: true,
        lent: false,
        crew: false,
        steps: 0,
    };
    match root {
        Root::Body(body) => {
            let places = frame.places.borrow();
            let places = places[..body.parameters].iter().enumerate();
            let sorts = places.map(|(i, place)| match place {
                Place::Full(Value::Integer(_)) if fractions.arguments >> i & 1 != 0 => {
                    Some(Sort::Exact)
                }
                Place::Full(v) => plan.found(v),
                _ => None,
            });
            let sorts = sorts.collect::<Option<_>>()?;
            let bodies = run.pool.bodies.borrow();
            let at = bodies.iter().position(|b| std::ptr::eq(&**b, body));
            drop(bodies);
            let newer = || run.pool.known.borrow().get(&body.id?).copied();
            plan.add((at.or_else(newer)?, Home::Level(0)), sorts)?;
        }
        Root::Loop(..) => {
            // Where the items are, and how many.
            let lead = vec![Sort::Integer; 2];
            plan.functions
                .push(Function::new(None, Home::Level(0), lead));
            plan.changed = true;
        }
    }
    plan.settle()?;
    Some(plan)
}

fn begin(plan: &mut Plan<'_, '_, '_>) -> Option<Waiting> {
    HOST.with(|host| {
        let host = host.as_ref()?;
        let (contexts, parts) = plan.emit(host)?;
        let (sender, answer) = channel();
        host.send(Job {
            contexts,
            isa: host.quick.clone(),
            answer: sender,
        })?;
        Some(Waiting { answer, parts })
    })
}

/// A function of the unit.
struct Function {
    /// Nothing for code that is no function.
    routine: Option<(usize, Rc<Body>)>,
    home: Home,
    parameters: Vec<Sort>,
    answer: Sort,
    /// Whether declared types say the sorts of the arguments and the answer.
    fixed: Vec<bool>,
    /// The places of the block definitions that it reads.
    definitions: BTreeSet<usize>,
    /// Whether the code calls it. The evaluator checks the answer of the first
    /// function, unless it calls itself in the middle.
    called: bool,
}

impl Function {
    fn new(routine: Option<(usize, Rc<Body>)>, home: Home, parameters: Vec<Sort>) -> Self {
        Self {
            routine,
            home,
            fixed: vec![false; parameters.len() + 1],
            parameters,
            answer: Sort::Never,
            definitions: BTreeSet::new(),
            called: false,
        }
    }
    fn body(&self) -> Option<&Rc<Body>> {
        self.routine.as_ref().map(|(_, body)| body)
    }
}

/// A function, what is around it and the functions that it is given.
type Key = (usize, Home, Vec<(usize, usize)>);

fn key((routine, home): (usize, Home), sorts: &[Sort]) -> Key {
    (routine, home, given(sorts))
}

/// Which of the values are functions.
fn given(sorts: &[Sort]) -> Vec<(usize, usize)> {
    let given = sorts.iter().enumerate().filter_map(|(i, sort)| match sort {
        Sort::Function(target) => Some((i, *target)),
        _ => None,
    });
    given.collect()
}

/// The functions that one function reaches, and the sorts of their values.
struct Plan<'r, 'a, 'p> {
    run: &'r Run<'a, 'p>,
    root: Root<'r>,
    home: Option<&'r Rc<Frame>>,
    outside: Vec<Outside>,
    /// Places of the evaluator's frame that the code of a loop computes itself.
    computed: BTreeSet<usize>,
    functions: Vec<Function>,
    known: HashMap<Key, usize>,
    /// Whether to compile functions for the functions that they are given.
    higher: bool,
    /// Whether arithmetic on numbers in other values is on fractions, and
    /// whether any was taken to be on integers.
    exact: bool,
    guessed: bool,
    targets: Vec<Target>,
    /// The names around the functions of blocks that were looked through.
    captures: HashMap<usize, Around>,
    /// The frame that the evaluator starts the unit with.
    frame: &'r Rc<Frame>,
    /// The targets that values from lists, records or conditions can be.
    loose: BTreeSet<usize>,
    /// Whether the unit calls such values, and the globals looked at for them.
    open: bool,
    looked: usize,
    globals: Vec<usize>,
    changed: bool,
    /// Whether any function makes values in the arena.
    builds: bool,
    /// Whether other threads than the evaluator's could run the code.
    apart: bool,
    /// Whether the evaluator made any of the functions that are values.
    lent: bool,
    /// Whether the code is for other threads than the evaluator's.
    crew: bool,
    /// How much code there was the last time that all was looked through.
    steps: u32,
}

/// The sorts of what the places of a frame hold.
#[derive(Clone, Default)]
struct Names {
    /// The function whose names they are.
    function: usize,
    places: HashMap<usize, Sort>,
    /// Definitions of the evaluator's frame that the code computes itself.
    fresh: BTreeSet<usize>,
    /// Definitions that are being looked through.
    open: Vec<usize>,
    /// Definitions that were found, for the function around them.
    definitions: BTreeSet<usize>,
}

impl Plan<'_, '_, '_> {
    fn add(&mut self, (routine, home): (usize, Home), parameters: Vec<Sort>) -> Option<usize> {
        let pool = self.run.pool;
        let mut body = pool.body(routine);
        if body.plain.get() > 0 {
            pool.renew(&self.run.program, &body);
            body = pool.body(routine);
        }
        if body.parameters != parameters.len() || parameters.len() > MOST {
            return None;
        }
        let code = body.code(self.run.program, pool)?;
        let sizes = (0..self.functions.len()).filter_map(|i| Some(size(self.code(i)?)));
        if sizes.sum::<usize>() + size(code) > LARGEST {
            return None;
        }
        let key = key((routine, home), &parameters);
        let mut f = Function::new(Some((routine, body.clone())), home, parameters);
        if let Some(d) = &body.declared {
            for (i, check) in &d.parameters {
                (f.parameters[*i], f.fixed[*i]) = (declared(check)?, true);
            }
            if let Some(check) = &d.result {
                f.answer = declared(check)?;
                f.fixed[body.parameters] = true;
            }
        }
        self.functions.push(f);
        let last = self.functions.len() - 1;
        self.known.insert(key, last);
        self.changed = true;
        Some(self.functions.len() - 1)
    }

    fn code(&self, function: usize) -> Option<&Code> {
        self.functions[function].body()?.code.get()?.as_ref()
    }

    /// Look through all functions until nothing new turns up.
    fn settle(&mut self) -> Option<()> {
        while std::mem::take(&mut self.changed) {
            self.steps = 0;
            if self.open {
                self.look();
            }
            let mut i = 0;
            while i < self.functions.len() {
                let mut names = self.names(i);
                let answer = match self.functions[i].body().cloned() {
                    Some(body) => self.sort(body.code.get()?.as_ref()?, &mut names)?,
                    None => match self.root {
                        Root::Loop(at, rest, element) => {
                            names.places.insert(at, Sort::Shared);
                            self.looped(rest, element, &mut names)?;
                            Sort::Integer
                        }
                        Root::Body(_) => return None,
                    },
                };
                // An answer has to be a value.
                let answer = match answer {
                    Sort::Function(target) => self.loosen(target)?,
                    sort => sort,
                };
                if self.functions[i].routine.is_none() {
                    self.computed.extend(names.places.keys());
                    self.computed.extend(&names.fresh);
                }
                let f = &mut self.functions[i];
                f.definitions = names.definitions;
                if !*f.fixed.last()? {
                    let answer = f.answer.join(answer);
                    self.changed |= answer != f.answer;
                    f.answer = answer;
                }
                i += 1;
            }
        }
        let known = |f: &Function| {
            let around = match f.home {
                Home::Made(target) => &self.targets[target].sorts[..],
                Home::Level(_) => &[],
            };
            let mut all = f.parameters.iter().chain(around);
            f.answer != Sort::Never && all.all(|&p| p != Sort::Never)
        };
        // The evaluator's frame has no current value of what the loop computes.
        let old = |o: &Outside| o.level == 0 && self.computed.contains(&o.at);
        let fits = self.functions.iter().all(known) && !self.outside.iter().any(old);
        fits.then_some(())
    }

    fn names(&self, function: usize) -> Names {
        let f = &self.functions[function];
        let places = match f.routine {
            Some(_) => f.parameters.iter().copied().enumerate().collect(),
            None => HashMap::new(),
        };
        Names {
            function,
            places,
            ..Names::default()
        }
    }

    /// The level of a frame that is `up` frames out from a function's own. The
    /// evaluator has no frame for a function of the unit.
    fn level(&self, function: usize, up: usize) -> Option<usize> {
        let f = &self.functions[function];
        match (&f.routine, f.home) {
            (None, _) => Some(up),
            (Some(_), Home::Level(level)) => Some(level + up.checked_sub(1)?),
            (Some(_), Home::Made(_)) => None,
        }
    }

    /// Where a function that the unit made has a name from a frame around it.
    fn captured(&self, function: usize, up: usize, at: usize) -> Option<(usize, Sort)> {
        let Home::Made(target) = self.functions[function].home else {
            return None;
        };
        let target = &self.targets[target];
        let i = (target.captures.names.iter()).position(|c| c.up == up && c.at == at)?;
        Some((i, target.sorts[i]))
    }

    /// The sort of a name from a frame around a function.
    fn around(&mut self, function: usize, up: usize, at: usize) -> Option<Sort> {
        if let Some((_, sort)) = self.captured(function, up, at) {
            return Some(sort);
        }
        let i = self.seen(function, up, at)?;
        Some(self.outside[i].sort)
    }

    /// The target for a function of a block that is `up` frames out from some
    /// code.
    fn closure(&mut self, up: usize, routine: usize, names: &mut Names) -> Option<usize> {
        let captures = self.captures(routine)?;
        let own = |c: &captures::Capture| match c.code(up) {
            Code::Read(0, at) => names.places.contains_key(&at),
            Code::Demand(0, at, _) => names.fresh.contains(&at),
            _ => false,
        };
        // The evaluator's frames can have all of the names.
        if let Some(level) = self.level(names.function, up)
            && !captures.names.iter().any(own)
        {
            return self.target(routine, Home::Level(level), None);
        }
        if captures.names.is_empty() {
            return self.target(routine, Home::Level(0), None);
        }
        // A function that calls itself has the names already.
        if up == 1
            && let Home::Made(target) = self.functions[names.function].home
            && self.targets[target].routine == routine
        {
            return Some(target);
        }
        let mut sorts = vec![];
        for capture in &*captures.names {
            sorts.push(self.sort(&capture.code(up), names)?);
        }
        self.made(routine, captures, sorts)
    }

    fn captures(&mut self, routine: usize) -> Option<Around> {
        if let Some(known) = self.captures.get(&routine) {
            return Some(known.clone());
        }
        let new = captures(self.run, routine)?;
        self.captures.insert(routine, new.clone());
        Some(new)
    }

    /// The target for a function with values of these sorts around it.
    fn made(&mut self, routine: usize, captures: Around, sorts: Vec<Sort>) -> Option<usize> {
        let same = |t: &Target| {
            t.routine == routine
                && matches!(t.home, Home::Made(_))
                && given(&t.sorts) == given(&sorts)
        };
        let Some(i) = self.targets.iter().position(same) else {
            let home = Home::Made(self.targets.len());
            return self.keep(Target {
                routine,
                home,
                value: None,
                captures,
                sorts,
                body: Rc::downgrade(&self.run.pool.body(routine)),
            });
        };
        for (known, sort) in self.targets[i].sorts.iter_mut().zip(sorts) {
            let joined = known.join(sort);
            self.changed |= joined != *known;
            *known = joined;
        }
        Some(i)
    }

    fn keep(&mut self, target: Target) -> Option<usize> {
        // Functions that are made of one another could go on for ever.
        (self.targets.len() < TARGETS).then(|| {
            self.targets.push(target);
            self.targets.len() - 1
        })
    }

    /// Which place of the evaluator's frames some code of a function reads.
    fn seen(&mut self, function: usize, up: usize, at: usize) -> Option<usize> {
        self.seen_at(self.level(function, up)?, at)
    }

    fn seen_at(&mut self, level: usize, at: usize) -> Option<usize> {
        let known = |o: &Outside| o.level == level && o.at == at;
        if let Some(i) = self.outside.iter().position(known) {
            return Some(i);
        }
        // A specialized closure may encounter a different enclosing frame.
        // Decline this specialization if its captured slot is absent.
        let sort = match outward(self.home?, level)?.places.borrow().get(at)? {
            Place::Full(v) => self.found(v)?,
            _ => Sort::Shared,
        };
        self.outside.push(Outside { level, at, sort });
        Some(self.outside.len() - 1)
    }

    /// The function that a call reaches: its number and what is around it.
    fn reached(&mut self, callee: &Callee, names: &mut Names) -> Option<(usize, Home)> {
        match callee {
            Callee::Routine(i) => Some((*i, Home::Level(0))),
            Callee::Local(up, i) if self.higher => {
                let target = self.closure(*up, *i, names)?;
                Some((*i, self.targets[target].home))
            }
            Callee::Local(up, i) => Some((*i, Home::Level(self.level(names.function, *up)?))),
            Callee::Foreign(_) => None,
            Callee::Value(code) => match self.passed(code, names)? {
                Sort::Function(target) => Some(self.targets[target].reached()),
                _ => None,
            },
        }
    }

    /// The number of a target, which is new or known.
    fn target(&mut self, routine: usize, home: Home, value: Option<Value>) -> Option<usize> {
        let same = |t: &Target| t.routine == routine && t.home == home;
        let known = self.targets.iter().position(same);
        known.or_else(|| {
            self.keep(Target {
                routine,
                home,
                value,
                captures: Around {
                    names: [].into(),
                    depth: 0,
                },
                sorts: vec![],
                body: Rc::downgrade(&self.run.pool.body(routine)),
            })
        })
    }

    /// The target for a function that the evaluator made.
    fn lent(&mut self, f: &Closure) -> Option<usize> {
        let bodies = self.run.pool.bodies.borrow();
        let routine = bodies.iter().position(|b| Rc::ptr_eq(b, &f.body))?;
        drop(bodies);
        let captures = self.captures(routine)?;
        let mut sorts = vec![];
        for capture in &*captures.names {
            let frame = outward(f.frame.as_ref()?, capture.up - 1)?;
            let places = frame.places.borrow();
            let Place::Full(v) = places.get(capture.at)? else {
                return None;
            };
            sorts.push(self.found(v)?);
        }
        let target = self.made(routine, captures, sorts)?;
        self.targets[target].body = Rc::downgrade(&f.body);
        // Other threads would share what is around it.
        self.lent = true;
        Some(target)
    }

    /// The sort of a value that the evaluator has.
    fn found(&mut self, v: &Value) -> Option<Sort> {
        if self.higher
            && let Value::Function(instance, id) = v
            && let Some(routine) = self.run.routine(*instance, *id)
        {
            let target = self.target(routine, Home::Level(0), Some(v.clone()))?;
            return Some(Sort::Function(target));
        }
        if self.higher
            && let Value::Compiled(f) = v
        {
            return Some(self.lent(f).map_or(Sort::Boxed, Sort::Function));
        }
        Sort::of(v)
    }

    /// The sort of an argument, which can be a function.
    fn passed(&mut self, code: &Code, names: &mut Names) -> Option<Sort> {
        match code {
            Code::Constant(v) => self.found(v),
            _ => self.sort(code, names),
        }
    }

    /// The sort of a value that goes into another one or gets compared.
    fn item(&mut self, code: &Code, names: &mut Names) -> Option<Sort> {
        match self.sort(code, names)? {
            // It has to be there as a value then.
            Sort::Function(target) => self.loosen(target),
            sort => Some(sort),
        }
    }

    /// Note that a function goes where the code does not follow it. Gives the
    /// sort that it has there.
    fn loosen(&mut self, target: usize) -> Option<Sort> {
        let target = self.boxed(target)?.0;
        if self.loose.insert(target) {
            self.changed = true;
        }
        Some(Sort::Boxed)
    }

    /// The target for the values of a function, and the level of the names
    /// around it if the evaluator has them.
    fn boxed(&mut self, target: usize) -> Option<(usize, Option<usize>)> {
        let Target {
            routine,
            home,
            value,
            sorts,
            ..
        } = self.targets[target].clone();
        if value.is_some() {
            return Some((target, None));
        }
        let Home::Level(level) = home else {
            // Those around it need values of their own.
            for (_, inner) in given(&sorts) {
                let inner = &self.targets[inner];
                if inner.value.is_none() && matches!(inner.home, Home::Level(_)) {
                    return None;
                }
            }
            return Some((target, None));
        };
        let captures = self.captures(routine)?;
        let mut sorts = vec![];
        for capture in &*captures.names {
            let i = self.seen_at(level + capture.up - 1, capture.at)?;
            sorts.push(self.outside[i].sort);
        }
        Some((self.made(routine, captures, sorts)?, Some(level)))
    }

    /// One sort for two values that can be functions.
    fn merge(&mut self, a: Sort, b: Sort) -> Option<Sort> {
        let joined = a.join(b);
        for sort in [a, b] {
            if let Sort::Function(target) = sort
                && joined != sort
            {
                self.loosen(target)?;
            }
        }
        Some(joined)
    }

    /// Find functions in what the evaluator has, for calls of values.
    fn look(&mut self) {
        let mut left = LOOKS;
        if self.looked == 0 {
            let mut frame = Some(self.frame);
            while let Some(f) = frame {
                let places = f.places.borrow();
                let all = places.iter().filter_map(|place| match place {
                    Place::Full(v) => Some(v.clone()),
                    _ => None,
                });
                let all: Vec<_> = all.collect();
                drop(places);
                all.iter().for_each(|v| self.search(v, &mut left));
                frame = f.outer.as_ref();
            }
            self.looked = 1;
        }
        while let Some(&i) = self.globals.get(self.looked - 1) {
            self.looked += 1;
            if let Some(Some(v)) = self.run.globals.get(i) {
                self.search(&v.clone(), &mut left);
            }
        }
    }

    fn search(&mut self, v: &Value, left: &mut usize) {
        if *left == 0 || self.loose.len() >= CHOICES {
            return;
        }
        *left -= 1;
        match v {
            Value::Function(..) | Value::Compiled(_) => {
                if let Some(Sort::Function(target)) = self.found(v) {
                    self.loosen(target);
                }
            }
            Value::List(items) | Value::Tuple(items) => {
                items.iter().for_each(|v| self.search(v, left));
            }
            Value::Record(fields) => fields.values().for_each(|v| self.search(v, left)),
            _ => {}
        }
    }

    /// The functions that a value with some number of parameters can be.
    fn choices(&mut self, count: usize) -> Vec<usize> {
        if !self.open {
            (self.open, self.changed) = (true, true);
        }
        let fits = |&&t: &&usize| self.run.pool.body(self.targets[t].routine).parameters == count;
        self.loose.iter().filter(fits).copied().collect()
    }

    /// The functions that a call can reach, or none if they are not known yet.
    fn callees(
        &mut self,
        callee: &Callee,
        count: usize,
        names: &mut Names,
    ) -> Option<Vec<(usize, Home)>> {
        match callee {
            Callee::Value(code) => self.values(code, count, names),
            _ => Some(vec![self.reached(callee, names)?]),
        }
    }

    fn values(
        &mut self,
        code: &Code,
        count: usize,
        names: &mut Names,
    ) -> Option<Vec<(usize, Home)>> {
        Some(match self.passed(code, names)? {
            Sort::Function(target) => vec![self.targets[target].reached()],
            Sort::Never => vec![],
            sort if sort.held() && self.higher => {
                let choices = self.choices(count).into_iter();
                choices.map(|t| self.targets[t].reached()).collect()
            }
            _ => return None,
        })
    }

    /// The sort of an operand, if it can have the given one.
    fn operand(&mut self, code: &Code, names: &mut Names, sort: Sort) -> Option<()> {
        let found = self.sort(code, names)?;
        let whole = found == Sort::Exact && sort == Sort::Integer;
        let fits = found == Sort::Never || found.held() || found == sort || whole;
        fits.then_some(())
    }

    /// Whether arithmetic without floats is on integers or fractions.
    fn numbers(&mut self, a: Sort, b: Sort) -> Option<Sort> {
        let number = |s: Sort| s.held() || matches!(s, Sort::Never | Sort::Integer | Sort::Exact);
        if !number(a) || !number(b) {
            return None;
        }
        let held = a.held() || b.held();
        if a == Sort::Exact || b == Sort::Exact || held && self.exact {
            return Some(Sort::Exact);
        }
        self.guessed |= held;
        Some(Sort::Integer)
    }

    /// Note the sorts of the arguments of a call. Gives the one of the answer.
    fn passes(&mut self, routine: (usize, Home), sorts: Vec<Sort>) -> Option<Sort> {
        let Some(&i) = self.known.get(&key(routine, &sorts)) else {
            self.add(routine, sorts)?;
            return Some(Sort::Never);
        };
        let f = &mut self.functions[i];
        if f.parameters.len() != sorts.len() {
            return None;
        }
        for ((known, sort), fixed) in f.parameters.iter_mut().zip(sorts).zip(&f.fixed) {
            if *fixed {
                continue;
            }
            let joined = known.join(sort);
            self.changed |= joined != *known;
            *known = joined;
        }
        Some(f.answer)
    }

    /// The sort of the items that a loop goes through.
    fn items(&mut self, source: &Code, names: &mut Names) -> Option<Sort> {
        Some(match source {
            Code::Native(Native::Arange, args, _) => {
                for arg in args {
                    self.operand(arg, names, Sort::Integer)?;
                }
                Sort::Integer
            }
            _ => {
                self.operand(source, names, Sort::Shared)?;
                Sort::Shared
            }
        })
    }

    /// Look through a list expression.
    fn looped(&mut self, clauses: &[Clause], element: &Code, names: &mut Names) -> Option<()> {
        for clause in clauses {
            match clause {
                Clause::Guard(test, _) => self.operand(&test.code, names, Sort::Boolean)?,
                Clause::Each(at, source, _) => {
                    let sort = self.items(source, names)?;
                    names.places.insert(*at, sort);
                }
            }
        }
        self.item(element, names)?;
        Some(())
    }

    /// The sort of the value of some code, or `None` if it is not for here.
    fn sort(&mut self, code: &Code, names: &mut Names) -> Option<Sort> {
        self.steps += 1;
        if let Some(parts) = floored(code) {
            let a = self.sort(&parts[0], names)?;
            let b = self.sort(&parts[1], names)?;
            self.numbers(a, b)?;
            return Some(Sort::Integer);
        }
        Some(match code {
            Code::Constant(v) => Sort::of(v)?,
            Code::Read(up, at) => match names.places.get(at) {
                Some(&sort) if *up == 0 => sort,
                _ => self.around(names.function, *up, *at)?,
            },
            Code::Demand(up, at, _)
                if *up > 0
                    || self.functions[names.function].routine.is_none()
                        && !names.fresh.contains(at) =>
            {
                self.around(names.function, *up, *at)?
            }
            Code::Demand(0, at, definition) => {
                names.definitions.insert(*at);
                if let Some(&known) = names.places.get(at) {
                    return Some(known);
                }
                if names.open.contains(at) {
                    return None;
                }
                names.open.push(*at);
                let sort = self.sort(&definition.code.code, names)?;
                names.open.pop();
                names.places.insert(*at, sort);
                sort
            }
            Code::Closure(up, i) if self.higher => Sort::Function(self.closure(*up, *i, names)?),
            Code::Global(i) => {
                if !self.globals.contains(i) {
                    self.globals.push(*i);
                }
                Sort::Shared
            }
            Code::If(parts, _) => {
                self.operand(&parts[0], names, Sort::Boolean)?;
                let yes = self.passed(&parts[1], names)?;
                let no = self.passed(&parts[2], names)?;
                self.merge(yes, no)?
            }
            Code::Fresh(places, inner) => {
                names.fresh.extend(places);
                self.sort(inner, names)?
            }
            Code::Record(_, items) | Code::List(items) | Code::Tuple(items) => {
                for item in items {
                    self.item(item, names)?;
                }
                self.builds = true;
                Sort::Boxed
            }
            Code::Collect(clauses, element) => {
                self.looped(clauses, &element.code, names)?;
                self.builds = true;
                Sort::Boxed
            }
            Code::Member(base, ..) => {
                self.operand(base, names, Sort::Shared)?;
                Sort::Shared
            }
            Code::Index(parts, _) => {
                self.operand(&parts[0], names, Sort::Shared)?;
                self.operand(&parts[1], names, Sort::Integer)?;
                Sort::Shared
            }
            Code::Arithmetic(op, parts, _) => {
                let a = self.sort(&parts[0], names)?;
                let b = self.sort(&parts[1], names)?;
                if let Some(p) = floating(a, b)? {
                    Sort::Float(p)
                } else if matches!(op, Math::Divide) {
                    // It may turn out to divide floats.
                    let never = a == Sort::Never || b == Sort::Never;
                    let sort = self.numbers(a, b)?;
                    if never {
                        Sort::Never
                    } else {
                        sort.join(Sort::Exact)
                    }
                } else {
                    self.numbers(a, b)?
                }
            }
            Code::Negative(inner, _) | Code::Positive(inner, _) => {
                match self.sort(inner, names)? {
                    Sort::Float(p) => Sort::Float(p),
                    s => self.numbers(s, Sort::Integer)?,
                }
            }
            Code::Nested(inner, ..) => self.sort(inner, names)?,
            Code::Native(Native::Count, args, _) if args.len() == 1 => {
                self.operand(&args[0], names, Sort::Shared)?;
                Sort::Integer
            }
            Code::Native(Native::Float(p), args, _) if args.len() == 1 => {
                if self.sort(&args[0], names)? == Sort::Boolean {
                    return None;
                }
                Sort::Float(*p)
            }
            Code::Native(native, args, _)
                if !matches!(
                    native,
                    Native::Floor | Native::Other | Native::Count | Native::Float(_)
                ) =>
            {
                for arg in args {
                    self.item(arg, names)?;
                }
                self.builds = true;
                Sort::Shared
            }
            Code::Append(list, items, _) => {
                self.operand(list, names, Sort::Shared)?;
                for item in items {
                    self.item(item, names)?;
                }
                self.builds = true;
                Sort::Boxed
            }
            Code::Iterate(callee, parts, _) => {
                let state = self.item(&parts[0], names)?;
                self.operand(&parts[1], names, Sort::Integer)?;
                let mut last = Sort::Never;
                for routine in self.callees(callee, 2, names)? {
                    let answer = self.passes(routine, vec![state, Sort::Integer])?;
                    self.passes(routine, vec![answer, Sort::Integer])?;
                    let i = *self.known.get(&key(routine, &[]))?;
                    last = last.join(self.functions[i].parameters[0]);
                }
                last
            }
            Code::Map(parts, ..) => {
                let item = self.items(&parts[1], names)?;
                for routine in self.values(&parts[0], 1, names)? {
                    self.passes(routine, vec![item])?;
                }
                self.builds = true;
                Sort::Boxed
            }
            Code::Not(inner, _) => {
                self.operand(inner, names, Sort::Boolean)?;
                Sort::Boolean
            }
            Code::Gate(_, parts, _) => {
                self.operand(&parts[0], names, Sort::Boolean)?;
                self.operand(&parts[1], names, Sort::Boolean)?;
                Sort::Boolean
            }
            Code::Order(_, parts, _) => {
                let a = self.sort(&parts[0], names)?;
                let b = self.sort(&parts[1], names)?;
                if floating(a, b)?.is_none() {
                    self.numbers(a, b)?;
                }
                Sort::Boolean
            }
            Code::Equal(_, parts, _) => {
                self.item(&parts[0], names)?;
                self.item(&parts[1], names)?;
                Sort::Boolean
            }
            Code::Within(parts, _) => {
                self.item(&parts[0], names)?;
                self.operand(&parts[1], names, Sort::Shared)?;
                Sort::Boolean
            }
            Code::Inline(call) => {
                for (arg, place) in call.args.iter().zip(&call.places) {
                    let sort = self.passed(arg, names)?;
                    if let Some(at) = place {
                        names.places.insert(*at, sort);
                    }
                }
                self.sort(&call.code, names)?
            }
            Code::Call(callee, args, _) => {
                let routines = self.callees(callee, args.len(), names)?;
                let sorts = args.iter().map(|a| self.passed(a, names));
                let sorts = sorts.collect::<Option<Vec<_>>>()?;
                let mut answer = Sort::Never;
                for routine in routines {
                    answer = answer.join(self.passes(routine, sorts.clone())?);
                }
                answer
            }
            _ => return None,
        })
    }

    fn emit(&mut self, host: &Host) -> Option<(Vec<Context>, Parts)> {
        let isa = &*host.quick;
        if isa.pointer_type() != types::I64 {
            return None;
        }
        let (mut contexts, mut parts) = loop {
            let builds = self.builds;
            self.apart = true;
            let mut parts = Parts {
                outside: self.outside.clone(),
                seen: self.outside.iter().map(|_| Cell::new(0)).collect(),
                parameters: self.functions[0].parameters.clone(),
                answer: self.functions[0].answer,
                known: Box::new(Known {
                    targets: self.targets.clone(),
                    around: RefCell::default(),
                }),
                reaches: vec![],
                functions: self.functions.iter().map(|_| Cell::new(0)).collect(),
                globals: self.globals.clone(),
                found: (self.globals.iter())
                    .map(|_| Cell::new(std::ptr::null()))
                    .collect(),
                limits: Box::default(),
                arena: Box::new(Arena {
                    ledger: self.crew.then(Ledger::default),
                    ..Arena::default()
                }),
                apart: false,
                guessed: self.guessed,
                mixed: Cell::new(0),
                _shapes: vec![],
                declared: vec![],
                unreported: Cell::new(0),
                _constants: vec![],
                _names: vec![],
                _hints: vec![],
            };
            let mut contexts = vec![];
            let mut budget = 2 * LARGEST;
            for i in 0..self.functions.len() {
                contexts.push(self.function(i, host, &mut parts, &mut budget)?);
            }
            for f in &self.functions {
                if let Some(body) = f.body()
                    && checks_of(body, f.called).next().is_some()
                {
                    parts.declared.push((Rc::downgrade(body), f.called));
                }
            }
            // A number that had to be boxed is the first use of the arena.
            if builds == self.builds {
                break (contexts, parts);
            }
        };
        parts.apart = self.apart && !self.lent;
        contexts.push(outer(isa, &parts));
        Some((contexts, parts))
    }

    fn function(
        &mut self,
        i: usize,
        host: &Host,
        parts: &mut Parts,
        budget: &mut usize,
    ) -> Option<Context> {
        let isa = &*host.quick;
        let body = self.functions[i].body().cloned();
        let root = self.root;
        let names = self.names(i);
        let made = matches!(self.functions[i].home, Home::Made(_));
        let words = self.functions[i].parameters.len() + usize::from(made);
        let mut context = Context::new();
        context.func.signature = inner(isa, words);
        let mut scratch = FunctionBuilderContext::new();
        let mut b = FunctionBuilder::new(&mut context.func, &mut scratch);
        let first = b.create_block();
        b.append_block_params_for_function_params(first);
        b.switch_to_block(first);
        let mut arguments = b.block_params(first).to_vec();
        let around = if made { arguments.pop() } else { None };
        let (again, miss) = (b.create_block(), b.create_block());
        b.set_cold_block(miss);
        let mut e = Typed {
            jumps: b.declare_var(types::I64),
            mark: b.declare_var(types::I64),
            outside: HashMap::new(),
            b,
            layout: &host.layout,
            plan: self,
            parts,
            budget,
            names,
            places: HashMap::new(),
            made: HashMap::new(),
            around,
            function: i,
            again,
            miss,
        };
        let here = e.b.ins().get_stack_pointer(types::I64);
        let limit = e.cell(std::ptr::from_ref(&e.parts.limits.stack));
        let fits = e.b.ins().icmp(IntCC::UnsignedGreaterThan, here, limit);
        e.require(fits);
        for (at, v) in arguments.into_iter().enumerate() {
            let place = match body {
                Some(_) => e.place(at),
                None => e.outside(at),
            };
            e.b.def_var(place, v);
        }
        if e.plan.builds {
            let len = e.cell(std::ptr::from_ref(&e.parts.arena.len));
            e.b.def_var(e.mark, len);
        }
        let zero = e.constant(0);
        e.b.def_var(e.jumps, zero);
        e.go(again);
        e.b.switch_to_block(again);
        let definitions = e.plan.functions[i].definitions.clone();
        e.forget(definitions);
        // The other declared types are the sorts of the arguments.
        for (at, check) in body
            .iter()
            .flat_map(|b| &b.declared)
            .flat_map(|d| &d.parameters)
        {
            if check.ty == Type::Primitive("String") {
                let place = e.place(*at);
                let v = e.b.use_var(place);
                e.require_kind(v, STRING);
            }
        }
        match (&body, root) {
            (Some(body), _) => e.tail(body.code.get()?.as_ref()?)?,
            (None, Root::Loop(at, rest, element)) => {
                let (items, count) = (e.outside(0), e.outside(1));
                let (items, count) = (e.b.use_var(items), e.b.use_var(count));
                let arena = e.pointer::<Arena>(&*e.parts.arena);
                let list = e.answer(opened as *const c_void, &[arena]);
                let budget = e.b.declare_var(types::I64);
                let left = e.cell(std::ptr::from_ref(&e.parts.limits.budget));
                e.b.def_var(budget, left);
                let source = Source::List(items);
                e.names.places.insert(at, Sort::Shared);
                e.each(at, source, count, (rest, element), (list, budget))?;
                let left = e.b.use_var(budget);
                let at = e.pointer(std::ptr::from_ref(&e.parts.limits.budget));
                e.b.ins().store(TRUSTED(), left, at, 0);
                let yes = e.constant(1);
                e.b.ins().return_(&[yes, yes]);
            }
            _ => return None,
        }
        e.b.switch_to_block(miss);
        let zero = e.constant(0);
        e.b.ins().return_(&[zero, zero]);
        e.b.seal_all_blocks();
        e.b.finalize(isa.frontend_config());
        Some(context)
    }
}

/// The signature of a function: words, then whether it has an answer and the
/// answer.
fn inner(isa: &dyn TargetIsa, parameters: usize) -> Signature {
    let word = AbiParam::new(types::I64);
    let mut signature = Signature::new(isa.default_call_conv());
    signature.params = vec![word; parameters];
    signature.returns = vec![word; 2];
    signature
}

/// The function that `Unit::call` runs, which has the signature of `Start`.
fn outer(isa: &dyn TargetIsa, parts: &Parts) -> Context {
    let word = AbiParam::new(types::I64);
    let mut context = Context::new();
    context.func.signature.call_conv = isa.default_call_conv();
    context.func.signature.params = vec![word; 2];
    context.func.signature.returns = vec![word];
    let mut scratch = FunctionBuilderContext::new();
    let mut b = FunctionBuilder::new(&mut context.func, &mut scratch);
    let start = b.create_block();
    b.append_block_params_for_function_params(start);
    b.switch_to_block(start);
    let (words, out) = (b.block_params(start)[0], b.block_params(start)[1]);
    let count = parts.parameters.len();
    let load = |i| b.ins().load(types::I64, TRUSTED(), words, 8 * i as i32);
    let args: Vec<_> = (0..count).map(load).collect();
    let cell = std::ptr::from_ref(&parts.functions[0]) as i64;
    let cell = b.ins().iconst(types::I64, cell);
    let f = b.ins().load(types::I64, TRUSTED(), cell, 0);
    let signature = b.import_signature(inner(isa, count));
    let call = b.ins().call_indirect(signature, f, &args);
    let (ok, v) = (b.inst_results(call)[0], b.inst_results(call)[1]);
    b.ins().store(TRUSTED(), v, out, 0);
    b.ins().return_(&[ok]);
    b.seal_all_blocks();
    b.finalize(isa.frontend_config());
    context
}

/// Where a loop finds its items.
#[derive(Clone, Copy)]
enum Source {
    /// The address of the first one.
    List(Ssa),
    /// The first number and the step to the next one.
    Numbers(Ssa, Ssa),
}

impl Source {
    fn sort(self) -> Sort {
        match self {
            Self::List(_) => Sort::Shared,
            Self::Numbers(..) => Sort::Integer,
        }
    }
}

struct Typed<'e, 'b, 'r, 'a, 'p> {
    b: FunctionBuilder<'b>,
    layout: &'e Layout,
    plan: &'e mut Plan<'r, 'a, 'p>,
    parts: &'e mut Parts,
    /// Steps that may still be written. Definitions can be read many times.
    budget: &'e mut usize,
    names: Names,
    places: HashMap<usize, Variable>,
    /// Whether a block definition has its value.
    made: HashMap<usize, Variable>,
    jumps: Variable,
    /// The length of the arena when the function started.
    mark: Variable,
    /// The arguments of code that is no function.
    outside: HashMap<usize, Variable>,
    /// The address of the names around a function that the unit made.
    around: Option<Ssa>,
    function: usize,
    /// Where the function starts again when it ends in a call of itself.
    again: Block,
    miss: Block,
}

impl Typed<'_, '_, '_, '_, '_> {
    fn constant(&mut self, n: i64) -> Ssa {
        self.b.ins().iconst(types::I64, n)
    }
    fn pointer<T>(&mut self, p: *const T) -> Ssa {
        self.constant(p as i64)
    }
    fn load(&mut self, from: Ssa, at: i32) -> Ssa {
        self.b.ins().load(types::I64, TRUSTED(), from, at)
    }
    fn cell<T>(&mut self, cell: *const Cell<T>) -> Ssa {
        let at = self.pointer(cell);
        self.load(at, 0)
    }
    fn is(&mut self, x: Ssa, n: i64) -> Ssa {
        self.b.ins().icmp_imm_u(IntCC::Equal, x, n)
    }
    fn go(&mut self, to: Block) {
        self.b.ins().jump(to, &[]);
    }
    /// Leave everything to the evaluator unless `ok` holds.
    fn require(&mut self, ok: Ssa) {
        let next = self.b.create_block();
        self.b.ins().brif(ok, next, &[], self.miss, &[]);
        self.b.switch_to_block(next);
    }
    fn require_kind(&mut self, v: Ssa, kind: i64) {
        let found = self.b.ins().uload8(types::I64, TRUSTED(), v, 0);
        let ok = self.is(found, kind);
        self.require(ok);
    }
    fn refuse_kind(&mut self, v: Ssa, kind: i64) {
        let found = self.b.ins().uload8(types::I64, TRUSTED(), v, 0);
        let ok = self.b.ins().icmp_imm_u(IntCC::NotEqual, found, kind);
        self.require(ok);
    }
    /// Code that never has the value it should.
    fn never(&mut self) -> Ssa {
        self.go(self.miss);
        let next = self.b.create_block();
        self.b.switch_to_block(next);
        self.constant(0)
    }
    fn answer(&mut self, f: *const c_void, args: &[Ssa]) -> Ssa {
        let word = AbiParam::new(types::I64);
        let mut signature = Signature::new(self.b.func.signature.call_conv);
        signature.params = vec![word; args.len()];
        signature.returns = vec![word];
        let signature = self.b.import_signature(signature);
        let f = self.pointer(f);
        let call = self.b.ins().call_indirect(signature, f, args);
        self.b.inst_results(call)[0]
    }

    // Numeric loops can run without allocating or returning to Run::run.
    // At a checkpoint, use the existing miss path to report a source error.
    fn checkpoint(&mut self, completed: Ssa) {
        extern "C" fn running() -> i64 {
            i64::from(crate::memory::exceeded().is_none())
        }
        let low = self.b.ins().band_imm_u(completed, 1023);
        let due = self.is(low, 0);
        let poll = self.b.create_block();
        let next = self.b.create_block();
        self.b.ins().brif(due, poll, &[], next, &[]);
        self.b.switch_to_block(poll);
        let ok = self.answer(running as *const c_void, &[]);
        self.b.ins().brif(ok, next, &[], self.miss, &[]);
        self.b.switch_to_block(next);
    }

    fn place(&mut self, at: usize) -> Variable {
        let b = &mut self.b;
        *self
            .places
            .entry(at)
            .or_insert_with(|| b.declare_var(types::I64))
    }
    fn outside(&mut self, i: usize) -> Variable {
        let b = &mut self.b;
        *self
            .outside
            .entry(i)
            .or_insert_with(|| b.declare_var(types::I64))
    }
    fn made(&mut self, at: usize) -> Variable {
        let b = &mut self.b;
        *self
            .made
            .entry(at)
            .or_insert_with(|| b.declare_var(types::I64))
    }
    fn forget(&mut self, definitions: impl IntoIterator<Item = usize>) {
        for at in definitions {
            let (made, no) = (self.made(at), self.constant(0));
            self.b.def_var(made, no);
        }
    }

    fn sort(&mut self, code: &Code) -> Option<Sort> {
        self.plan.sort(code, &mut self.names)
    }

    fn item(&mut self, code: &Code) -> Option<Sort> {
        self.plan.item(code, &mut self.names)
    }

    /// The same value held in another way.
    fn turn(&mut self, v: Ssa, from: Sort, to: Sort) -> Ssa {
        match (from, to) {
            _ if from == to || from.held() && to.held() => v,
            (Sort::Shared | Sort::Boxed, Sort::Integer) => {
                self.require_kind(v, INTEGER);
                self.load(v, PAYLOAD)
            }
            (Sort::Shared | Sort::Boxed, Sort::Boolean) => {
                self.require_kind(v, BOOL);
                self.b.ins().uload8(types::I64, TRUSTED(), v, 1)
            }
            (Sort::Shared | Sort::Boxed, Sort::Float(p)) => self.unbox(v, p, false),
            (Sort::Shared | Sort::Boxed, Sort::Exact) => self.fraction_of(v),
            (Sort::Integer, Sort::Exact) => {
                let n = self.b.ins().ishl_imm_u(v, i64::from(Packed::LOW));
                let back = self.b.ins().sshr_imm_u(n, i64::from(Packed::LOW));
                let same = self.b.ins().icmp(IntCC::Equal, back, v);
                self.require(same);
                n
            }
            (Sort::Exact, Sort::Integer) => {
                let kind = self.b.ins().band_imm_u(v, (1 << Packed::LOW) - 1);
                let whole = self.is(kind, 0);
                self.require(whole);
                self.b.ins().sshr_imm_u(v, i64::from(Packed::LOW))
            }
            (
                Sort::Integer | Sort::Boolean | Sort::Float(_) | Sort::Exact,
                Sort::Shared | Sort::Boxed,
            ) => self.make(Make::Item, vec![from], &[v]),
            (Sort::Function(target), Sort::Shared | Sort::Boxed) => self
                .function_value(v, target)
                .unwrap_or_else(|| self.never()),
            _ => self.never(),
        }
    }

    /// The fraction of a value, which most often is no integer.
    fn fraction_of(&mut self, v: Ssa) -> Ssa {
        let n = self.answer(fraction_of as *const c_void, &[v]);
        self.fraction(n)
    }

    /// A fraction that some function gave, unless it did not fit.
    fn fraction(&mut self, n: Ssa) -> Ssa {
        let fits = self
            .b
            .ins()
            .icmp_imm_s(IntCC::NotEqual, n, Packed::NONE.0 as i64);
        self.require(fits);
        n
    }

    /// Arithmetic on fractions.
    fn exact(&mut self, code: &Code) -> Option<Ssa> {
        Some(match code {
            Code::Arithmetic(op, parts, _) => {
                let a = self.value(&parts[0], Sort::Exact)?;
                let b = self.value(&parts[1], Sort::Exact)?;
                let f = match op {
                    Math::Add => add_exact as *const c_void,
                    Math::Subtract => subtract_exact as *const c_void,
                    Math::Multiply => multiply_exact as *const c_void,
                    Math::Divide => divide_exact as *const c_void,
                };
                let n = self.answer(f, &[a, b]);
                self.fraction(n)
            }
            Code::Negative(inner, _) => {
                let v = self.value(inner, Sort::Exact)?;
                let n = self.answer(negative_exact as *const c_void, &[v]);
                self.fraction(n)
            }
            Code::Positive(inner, _) => self.value(inner, Sort::Exact)?,
            _ => return None,
        })
    }

    /// A function as a value.
    fn function_value(&mut self, v: Ssa, target: usize) -> Option<Ssa> {
        if let Some(v) = self.plan.targets[target].value.clone() {
            return Some(self.kept(v));
        }
        let (target, level) = self.plan.boxed(target)?;
        let Target {
            captures,
            sorts,
            body,
            ..
        } = self.plan.targets[target].clone();
        let mut words = vec![];
        let mut items = vec![];
        for (i, (capture, &sort)) in captures.names.iter().zip(&sorts).enumerate() {
            let v = match level {
                Some(level) => {
                    let i = self.plan.seen_at(level + capture.up - 1, capture.at)?;
                    self.seen(i, sort)?
                }
                None => self.load(v, 8 * i as i32),
            };
            let to = match sort {
                Sort::Function(_) => Sort::Boxed,
                sort => sort,
            };
            words.push(self.turn(v, sort, to));
            items.push(to);
        }
        let names = captures.names.iter().map(|c| (c.up, c.at)).collect();
        let make = Make::Function(body, names, captures.depth);
        Some(self.make(make, items, &words))
    }

    /// Leave a call of a value to the function that the value is. `call` gets
    /// the function of the unit, and what is around it.
    fn choose(
        &mut self,
        code: &Code,
        sorts: &[Sort],
        mut call: impl FnMut(&mut Self, usize, Option<Ssa>) -> Option<Ssa>,
    ) -> Option<Ssa> {
        let sort = self.plan.passed(code, &mut self.names)?;
        if let Sort::Function(target) = sort {
            let reached = self.plan.targets[target].reached();
            let i = *self.plan.known.get(&key(reached, sorts))?;
            let v = self.value(code, sort)?;
            let around = matches!(reached.1, Home::Made(_)).then_some(v);
            self.plan.functions[i].called = true;
            return call(self, i, around);
        }
        let v = self.value(code, Sort::Shared)?;
        let targets = self.plan.choices(sorts.len());
        let most = (targets.iter())
            .map(|&t| self.plan.targets[t].sorts.len())
            .max()?;
        let zero = self.constant(0);
        let words = self.spill(&vec![zero; most]);
        let reach_of = Box::new(Reach {
            known: &raw const *self.parts.known,
            targets: targets.clone(),
        });
        let from = self.pointer::<Reach>(&*reach_of);
        self.parts.reaches.push(reach_of);
        let found = self.answer(reach as *const c_void, &[from, v, words]);
        self.require(found);
        let done = self.b.create_block();
        self.b.append_block_param(done, types::I64);
        for (n, &target) in targets.iter().enumerate() {
            let next = self.b.create_block();
            if n + 1 < targets.len() {
                let here = self.b.create_block();
                let same = self.is(found, n as i64 + 1);
                self.b.ins().brif(same, here, &[], next, &[]);
                self.b.switch_to_block(here);
            }
            let reached = self.plan.targets[target].reached();
            let i = *self.plan.known.get(&key(reached, sorts))?;
            let around = matches!(reached.1, Home::Made(_)).then_some(words);
            self.plan.functions[i].called = true;
            let v = call(self, i, around)?;
            self.b.ins().jump(done, &[BlockArg::Value(v)]);
            if n + 1 < targets.len() {
                self.b.switch_to_block(next);
            }
        }
        self.b.switch_to_block(done);
        Some(self.b.block_params(done)[0])
    }

    /// The address of a constant.
    fn kept(&mut self, v: Value) -> Ssa {
        let kept = Box::new(v);
        let at = self.pointer::<Value>(&*kept);
        self.parts._constants.push(kept);
        at
    }

    /// Make a value in the arena.
    fn make(&mut self, make: Make, items: Vec<Sort>, words: &[Ssa]) -> Ssa {
        self.plan.builds = true;
        let (shape, words) = self.keep(make, items, words);
        self.built(shape, words)
    }

    fn built(&mut self, shape: Ssa, words: Ssa) -> Ssa {
        let arena = self.pointer::<Arena>(&*self.parts.arena);
        let build = self.either(build as *const c_void, crew::build as *const c_void);
        let v = self.answer(build, &[shape, words, arena]);
        self.require(v);
        v
    }

    /// The function for this thread or the one for others.
    fn either(&self, own: *const c_void, others: *const c_void) -> *const c_void {
        if self.plan.crew { others } else { own }
    }

    /// The addresses of a shape and of the words for it.
    fn keep(&mut self, make: Make, items: Vec<Sort>, words: &[Ssa]) -> (Ssa, Ssa) {
        self.plan.apart &= match &make {
            Make::Native(Native::Concat | Native::Take | Native::Arange) => true,
            Make::Native(native) => native.reads(),
            // The counts of its parts are for one thread.
            Make::Function(..) => false,
            _ => true,
        };
        let shape = Box::new(Shape { make, items });
        let at = self.pointer::<Shape>(&*shape);
        self.parts._shapes.push(shape);
        (at, self.spill(words))
    }

    /// What `keep` gives for code that makes a record, list or tuple.
    fn shape(&mut self, code: &Code) -> Option<Option<(Ssa, Ssa)>> {
        let (make, items) = match code {
            Code::Record(names, items) => (Make::Record(names.clone()), items),
            Code::List(items) => (Make::List, items),
            Code::Tuple(items) => (Make::Tuple, items),
            Code::Append(_, items, _) => (Make::More, items),
            Code::Native(native, items, _)
                if !matches!(native, Native::Count | Native::Float(_)) =>
            {
                (Make::Native(*native), items)
            }
            _ => return Some(None),
        };
        let mut sorts = vec![];
        let mut words = vec![];
        let list = match code {
            Code::Append(list, ..) => Some(&**list),
            _ => None,
        };
        for item in list.into_iter().chain(items) {
            let mut from = self.item(item)?;
            if from == Sort::Exact
                && let Make::Native(native) = &make
                && native.reads()
            {
                // Nobody drops what such a function gets, so the arena owns it.
                from = Sort::Boxed;
            }
            sorts.push(from);
            words.push(self.value(item, from)?);
        }
        Some(Some(self.keep(make, sorts, &words)))
    }

    /// Put words next to one another in memory.
    fn spill(&mut self, words: &[Ssa]) -> Ssa {
        let size = 8 * words.len().max(1) as u32;
        let room = StackSlotData::new(StackSlotKind::ExplicitSlot, size, 3);
        let room = self.b.create_sized_stack_slot(room);
        for (i, v) in words.iter().enumerate() {
            self.b.ins().stack_store(types::I64, *v, room, 8 * i as i32);
        }
        self.b.ins().stack_addr(types::I64, room, 0)
    }

    /// Drop what the function made if that is much, except for `values`.
    fn sweep(&mut self, sorts: &[Sort], values: &mut [Ssa]) {
        if !self.plan.builds {
            return;
        }
        let len = self.cell(std::ptr::from_ref(&self.parts.arena.len));
        let mark = self.b.use_var(self.mark);
        let made = self.b.ins().isub(len, mark);
        let items = self.cell(std::ptr::from_ref(&self.parts.arena.items));
        let made = self.b.ins().iadd(made, items);
        let much = (self.b.ins()).icmp_imm_u(IntCC::UnsignedGreaterThan, made, MUCH);
        let (drop, next) = (self.b.create_block(), self.b.create_block());
        self.b.set_cold_block(drop);
        let held: Vec<_> = (0..values.len()).filter(|&i| sorts[i].held()).collect();
        for _ in &held {
            self.b.append_block_param(next, types::I64);
        }
        let kept: Vec<_> = held.iter().map(|&i| BlockArg::Value(values[i])).collect();
        self.b.ins().brif(much, drop, &[], next, &kept);
        self.b.switch_to_block(drop);
        let words: Vec<_> = held.iter().map(|&i| values[i]).collect();
        let words = self.spill(&words);
        let arena = self.pointer::<Arena>(&*self.parts.arena);
        let count = self.constant(held.len() as i64);
        let compact = self.either(compact as *const c_void, crew::compact as *const c_void);
        self.answer(compact, &[arena, mark, words, count]);
        let moved: Vec<_> = (0..held.len())
            .map(|i| BlockArg::Value(self.load(words, 8 * i as i32)))
            .collect();
        self.b.ins().jump(next, &moved);
        self.b.switch_to_block(next);
        for (n, i) in held.into_iter().enumerate() {
            values[i] = self.b.block_params(next)[n];
        }
    }

    /// Start a list. Its address is good until it is closed.
    fn open(&mut self) -> Ssa {
        let arena = self.pointer::<Arena>(&*self.parts.arena);
        self.answer(open as *const c_void, &[arena])
    }

    /// Add a value to a list.
    fn append(&mut self, list: Ssa, v: Ssa, sort: Sort) {
        let ok = if sort == Sort::Integer {
            self.answer(append_integer as *const c_void, &[list, v])
        } else {
            let v = self.in_memory(v, sort);
            if self.plan.crew {
                let arena = self.pointer::<Arena>(&*self.parts.arena);
                self.answer(crew::append as *const c_void, &[list, v, arena])
            } else {
                self.answer(append as *const c_void, &[list, v])
            }
        };
        self.require(ok);
    }

    /// The loops and guards of a list expression, then its element.
    fn clauses(
        &mut self,
        (clauses, element): (&[Clause], &Code),
        (list, budget): (Ssa, Variable),
    ) -> Option<()> {
        let Some((clause, rest)) = clauses.split_first() else {
            if let Some((shape, words)) = self.shape(element)? {
                let ok = if self.plan.crew {
                    let arena = self.pointer::<Arena>(&*self.parts.arena);
                    let append = crew::append_made as *const c_void;
                    self.answer(append, &[list, shape, words, arena])
                } else {
                    self.answer(append_made as *const c_void, &[list, shape, words])
                };
                self.require(ok);
                return Some(());
            }
            let sort = self.item(element)?;
            let v = self.value(element, sort)?;
            self.append(list, v, sort);
            return Some(());
        };
        match clause {
            Clause::Guard(test, _) => {
                let (yes, no) = (self.b.create_block(), self.b.create_block());
                self.condition(&test.code, yes, no)?;
                self.b.switch_to_block(yes);
                self.clauses((rest, element), (list, budget))?;
                self.go(no);
                self.b.switch_to_block(no);
            }
            Clause::Each(at, source, _) => {
                let (source, count) = self.source(source)?;
                self.names.places.insert(*at, source.sort());
                let left = self.b.use_var(budget);
                let fits = (self.b.ins()).icmp(IntCC::UnsignedLessThanOrEqual, count, left);
                self.require(fits);
                let left = self.b.ins().isub(left, count);
                self.b.def_var(budget, left);
                self.each(*at, source, count, (rest, element), (list, budget))?;
            }
        }
        Some(())
    }

    /// The items that a loop goes through and how many there are.
    fn source(&mut self, source: &Code) -> Option<(Source, Ssa)> {
        if let Code::Native(Native::Arange, args, _) = source {
            return self.numbers(args);
        }
        let v = self.value(source, Sort::Shared)?;
        self.require_kind(v, LIST);
        let count = self.load(v, PAYLOAD + self.layout.values.len);
        let buffer = self.load(v, PAYLOAD + self.layout.values.buffer);
        let items = self.load(buffer, self.layout.values.elements);
        Some((Source::List(items), count))
    }

    /// A list of what a function answers for the items of another.
    fn map(&mut self, parts: &[Code; 2]) -> Option<Ssa> {
        // The calls that are left are known to one thread only.
        self.plan.apart = false;
        let (source, count) = self.source(&parts[1])?;
        let limit = std::ptr::from_ref(&self.parts.limits.mapped);
        let left = self.cell(limit);
        let enough = (self.b.ins()).icmp(IntCC::UnsignedLessThanOrEqual, count, left);
        self.require(enough);
        let left = self.b.ins().isub(left, count);
        let limit = self.pointer(limit);
        self.b.ins().store(TRUSTED(), left, limit, 0);
        let left = self.constant(super::super::super::neural::LIMIT as i64);
        let left = self.spill(&[left]);
        let list = self.open();
        self.choose(&parts[0], &[source.sort()], |e, i, around| {
            let f = &e.plan.functions[i];
            let (given, answer) = (f.parameters[0], f.answer);
            e.repeat(source, count, |e, item| {
                let item = e.turn(item, source.sort(), given);
                let args: Vec<_> = [item].into_iter().chain(around).collect();
                let v = e.invoke(i, &args);
                // There are no more numbers than calls.
                if answer.held() {
                    let ok = e.answer(fits as *const c_void, &[v, left]);
                    e.require(ok);
                }
                e.append(list, v, answer);
                Some(())
            })?;
            Some(e.constant(0))
        })?;
        let arena = self.pointer::<Arena>(&*self.parts.arena);
        let close = self.either(close as *const c_void, crew::close as *const c_void);
        Some(self.answer(close, &[arena]))
    }

    /// The numbers of a range and how many there are.
    fn numbers(&mut self, args: &[Code]) -> Option<(Source, Ssa)> {
        const MOST: i64 = 1 << 32;
        let mut parts = vec![];
        for arg in args {
            parts.push(self.value(arg, Sort::Integer)?);
        }
        let (first, end, step) = match parts[..] {
            [first, end, step] => (first, end, step),
            [end] => (self.constant(0), end, self.constant(1)),
            _ => return None,
        };
        // Leave huge numbers and wrong ranges to the evaluator.
        for n in [first, end, step] {
            let fits = self.b.ins().icmp_imm_u(IntCC::UnsignedLessThan, n, MOST);
            self.require(fits);
        }
        self.require(step);
        let fits = (self.b.ins()).icmp(IntCC::UnsignedGreaterThanOrEqual, end, first);
        self.require(fits);
        let all = self.b.ins().isub(end, first);
        let all = self.b.ins().iadd(all, step);
        let all = self.b.ins().iadd_imm_s(all, -1);
        let count = self.b.ins().udiv(all, step);
        let most = super::super::super::neural::LIMIT as i64;
        let fits = (self.b.ins()).icmp_imm_u(IntCC::UnsignedLessThanOrEqual, count, most);
        self.require(fits);
        Some((Source::Numbers(first, step), count))
    }

    /// Run the rest of a list expression for each item of one list.
    fn each(
        &mut self,
        at: usize,
        source: Source,
        count: Ssa,
        rest: (&[Clause], &Code),
        to: (Ssa, Variable),
    ) -> Option<()> {
        self.repeat(source, count, |e, item| {
            let place = e.place(at);
            e.b.def_var(place, item);
            e.clauses(rest, to)
        })
    }

    /// Run a step for each item of a loop.
    fn repeat(
        &mut self,
        source: Source,
        count: Ssa,
        step: impl FnOnce(&mut Self, Ssa) -> Option<()>,
    ) -> Option<()> {
        let mark = self.cell(std::ptr::from_ref(&self.parts.arena.len));
        let [i, item] = [(); 2].map(|()| self.b.declare_var(types::I64));
        let zero = self.constant(0);
        self.b.def_var(i, zero);
        let (Source::List(first) | Source::Numbers(first, _)) = source;
        self.b.def_var(item, first);
        let [next, body, done] = [(); 3].map(|()| self.b.create_block());
        self.go(next);
        self.b.switch_to_block(next);
        let n = self.b.use_var(i);
        let more = self.b.ins().icmp(IntCC::UnsignedLessThan, n, count);
        self.b.ins().brif(more, body, &[], done, &[]);
        self.b.switch_to_block(body);
        let v = self.b.use_var(item);
        step(self, v)?;
        self.trim(mark, None);
        let n = self.b.use_var(i);
        let n = self.b.ins().iadd_imm_u(n, 1);
        self.checkpoint(n);
        self.b.def_var(i, n);
        let v = self.b.use_var(item);
        let v = match source {
            Source::List(_) => self.b.ins().iadd_imm_u(v, i64::from(VALUE)),
            Source::Numbers(_, step) => self.b.ins().iadd(v, step),
        };
        self.b.def_var(item, v);
        self.go(next);
        self.b.switch_to_block(done);
        Some(())
    }

    /// Drop what a step of a loop made if that is much, except for the block
    /// definitions, which later steps may read, and the state of the loop.
    fn trim(&mut self, mark: Ssa, state: Option<Variable>) {
        if !self.plan.builds {
            return;
        }
        let len = self.cell(std::ptr::from_ref(&self.parts.arena.len));
        let made = self.b.ins().isub(len, mark);
        let items = self.cell(std::ptr::from_ref(&self.parts.arena.items));
        let made = self.b.ins().iadd(made, items);
        let much = (self.b.ins()).icmp_imm_u(IntCC::UnsignedGreaterThan, made, MUCH);
        let (drop, next) = (self.b.create_block(), self.b.create_block());
        self.b.set_cold_block(drop);
        self.b.ins().brif(much, drop, &[], next, &[]);
        self.b.switch_to_block(drop);
        let definitions = self.names.definitions.iter().copied();
        let held = |at: &usize| self.names.places.get(at).is_some_and(|sort| sort.held());
        let held: Vec<_> = definitions.filter(held).collect();
        let mut words = vec![];
        for &at in &held {
            let (Some(&place), Some(&made)) = (self.places.get(&at), self.made.get(&at)) else {
                words.push(self.constant(0));
                continue;
            };
            let (v, made, none) = (
                self.b.use_var(place),
                self.b.use_var(made),
                self.constant(0),
            );
            words.push(self.b.ins().select(made, v, none));
        }
        words.extend(state.map(|state| self.b.use_var(state)));
        let words = self.spill(&words);
        let arena = self.pointer::<Arena>(&*self.parts.arena);
        let count = self.constant((held.len() + usize::from(state.is_some())) as i64);
        let compact = self.either(compact as *const c_void, crew::compact as *const c_void);
        self.answer(compact, &[arena, mark, words, count]);
        if let Some(state) = state {
            let v = self.load(words, 8 * held.len() as i32);
            self.b.def_var(state, v);
        }
        for (i, at) in held.into_iter().enumerate() {
            if let Some(&place) = self.places.get(&at) {
                let v = self.load(words, 8 * i as i32);
                self.b.def_var(place, v);
            }
        }
        self.go(next);
        self.b.switch_to_block(next);
    }

    /// The code that ends the function.
    fn tail(&mut self, code: &Code) -> Option<()> {
        let sort = self.plan.functions[self.function].answer;
        match code {
            Code::If(parts, _) => {
                let (yes, no) = (self.b.create_block(), self.b.create_block());
                self.condition(&parts[0], yes, no)?;
                self.b.switch_to_block(yes);
                self.tail(&parts[1])?;
                self.b.switch_to_block(no);
                self.tail(&parts[2])?;
            }
            Code::Fresh(places, inner) => {
                self.names.fresh.extend(places);
                self.forget(places.iter().copied());
                self.tail(inner)?;
            }
            // The last step refuses a pattern, which would take a name here.
            Code::Inline(call) => {
                self.arguments(call)?;
                self.tail(&call.code)?;
            }
            Code::Call(callee, args, _)
                if self
                    .callee(callee, args)
                    .is_some_and(|i| i == self.function)
                    && self.repeats(callee, args)? =>
            {
                let mut values = self.passed(self.function, args)?;
                let sorts = self.plan.functions[self.function].parameters.clone();
                self.sweep(&sorts, &mut values);
                for (at, v) in values.into_iter().enumerate() {
                    let place = self.place(at);
                    self.b.def_var(place, v);
                }
                let jumps = self.b.use_var(self.jumps);
                let limit = self.cell(std::ptr::from_ref(&self.parts.limits.jumps));
                let fits = self.b.ins().icmp(IntCC::UnsignedLessThan, jumps, limit);
                self.require(fits);
                let jumps = self.b.ins().iadd_imm_u(jumps, 1);
                self.checkpoint(jumps);
                self.b.def_var(self.jumps, jumps);
                self.go(self.again);
            }
            _ => {
                let v = self.value(code, sort)?;
                let body = self.plan.functions[self.function].body();
                if body.is_some_and(|b| result(b).is_some()) && sort.held() {
                    self.require_kind(v, STRING);
                } else if sort.held() {
                    // A pattern takes the name of the function.
                    self.refuse_kind(v, PATTERN);
                }
                let mut v = [v];
                self.sweep(&[sort], &mut v);
                let yes = self.constant(1);
                self.b.ins().return_(&[yes, v[0]]);
            }
        }
        Some(())
    }

    /// Whether a call of the function itself can start it again in its place.
    /// What the functions made here have around them is lost then.
    fn repeats(&mut self, callee: &Callee, args: &[Code]) -> Option<bool> {
        let here = &self.plan.functions[self.function];
        let count = here.parameters.len();
        if matches!(here.home, Home::Made(_)) && !matches!(callee, Callee::Local(1, _)) {
            return Some(false);
        }
        for arg in args {
            let Sort::Function(target) = self.plan.passed(arg, &mut self.names)? else {
                continue;
            };
            let old = match arg {
                Code::Read(up, at) => *up > 0 || *at < count,
                Code::Demand(up, ..) => *up > 0,
                _ => false,
            };
            if !old && matches!(self.plan.targets[target].home, Home::Made(_)) {
                return Some(false);
            }
        }
        Some(true)
    }

    /// The word for what a function of the unit has around it.
    fn context(&mut self, callee: &Callee, i: usize) -> Option<Option<Ssa>> {
        let Home::Made(target) = self.plan.functions[i].home else {
            return Some(None);
        };
        Some(Some(match callee {
            Callee::Local(up, _) => self.close(*up, target)?,
            Callee::Value(code) => self.value(code, Sort::Function(target))?,
            _ => return None,
        }))
    }

    /// Put what a function reads around it where the function finds it.
    fn close(&mut self, up: usize, target: usize) -> Option<Ssa> {
        if up == 1 && self.plan.functions[self.function].home == Home::Made(target) {
            return self.around;
        }
        let Target {
            captures, sorts, ..
        } = self.plan.targets[target].clone();
        let mut words = vec![];
        for (capture, sort) in captures.names.iter().zip(sorts) {
            words.push(self.argument(&capture.code(up), sort)?);
        }
        Some(self.spill(&words))
    }

    /// The arguments of a call, as the function takes them.
    fn passed(&mut self, function: usize, args: &[Code]) -> Option<Vec<Ssa>> {
        let sorts = self.plan.functions[function].parameters.clone();
        let mut values = vec![];
        for (arg, sort) in args.iter().zip(sorts) {
            values.push(self.argument(arg, sort)?);
        }
        Some(values)
    }

    fn argument(&mut self, code: &Code, sort: Sort) -> Option<Ssa> {
        let v = self.value(code, sort)?;
        if sort.held() && !matches!(code, Code::Read(..) | Code::Constant(_)) {
            // Only the evaluator passes unknowns to a function.
            self.refuse_kind(v, RESIDUAL);
        }
        Some(v)
    }

    /// Put the arguments of an inlined call where its code reads them.
    fn arguments(&mut self, call: &Inline) -> Option<()> {
        for (arg, place) in call.args.iter().zip(&call.places) {
            if let Some(at) = place {
                let sort = self.plan.passed(arg, &mut self.names)?;
                let v = self.argument(arg, sort)?;
                self.names.places.insert(*at, sort);
                let place = self.place(*at);
                self.b.def_var(place, v);
            }
        }
        Some(())
    }

    /// The value of code, held as `sort`. `None` gives up the whole unit.
    fn value(&mut self, code: &Code, sort: Sort) -> Option<Ssa> {
        *self.budget = self.budget.checked_sub(1)?;
        Some(match code {
            Code::Constant(v) => match (v, sort) {
                (Value::Integer(n), Sort::Integer) => self.constant(*n),
                (Value::Bool(b), Sort::Boolean) => self.constant((*b).into()),
                (Value::Float(x), Sort::Float(p)) if x.precision() == p => {
                    self.constant(x.value().to_bits() as i64)
                }
                (v, Sort::Exact) if packed(v) != Packed::NONE => self.constant(packed(v).0 as i64),
                (v, Sort::Shared | Sort::Boxed) if Sort::of(v).is_some() => self.kept(v.clone()),
                (Value::Function(..), Sort::Function(_)) => self.constant(0),
                _ => self.never(),
            },
            Code::Closure(up, _) => match sort {
                Sort::Function(i) if matches!(self.plan.targets[i].home, Home::Made(_)) => {
                    self.close(*up, i)?
                }
                Sort::Function(_) => self.constant(0),
                _ => {
                    let from = self.sort(code)?;
                    if !matches!(from, Sort::Function(_)) {
                        return None;
                    }
                    let v = self.value(code, from)?;
                    self.turn(v, from, sort)
                }
            },
            Code::Read(up, at) if *up > 0 || !self.names.places.contains_key(at) => {
                self.given(*up, *at, sort)?
            }
            Code::Demand(up, at, _)
                if *up > 0
                    || self.plan.functions[self.function].routine.is_none()
                        && !self.names.fresh.contains(at) =>
            {
                self.given(*up, *at, sort)?
            }
            Code::Read(_, at) => {
                let from = *self.names.places.get(at)?;
                let place = self.place(*at);
                let v = self.b.use_var(place);
                self.turn(v, from, sort)
            }
            Code::Demand(0, at, definition) => {
                let from = self.sort(code)?;
                if matches!(from, Sort::Function(_)) {
                    // What it has around it can move, so nothing keeps it.
                    let v = self.value(&definition.code.code, from)?;
                    return Some(self.turn(v, from, sort));
                }
                let (place, made) = (self.place(*at), self.made(*at));
                let (first, next) = (self.b.create_block(), self.b.create_block());
                let known = self.b.use_var(made);
                self.b.ins().brif(known, next, &[], first, &[]);
                self.b.switch_to_block(first);
                let v = self.value(&definition.code.code, from)?;
                self.b.def_var(place, v);
                let yes = self.constant(1);
                self.b.def_var(made, yes);
                self.go(next);
                self.b.switch_to_block(next);
                let v = self.b.use_var(place);
                self.turn(v, from, sort)
            }
            Code::If(parts, _) => {
                let (yes, no) = (self.b.create_block(), self.b.create_block());
                let done = self.b.create_block();
                self.b.append_block_param(done, types::I64);
                self.condition(&parts[0], yes, no)?;
                for (block, part) in [(yes, &parts[1]), (no, &parts[2])] {
                    self.b.switch_to_block(block);
                    let v = self.value(part, sort)?;
                    self.b.ins().jump(done, &[BlockArg::Value(v)]);
                }
                self.b.switch_to_block(done);
                self.b.block_params(done)[0]
            }
            Code::Fresh(places, inner) => {
                self.names.fresh.extend(places);
                self.forget(places.iter().copied());
                self.value(inner, sort)?
            }
            Code::Native(Native::Float(p), args, _) => {
                let v = self.converted(&args[0], *p)?;
                self.turn(v, Sort::Float(*p), sort)
            }
            Code::Native(Native::Count | Native::Floor, ..) => {
                let v = self.integer(code)?;
                self.turn(v, Sort::Integer, sort)
            }
            Code::Record(..)
            | Code::List(_)
            | Code::Tuple(_)
            | Code::Append(..)
            | Code::Native(..) => {
                let (shape, words) = self.shape(code)??;
                let v = self.built(shape, words);
                self.turn(v, Sort::Boxed, sort)
            }
            Code::Collect(clauses, element) => {
                let list = self.open();
                let budget = self.b.declare_var(types::I64);
                let left = self.constant(super::super::super::LIST_LIMIT as i64);
                self.b.def_var(budget, left);
                self.clauses((clauses, &element.code), (list, budget))?;
                let arena = self.pointer::<Arena>(&*self.parts.arena);
                let close = self.either(close as *const c_void, crew::close as *const c_void);
                let v = self.answer(close, &[arena]);
                self.turn(v, Sort::Boxed, sort)
            }
            Code::Map(parts, ..) => {
                let v = self.map(parts)?;
                self.turn(v, Sort::Boxed, sort)
            }
            Code::Nested(inner, ..) => self.value(inner, sort)?,
            Code::Inline(call) => {
                self.arguments(call)?;
                let v = self.value(&call.code, sort)?;
                if sort.held() {
                    self.refuse_kind(v, PATTERN);
                }
                v
            }
            Code::Call(Callee::Value(callee), args, _)
                if !matches!(
                    self.plan.passed(callee, &mut self.names)?,
                    Sort::Function(_)
                ) =>
            {
                let mut given = vec![];
                for arg in args {
                    let sort = self.plan.passed(arg, &mut self.names)?;
                    given.push((sort, self.argument(arg, sort)?));
                }
                let sorts: Vec<_> = given.iter().map(|(sort, _)| *sort).collect();
                self.choose(callee, &sorts, |e, i, around| {
                    let to = e.plan.functions[i].parameters.clone();
                    let words = given.iter().zip(to);
                    let mut words: Vec<_> =
                        words.map(|(&(from, v), to)| e.turn(v, from, to)).collect();
                    words.extend(around);
                    let v = e.invoke(i, &words);
                    Some(e.turn(v, e.plan.functions[i].answer, sort))
                })?
            }
            Code::Call(callee, args, _) => {
                let i = self.callee(callee, args)?;
                self.plan.functions[i].called = true;
                let mut args = self.passed(i, args)?;
                args.extend(self.context(callee, i)?);
                let v = self.invoke(i, &args);
                self.turn(v, self.plan.functions[i].answer, sort)
            }
            Code::Iterate(callee, parts, _) => {
                let from = self.item(&parts[0])?;
                let first = self.argument(&parts[0], from)?;
                let steps = self.value(&parts[1], Sort::Integer)?;
                let all = |e: &mut Self, i: usize, around| {
                    let to = e.plan.functions[i].parameters[0];
                    let first = e.turn(first, from, to);
                    let v = e.iterate(i, first, steps, around);
                    Some(e.turn(v, to, sort))
                };
                if let Callee::Value(code) = callee {
                    return self.choose(code, &[from, Sort::Integer], all);
                }
                let i = self.callee(callee, &[])?;
                let around = self.context(callee, i)?;
                all(self, i, around)?
            }
            Code::Member(..) | Code::Index(..) | Code::Global(_) => {
                let v = self.shared(code)?;
                self.turn(v, Sort::Shared, sort)
            }
            Code::Arithmetic(..) | Code::Negative(..) | Code::Positive(..) => {
                match self.sort(code)? {
                    Sort::Float(p) => {
                        let v = self.floats(code, p)?;
                        self.turn(v, Sort::Float(p), sort)
                    }
                    Sort::Exact => {
                        let v = self.exact(code)?;
                        self.turn(v, Sort::Exact, sort)
                    }
                    _ => {
                        let v = self.integer(code)?;
                        self.turn(v, Sort::Integer, sort)
                    }
                }
            }
            Code::Floor(..) => {
                let v = self.integer(code)?;
                self.turn(v, Sort::Integer, sort)
            }
            Code::Not(..)
            | Code::Gate(..)
            | Code::Equal(..)
            | Code::Order(..)
            | Code::Within(..) => {
                let (yes, no) = (self.b.create_block(), self.b.create_block());
                let done = self.b.create_block();
                self.b.append_block_param(done, types::I64);
                self.condition(code, yes, no)?;
                for (block, answer) in [(yes, 1), (no, 0)] {
                    self.b.switch_to_block(block);
                    let v = self.constant(answer);
                    self.b.ins().jump(done, &[BlockArg::Value(v)]);
                }
                self.b.switch_to_block(done);
                let v = self.b.block_params(done)[0];
                self.turn(v, Sort::Boolean, sort)
            }
            _ => return None,
        })
    }

    /// Call another function of the unit.
    fn invoke(&mut self, i: usize, args: &[Ssa]) -> Ssa {
        let f = self.cell(std::ptr::from_ref(&self.parts.functions[i]));
        let mut signature = self.b.func.signature.clone();
        signature.params = vec![AbiParam::new(types::I64); args.len()];
        let signature = self.b.import_signature(signature);
        let call = self.b.ins().call_indirect(signature, f, args);
        let (ok, v) = (self.b.inst_results(call)[0], self.b.inst_results(call)[1]);
        self.require(ok);
        v
    }

    /// Run a function on a state and the number of the step, again and again.
    fn iterate(&mut self, function: usize, first: Ssa, steps: Ssa, around: Option<Ssa>) -> Ssa {
        self.plan.functions[function].called = true;
        let f = &self.plan.functions[function];
        let (sorts, answer) = (f.parameters.clone(), f.answer);
        // The evaluator reports too many steps, and a number below zero.
        let limit = self.cell(std::ptr::from_ref(&self.parts.limits.jumps));
        let fits = (self.b.ins()).icmp(IntCC::UnsignedLessThanOrEqual, steps, limit);
        self.require(fits);
        let mark = self.cell(std::ptr::from_ref(&self.parts.arena.len));
        let [i, state] = [(); 2].map(|()| self.b.declare_var(types::I64));
        let zero = self.constant(0);
        self.b.def_var(i, zero);
        self.b.def_var(state, first);
        let [next, body, done] = [(); 3].map(|()| self.b.create_block());
        self.go(next);
        self.b.switch_to_block(next);
        let n = self.b.use_var(i);
        let more = self.b.ins().icmp(IntCC::UnsignedLessThan, n, steps);
        self.b.ins().brif(more, body, &[], done, &[]);
        self.b.switch_to_block(body);
        let v = self.b.use_var(state);
        let step = self.turn(n, Sort::Integer, sorts[1]);
        let args: Vec<_> = [v, step].into_iter().chain(around).collect();
        let v = self.invoke(function, &args);
        let v = self.turn(v, answer, sorts[0]);
        self.b.def_var(state, v);
        self.trim(mark, sorts[0].held().then_some(state));
        let n = self.b.ins().iadd_imm_u(n, 1);
        self.checkpoint(n);
        self.b.def_var(i, n);
        self.go(next);
        self.b.switch_to_block(done);
        self.b.use_var(state)
    }

    /// The function of the unit that a call reaches.
    fn callee(&mut self, callee: &Callee, args: &[Code]) -> Option<usize> {
        let routine = self.plan.reached(callee, &mut self.names)?;
        let mut sorts = vec![];
        if self.plan.higher {
            for arg in args {
                sorts.push(self.plan.passed(arg, &mut self.names)?);
            }
        }
        self.plan.known.get(&key(routine, &sorts)).copied()
    }

    /// A value from a frame around the function.
    fn given(&mut self, up: usize, at: usize, sort: Sort) -> Option<Ssa> {
        if let Some((i, from)) = self.plan.captured(self.function, up, at) {
            let v = self.load(self.around?, 8 * i as i32);
            return Some(self.turn(v, from, sort));
        }
        let i = self.plan.seen(self.function, up, at)?;
        self.seen(i, sort)
    }

    fn seen(&mut self, i: usize, sort: Sort) -> Option<Ssa> {
        let from = self.plan.outside[i].sort;
        let v = self.cell(std::ptr::from_ref(self.parts.seen.get(i)?));
        if from.held() {
            self.require(v);
        }
        Some(self.turn(v, from, sort))
    }

    /// Arithmetic on floats of precision `p`, as bits.
    fn floats(&mut self, code: &Code, p: Precision) -> Option<Ssa> {
        Some(match code {
            Code::Arithmetic(op, parts, _) => {
                let a = self.operand_of(&parts[0], p)?;
                let b = self.operand_of(&parts[1], p)?;
                let a = self.number(a);
                let b = self.number(b);
                // Rounding an FP32 result through binary64 gives the FP32
                // result. Division by zero gives no finite number.
                let n = match op {
                    Math::Add => self.b.ins().fadd(a, b),
                    Math::Subtract => self.b.ins().fsub(a, b),
                    Math::Multiply => self.b.ins().fmul(a, b),
                    Math::Divide => self.b.ins().fdiv(a, b),
                };
                self.finite(n, p)
            }
            Code::Negative(inner, _) => {
                let v = self.operand_of(inner, p)?;
                let v = self.number(v);
                let n = self.b.ins().fneg(v);
                self.bits(n)
            }
            Code::Positive(inner, _) => self.operand_of(inner, p)?,
            _ => return None,
        })
    }

    /// An operand of float arithmetic. A number that is no float is converted.
    fn operand_of(&mut self, code: &Code, p: Precision) -> Option<Ssa> {
        if let Some(x) = literal(code, p) {
            return Some(self.constant(x.to_bits() as i64));
        }
        Some(match self.sort(code)? {
            Sort::Float(q) if p == q => self.value(code, Sort::Float(p))?,
            Sort::Integer => {
                let v = self.value(code, Sort::Integer)?;
                self.whole(v, p)
            }
            s if s.held() => {
                let v = self.value(code, s)?;
                self.unbox(v, p, false)
            }
            Sort::Exact => self.never(),
            _ => return None,
        })
    }

    /// `Float32(x)` or `Float64(x)`.
    fn converted(&mut self, code: &Code, p: Precision) -> Option<Ssa> {
        if let Some(x) = literal(code, p) {
            return Some(self.constant(x.to_bits() as i64));
        }
        Some(match self.sort(code)? {
            Sort::Float(q) => {
                let v = self.value(code, Sort::Float(q))?;
                let n = self.number(v);
                self.finite(n, p)
            }
            Sort::Integer => {
                let v = self.value(code, Sort::Integer)?;
                self.whole(v, p)
            }
            s if s.held() => {
                let v = self.value(code, s)?;
                self.unbox(v, p, true)
            }
            Sort::Exact => self.never(),
            _ => return None,
        })
    }

    fn number(&mut self, bits: Ssa) -> Ssa {
        self.b.ins().bitcast(types::F64, MemFlagsData::new(), bits)
    }

    fn bits(&mut self, number: Ssa) -> Ssa {
        self.b
            .ins()
            .bitcast(types::I64, MemFlagsData::new(), number)
    }

    /// Round to the precision, and leave overflow to the evaluator.
    fn finite(&mut self, mut n: Ssa, p: Precision) -> Ssa {
        if p == Precision::Float32 {
            let short = self.b.ins().fdemote(types::F32, n);
            n = self.b.ins().fpromote(types::F64, short);
        }
        let size = self.b.ins().fabs(n);
        let most = self.b.ins().f64const(f64::MAX);
        let fits = self.b.ins().fcmp(FloatCC::LessThanOrEqual, size, most);
        self.require(fits);
        self.bits(n)
    }

    /// An integer as a float. Those that binary64 cannot hold are left to the
    /// evaluator, so that no number is rounded twice.
    fn whole(&mut self, v: Ssa, p: Precision) -> Ssa {
        let most = 1_i64 << 53;
        let shifted = self.b.ins().iadd_imm_s(v, most);
        let fits = (self.b.ins()).icmp_imm_u(IntCC::UnsignedLessThanOrEqual, shifted, 2 * most);
        self.require(fits);
        let n = self.b.ins().fcvt_from_sint(types::F64, v);
        self.finite(n, p)
    }

    /// The float of a value. With `any`, an integer or a float of the other
    /// precision is converted.
    fn unbox(&mut self, v: Ssa, p: Precision, any: bool) -> Ssa {
        let kind = self.b.ins().uload8(types::I64, TRUSTED(), v, 0);
        let float = self.is(kind, i64::from(float_kind()));
        let done = self.b.create_block();
        self.b.append_block_param(done, types::I64);
        let (yes, no) = (self.b.create_block(), self.b.create_block());
        self.b.ins().brif(float, yes, &[], no, &[]);
        self.b.switch_to_block(yes);
        let precision = self.b.ins().uload8(types::I64, TRUSTED(), v, PAYLOAD);
        let same = self.is(precision, p as i64);
        let bits = self.load(v, 2 * PAYLOAD);
        if any {
            let n = self.number(bits);
            let bits = self.finite(n, p);
            self.b.ins().jump(done, &[BlockArg::Value(bits)]);
        } else {
            self.require(same);
            self.b.ins().jump(done, &[BlockArg::Value(bits)]);
        }
        self.b.switch_to_block(no);
        if any {
            let integer = self.is(kind, INTEGER);
            self.require(integer);
            let n = self.load(v, PAYLOAD);
            let bits = self.whole(n, p);
            self.b.ins().jump(done, &[BlockArg::Value(bits)]);
        } else {
            self.b.ins().jump(self.miss, &[]);
        }
        self.b.switch_to_block(done);
        self.b.block_params(done)[0]
    }

    fn integer(&mut self, code: &Code) -> Option<Ssa> {
        Some(match code {
            Code::Arithmetic(op, parts, _) => {
                let a = self.value(&parts[0], Sort::Integer)?;
                let b = self.value(&parts[1], Sort::Integer)?;
                self.compute(*op, a, b)?
            }
            Code::Negative(inner, _) => {
                let v = self.value(inner, Sort::Integer)?;
                let zero = self.constant(0);
                self.compute(Math::Subtract, zero, v)?
            }
            Code::Positive(inner, _) => self.value(inner, Sort::Integer)?,
            Code::Floor(..) | Code::Native(Native::Floor, ..) => {
                let parts = floored(code)?;
                let (a, b) = (self.sort(&parts[0])?, self.sort(&parts[1])?);
                if self.plan.numbers(a, b)? == Sort::Exact {
                    let a = self.value(&parts[0], Sort::Exact)?;
                    let b = self.value(&parts[1], Sort::Exact)?;
                    let n = self.answer(divide_exact as *const c_void, &[a, b]);
                    let n = self.fraction(n);
                    return Some(self.answer(floor_exact as *const c_void, &[n]));
                }
                let a = self.value(&parts[0], Sort::Integer)?;
                let b = self.value(&parts[1], Sort::Integer)?;
                // Leave zero, and -1 with its overflow, to the evaluator.
                let next = self.b.ins().iadd_imm_s(b, 1);
                let fits = self.b.ins().icmp_imm_u(IntCC::UnsignedGreaterThan, next, 1);
                self.require(fits);
                let n = self.b.ins().sdiv(a, b);
                let whole = self.b.ins().imul(n, b);
                let rest = self.b.ins().isub(a, whole);
                // Division drops the fraction, which rounds up below zero.
                let signs = self.b.ins().bxor(rest, b);
                let apart = self.b.ins().icmp_imm_s(IntCC::SignedLessThan, signs, 0);
                let uneven = self.b.ins().icmp_imm_s(IntCC::NotEqual, rest, 0);
                let below = self.b.ins().band(apart, uneven);
                let below = self.b.ins().uextend(types::I64, below);
                self.b.ins().isub(n, below)
            }
            Code::Native(Native::Count, args, _) => {
                let list = self.value(&args[0], Sort::Shared)?;
                self.require_kind(list, LIST);
                self.load(list, PAYLOAD + self.layout.values.len)
            }
            _ => return None,
        })
    }

    fn compute(&mut self, op: Math, a: Ssa, b: Ssa) -> Option<Ssa> {
        let (n, over) = match op {
            Math::Add => self.b.ins().sadd_overflow(a, b),
            Math::Subtract => self.b.ins().ssub_overflow(a, b),
            Math::Multiply => self.b.ins().smul_overflow(a, b),
            Math::Divide => return None,
        };
        let next = self.b.create_block();
        self.b.ins().brif(over, self.miss, &[], next, &[]);
        self.b.switch_to_block(next);
        Some(n)
    }

    /// The address of a part of a value.
    fn shared(&mut self, code: &Code) -> Option<Ssa> {
        Some(match code {
            Code::Global(i) => {
                let at = self.parts.globals.iter().position(|g| g == i)?;
                self.cell(std::ptr::from_ref(&self.parts.found[at]))
            }
            Code::Member(base, name, hint, _) => {
                let base = self.value(base, Sort::Shared)?;
                self.require_kind(base, RECORD);
                let done = self.b.create_block();
                self.b.append_block_param(done, types::I64);
                let size = i64::from(VALUE);
                // The names that records had here, and the place of the field.
                let near = if let Some((names, at)) = hint.known() {
                    let expected = self.constant(address(&names) as i64);
                    self.parts._names.push(names);
                    let at = self.constant(at as i64 * size);
                    Some((expected, at))
                } else if self.plan.crew {
                    None
                } else {
                    // Not known yet, so that the first record has to say.
                    let (names, at) = hint.cells();
                    let (names, at) = (self.pointer(names), self.pointer(at));
                    let (expected, at) = (self.load(names, 0), self.load(at, 0));
                    Some((expected, self.b.ins().imul_imm_u(at, size)))
                };
                if let Some((expected, at)) = near {
                    let body = self.load(base, PAYLOAD);
                    let found = self.load(body, self.layout.values.names);
                    let same = self.b.ins().icmp(IntCC::Equal, found, expected);
                    let (near, far) = (self.b.create_block(), self.b.create_block());
                    self.b.set_cold_block(far);
                    self.b.ins().brif(same, near, &[], far, &[]);
                    self.b.switch_to_block(near);
                    let fields = self.load(body, self.layout.values.fields);
                    let v = self.b.ins().iadd(fields, at);
                    self.b.ins().jump(done, &[BlockArg::Value(v)]);
                    self.b.switch_to_block(far);
                }
                let kept = Box::new(Value::String(name.as_str().into()));
                let name = self.pointer::<Value>(&*kept);
                self.parts._constants.push(kept);
                let v = if self.plan.crew || hint.known().is_some() {
                    self.answer(find as *const c_void, &[name, base])
                } else {
                    let near = self.pointer::<Near>(&**hint);
                    self.parts._hints.push(hint.clone());
                    self.answer(look as *const c_void, &[name, base, near])
                };
                self.require(v);
                self.b.ins().jump(done, &[BlockArg::Value(v)]);
                self.b.switch_to_block(done);
                self.b.block_params(done)[0]
            }
            Code::Index(parts, _) => {
                let base = self.value(&parts[0], Sort::Shared)?;
                let i = self.value(&parts[1], Sort::Integer)?;
                let kind = self.b.ins().uload8(types::I64, TRUSTED(), base, 0);
                // A list or a tuple.
                let kind = self.b.ins().iadd_imm_s(kind, -LIST);
                let most = TUPLE - LIST;
                let ok = self
                    .b
                    .ins()
                    .icmp_imm_u(IntCC::UnsignedLessThanOrEqual, kind, most);
                self.require(ok);
                let len = self.load(base, PAYLOAD + self.layout.values.len);
                let ok = self.b.ins().icmp(IntCC::UnsignedLessThan, i, len);
                self.require(ok);
                let buffer = self.load(base, PAYLOAD + self.layout.values.buffer);
                let items = self.load(buffer, self.layout.values.elements);
                let at = self.b.ins().imul_imm_u(i, i64::from(VALUE));
                self.b.ins().iadd(items, at)
            }
            _ => return None,
        })
    }

    fn condition(&mut self, code: &Code, yes: Block, no: Block) -> Option<()> {
        *self.budget = self.budget.checked_sub(1)?;
        match code {
            Code::Constant(Value::Bool(b)) => self.go(if *b { yes } else { no }),
            Code::Not(inner, _) => self.condition(inner, no, yes)?,
            Code::Gate(decided, parts, _) => {
                let next = self.b.create_block();
                let (first_yes, first_no) = if *decided { (yes, next) } else { (next, no) };
                self.condition(&parts[0], first_yes, first_no)?;
                self.b.switch_to_block(next);
                self.condition(&parts[1], yes, no)?;
            }
            Code::If(parts, _) => {
                let (then, other) = (self.b.create_block(), self.b.create_block());
                self.condition(&parts[0], then, other)?;
                self.b.switch_to_block(then);
                self.condition(&parts[1], yes, no)?;
                self.b.switch_to_block(other);
                self.condition(&parts[2], yes, no)?;
            }
            Code::Fresh(places, inner) => {
                self.names.fresh.extend(places);
                self.forget(places.iter().copied());
                self.condition(inner, yes, no)?;
            }
            Code::Inline(call) => {
                self.arguments(call)?;
                self.condition(&call.code, yes, no)?;
            }
            Code::Order(than, parts, _)
                if let Some(Some(p)) = floating(self.sort(&parts[0])?, self.sort(&parts[1])?) =>
            {
                let a = self.operand_of(&parts[0], p)?;
                let b = self.operand_of(&parts[1], p)?;
                let (a, b) = (self.number(a), self.number(b));
                let than = match than {
                    Than::Less => FloatCC::LessThan,
                    Than::AtMost => FloatCC::LessThanOrEqual,
                    Than::More => FloatCC::GreaterThan,
                    Than::AtLeast => FloatCC::GreaterThanOrEqual,
                };
                let ok = self.b.ins().fcmp(than, a, b);
                self.b.ins().brif(ok, yes, &[], no, &[]);
            }
            Code::Order(than, parts, _) => {
                let (a, b) = (self.sort(&parts[0])?, self.sort(&parts[1])?);
                let sort = self.plan.numbers(a, b)?;
                let mut a = self.value(&parts[0], sort)?;
                let mut b = self.value(&parts[1], sort)?;
                if sort == Sort::Exact {
                    a = self.answer(compare_exact as *const c_void, &[a, b]);
                    b = self.constant(0);
                }
                let than = match than {
                    Than::Less => IntCC::SignedLessThan,
                    Than::AtMost => IntCC::SignedLessThanOrEqual,
                    Than::More => IntCC::SignedGreaterThan,
                    Than::AtLeast => IntCC::SignedGreaterThanOrEqual,
                };
                let ok = self.b.ins().icmp(than, a, b);
                self.b.ins().brif(ok, yes, &[], no, &[]);
            }
            Code::Equal(expected, parts, _) => {
                let (yes, no) = if *expected { (yes, no) } else { (no, yes) };
                self.equality(&parts[0], &parts[1], yes, no)?;
            }
            Code::Within(parts, _) => {
                let item = self.boxed(&parts[0])?;
                let list = self.value(&parts[1], Sort::Shared)?;
                let answer = self.answer(within as *const c_void, &[item, list]);
                self.decide(answer, yes, no);
            }
            _ => {
                let v = self.value(code, Sort::Boolean)?;
                self.b.ins().brif(v, yes, &[], no, &[]);
            }
        }
        Some(())
    }

    fn decide(&mut self, answer: Ssa, yes: Block, no: Block) {
        self.require(answer);
        let holds = self.is(answer, YES);
        self.b.ins().brif(holds, yes, &[], no, &[]);
    }

    /// The address of a value, which can be a number that nothing owns.
    fn boxed(&mut self, code: &Code) -> Option<Ssa> {
        let sort = self.item(code)?;
        let v = self.value(code, sort)?;
        Some(self.in_memory(v, sort))
    }

    fn in_memory(&mut self, v: Ssa, sort: Sort) -> Ssa {
        if matches!(sort, Sort::Float(_) | Sort::Exact) {
            return self.make(Make::Item, vec![sort], &[v]);
        }
        if !matches!(sort, Sort::Integer | Sort::Boolean) {
            return v;
        }
        let room = StackSlotData::new(StackSlotKind::ExplicitSlot, VALUE as u32, 3);
        let room = self.b.create_sized_stack_slot(room);
        let at = self.b.ins().stack_addr(types::I64, room, 0);
        let first = if sort == Sort::Boolean {
            // The answer is the byte after the kind.
            let answer = self.b.ins().ishl_imm_u(v, 8);
            self.b.ins().bor_imm_u(answer, BOOL)
        } else {
            self.constant(INTEGER)
        };
        self.b.ins().store(TRUSTED(), first, at, 0);
        self.b.ins().store(TRUSTED(), v, at, PAYLOAD);
        at
    }

    fn equality(&mut self, a: &Code, b: &Code, yes: Block, no: Block) -> Option<()> {
        let (p, q) = (self.item(a)?, self.item(b)?);
        let (x, y) = (self.value(a, p)?, self.value(b, q)?);
        // Equal floats can differ in their bits, so they are compared as values.
        if p == q && matches!(p, Sort::Integer | Sort::Boolean) {
            let same = self.b.ins().icmp(IntCC::Equal, x, y);
            self.b.ins().brif(same, yes, &[], no, &[]);
            return Some(());
        }
        let number = |s: Sort| matches!(s, Sort::Integer | Sort::Exact);
        if number(p) && number(q) {
            let (x, y) = (self.turn(x, p, Sort::Exact), self.turn(y, q, Sort::Exact));
            let order = self.answer(compare_exact as *const c_void, &[x, y]);
            self.b.ins().brif(order, no, &[], yes, &[]);
            return Some(());
        }
        if let (Sort::Exact, held, n, v) | (held, Sort::Exact, v, n) = (p, q, x, y)
            && held.held()
        {
            let answer = self.answer(equal_exact as *const c_void, &[v, n]);
            self.decide(answer, yes, no);
            return Some(());
        }
        if let (Sort::Integer, held, n, v) | (held, Sort::Integer, v, n) = (p, q, x, y)
            && held.held()
        {
            // Most often the other one is a number too.
            let kind = self.b.ins().uload8(types::I64, TRUSTED(), v, 0);
            let number = self.is(kind, INTEGER);
            let (near, far) = (self.b.create_block(), self.b.create_block());
            self.b.ins().brif(number, near, &[], far, &[]);
            self.b.switch_to_block(near);
            let m = self.load(v, PAYLOAD);
            let same = self.b.ins().icmp(IntCC::Equal, m, n);
            self.b.ins().brif(same, yes, &[], no, &[]);
            self.b.switch_to_block(far);
        }
        let (x, y) = (self.in_memory(x, p), self.in_memory(y, q));
        let text = |code: &Code| matches!(code, Code::Constant(Value::String(t)) if !t.is_empty());
        if p.held() && q.held() && (text(a) || text(b)) {
            // Equal constants share their characters, so most texts that are
            // the same have one address, and most others another length.
            for v in [x, y] {
                self.require_kind(v, STRING);
            }
            let (p, q) = (self.load(x, PAYLOAD), self.load(y, PAYLOAD));
            let same = self.b.ins().icmp(IntCC::Equal, p, q);
            let (other, both) = (self.b.create_block(), self.b.create_block());
            self.b.ins().brif(same, yes, &[], other, &[]);
            self.b.switch_to_block(other);
            // Empty text has no address, and any length.
            let some = self.b.ins().umin(p, q);
            self.b.ins().brif(some, both, &[], no, &[]);
            self.b.switch_to_block(both);
            let (m, n) = (self.load(x, 2 * PAYLOAD), self.load(y, 2 * PAYLOAD));
            let long = self.b.ins().icmp(IntCC::Equal, m, n);
            let close = self.b.create_block();
            self.b.ins().brif(long, close, &[], no, &[]);
            self.b.switch_to_block(close);
            let at = i64::from(self.layout.characters);
            let (p, q) = (
                self.b.ins().iadd_imm_u(p, at),
                self.b.ins().iadd_imm_u(q, at),
            );
            let same = self.answer(alike as *const c_void, &[p, q, m]);
            self.b.ins().brif(same, yes, &[], no, &[]);
            return Some(());
        }
        let equal = self.either(equal as *const c_void, crew::equal as *const c_void);
        let answer = self.answer(equal, &[x, y]);
        self.decide(answer, yes, no);
        Some(())
    }
}

/// The field of a record by its name, or null.
unsafe extern "C" fn find(name: *const Value, base: *const Value) -> *const Value {
    match unsafe { (&*name, &*base) } {
        (Value::String(name), Value::Record(fields)) => fields
            .get(name.as_str())
            .map_or(std::ptr::null(), std::ptr::from_ref),
        _ => std::ptr::null(),
    }
}

/// The same, and note where the field is.
unsafe extern "C" fn look(
    name: *const Value,
    base: *const Value,
    near: *const Near,
) -> *const Value {
    match unsafe { (&*name, &*base) } {
        (Value::String(name), Value::Record(fields)) => fields
            .near(name.as_str(), unsafe { &*near })
            .map_or(std::ptr::null(), std::ptr::from_ref),
        _ => std::ptr::null(),
    }
}

/// Make a value from words. Null at the memory limit.
unsafe extern "C" fn build(
    shape: *const Shape,
    words: *const u64,
    arena: *const Arena,
) -> *const Value {
    let arena = unsafe { &*arena };
    if arena.len.get().is_multiple_of(1024) && crate::memory::exceeded().is_some() {
        return std::ptr::null();
    }
    match unsafe { made(&*shape, words) } {
        Some(v) => arena.push(v),
        None => std::ptr::null(),
    }
}

/// The value of a shape, or `None` where only the evaluator knows more.
unsafe fn made(shape: &Shape, words: *const u64) -> Option<Value> {
    let item = |(i, sort): (usize, &Sort)| unsafe {
        let word = *words.add(i);
        match sort {
            Sort::Integer => Value::Integer(word as i64),
            Sort::Boolean => Value::Bool(word != 0),
            // The code keeps only finite numbers.
            Sort::Float(p) => float(*p, word).unwrap_or(Value::Null),
            Sort::Exact => unpacked(Packed(word)),
            _ => (*(word as *const Value)).clone(),
        }
    };
    let mut items = shape.items.iter().enumerate().map(item);
    Some(match &shape.make {
        Make::Record(names) => Value::Record(super::super::Fields::shaped(names.clone(), items)),
        Make::List => Value::List(super::super::Items::few(items)),
        Make::Tuple => Value::Tuple(super::super::Items::few(items)),
        Make::Item => items.next_back()?,
        Make::Function(body, names, depth) => {
            let mut frames = vec![vec![]; *depth];
            for (&(up, at), v) in names.iter().zip(items) {
                let frame: &mut Vec<_> = &mut frames[up - 1];
                if frame.len() <= at {
                    frame.resize_with(at + 1, || None);
                }
                frame[at] = Some(v);
            }
            let frame = frames.into_iter().rev().fold(None, |outer, places| {
                let place = |v: Option<Value>| v.map_or(Place::Empty, Place::Full);
                Some(Rc::new(Frame {
                    outer,
                    places: places.into_iter().map(place).collect::<Vec<_>>().into(),
                    kept: Cell::new(false),
                }))
            });
            Value::Compiled(Rc::new(Closure {
                body: body.upgrade()?,
                frame,
                home: None,
            }))
        }
        Make::More => {
            let Some(Value::List(mut list)) = items.next() else {
                return None;
            };
            if list.len() + items.len() > super::super::super::LIST_LIMIT {
                return None;
            }
            items.for_each(|v| list.push(v));
            Value::List(list)
        }
        Make::Native(native) => {
            if crate::memory::exceeded().is_some() {
                return None;
            }
            if shape.make.reads() {
                return native.apply(&mut unsafe { lent(&shape.items, words) });
            }
            native.apply(&mut items.collect::<Vec<_>>())?
        }
    })
}

/// Values for a function that only reads them. They stay where they are, so
/// nobody drops these copies.
unsafe fn lent(sorts: &[Sort], words: *const u64) -> Lent {
    let item = |(i, sort): (usize, &Sort)| unsafe {
        let word = *words.add(i);
        match sort {
            Sort::Integer => Value::Integer(word as i64),
            Sort::Boolean => Value::Bool(word != 0),
            Sort::Float(p) => float(*p, word).unwrap_or(Value::Null),
            Sort::Exact => unpacked(Packed(word)),
            _ => std::ptr::read(word as *const Value),
        }
    };
    Lent(sorts.iter().enumerate().map(item).collect())
}

struct Lent(Vec<Value>);

impl std::ops::Deref for Lent {
    type Target = [Value];
    fn deref(&self) -> &[Value] {
        &self.0
    }
}

impl std::ops::DerefMut for Lent {
    fn deref_mut(&mut self) -> &mut [Value] {
        &mut self.0
    }
}

impl Drop for Lent {
    fn drop(&mut self) {
        // SAFETY: the owners of the values are elsewhere.
        unsafe { self.0.set_len(0) }
    }
}

/// Shorten the arena, but keep some values, which move.
unsafe extern "C" fn compact(
    arena: *const Arena,
    mark: usize,
    words: *mut *const Value,
    count: usize,
) -> i64 {
    let arena = unsafe { &*arena };
    let at = |i| unsafe { &mut *words.add(i) };
    // Null stands for a definition without a value.
    let kept = (0..count).map(|i| unsafe { at(i).as_ref().cloned() });
    let kept: Vec<_> = kept.collect();
    arena.truncate(mark);
    for (i, v) in kept.into_iter().enumerate() {
        if let Some(v) = v {
            *at(i) = arena.push(v);
        }
    }
    arena.items.set(0);
    1
}

unsafe extern "C" fn open(arena: *const Arena) -> *mut Vec<Value> {
    let mut building = unsafe { &*arena }.building.borrow_mut();
    building.push(Box::default());
    &mut **building.last_mut().expect("just pushed")
}

/// Which of some targets a value is, counted from 1. Puts what it has around it
/// into `words`.
unsafe extern "C" fn reach(from: *const Reach, v: *const Value, words: *mut u64) -> i64 {
    let (from, v) = unsafe { (&*from, &*v) };
    let known = unsafe { &*from.known };
    for (n, &target) in from.targets.iter().enumerate() {
        let target = &known.targets[target];
        let words = unsafe { std::slice::from_raw_parts_mut(words, target.sorts.len()) };
        if known.names(target, v, words).is_some() {
            return n as i64 + 1;
        }
    }
    0
}

unsafe extern "C" fn fraction_of(v: *const Value) -> u64 {
    packed(unsafe { &*v }).0
}

extern "C" fn add_exact(a: Packed, b: Packed) -> Packed {
    Packed::apply(&Op::Add, a, b)
}

extern "C" fn subtract_exact(a: Packed, b: Packed) -> Packed {
    Packed::apply(&Op::Sub, a, b)
}

extern "C" fn multiply_exact(a: Packed, b: Packed) -> Packed {
    Packed::apply(&Op::Mul, a, b)
}

extern "C" fn divide_exact(a: Packed, b: Packed) -> Packed {
    Packed::apply(&Op::Div, a, b)
}

extern "C" fn negative_exact(n: Packed) -> Packed {
    n.negative()
}

extern "C" fn floor_exact(n: Packed) -> i64 {
    n.floor()
}

/// Below zero if the first one is less, and zero for equal ones.
extern "C" fn compare_exact(a: Packed, b: Packed) -> i64 {
    a.compare(b) as i64
}

/// Whether a value equals a fraction, or 0 if the evaluator has to say.
unsafe extern "C" fn equal_exact(v: *const Value, n: Packed) -> i64 {
    match packed(unsafe { &*v }) {
        Packed::NONE => 0,
        known => 1 + i64::from(known.compare(n).is_eq()),
    }
}

/// Whether a value is within what `map` may still answer.
unsafe extern "C" fn fits(v: *const Value, left: *mut usize) -> i64 {
    unsafe { super::super::super::neural::fits(&*v, &mut *left) }.into()
}

/// The list that was opened last.
unsafe extern "C" fn opened(arena: *const Arena) -> *mut Vec<Value> {
    let mut building = unsafe { &*arena }.building.borrow_mut();
    &mut **building.last_mut().expect("an open list")
}

/// Add an item. 0 at the memory limit.
unsafe extern "C" fn append(list: *mut Vec<Value>, v: *const Value) -> i64 {
    unsafe { add(list, (*v).clone()) }
}

unsafe extern "C" fn append_integer(list: *mut Vec<Value>, n: i64) -> i64 {
    unsafe { add(list, Value::Integer(n)) }
}

unsafe extern "C" fn append_made(
    list: *mut Vec<Value>,
    shape: *const Shape,
    words: *const u64,
) -> i64 {
    match unsafe { made(&*shape, words) } {
        Some(v) => unsafe { add(list, v) },
        None => 0,
    }
}

unsafe fn add(list: *mut Vec<Value>, v: Value) -> i64 {
    let list = unsafe { &mut *list };
    list.push(v);
    let full = list.len().is_multiple_of(1024) && crate::memory::exceeded().is_some();
    (!full).into()
}

/// The list that was opened last, as a value.
unsafe extern "C" fn close(arena: *const Arena) -> *const Value {
    let arena = unsafe { &*arena };
    let list = arena.building.borrow_mut().pop().expect("an open list");
    arena.push(Value::List((*list).into()))
}
