//! Key-sensitive inference for persistent maps. Use the same RDF spelling
//! and order as the interpreter. A nonconstant update erases the finite
//! domain, including any old values it might overwrite.
use super::{BTreeMap, Id, Node, Result, Signature, Types};
use crate::{Ground, program::Value};
use oxrdf::NamedNode;

#[derive(Clone, PartialEq)]
struct Slot {
    source: Node,
    key: Id,
    value: Id,
}

type Domain = BTreeMap<Ground, Slot>;

#[derive(Default)]
pub(super) struct Maps {
    pub(super) iris: BTreeMap<Id, NamedNode>,
    known: BTreeMap<Id, Domain>,
}

impl Maps {
    pub(super) fn merge(&mut self, a: Id, b: Id) {
        if self.known.get(&a) != self.known.get(&b) {
            self.known.remove(&b);
        }
    }
}

impl Types {
    pub(super) fn empty_map(&mut self) -> Id {
        let map = self.make("Map", vec![]);
        self.maps.known.insert(map, Domain::new());
        map
    }

    pub(super) fn is_map(&self, ty: Id) -> bool {
        matches!(&self.nodes[self.root(ty)],Some((kind,_)) if kind=="Map")
    }

    pub(super) fn require_ground_key(&mut self, ty: Id) -> Result<()> {
        match &self.nodes[self.root(ty)] {
            Some((k, _)) if matches!(k.as_str(), "String" | "IRI" | "Bool" | "Int" | "Term") => {
                Ok(())
            }
            Some((k, _)) if matches!(k.as_str(), "Decimal" | "Rational") => {
                self.shapes
                    .residuals
                    .insert("exact numeric key must be integral".into());
                Ok(())
            }
            _ => Err("expected an RDF scalar key".into()),
        }
    }

    fn map_key(&self, site: &Node, ty: Id) -> Option<Ground> {
        let origin = *self.origins.get(&ty).unwrap_or(&ty);
        if let Some(name) = self
            .maps
            .iris
            .get(&origin)
            .or_else(|| self.plan.as_ref()?.required_iris.get(site))
        {
            return Some(Ground::Iri(ebo_core::Iri::new(name.clone())));
        }
        if let Some(s) = self.strings.get(&origin) {
            return Value::String(s.as_str().into()).as_ground();
        }
        if let Some(&b) = self.booleans.get(&origin) {
            return Value::Bool(b).as_ground();
        }
        if self.sort(ty) == "Int" {
            let n = self.shapes.index_constant(origin)?;
            return Value::Integer(n.try_into().ok()?).as_ground();
        }
        None
    }

    pub(super) fn update_map(
        &mut self,
        input: Id,
        site: &Node,
        ty: Id,
        value: Option<Id>,
    ) -> Result<Id> {
        if !self.is_map(input) {
            return Err("expected a map".into());
        }
        self.require_ground_key(ty)?;
        let next = self.make("Map", vec![]);
        let Some(key) = self.map_key(site, ty) else {
            self.shapes
                .residuals
                .insert("map key must be a stable RDF term".into());
            return Ok(next);
        };
        if let Some(mut domain) = self.maps.known.get(&self.root(input)).cloned() {
            if let Some(value) = value {
                domain.insert(
                    key,
                    Slot {
                        source: site.clone(),
                        key: ty,
                        value,
                    },
                );
            } else {
                domain.remove(&key);
            }
            if domain.len() <= 64 {
                self.maps.known.insert(next, domain);
            }
        }
        Ok(next)
    }

    fn domain(&self, input: Id) -> Result<&Domain> {
        self.maps
            .known
            .get(&self.root(input))
            .ok_or_else(|| "unknown map keys".into())
    }

    pub(super) fn map_get(&mut self, input: Id, site: &Node, ty: Id) -> Result<Id> {
        self.require_ground_key(ty)?;
        let key = self.map_key(site, ty).ok_or("unresolved map lookup key")?;
        let result = self.domain(input)?.get(&key).map(|s| s.value);
        Ok(self.tagged_lookup(result))
    }

    pub(super) fn map_entries(&mut self, input: Id) -> Result<Id> {
        let values: Vec<_> = self
            .domain(input)?
            .values()
            .map(|v| (v.key, v.value))
            .collect();
        let entries = values
            .into_iter()
            .map(|(k, v)| self.make("record:key,value", vec![k, v]))
            .collect();
        Ok(self.make("FixedList", entries))
    }
}

impl Signature {
    pub(in crate::static_check) fn map_slots(
        &self,
        ty: Id,
    ) -> Option<impl Iterator<Item = (&Node, Id, Id)>> {
        Some(
            self.types
                .maps
                .known
                .get(&ty)?
                .values()
                .map(|v| (&v.source, self.types.root(v.key), self.types.root(v.value))),
        )
    }
}
