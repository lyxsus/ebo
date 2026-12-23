use super::super::calls::Args;
use super::{Engine, Env, Ground, Issue, Traversal, Value};
use crate::datatype;
use crate::exact::{Atom, parse_number};
use ebo_modules::Result;
use ebo_syntax::Node;
use oxrdf::vocab::xsd;

/// Decode a supported scalar only after RDF identity and cardinality are
/// settled. An unsupported lexical form remains a term, never a guessed number.
pub(in crate::program) fn scalar(value: &Ground) -> Value {
    if let Ground::Iri(iri) = value {
        return Value::Iri(iri.clone());
    }
    if let Some(literal) = datatype::literal(value) {
        let dt = literal.datatype();
        let s = literal.value();
        if dt == xsd::STRING {
            return Value::String(s.to_owned());
        }
        if (dt == xsd::INTEGER || dt == xsd::DECIMAL)
            && datatype::accepts(value, dt.as_str())
            && let Ok(n) = parse_number(s.trim_start_matches('+'))
        {
            return Value::from_atom(match n {
                Atom::Num(n) if dt == xsd::DECIMAL => Atom::Decimal(n, false),
                n => n,
            });
        }
        if dt == xsd::BOOLEAN {
            match s {
                "true" | "1" => return Value::Bool(true),
                "false" | "0" => return Value::Bool(false),
                _ => (),
            }
        }
    }
    Value::Term(value.clone())
}

impl Traversal {
    pub fn endpoint(&self, term: &Ground) -> Value {
        if let Some(projection) = &self.projection
            && let Some(fields) = projection.get(term)
        {
            return Value::Record(fields.clone().into());
        }
        if let Some(lists) = &self.lists
            && let Some(items) = lists.get(term)
        {
            return Value::List(items.clone().into());
        }
        scalar(term)
    }
    pub fn known(&self) -> Vec<Value> {
        self.keys.keys().map(|t| self.endpoint(t)).collect()
    }

    pub(in crate::program) fn count_value(&self) -> Value {
        if self.valid() && self.complete() {
            Value::Integer(self.keys.len() as i64)
        } else {
            self.unresolved("count")
        }
    }
    fn one(&self) -> Value {
        if self.valid() && self.complete() && self.keys.len() == 1 {
            return self.endpoint(self.keys.first_key_value().unwrap().0);
        }
        let mut value = self.clone();
        if value.keys.len() > 1 || (value.complete() && value.keys.is_empty()) {
            value.require(
                Issue::Invalid,
                format!("unique requires one endpoint, got {}", value.keys.len()),
            );
        }
        value.unresolved("unique")
    }
}
impl Engine<'_> {
    pub(super) fn observe_path(
        &mut self,
        env: &Env,
        node: &Node,
        name: &str,
        args: &Args,
    ) -> Result<Value> {
        let Value::Traversal(path) = self.eval(env, &args.positional[0])? else {
            return Err(self.error(
                env,
                node,
                "G001",
                format!("{name} expects a graph-bound path"),
            ));
        };
        if path.operation.is_some() {
            return Ok(Value::Traversal(path));
        }
        Ok(match name {
            "known" => Value::List(path.known().into()),
            "complete" => Value::Bool(path.complete()),
            "exists" => path
                .exists()
                .map(Value::Bool)
                .unwrap_or_else(|| path.unresolved("exists")),
            "unique" => path.one(),
            "otherwise" => {
                if path.valid() && path.complete() && path.keys.is_empty() {
                    self.eval(env, &args.positional[1])?
                } else if path.valid() && path.complete() {
                    path.one()
                } else {
                    path.unresolved("otherwise")
                }
            }
            _ => unreachable!(),
        })
    }
}
