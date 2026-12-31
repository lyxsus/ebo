//! Compile lowered functions to machine code in this process.
//!
//! Compiled code only ever returns an answer that the virtual machine would
//! return as well. When it meets a failure, or a whole number that needs more
//! than 64 bits, it says so and the caller runs the virtual machine instead.
use crate::program::{
    ExecutionContext,
    execution::{Execution, Kind, Occurrence, Phase, Task, Work},
};
use super::{Function, Input, Ir, Op, Routine, Type, Unary, lower_binding};
use crate::{
    program::Value,
    tensor::{Float, Precision},
};
use cranelift::{
    codegen::ir::{BlockArg, FuncRef, StackSlotData, StackSlotKind, UserFuncName},
    prelude::{
        AbiParam, Block, Configurable, FloatCC, FunctionBuilder, FunctionBuilderContext,
        InstBuilder, IntCC, MemFlagsData, Signature, Value as Ssa, settings, types,
    },
};
use cranelift_jit::{JITBuilder, JITModule};
use cranelift_module::{FuncId, Linkage, Module, default_libcall_names};
use ebo_modules::{BindingId, Program};
use std::{cell::Cell, collections::BTreeMap};

type Checked<T> = std::result::Result<T, String>;

// The evaluator's codes and messages.
const NONFINITE: (&str, &str) = ("A002", "floating operation produced a nonfinite value");
const DIVISION: (&str, &str) = ("N003", "division by zero");
const LOGARITHM: (&str, &str) = ("N003", "log requires a positive argument");
const EXPONENT: (&str, &str) = ("N003", "unsupported floating or derivative operation");

/// What went wrong at a numbered failure point.
enum Fault {
    Error(usize, (&'static str, &'static str)),
    /// The virtual machine can continue with a larger whole number.
    Outgrown,
}

/// The outcome of one call.
#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Value(Input),
    /// The evaluator's message for the same failure.
    Error(String),
    /// Only the virtual machine can answer.
    Outgrown,
}

/// Machine code for one function. It owns the memory that it runs from.
pub struct Compiled {
    module: Option<JITModule>,
    entry: extern "C" fn(*const u64, *mut u64) -> i32,
    parameters: Vec<Type>,
    result: Type,
    faults: Vec<Fault>,
    sites: Vec<String>,
    /// Two words for each module definition: its value and whether it is known.
    /// The code holds their address, so they live as long as it does.
    _globals: Box<[Cell<u64>]>,
    arguments: Vec<u64>,
}

impl Drop for Compiled {
    fn drop(&mut self) {
        if let Some(module) = self.module.take() {
            // SAFETY: `entry` is the only pointer into this memory. It is
            // private, never copied out, and cannot be running now, because
            // a call borrows the whole value.
            unsafe { module.free_memory() }
        }
    }
}

extern "C" fn exp(x: f64) -> f64 {
    x.exp()
}
extern "C" fn log(x: f64) -> f64 {
    x.ln()
}
extern "C" fn power(x: f64, n: i32) -> f64 {
    x.powi(n)
}
extern "C" fn exp32(x: f32) -> f32 {
    x.exp()
}
extern "C" fn log32(x: f32) -> f32 {
    x.ln()
}
extern "C" fn power32(x: f32, n: i32) -> f32 {
    x.powi(n)
}
const HOST: [(&str, *const u8); 6] = [
    ("ebo_exp", exp as *const u8),
    ("ebo_log", log as *const u8),
    ("ebo_power", power as *const u8),
    ("ebo_exp32", exp32 as *const u8),
    ("ebo_log32", log32 as *const u8),
    ("ebo_power32", power32 as *const u8),
];

fn machine(ty: Type) -> types::Type {
    match ty {
        Type::Float32 => types::F32,
        Type::Float64 => types::F64,
        Type::Int => types::I64,
        Type::Bool => types::I8,
    }
}

impl Compiled {
    pub fn new(f: &Function) -> Checked<Self> {
        let text = |e: &dyn std::fmt::Display| format!("machine code: {e}");
        let mut flags = settings::builder();
        for (name, value) in [
            ("use_colocated_libcalls", "false"),
            ("is_pic", "false"),
            ("opt_level", "speed"),
            ("enable_verifier", super::verifies()),
        ] {
            flags.set(name, value).map_err(|e| text(&e))?;
        }
        let isa = cranelift_native::builder()
            .map_err(|e| text(&e))?
            .finish(settings::Flags::new(flags))
            .map_err(|e| text(&e))?;
        let mut builder = JITBuilder::with_isa(isa, default_libcall_names());
        builder.symbols(HOST);
        let mut emitter = Emitter {
            module: JITModule::new(builder),
            context: FunctionBuilderContext::new(),
            faults: vec![],
            globals: vec![Cell::new(0); f.globals.len() * 2].into(),
            routines: vec![],
            definitions: vec![],
            host: vec![],
        };
        match emitter.emit(f) {
            Ok(entry) => {
                let pointer = emitter.module.get_finalized_function(entry);
                Ok(Self {
                    // SAFETY: `entry` was defined with exactly this signature
                    // and calling convention, and its code is finalized.
                    entry: unsafe {
                        std::mem::transmute::<*const u8, extern "C" fn(*const u64, *mut u64) -> i32>(
                            pointer,
                        )
                    },
                    module: Some(emitter.module),
                    parameters: f.parameters.iter().map(|(_, t)| *t).collect(),
                    result: f.result,
                    faults: emitter.faults,
                    sites: f.sites.clone(),
                    _globals: emitter.globals,
                    arguments: vec![],
                })
            }
            Err(e) => {
                // SAFETY: no pointer into this module was ever taken.
                unsafe { emitter.module.free_memory() }
                Err(e)
            }
        }
    }

    /// Observe the native boundary without serializing arguments or faults.
    pub fn call_observed(&mut self, row: &[Input], journal: &Execution) -> Checked<Outcome> {
        self.instrument(row, journal.task(Kind::Native, None, None, vec![], Work::Unknown))
    }

    fn instrument(&mut self, row: &[Input], task: Option<Task>) -> Checked<Outcome> {
        let Some(mut task) = task else { return self.call(row) };
        task.start_backend("cranelift");
        let result = self.call(row);
        task.end(match &result {
            Ok(Outcome::Value(_)) => Phase::Completed,
            Ok(Outcome::Outgrown) => Phase::Fallback,
            Ok(Outcome::Error(_)) | Err(_) => Phase::Failed,
        });
        result
    }

    pub fn call(&mut self, row: &[Input]) -> Checked<Outcome> {
        if row.len() != self.parameters.len()
            || row.iter().zip(&self.parameters).any(|(x, t)| x.ty() != *t)
        {
            return Err("arguments do not match the compiled types".into());
        }
        self.arguments.clear();
        self.arguments.extend(row.iter().map(|x| match *x {
            Input::Float32(x) => x.to_bits().into(),
            Input::Float64(x) => x.to_bits(),
            Input::Int(n) => n as u64,
            Input::Bool(b) => b.into(),
        }));
        let mut out = 0;
        // The code reads one word per parameter, checked above, writes `out`
        // and its own `globals`, and calls nothing but the functions in HOST.
        let status = (self.entry)(self.arguments.as_ptr(), &mut out);
        Ok(match status {
            0 => Outcome::Value(match self.result {
                Type::Float32 => Input::Float32(f32::from_bits(out as u32)),
                Type::Float64 => Input::Float64(f64::from_bits(out)),
                Type::Int => Input::Int(out as i64),
                Type::Bool => Input::Bool(out != 0),
            }),
            n => match self.faults[n as usize - 1] {
                Fault::Error(site, (code, message)) => {
                    Outcome::Error(format!("{} [{code}] {message}", self.sites[site]))
                }
                Fault::Outgrown => Outcome::Outgrown,
            },
        })
    }
}

struct Emitter {
    module: JITModule,
    context: FunctionBuilderContext,
    faults: Vec<Fault>,
    globals: Box<[Cell<u64>]>,
    routines: Vec<FuncId>,
    definitions: Vec<FuncId>,
    host: Vec<FuncId>,
}

impl Emitter {
    fn declare(&mut self, signature: &Signature) -> Checked<FuncId> {
        self.module
            .declare_anonymous_function(signature)
            .map_err(|e| e.to_string())
    }
    fn signature(&self, parameters: &[types::Type], returns: &[types::Type]) -> Signature {
        let mut s = self.module.make_signature();
        s.params
            .extend(parameters.iter().map(|t| AbiParam::new(*t)));
        s.returns.extend(returns.iter().map(|t| AbiParam::new(*t)));
        s
    }

    fn emit(&mut self, f: &Function) -> Checked<FuncId> {
        for (i, (name, _)) in HOST.iter().enumerate() {
            let ty = if i < 3 { types::F64 } else { types::F32 };
            let parameters = if i % 3 == 2 {
                vec![ty, types::I32]
            } else {
                vec![ty]
            };
            let signature = self.signature(&parameters, &[ty]);
            let id = self
                .module
                .declare_function(name, Linkage::Import, &signature)
                .map_err(|e| e.to_string())?;
            self.host.push(id);
        }
        // Globals can call functions and the reverse, so declare them first.
        for g in &f.globals {
            let id = self.declare(&self.signature(&[], &[machine(g.result), types::I32]))?;
            self.definitions.push(id);
        }
        for r in &f.routines {
            let parameters = r.parameters.iter().map(|t| machine(*t)).collect::<Vec<_>>();
            let id =
                self.declare(&self.signature(&parameters, &[machine(r.result), types::I32]))?;
            self.routines.push(id);
        }
        for (i, g) in f.globals.iter().enumerate() {
            let cell = self.globals[i * 2].as_ptr() as i64;
            self.routine(self.definitions[i], g, Some(cell))?;
        }
        for (i, r) in f.routines.iter().enumerate() {
            self.routine(self.routines[i], r, None)?;
        }
        let entry = self.entry(f)?;
        self.module
            .finalize_definitions()
            .map_err(|e| e.to_string())?;
        Ok(entry)
    }

    /// Unpack the argument words, call the function and store its answer.
    fn entry(&mut self, f: &Function) -> Checked<FuncId> {
        let word = self.module.target_config().pointer_type();
        let signature = self.signature(&[word, word], &[types::I32]);
        let target = self.routines[f.entry];
        let id = self.declare(&signature)?;
        self.define(id, signature, |emitter, b| {
            let block = b.create_block();
            b.append_block_params_for_function_params(block);
            b.switch_to_block(block);
            let [input, out] = b.block_params(block)[..] else {
                unreachable!()
            };
            let args = (0..f.parameters.len())
                .map(|i| {
                    let at = i as i32 * 8;
                    b.ins().load(
                        machine(f.parameters[i].1),
                        MemFlagsData::trusted(),
                        input,
                        at,
                    )
                })
                .collect::<Vec<_>>();
            let target = emitter.module.declare_func_in_func(target, b.func);
            let call = b.ins().call(target, &args);
            let [mut value, status] = b.inst_results(call)[..] else {
                unreachable!()
            };
            if f.result == Type::Bool {
                value = b.ins().uextend(types::I64, value);
            }
            b.ins().store(MemFlagsData::trusted(), value, out, 0);
            b.ins().return_(&[status]);
            Ok(())
        })?;
        Ok(id)
    }

    fn define(
        &mut self,
        id: FuncId,
        signature: Signature,
        body: impl FnOnce(&mut Self, &mut FunctionBuilder<'_>) -> Checked<()>,
    ) -> Checked<()> {
        let mut context = self.module.make_context();
        context.func.signature = signature;
        context.func.name = UserFuncName::user(0, id.as_u32());
        let mut scratch = std::mem::take(&mut self.context);
        let mut b = FunctionBuilder::new(&mut context.func, &mut scratch);
        body(self, &mut b)?;
        b.seal_all_blocks();
        b.finalize(self.module.target_config());
        self.context = scratch;
        self.module
            .define_function(id, &mut context)
            .map_err(|e| format!("{e:?}"))
    }

    /// Emit a function, or a module definition that keeps its answer in `cell`.
    fn routine(&mut self, id: FuncId, r: &Routine, cell: Option<i64>) -> Checked<()> {
        let word = self.module.target_config().pointer_type();
        // Each block definition also becomes a function over the caller's
        // frame, for reads that cannot tell whether it has already run.
        let mut forces = vec![];
        for _ in &r.locals {
            forces.push(self.declare(&self.signature(&[word], &[types::I32]))?);
        }
        for (i, (_, code)) in r.locals.iter().enumerate() {
            let signature = self.signature(&[word], &[types::I32]);
            self.define(forces[i], signature, |emitter, b| {
                let block = b.create_block();
                b.append_block_params_for_function_params(block);
                b.switch_to_block(block);
                let frame = b.block_params(block)[0];
                let mut body = Body::new(emitter, b, r, &forces, Some(frame), None);
                body.settled = vec![State::Unsure; i];
                body.define_local(i, code)?;
                let done = body.b.ins().iconst(types::I32, 0);
                body.b.ins().return_(&[done]);
                body.close();
                Ok(())
            })?;
        }

        let parameters = r.parameters.iter().map(|t| machine(*t)).collect::<Vec<_>>();
        let signature = self.signature(&parameters, &[machine(r.result), types::I32]);
        self.define(id, signature, |emitter, b| {
            let block = b.create_block();
            b.append_block_params_for_function_params(block);
            b.switch_to_block(block);
            let args = b.block_params(block).to_vec();
            let trusted = MemFlagsData::trusted();
            let cell = cell.map(|address| b.ins().iconst(word, address));
            if let Some(cell) = cell {
                let known = b.ins().load(types::I64, trusted, cell, 8);
                let (ready, compute) = (b.create_block(), b.create_block());
                b.ins().brif(known, ready, &[], compute, &[]);
                b.switch_to_block(ready);
                let value = b.ins().load(machine(r.result), trusted, cell, 0);
                let done = b.ins().iconst(types::I32, 0);
                b.ins().return_(&[value, done]);
                b.switch_to_block(compute);
            }
            let frame = (!r.locals.is_empty()).then(|| {
                let size = (r.parameters.len() + 2 * r.locals.len()) as u32 * 8;
                let slot = b.create_sized_stack_slot(StackSlotData::new(
                    StackSlotKind::ExplicitSlot,
                    size,
                    3,
                ));
                let frame = b.ins().stack_addr(word, slot, 0);
                for (i, arg) in args.iter().enumerate() {
                    b.ins().store(trusted, *arg, frame, i as i32 * 8);
                }
                let unknown = b.ins().iconst(types::I64, 0);
                for i in 0..r.locals.len() {
                    b.ins().store(trusted, unknown, frame, flag(r, i));
                }
                frame
            });
            let mut body = Body::new(emitter, b, r, &forces, frame, Some(machine(r.result)));
            body.args = args;
            let value = body.expression(&r.body)?;
            if let Some(cell) = cell {
                body.b.ins().store(trusted, value, cell, 0);
                let known = body.b.ins().iconst(types::I64, 1);
                body.b.ins().store(trusted, known, cell, 8);
            }
            let done = body.b.ins().iconst(types::I32, 0);
            body.b.ins().return_(&[value, done]);
            body.close();
            Ok(())
        })
    }
}

fn place(r: &Routine, local: usize) -> i32 {
    (r.parameters.len() + 2 * local) as i32 * 8
}
fn flag(r: &Routine, local: usize) -> i32 {
    place(r, local) + 8
}

/// What the code being emitted knows about a block definition.
#[derive(Clone, Copy)]
enum State {
    /// Nothing on the way here has read it.
    Untouched,
    /// Another path may have run it.
    Unsure,
    Known(Ssa),
}

struct Body<'a, 'b> {
    emitter: &'a mut Emitter,
    b: &'a mut FunctionBuilder<'b>,
    routine: &'a Routine,
    forces: &'a [FuncId],
    frame: Option<Ssa>,
    /// Empty while emitting a block definition, which reads the frame.
    args: Vec<Ssa>,
    settled: Vec<State>,
    /// A definition's body is emitted in line once. Other reads call it.
    placed: Vec<bool>,
    result: Option<types::Type>,
    /// Leaves the function with a failure number.
    exit: Block,
}

impl<'a, 'b> Body<'a, 'b> {
    fn new(
        emitter: &'a mut Emitter,
        b: &'a mut FunctionBuilder<'b>,
        routine: &'a Routine,
        forces: &'a [FuncId],
        frame: Option<Ssa>,
        result: Option<types::Type>,
    ) -> Self {
        let exit = b.create_block();
        b.append_block_param(exit, types::I32);
        b.set_cold_block(exit);
        Self {
            emitter,
            b,
            routine,
            forces,
            frame,
            args: vec![],
            settled: vec![State::Untouched; routine.locals.len()],
            placed: vec![false; routine.locals.len()],
            result,
            exit,
        }
    }

    fn close(&mut self) {
        self.b.switch_to_block(self.exit);
        let status = self.b.block_params(self.exit)[0];
        match self.result {
            None => self.b.ins().return_(&[status]),
            Some(ty) => {
                let zero = if ty == types::F64 {
                    self.b.ins().f64const(0.0)
                } else if ty == types::F32 {
                    self.b.ins().f32const(0.0)
                } else {
                    self.b.ins().iconst(ty, 0)
                };
                self.b.ins().return_(&[zero, status])
            }
        };
    }

    /// Continue only if `ok` holds.
    fn require(&mut self, ok: Ssa, fault: Fault) {
        self.emitter.faults.push(fault);
        let number = self.emitter.faults.len() as i64;
        let status = self.b.ins().iconst(types::I32, number);
        let next = self.b.create_block();
        self.b
            .ins()
            .brif(ok, next, &[], self.exit, &[BlockArg::Value(status)]);
        self.b.switch_to_block(next);
    }
    /// Pass on a failure from a call.
    fn propagate(&mut self, status: Ssa) {
        let next = self.b.create_block();
        self.b
            .ins()
            .brif(status, self.exit, &[BlockArg::Value(status)], next, &[]);
        self.b.switch_to_block(next);
    }
    fn reference(&mut self, id: FuncId) -> FuncRef {
        self.emitter.module.declare_func_in_func(id, self.b.func)
    }
    fn host(&mut self, which: usize, args: &[Ssa]) -> Ssa {
        let f = self.reference(self.emitter.host[which]);
        let call = self.b.ins().call(f, args);
        self.b.inst_results(call)[0]
    }
    fn finite(&mut self, ty: Type, x: Ssa, site: usize) -> Ssa {
        let size = self.b.ins().fabs(x);
        let limit = self.float(ty, f64::INFINITY);
        let ok = self.b.ins().fcmp(FloatCC::LessThan, size, limit);
        self.require(ok, Fault::Error(site, NONFINITE));
        x
    }
    fn float(&mut self, ty: Type, x: f64) -> Ssa {
        match ty {
            Type::Float32 => self.b.ins().f32const(x as f32),
            _ => self.b.ins().f64const(x),
        }
    }
    fn fits(&mut self, (value, overflow): (Ssa, Ssa)) -> Ssa {
        let ok = self.b.ins().icmp_imm_u(IntCC::Equal, overflow, 0);
        self.require(ok, Fault::Outgrown);
        value
    }

    /// Run a block definition here and keep it for later reads.
    fn define_local(&mut self, i: usize, code: &Ir) -> Checked<Ssa> {
        let value = self.expression(code)?;
        let frame = self.frame.expect("a frame for block definitions");
        let trusted = MemFlagsData::trusted();
        self.b
            .ins()
            .store(trusted, value, frame, place(self.routine, i));
        let known = self.b.ins().iconst(types::I64, 1);
        self.b
            .ins()
            .store(trusted, known, frame, flag(self.routine, i));
        Ok(value)
    }

    fn local(&mut self, i: usize) -> Checked<Ssa> {
        let routine = self.routine;
        let (ty, code) = &routine.locals[i];
        let value = match self.settled[i] {
            State::Known(value) => return Ok(value),
            State::Untouched if !self.placed[i] => {
                self.placed[i] = true;
                self.define_local(i, code)?
            }
            _ => {
                let frame = self.frame.expect("a frame for block definitions");
                let trusted = MemFlagsData::trusted();
                let known = self
                    .b
                    .ins()
                    .load(types::I64, trusted, frame, flag(routine, i));
                let (compute, ready) = (self.b.create_block(), self.b.create_block());
                self.b.ins().brif(known, ready, &[], compute, &[]);
                self.b.switch_to_block(compute);
                let force = self.reference(self.forces[i]);
                let call = self.b.ins().call(force, &[frame]);
                let status = self.b.inst_results(call)[0];
                self.propagate(status);
                self.b.ins().jump(ready, &[]);
                self.b.switch_to_block(ready);
                // That call can have run any definition it depends on.
                for state in &mut self.settled[..i] {
                    if matches!(state, State::Untouched) {
                        *state = State::Unsure;
                    }
                }
                self.b
                    .ins()
                    .load(machine(*ty), trusted, frame, place(routine, i))
            }
        };
        self.settled[i] = State::Known(value);
        Ok(value)
    }

    /// Values from inside an arm do not reach the code after it.
    fn arm(&mut self, code: &Ir, next: Block) -> Checked<Vec<State>> {
        let before = self.settled.clone();
        let value = self.expression(code)?;
        self.b.ins().jump(next, &[BlockArg::Value(value)]);
        Ok(std::mem::replace(&mut self.settled, before))
    }

    fn expression(&mut self, code: &Ir) -> Checked<Ssa> {
        Ok(match code {
            Ir::Float(ty, x) => self.float(*ty, *x),
            Ir::Int(n) => {
                let n = i64::try_from(*n).map_err(|_| "a constant needs more than 64 bits")?;
                self.b.ins().iconst(types::I64, n)
            }
            Ir::Bool(b) => self.b.ins().iconst(types::I8, i64::from(*b)),
            Ir::Param(i) => match self.args.get(*i) {
                Some(value) => *value,
                None => {
                    let ty = machine(self.routine.parameters[*i]);
                    let frame = self.frame.expect("a frame for block definitions");
                    self.b
                        .ins()
                        .load(ty, MemFlagsData::trusted(), frame, *i as i32 * 8)
                }
            },
            Ir::Local(i) => self.local(*i)?,
            Ir::Global(i) => self.call(self.emitter.definitions[*i], &[])?,
            Ir::Call(f, args) => self.call(self.emitter.routines[*f], args)?,
            Ir::If(parts) => {
                let [test, yes, no] = &**parts;
                let test = self.expression(test)?;
                let (a, b) = (self.b.create_block(), self.b.create_block());
                let next = self.b.create_block();
                self.b.ins().brif(test, a, &[], b, &[]);
                // Both arms have one type, so take it from the values.
                self.b.switch_to_block(a);
                let before = self.settled.clone();
                let value = self.expression(yes)?;
                let ty = self.b.func.dfg.value_type(value);
                let joined = self.b.append_block_param(next, ty);
                self.b.ins().jump(next, &[BlockArg::Value(value)]);
                let after_a = std::mem::replace(&mut self.settled, before);
                self.b.switch_to_block(b);
                let after_b = self.arm(no, next)?;
                self.b.switch_to_block(next);
                for (i, state) in self.settled.iter_mut().enumerate() {
                    let touched = |s: &State| !matches!(s, State::Untouched);
                    if !touched(state) && (touched(&after_a[i]) || touched(&after_b[i])) {
                        *state = State::Unsure;
                    }
                }
                joined
            }
            Ir::Unary(op, x, site) => {
                let x = self.expression(x)?;
                match op {
                    Unary::Convert(from, to) => match (from, to) {
                        (Type::Int, Type::Float64) => self.b.ins().fcvt_from_sint(types::F64, x),
                        // The evaluator rounds to Float64 on the way.
                        (Type::Int, _) => {
                            let wide = self.b.ins().fcvt_from_sint(types::F64, x);
                            self.b.ins().fdemote(types::F32, wide)
                        }
                        (Type::Float32, _) => self.b.ins().fpromote(types::F64, x),
                        _ => {
                            let narrow = self.b.ins().fdemote(types::F32, x);
                            self.finite(Type::Float32, narrow, *site)
                        }
                    },
                    Unary::Not => self.b.ins().icmp_imm_u(IntCC::Equal, x, 0),
                    Unary::Negative(_) => self.b.ins().fneg(x),
                    Unary::Sign(ty) => {
                        let whole = match ty {
                            Type::Float32 => types::I32,
                            _ => types::I64,
                        };
                        let bits = self.b.ins().bitcast(whole, MemFlagsData::new(), x);
                        self.b.ins().icmp_imm_s(IntCC::SignedLessThan, bits, 0)
                    }
                    Unary::Exp(ty) => {
                        let y = self.host(host(*ty, 0), &[x]);
                        self.finite(*ty, y, *site)
                    }
                    Unary::Log(ty) => {
                        let zero = self.float(*ty, 0.0);
                        let ok = self.b.ins().fcmp(FloatCC::GreaterThan, x, zero);
                        self.require(ok, Fault::Error(*site, LOGARITHM));
                        let y = self.host(host(*ty, 1), &[x]);
                        self.finite(*ty, y, *site)
                    }
                    Unary::Minus => {
                        let zero = self.b.ins().iconst(types::I64, 0);
                        let pair = self.b.ins().ssub_overflow(zero, x);
                        self.fits(pair)
                    }
                    Unary::Power(n) => self.whole_power(x, *n),
                }
            }
            Ir::Binary(op, ty, operands, site) => {
                let a = self.expression(&operands[0])?;
                let b = self.expression(&operands[1])?;
                match ty {
                    Type::Float32 | Type::Float64 => self.floating(*ty, op, a, b, *site),
                    _ => self.whole(op, a, b),
                }
            }
        })
    }

    fn call(&mut self, id: FuncId, args: &[Ir]) -> Checked<Ssa> {
        let args = args
            .iter()
            .map(|a| self.expression(a))
            .collect::<Checked<Vec<_>>>()?;
        let f = self.reference(id);
        let call = self.b.ins().call(f, &args);
        let [value, status] = self.b.inst_results(call)[..] else {
            unreachable!()
        };
        self.propagate(status);
        Ok(value)
    }

    fn whole_power(&mut self, mut base: Ssa, mut n: u32) -> Ssa {
        let mut answer = None;
        loop {
            if n & 1 == 1 {
                answer = Some(match answer {
                    None => base,
                    Some(y) => {
                        let pair = self.b.ins().smul_overflow(y, base);
                        self.fits(pair)
                    }
                });
            }
            n >>= 1;
            if n == 0 {
                return answer.expect("a positive exponent");
            }
            let pair = self.b.ins().smul_overflow(base, base);
            base = self.fits(pair);
        }
    }

    fn whole(&mut self, op: &Op, a: Ssa, b: Ssa) -> Ssa {
        let test = match op {
            Op::Eq => IntCC::Equal,
            Op::Ne => IntCC::NotEqual,
            Op::Lt => IntCC::SignedLessThan,
            Op::Le => IntCC::SignedLessThanOrEqual,
            Op::Gt => IntCC::SignedGreaterThan,
            Op::Ge => IntCC::SignedGreaterThanOrEqual,
            Op::Max => return self.b.ins().smax(a, b),
            Op::Min => return self.b.ins().smin(a, b),
            _ => {
                let pair = match op {
                    Op::Add => self.b.ins().sadd_overflow(a, b),
                    Op::Sub => self.b.ins().ssub_overflow(a, b),
                    Op::Mul => self.b.ins().smul_overflow(a, b),
                    _ => unreachable!("lowering admits no other operator"),
                };
                return self.fits(pair);
            }
        };
        self.b.ins().icmp(test, a, b)
    }

    fn floating(&mut self, ty: Type, op: &Op, a: Ssa, b: Ssa, site: usize) -> Ssa {
        let test = match op {
            Op::Eq => FloatCC::Equal,
            Op::Ne => FloatCC::NotEqual,
            Op::Lt => FloatCC::LessThan,
            Op::Le => FloatCC::LessThanOrEqual,
            Op::Gt => FloatCC::GreaterThan,
            Op::Ge => FloatCC::GreaterThanOrEqual,
            Op::Max | Op::Min => {
                // On a tie the evaluator keeps the left operand, which shows
                // in the sign of a zero.
                let test = match op {
                    Op::Max => FloatCC::GreaterThanOrEqual,
                    _ => FloatCC::LessThanOrEqual,
                };
                let left = self.b.ins().fcmp(test, a, b);
                return self.b.ins().select(left, a, b);
            }
            _ => {
                let value = match op {
                    Op::Add => self.b.ins().fadd(a, b),
                    Op::Sub => self.b.ins().fsub(a, b),
                    Op::Mul => self.b.ins().fmul(a, b),
                    Op::Div => {
                        let zero = self.float(ty, 0.0);
                        let ok = self.b.ins().fcmp(FloatCC::NotEqual, b, zero);
                        self.require(ok, Fault::Error(site, DIVISION));
                        self.b.ins().fdiv(a, b)
                    }
                    Op::Pow => {
                        let whole = self.b.ins().trunc(b);
                        let exact = self.b.ins().fcmp(FloatCC::Equal, whole, b);
                        let size = self.b.ins().fabs(b);
                        let limit = self.float(ty, 4096.0);
                        let small = self.b.ins().fcmp(FloatCC::LessThanOrEqual, size, limit);
                        let ok = self.b.ins().band(exact, small);
                        self.require(ok, Fault::Error(site, EXPONENT));
                        let n = self.b.ins().fcvt_to_sint_sat(types::I32, b);
                        self.host(host(ty, 2), &[a, n])
                    }
                    _ => unreachable!("lowering admits no other operator"),
                };
                return self.finite(ty, value, site);
            }
        };
        self.b.ins().fcmp(test, a, b)
    }
}

/// The index in `HOST` of exp, log or power for a floating type.
fn host(ty: Type, which: usize) -> usize {
    if ty == Type::Float32 {
        which + 3
    } else {
        which
    }
}

/// Calls with the same argument types before a function is compiled.
const WARM: u32 = 16;
/// Compiled functions kept for one program.
const KEPT: usize = 256;

enum Entry {
    Counting(u32),
    Ready(Box<Compiled>),
    Refused(String),
}

/// What is known of one function.
#[derive(Default)]
struct Known {
    /// There are few, one for each choice of argument types.
    entries: Vec<(Vec<Type>, Entry)>,
    /// It was refused for the arguments of some call.
    refused: bool,
}

/// Compiled functions of one linked program. A program never changes, so the
/// function and its argument types identify the code. Module definitions stay
/// valid for the same reason.
#[derive(Default)]
pub struct Cache {
    functions: BTreeMap<BindingId, Known>,
    ready: usize,
    /// The arguments of the current call, to reuse the space.
    row: Vec<Input>,
    native: u64,
    returned: u64,
}

impl Cache {
    /// The answer, or `None` to let the virtual machine run the call.
    pub(in crate::program) fn call<'v>(
        &mut self,
        program: &Program,
        id: BindingId,
        arguments: impl Iterator<Item = &'v Value>,
        alone: bool,
        observation: Option<&ExecutionContext>,
    ) -> Option<Value> {
        let mut row = std::mem::take(&mut self.row);
        row.clear();
        for value in arguments {
            row.push(match value {
                Value::Float(x) if x.precision() == Precision::Float32 => {
                    Input::Float32(x.value() as f32)
                }
                Value::Float(x) if x.precision() == Precision::Float64 => Input::Float64(x.value()),
                Value::Integer(n) => Input::Int(*n),
                Value::Bool(b) => Input::Bool(*b),
                _ => return None,
            });
        }
        let answer = self.answer(program, id, &row, alone, observation);
        self.row = row;
        answer
    }

    fn answer(
        &mut self,
        program: &Program,
        id: BindingId,
        row: &[Input],
        alone: bool,
        observation: Option<&ExecutionContext>,
    ) -> Option<Value> {
        let types = || row.iter().map(|x| x.ty());
        let full = self.ready >= KEPT;
        let Known { entries, refused } = self.functions.entry(id).or_default();
        let found = entries
            .iter()
            .position(|(t, _)| types().eq(t.iter().copied()));
        let found = found.unwrap_or_else(|| {
            entries.push((types().collect(), Entry::Counting(0)));
            entries.len() - 1
        });
        let (known, entry) = &mut entries[found];
        if let Entry::Counting(n) = entry {
            *n += 1;
            if *n < WARM {
                return None;
            }
            *entry = if full {
                *refused = true;
                Entry::Refused("the cache is full".into())
            } else {
                match lower_binding(program, id, Some(known))
                    .map_err(|e| e.to_string())
                    .and_then(|f| {
                        if alone && !f.records_nothing(program, id) {
                            return Err("its checks or calls appear in the report".into());
                        }
                        Compiled::new(&f)
                    }) {
                    Ok(code) => {
                        self.ready += 1;
                        Entry::Ready(code.into())
                    }
                    Err(reason) => {
                        *refused = true;
                        Entry::Refused(reason)
                    }
                }
            };
        }
        let Entry::Ready(code) = entry else {
            return None;
        };
        // The virtual machine repeats a failed call and explains it in full.
        let task = observation.and_then(|context| {
            let binding = program.binding(id);
            let range = binding.statement.text_range();
            let site = Occurrence {
                module: binding.owner,
                start: range.start().into(),
                end: range.end().into(),
            };
            context.journal.task(Kind::Native, Some(context.parent), Some(site), vec![], Work::Unknown)
        });
        match code.instrument(row, task) {
            Ok(Outcome::Value(value)) => {
                self.native += 1;
                Some(match value {
                    Input::Float32(x) => {
                        Value::Float(Float::new(Precision::Float32, x.into()).ok()?)
                    }
                    Input::Float64(x) => Value::Float(Float::new(Precision::Float64, x).ok()?),
                    Input::Int(n) => Value::Integer(n),
                    Input::Bool(b) => Value::Bool(b),
                })
            }
            _ => {
                self.returned += 1;
                None
            }
        }
    }

    /// Whether this function was refused before.
    pub(in crate::program) fn refuses(&self, id: BindingId) -> bool {
        self.functions.get(&id).is_some_and(|known| known.refused)
    }

    pub fn report(&self, program: &Program) -> serde_json::Value {
        let mut compiled = vec![];
        let mut refused = BTreeMap::new();
        let all = self.functions.iter();
        for (id, (types, entry)) in all.flat_map(|(id, f)| f.entries.iter().map(move |e| (id, e))) {
            let types = types.iter().map(|t| t.name()).collect::<Vec<_>>();
            let name = format!("{}({})", program.binding(*id).name.text(), types.join(", "));
            match entry {
                Entry::Counting(_) => (),
                Entry::Ready(_) => compiled.push(name),
                Entry::Refused(reason) => {
                    refused.insert(name, reason.clone());
                }
            }
        }
        compiled.sort();
        serde_json::json!({
            "compiled": compiled,
            "nativeCalls": self.native,
            "returnedToVm": self.returned,
            "refused": refused,
        })
    }
}
