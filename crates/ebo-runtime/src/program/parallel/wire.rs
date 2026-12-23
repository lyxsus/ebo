//! Share immutable values, never a session or a thread-local Rc. Matrix
//! transport preserves keyed cells. Proof observations and provenance
//! contractions are excluded by the planner, even on the CPU path.
use super::super::{Value, decode, encode};
use crate::{
    tensor::{Algebra, Axis, Relation},
    view::{FrozenGraph, FrozenSnapshot},
};
use ebo_core::Iri;
use serde_json::Value as Json;

pub(super) enum Wire {
    Portable(Json),
    Iri(Iri),
    Keys(Vec<Iri>),
    Graph(FrozenGraph),
    Snapshot(FrozenSnapshot),
    Matrix {
        rows: Axis,
        cols: Axis,
        algebra: Algebra,
        entries: Vec<((usize, usize), u64)>,
    },
}

impl Wire {
    pub(super) fn pack(v: Value) -> Result<Self, String> {
        match v {
            Value::Graph(data) => Ok(Self::Graph(FrozenGraph::capture(&data)?)),
            Value::Snapshot(view) => Ok(Self::Snapshot(FrozenSnapshot::capture(&view)?)),
            Value::Iri(i) => Ok(Self::Iri(i)),
            Value::List(items) if matches!(items.first(), Some(Value::Iri(_))) => {
                let keys = items
                    .into_iter()
                    .map(|v| match v {
                        Value::Iri(i) => Ok(i),
                        _ => Err("expected only IRIs on the axis"),
                    })
                    .collect::<Result<_, _>>()?;
                Ok(Self::Keys(keys))
            }
            Value::Tensor(t) => {
                if t.algebra() == Algebra::Provenance || !t.paths().is_empty() {
                    return Err("cannot discard provenance during matrix transfer".into());
                }
                Ok(Self::Matrix {
                    rows: t.rows().clone(),
                    cols: t.columns().ok_or("expected a matrix")?.clone(),
                    algebra: t.algebra(),
                    entries: t.entries().iter().map(|(&k, &v)| (k, v)).collect(),
                })
            }
            other => {
                let json = encode(other)?;
                // A fraction has a JSON form but would come back as an error.
                decode(json.clone()).map_err(|e| format!("nonportable task value: {e}"))?;
                if serde_json::to_vec(&json).map_err(|e| e.to_string())?.len() > 1 << 20 {
                    return Err("binding exceeds 1 MiB transfer limit".into());
                }
                Ok(Self::Portable(json))
            }
        }
    }

    pub(super) fn value(&self) -> Result<Value, String> {
        match self {
            Self::Portable(json) => decode(json.clone()),
            Self::Iri(i) => Ok(Value::Iri(i.clone())),
            Self::Keys(keys) => Ok(Value::List(keys.iter().cloned().map(Value::Iri).collect())),
            Self::Graph(data) => Ok(Value::Graph(data.restore())),
            Self::Snapshot(view) => Ok(Value::Snapshot(view.restore()?)),
            Self::Matrix {
                rows,
                cols,
                algebra,
                entries,
            } => {
                let m = Relation::new(
                    rows.clone(),
                    Some(cols.clone()),
                    *algebra,
                    entries.iter().copied(),
                )
                .map_err(|e| e.message)?;
                Ok(Value::Tensor(m.into()))
            }
        }
    }
}
