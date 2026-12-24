use super::{Args, Atom, Engine, Env, Value};
use crate::{exchange::Description, view::Data};
use ebo_modules::Result;
use ebo_syntax::Node;
use std::collections::BTreeMap;

impl Engine<'_> {
    pub(super) fn exchange(
        &mut self,
        env: &Env,
        node: &Node,
        name: &str,
        args: &Args,
    ) -> Result<Value> {
        let pos = &args.positional;
        let program = self.program;
        let m = self.module_of(env.instance);
        let err = |e: String| program.error(m, node, "X001", e);
        if name == "exists" {
            let domain = self.domain_arg(env, &pos[0])?;
            let Value::Exact(domain) = &domain else {
                return Err(err("expected a scalar domain".into()));
            };
            let Atom::Domain(domain) = **domain else {
                return Err(err("expected a scalar domain".into()));
            };
            if pos[1]
                .descendants()
                .any(|n| n.kind() == ebo_syntax::Kind::Call)
                && (program.module(m).locals.contains_key("if") || env.locals.contains_key("if"))
            {
                return Err(err("cannot quote a shadowed conditional".into()));
            }
            return Description::exists(domain, &pos[1])
                .map(|d| Value::Description(d.into()))
                .map_err(err);
        }
        let input = self.eval(env, &pos[0])?;
        if name == "decode" {
            let Value::Graph(data) = input else {
                return Err(err("decode expects an expression graph".into()));
            };
            return Description::decode(&data.dataset)
                .map(|d| Value::Description(d.into()))
                .map_err(err);
        }
        let graph = if let Value::Function(_, id) = input {
            let mut captures = BTreeMap::new();
            for (label, arg) in &args.named {
                captures.insert(label.clone(), self.atom_arg(env, arg)?);
            }
            Description::function(self.program, self.program.binding(id), captures)
                .map_err(err)?
                .encode()
        } else {
            if !args.named.is_empty() {
                return Err(err("explicit captures require a function".into()));
            }
            match input {
                Value::Description(d) => d.encode(),
                v => Description::expression(self.expression_value(env, node, &v)?)
                    .map_err(err)?
                    .encode(),
            }
        };
        Ok(self.own_graph(env, Data::new(self.site(env, node), graph)))
    }
}
