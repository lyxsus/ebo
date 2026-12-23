//! Executable expression bytecode. Branches choose the demanded arm before
//! any of its instructions run. Native kernels retain their argument modes.
use super::*;
use ebo_syntax::{Kind, TextRange};
use std::collections::BTreeMap;

enum Code {
    Load(Node),
    Closure(Node),
    Eval(Node),
    Binary(Node, crate::exact::Op),
    List(usize),
    Tuple(usize),
    Branch(Node, usize),
    Jump(usize),
    Call(Node),
    Return,
}
impl Code {
    fn label(&self) -> &'static str {
        match self {
            Self::Load(_) => "load",
            Self::Closure(_) => "closure",
            Self::Eval(_) => "delegate",
            Self::Binary(..) => "binary",
            Self::Tuple(_) => "tuple",
            Self::List(_) => "list",
            Self::Branch(..) => "branch",
            Self::Jump(_) => "jump",
            Self::Call(_) => "call",
            Self::Return => "return",
        }
    }
}
pub type Observer = Box<dyn FnMut(&serde_json::Value) -> bool>;
use crate::tensor::Relation;
/// Return row-major match counts for two binary matrices, or `None` to leave
/// the contraction to the CPU. The evaluator verifies every count it receives.
pub type ContractKernel =
    Box<dyn FnMut(&Relation, &Relation) -> std::result::Result<Option<Vec<u32>>, String>>;
#[derive(Default)]
pub(super) struct Vm {
    pub(super) kernel: Option<ContractKernel>,
    cache: HashMap<(ModuleId, TextRange), Rc<Vec<Code>>>,
    counts: BTreeMap<&'static str, usize>,
    peak: usize,
    allocated: usize,
    events: Vec<serde_json::Value>,
    observer: Option<Observer>,
    trace: bool,
    /// Machine code for hot numeric functions, when a caller asked for it.
    #[cfg(not(target_family = "wasm"))]
    jit: Option<super::native::jit::Cache>,
}
fn compile(p: &Program, module: ModuleId, node: Node, code: &mut Vec<Code>) {
    match node.kind() {
        Kind::Group => compile(p, module, node.first_child().unwrap(), code),
        Kind::Literal | Kind::Reference => code.push(Code::Load(node)),
        Kind::Lambda => code.push(Code::Closure(node)),
        Kind::Tuple
            if node
                .children()
                .all(|n| !matches!(n.kind(), Kind::NamedArgument | Kind::Spread)) =>
        {
            for x in node.children() {
                compile(p, module, x, code)
            }
            code.push(Code::Tuple(node.children().count()))
        }
        Kind::List if !node.children().any(|n| n.kind() == Kind::Generator) => {
            for item in node.children() {
                compile(p, module, item, code)
            }
            code.push(Code::List(node.children().count()))
        }
        Kind::Call => {
            let parts = node.children().collect::<Vec<_>>();
            if parts.len() == 4
                && parts
                    .iter()
                    .skip(1)
                    .all(|n| !matches!(n.kind(), Kind::NamedArgument | Kind::Spread))
                && p.native(module, &parts[0]).as_deref() == Some("if")
            {
                compile_branch(p, module, &node, &parts[1..], code)
            } else {
                code.push(Code::Call(node))
            }
        }
        Kind::Choice => {
            let parts = node.children().collect::<Vec<_>>();
            compile_branch(p, module, &node, &parts, code)
        }
        Kind::Binary => {
            let op = node
                .children_with_tokens()
                .filter_map(|e| e.into_token())
                .find(|t| !matches!(t.kind(), Kind::Space | Kind::Comment))
                .unwrap();
            if matches!(op.text(), "+" | "*" | "/" | "^" | "<" | ">" | "<=" | ">=") {
                for child in node.children() {
                    compile(p, module, child, code)
                }
                code.push(Code::Binary(node, crate::exact::binary(op.text()).unwrap()));
            } else {
                code.push(Code::Eval(node))
            }
        }
        _ => code.push(Code::Eval(node)),
    }
}
fn compile_branch(
    p: &Program,
    module: ModuleId,
    node: &Node,
    parts: &[Node],
    code: &mut Vec<Code>,
) {
    compile(p, module, parts[0].clone(), code);
    let branch = code.len();
    code.push(Code::Branch(node.clone(), 0));
    compile(p, module, parts[1].clone(), code);
    let jump = code.len();
    code.push(Code::Jump(0));
    let otherwise = code.len();
    if let Code::Branch(_, dest) = &mut code[branch] {
        *dest = otherwise
    }
    compile(p, module, parts[2].clone(), code);
    code[jump] = Code::Jump(code.len());
}
impl Engine<'_> {
    /// Answer a call from machine code. The arguments already satisfy the
    /// parameter types. `None` leaves the call to the ordinary path, which
    /// also explains any failure.
    pub(super) fn compiled(
        &mut self,
        env: &Env,
        id: ebo_modules::BindingId,
        params: &Node,
    ) -> Option<Value> {
        #[cfg(not(target_family = "wasm"))]
        {
            let program = self.program;
            let vm = self.vm.as_mut()?;
            if vm.trace
                || vm.observer.is_some()
                || self.demand != Demand::Value
                || self.differentiating
                || self.symbolic
                || self.tape.is_some()
                || self.suspended != 0
                || !self.inputs.is_empty()
            {
                return None;
            }
            let arguments = params
                .children()
                .filter_map(|p| env.locals.get(p.first_token()?.text()));
            vm.jit.as_mut()?.call(program, id, arguments)
        }
        #[cfg(target_family = "wasm")]
        {
            let _ = (env, id, params);
            None
        }
    }
    pub(super) fn bytecode(&mut self, env: &Env, node: &Node) -> Result<Value> {
        let module = self.module_of(env.instance);
        let key = (module, node.text_range());
        let vm = self.vm.as_mut().unwrap();
        let code = vm
            .cache
            .entry(key)
            .or_insert_with(|| {
                let mut code = vec![];
                compile(self.program, module, node.clone(), &mut code);
                code.push(Code::Return);
                Rc::new(code)
            })
            .clone();
        let mut stack: Vec<Value> = vec![];
        let mut pc = 0;
        loop {
            let ins = &code[pc];
            let vm = self.vm.as_mut().unwrap();
            *vm.counts.entry(ins.label()).or_default() += 1;
            vm.peak = vm.peak.max(stack.len());
            if vm.observer.is_some() || (vm.trace && vm.events.len() < 10000) {
                let span = match ins {
                    Code::Load(n)
                    | Code::Closure(n)
                    | Code::Eval(n)
                    | Code::Binary(n, _)
                    | Code::Branch(n, _)
                    | Code::Call(n) => n.text_range(),
                    _ => key.1,
                };
                let line = 1 + self.program.module(module).source.text[..usize::from(span.start())]
                    .bytes()
                    .filter(|b| *b == 10)
                    .count();
                let event = serde_json::json!({"source":module,"line":line,"range":format!("{:?}",span),"pc":pc,"opcode":ins.label(),"stack":stack.iter().map(Value::kind).collect::<Vec<_>>() });
                if let Some(observe) = &mut vm.observer
                    && !observe(&event)
                {
                    return Err(self.error(env, node, "M008", "debugger stopped"));
                }
                if vm.trace && vm.events.len() < 10000 {
                    vm.events.push(event)
                }
            }
            pc += 1;
            let capacity = stack.capacity();
            match ins {
                Code::Return => {
                    return stack
                        .pop()
                        .ok_or_else(|| self.error(env, node, "M008", "empty bytecode stack"));
                }
                Code::Load(n) | Code::Eval(n) => stack.push(self.expression(env, n)?),
                Code::Closure(n) => stack.push(Value::Lambda(Rc::new(Lambda {
                    frame: env.clone(),
                    syntax: n.clone(),
                }))),
                Code::Call(n) => stack.push(self.call(env, n)?),
                Code::Binary(n, op) => {
                    let b = stack.pop().unwrap();
                    let a = stack.pop().unwrap();
                    stack.push(self.math_op(env, n, op.clone(), &[a, b])?)
                }
                Code::Tuple(n) => {
                    let items = stack.split_off(stack.len() - n);
                    vm.allocated += items.capacity() * size_of::<Value>();
                    stack.push(Value::Tuple(items.into()));
                }
                Code::List(n) => {
                    let items = stack.split_off(stack.len() - n);
                    vm.allocated += items.capacity() * size_of::<Value>();
                    stack.push(Value::List(items.into()))
                }
                Code::Jump(dest) => pc = *dest,
                Code::Branch(n, dest) => match stack.pop().unwrap() {
                    Value::Bool(false) => pc = *dest,
                    Value::Bool(true) => (),
                    other => {
                        let parts = n.children().skip(1).collect::<Vec<_>>();
                        let Code::Jump(end) = code[dest - 1] else {
                            unreachable!()
                        };
                        stack.push(self.conditional_value(env, n, &parts, other)?);
                        pc = end;
                    }
                },
            }
            self.vm.as_mut().unwrap().allocated +=
                (stack.capacity() - capacity) * size_of::<Value>();
        }
    }
}
pub fn execute(
    program: &Program,
    name: &str,
    values: Vec<Value>,
    trace: bool,
) -> Result<(Value, serde_json::Value)> {
    observe(program, name, values, trace, None)
}
pub fn observe(
    program: &Program,
    name: &str,
    values: Vec<Value>,
    trace: bool,
    observer: Option<Observer>,
) -> Result<(Value, serde_json::Value)> {
    let mut deny = |_: &str, _: &str| Err("bytecode cannot read graphs".into());
    let mut e = Engine::new(program, &mut deny);
    e.prepare_skill()?;
    e.vm = Some(Vm {
        trace,
        observer,
        ..Vm::default()
    });
    let value = e.skill_call(name, values)?;
    let vm = e.vm.unwrap();
    Ok((
        value,
        serde_json::json!({"instructions":vm.counts,"compiled":vm.cache.len(),"peakFrameSlots":vm.peak,"allocatedSlotBytes":vm.allocated,"trace":vm.events}),
    ))
}

/// Instructions are scoped to one linked program. Each invocation has a fresh
/// engine so graph identities, evidence and local caches cannot cross revisions.
pub struct Prepared<'a> {
    program: &'a Program,
    vm: Vm,
    dense_metal: bool,
    /// The program passed the checks before its first call. It cannot change
    /// while borrowed here, so later calls skip them.
    checked: bool,
    /// Facts about the source that every call would otherwise work out again.
    lookups: Lookups,
}
impl<'a> Prepared<'a> {
    pub fn new(program: &'a Program) -> Self {
        Self {
            program,
            vm: Vm::default(),
            dense_metal: false,
            checked: false,
            lookups: Lookups::default(),
        }
    }
    /// Run dense Float32 products on Metal from now on. Fail if there is none.
    pub fn enable_dense_metal(&mut self) -> std::result::Result<(), String> {
        let mut deny = |_: &str, _: &str| Err("bytecode cannot read graphs".into());
        Engine::new(self.program, &mut deny).enable_dense_metal()?;
        self.dense_metal = true;
        Ok(())
    }
    /// Run hot numeric functions as machine code from now on. Answers and
    /// failures stay those of the virtual machine.
    #[cfg(not(target_family = "wasm"))]
    pub fn enable_jit(&mut self) {
        self.vm.jit.get_or_insert_default();
    }
    /// What was compiled, what was refused and why.
    #[cfg(not(target_family = "wasm"))]
    pub fn jit_report(&self) -> Option<serde_json::Value> {
        Some(self.vm.jit.as_ref()?.report(self.program))
    }
    pub fn install_contract(&mut self, kernel: ContractKernel) {
        self.vm.kernel = Some(kernel);
    }
    pub fn call(&mut self, name: &str, values: Vec<Value>) -> Result<(Value, usize)> {
        let mut deny = |_: &str, _: &str| Err("bytecode cannot read graphs".into());
        let mut engine = Engine::new(self.program, &mut deny);
        if self.checked {
            engine.strict = true;
        } else {
            engine.prepare_skill()?;
            self.checked = true;
        }
        if self.dense_metal {
            engine.dense_metal = true;
            engine.kernels.enable_metal();
        }
        engine.swap_lookups(&mut self.lookups);
        let before = self.vm.cache.len();
        engine.vm = Some(Vm {
            cache: std::mem::take(&mut self.vm.cache),
            kernel: self.vm.kernel.take(),
            #[cfg(not(target_family = "wasm"))]
            jit: self.vm.jit.take(),
            ..Vm::default()
        });
        let value = engine.skill_call(name, values);
        self.vm = engine.vm.take().unwrap();
        engine.swap_lookups(&mut self.lookups);
        Ok((value?, self.vm.cache.len() - before))
    }
}
