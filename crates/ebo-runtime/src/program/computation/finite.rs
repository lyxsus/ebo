//! Exact equality over two small finite domains. Equality of general
//! functions is deliberately outside this evaluator.
use super::{Args, Atom, Engine, Env, Expr, Op, Value};
use crate::types::Type;
use ebo_modules::Result;
use ebo_syntax::{Kind, Node};
use std::collections::BTreeMap;

#[derive(PartialEq)]
enum Inputs {
    Bits(usize),
    Observers(usize),
}

impl Engine<'_> {
    pub(in crate::program) fn finite_equality(
        &mut self,
        env: &Env,
        n: &Node,
        l: &Value,
        r: &Value,
        eq: bool,
    ) -> Result<Value> {
        let (kind, x) = self.table(env, n, l)?;
        let (other, y) = self.table(env, n, r)?;
        if kind != other {
            return Err(self.error(
                env,
                n,
                "K001",
                "the two functions have different input domains",
            ));
        }
        let count = x.len();
        let input = Expr::new(
            if eq { Op::Eq } else { Op::Ne },
            vec![Expr::constant(Atom::List(x)), Expr::constant(Atom::List(y))],
            self.site(env, n),
        )
        .map_err(|e| self.math_error(env, n, e))?;
        let mut trace = input
            .reduce(BTreeMap::new())
            .map_err(|e| self.math_error(env, n, e))?;
        let domain = match kind {
            Inputs::Bits(_) => "Boolean inputs",
            Inputs::Observers(_) => "Boolean observers",
        };
        trace.steps[trace.root].operation =
            format!("{} over all {count} {domain}", if eq { "==" } else { "!=" });
        Ok(self.record(env, n, trace))
    }
    fn table(&mut self, env: &Env, site: &Node, f: &Value) -> Result<(Inputs, Vec<Atom>)> {
        let (frame, id, group) = match f {
            Value::Function(i, id) => (
                Env {
                    instance: *i,
                    ..Env::default()
                },
                *id,
                0,
            ),
            Value::Partial(p) => (p.frame.clone(), p.binding, p.group),
            Value::Compiled(f) if let Some(id) = f.binding() => (
                Env {
                    instance: self.program.binding(id).owner,
                    ..Env::default()
                },
                id,
                0,
            ),
            _ => unreachable!(),
        };
        let binding = self.program.binding(id);
        let mut groups = binding
            .statement
            .children()
            .filter(|n| n.kind() == Kind::Parameters)
            .skip(group);
        let params = groups.next().unwrap().children().collect::<Vec<_>>();
        let module = self.module_of(env.instance);
        let program = self.program;
        let outside = || {
            program.error(module,site,"K003","function equality needs a final group of up to eight Bool inputs or a direct Boolean observer application")
        };
        if groups.next().is_some() || params.is_empty() || params.len() > 8 {
            return Err(outside());
        }
        if params.iter().all(|p| {
            p.first_child()
                .and_then(|a| a.first_child())
                .and_then(|t| self.primitive(&frame, &t))
                == Some(Type::Primitive("Bool"))
        }) {
            let arity = params.len();
            let args = Args {
                positional: vec![site.clone(); arity],
                named: BTreeMap::new(),
            };
            let mut table = Vec::new();
            for mask in 0..(1 << arity) {
                let values = (0..arity)
                    .map(|index| Value::Bool(mask & (1 << index) != 0))
                    .collect();
                self.suspended += 1;
                let result = self.invoke(env, site, f.clone(), &args, Some(values));
                self.suspended -= 1;
                let Value::Bool(bit) = result? else {
                    return Err(outside());
                };
                table.push(Atom::Bool(bit));
            }
            return Ok((Inputs::Bits(arity), table));
        }
        // Given an unapplied observer with a fixed tuple of Boolean
        // arguments, enumerate its entire truth-table space. Arbitrary
        // functions are never sampled to infer an input type.
        let body = binding.body().unwrap();
        if params.len() != 1
            || params[0].first_child().is_some()
            || binding.annotation().is_some()
            || body.kind() != Kind::Call
        {
            return Err(outside());
        }
        let mut call = body.children();
        let head = call.next().unwrap();
        let observer = params[0].first_token().unwrap();
        if head.kind() != Kind::Reference || head.first_token().unwrap().text() != observer.text() {
            return Err(outside());
        }
        let mut index = 0;
        let mut arity = 0;
        for arg in call {
            let t = arg.first_token().unwrap();
            let bit = match (arg.kind(), t.kind()) {
                (Kind::Literal, Kind::Bool) => t.text() == "true",
                (Kind::Reference, Kind::Name) if t.text() != observer.text() => {
                    let Some(Value::Bool(bit)) = frame.locals.get(t.text()) else {
                        return Err(outside());
                    };
                    *bit
                }
                _ => return Err(outside()),
            };
            index = (index << 1) | usize::from(bit);
            arity += 1;
        }
        if !(1..=3).contains(&arity) {
            return Err(outside());
        }
        let table = (0..1 << (1 << arity))
            .map(|bits| Atom::Bool(bits & (1 << index) != 0))
            .collect();
        Ok((Inputs::Observers(arity), table))
    }
}
