//! The runtime folds a sequence from integer zero, then divides by its
//! length for a mean. A zero-length sum therefore has its own result type.
use super::{Check, Dim, Id, Kind, Node, Result, Signature, Types, literal_shape};
use crate::static_check::semantic::contracts;

impl Types {
    pub(super) fn collection_total(
        &mut self,
        op: &str,
        input: &Node,
        id: Id,
        kind: &str,
        args: &[Id],
    ) -> Result<Id> {
        let policy = contracts::native(op).ok_or("missing reduction policy")?;
        let seed = self.make(
            policy.get("initialKind").ok_or("missing initial value")?,
            vec![],
        );
        let mean = policy.get("divideByLength") == Some("true");
        let root = self.root(id);
        let source = self.origins.get(&id).copied().unwrap_or(id);
        let slots = self.positions.get(&root).cloned();
        let positions = slots.as_ref();
        let len = if kind == "FixedList" {
            Some(args.len())
        } else {
            self.shapes
                .known_length(source)
                .or_else(|| positions.map(Vec::len))
        };
        if len == Some(0) {
            return if mean {
                Err("mean of an empty collection".into())
            } else {
                Ok(seed)
            };
        }
        let items = positions.map_or(args, Vec::as_slice);
        if items.is_empty() || items.len() > 128 {
            return Err("unsupported reduction layout".into());
        }
        let mut total = seed;
        for &item in items {
            total = self.operation(Kind::Plus, total, item)?;
        }
        if mean {
            if len.is_none() {
                self.shapes
                    .residuals
                    .insert("mean requires a nonempty collection".into());
            }
            let n = self.make("Int", vec![]);
            return self.operation(Kind::Slash, total, n);
        }
        if len.is_some() || self.sort(total) == self.sort(seed) {
            return Ok(total);
        }
        let result = self.make(&format!("reduce:{}", self.nodes.len()), vec![seed, total]);
        self.reductions.insert(result, input.clone());
        Ok(result)
    }

    pub(super) fn classification(
        &mut self,
        op: &str,
        scores: Id,
        labels: Id,
        site: &Node,
    ) -> Result<Id> {
        let policy = contracts::native(op).ok_or("missing classification policy")?;
        let (_, dtype) = self.dtype(scores).ok_or("unresolved class scores")?;
        if !policy.accepted.iter().any(|k| k == dtype) {
            return Err("invalid class score dtype".into());
        }
        let mut batch = self.shape_of(scores).ok_or("unknown class axis")?;
        let classes = batch.pop().ok_or("classification requires a class axis")?;
        for dim in batch.iter().chain([&classes]) {
            self.shapes
                .checks
                .push(Check::Bound(Dim::Known(0), dim.clone()));
        }
        if batch.iter().any(|axis| matches!(axis, Dim::Keys(..))) {
            return Err("labels require a positional batch".into());
        }
        if let Some((_, kind)) = self.dtype(labels) {
            if matches!(classes, Dim::Keys(..))
                || !kind.parse::<ebo_binary::DType>().is_ok_and(|k| k.integer())
            {
                return Err("expected integer positional labels".into());
            }
            let actual = self.shape_of(labels).ok_or("unresolved label shape")?;
            self.shapes.same(&batch, &actual)?;
        } else {
            if let Some(actual) = literal_shape(site, 0)? {
                self.shapes.same(&batch, &actual)?;
            }
            let mut item = labels;
            for extent in &batch {
                let source = self.origins.get(&item).copied().unwrap_or(item);
                if let Some(len) = self.shapes.known_length(source) {
                    self.shapes
                        .same(std::slice::from_ref(extent), &[Dim::Known(len)])?;
                }
                let Some((name, parts)) = &self.nodes[self.root(item)] else {
                    return Err("unresolved label sequence".into());
                };
                if name != "List" || parts.len() != 1 {
                    return Err("labels must match the batch".into());
                }
                item = parts[0];
            }
            if matches!(classes, Dim::Keys(..)) {
                self.require_ground_key(item)?;
            } else {
                let int = self.make("Int", vec![]);
                self.unify(item, int)?;
                if batch.len() == 1 {
                    self.route_bounds(labels, &classes)
                }
                if batch.is_empty() {
                    let source = self.origins.get(&item).copied().unwrap_or(item);
                    self.shapes.sequence_index(
                        source,
                        self.shapes.size(&classes),
                        self.shapes.index_constant(source),
                    )?;
                }
            }
        }
        if let Some(check) = policy.get("valueCheck") {
            self.shapes.residuals.insert(check.into());
        }
        Ok(self.make(
            policy.get("resultKind").ok_or("missing class result")?,
            vec![],
        ))
    }
}

impl Signature {
    pub(in crate::static_check) fn reduction_site(&self, id: Id) -> Option<&Node> {
        self.types.reductions.get(&id)
    }
}
