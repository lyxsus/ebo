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
    /// Whether to run instruction by instruction, for a report or debugger.
    steps: bool,
}
impl Vm {
    /// Whether someone follows the instructions, which other code skips.
    pub(super) fn watched(&self) -> bool {
        self.steps
    }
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
            let mut children = node.children();
            if let (Some(condition), Some(yes), Some(no)) =
                (children.next(), children.next(), children.next())
                && children.next().is_none()
            {
                compile_branch(p, module, &node, &[condition, yes, no], code)
            } else {
                code.push(Code::Eval(node))
            }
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
                let line = 1 + self.program.module(module).source.text()
                    [..usize::from(span.start())]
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
                Code::Load(n) | Code::Eval(n) | Code::Closure(n) => {
                    let value = match self.compact(env, n) {
                        Some(value) => value?,
                        None => self.expression(env, n)?,
                    };
                    stack.push(value)
                }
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
                        let mut children = n.children();
                        if matches!(n.kind(), Kind::Call) {
                            children.next();
                        }
                        let Some(condition) = children.next() else {
                            return Err(self.error(env, n, "K001", "expected a condition"));
                        };
                        let Some(yes) = children.next() else {
                            return Err(self.error(env, n, "K001", "expected a true branch"));
                        };
                        let Some(no) = children.next() else {
                            return Err(self.error(env, n, "K001", "expected a false branch"));
                        };
                        if children.next().is_some() {
                            return Err(self.error(
                                env,
                                n,
                                "K001",
                                "expected exactly three conditional arguments",
                            ));
                        }
                        let parts = [condition, yes, no];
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

#[cfg(test)]
mod tests {
    use super::*;
    use ebo_modules::{Program, Source};

    fn evaluate(source: &str, name: &str) -> Result<Value> {
        let program = Program::link(Source::new("conditional-vm.ebo", source), |_, path| {
            Err(format!("unexpected host read {path}"))
        })
        .unwrap();
        let mut deny = |_: &str, _: &str| Err("unexpected host read".into());
        let mut engine = Engine::new(&program, &mut deny);
        engine.vm = Some(Vm {
            steps: true,
            ..Vm::default()
        });
        engine.select(name)
    }

    #[test]
    fn conditional_vm_choice_uses_its_first_child_as_condition() {
        let value = evaluate("answer = when { true: 17; otherwise: 1 / 0; }.", "answer").unwrap();
        assert!(matches!(value, Value::Integer(17)));
    }

    #[test]
    fn conditional_vm_inline_guarded_choice_executes_branch_instruction() {
        let program = Program::link(
            Source::new(
                "conditional-vm-inline.ebo",
                "answer = if true then 17 else 1 / 0.",
            ),
            |_, path| Err(format!("unexpected host read {path}")),
        )
        .unwrap();
        let mut deny = |_: &str, _: &str| Err("unexpected host read".into());
        let mut engine = Engine::new(&program, &mut deny);
        engine.vm = Some(Vm {
            steps: true,
            ..Vm::default()
        });
        let value = engine.select("answer").unwrap();
        assert!(matches!(value, Value::Integer(17)));
        assert!(engine.vm.as_ref().unwrap().counts.contains_key("branch"));
    }

    #[test]
    fn conditional_vm_selected_branch_propagates_its_error() {
        let error = match evaluate("answer = when { true: 1 / 0; otherwise: 29; }.", "answer") {
            Err(error) => error,
            Ok(_) => panic!("expected selected branch to fail"),
        };
        assert_eq!(error.code, "K002");
    }

    #[test]
    fn conditional_vm_symbolic_choice_reduces_both_branches() {
        let value = evaluate(
            "answer = reduce(when { ?flag: 17; otherwise: 29; }, flag:true).",
            "answer",
        )
        .unwrap();
        assert!(matches!(value, Value::Integer(17)));
    }

    #[test]
    fn conditional_vm_rejects_non_boolean_choice_condition() {
        let error = match evaluate("answer = when { 7: 17; otherwise: 29; }.", "answer") {
            Err(error) => error,
            Ok(_) => panic!("expected non-Boolean condition to fail"),
        };
        assert_eq!(error.code, "K001");
        assert!(error.message.contains("condition"));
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
        steps: true,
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
    #[cfg(all(feature = "jit", not(target_family = "wasm")))]
    jit: Option<super::native::jit::Cache>,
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
            #[cfg(all(feature = "jit", not(target_family = "wasm")))]
            jit: None,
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
    #[cfg(all(feature = "jit", not(target_family = "wasm")))]
    pub fn enable_jit(&mut self) {
        self.jit.get_or_insert_default();
    }

    /// Ask for the optional JIT without silently selecting the interpreter.
    pub fn try_enable_jit(&mut self) -> std::result::Result<(), String> {
        #[cfg(all(feature = "jit", not(target_family = "wasm")))]
        {
            self.enable_jit();
            Ok(())
        }
        #[cfg(not(all(feature = "jit", not(target_family = "wasm"))))]
        Err("JIT backend is not available in this build".into())
    }
    /// What was compiled, what was refused and why.
    #[cfg(all(feature = "jit", not(target_family = "wasm")))]
    pub fn jit_report(&self) -> Option<serde_json::Value> {
        Some(self.jit.as_ref()?.report(self.program))
    }
    pub fn install_contract(&mut self, kernel: ContractKernel) {
        self.vm.kernel = Some(kernel);
    }
    pub fn call(&mut self, name: &str, values: Vec<Value>) -> Result<(Value, usize)> {
        self.call_inner(name, values, None)
    }

    /// Observe a prepared call while retaining the warmed code cache.
    pub fn call_observed(
        &mut self,
        name: &str,
        values: Vec<Value>,
        journal: &super::execution::Execution,
    ) -> Result<(Value, usize)> {
        self.call_inner(name, values, Some(journal))
    }

    fn call_inner(
        &mut self,
        name: &str,
        values: Vec<Value>,
        journal: Option<&super::execution::Execution>,
    ) -> Result<(Value, usize)> {
        let mut deny = |_: &str, _: &str| Err("bytecode cannot read graphs".into());
        let mut engine = Engine::new(self.program, &mut deny);
        let run = |engine: &mut Engine<'_>| self.evaluate(engine, name, values);
        match journal {
            Some(journal) => engine.observe_execution(journal, run),
            None => run(&mut engine),
        }
    }

    fn evaluate(
        &mut self,
        engine: &mut Engine<'_>,
        name: &str,
        values: Vec<Value>,
    ) -> Result<(Value, usize)> {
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
        let before = engine.lowered();
        engine.vm = Some(Vm {
            kernel: self.vm.kernel.take(),
            ..Vm::default()
        });
        #[cfg(all(feature = "jit", not(target_family = "wasm")))]
        {
            engine.jit = self.jit.take();
        }
        let value = engine.skill_call(name, values);
        self.vm = engine.vm.take().unwrap();
        let lowered = engine.lowered() - before;
        engine.swap_lookups(&mut self.lookups);
        #[cfg(all(feature = "jit", not(target_family = "wasm")))]
        {
            self.jit = engine.jit.take();
        }
        Ok((value?, lowered))
    }
}
