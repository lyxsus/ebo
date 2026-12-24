//! A feature table is a finite family of independent cell observations.
//! Conversion to dense bytes is a checked elimination of the cell states.
//! Absence needs evidence. Unresolved acquisition is never a numerical value.
mod compute;
mod contract;
mod operations;
use super::{
    Engine, Env, Value, ad, binary, labeled, ordered,
    traversal::{Issue, Traversal},
};
use crate::{Ground, datatype, tensor::Axis, view::View};
use ebo_binary::{DType, Scalar, Tensor};
use ebo_syntax::{Kind, Node};
use std::{collections::BTreeMap, rc::Rc};
type Checked<T> = std::result::Result<T, String>;

pub(crate) fn optional(index: &Node) -> bool {
    index
        .children_with_tokens()
        .any(|t| t.kind() == Kind::Question)
}

pub(super) fn signature(name: &str) -> Option<(usize, &'static [&'static str])> {
    Some(match name {
        "completeRows" | "present" | "featureChanges" => (1, &[]),
        "fill" | "featurize" | "resolveCells" => (2, &[]),
        "categorical" => (2, &["unknown"]),
        "cellEvidence" | "refreshFeatures" => (3, &[]),
        _ => return None,
    })
}

#[derive(Clone)]
enum State {
    Known(Value),
    Absent,
    Pending(Issue, String),
}

impl State {
    fn name(&self) -> &'static str {
        match self {
            Self::Known(_) => "present",
            Self::Absent => "absent",
            Self::Pending(k, _) => k.name(),
        }
    }
    fn invalid(reason: impl Into<String>) -> Self {
        Self::Pending(Issue::Invalid, reason.into())
    }
    fn observed(value: Value) -> Self {
        let Value::Traversal(path) = &value else {
            return Self::Known(value);
        };
        if path.projection.is_some() {
            return Self::invalid("a nested projection is not a scalar");
        }
        if !path.valid() || path.keys.len() > 1 {
            let values = path
                .keys
                .keys()
                .take(3)
                .map(Ground::text)
                .collect::<Vec<_>>()
                .join(", ");
            return Self::invalid(format!(
                "expected one valid endpoint at {}, got {} ({values}) {:?}",
                path.label,
                path.keys.len(),
                path.obligations
            ));
        }
        if let Some((kind, reasons)) = path.obligations.last_key_value() {
            return Self::Pending(*kind, format!("{} {:?}", path.label, reasons));
        }
        if let Some(op) = path.operation {
            return Self::invalid(format!("unresolved {op} at {}", path.label));
        }
        match path.keys.first_key_value() {
            None => Self::Absent,
            Some((term, _)) => Self::Known(path.endpoint(term)),
        }
    }
    fn cast(&self, dtype: DType) -> Self {
        let Self::Known(v) = self else {
            return self.clone();
        };
        if let Value::Tracked(x) = v {
            let layout = x.layout();
            if !layout.shape.is_empty()
                || !dtype.float()
                || dtype.bits()
                    != match layout.p {
                        crate::tensor::Precision::Float32 => 32,
                        _ => 64,
                    }
            {
                return Self::invalid(
                    "tracked feature requires a scalar of the requested precision",
                );
            }
            return self.clone();
        }
        match number(v)
            .and_then(|x| dtype.round_scalar(x))
            .and_then(|x| binary::scalar_value(dtype, x))
        {
            Ok(value) => Self::Known(value),
            Err(e) => Self::invalid(e),
        }
    }
}
fn number(v: &Value) -> Checked<Scalar> {
    use oxrdf::vocab::{rdf, xsd};
    let Value::Term(term) = v else {
        return binary::scalar(v);
    };
    let invalid = || {
        format!(
            "expected an explicitly typed finite numeric or Boolean literal, got {}",
            term.text()
        )
    };
    let lit = datatype::literal(term).ok_or_else(invalid)?;
    let dt = lit.datatype();
    if !datatype::supported(dt.as_str()) || !datatype::accepts(term, dt.as_str()) {
        return Err(invalid());
    }
    let text = lit.value();
    match dt {
        xsd::STRING | rdf::LANG_STRING | rdf::DIR_LANG_STRING => Err(invalid()),
        xsd::BOOLEAN => Ok(Scalar::Bool(matches!(text, "true" | "1"))),
        xsd::FLOAT => text
            .parse::<f32>()
            .map(|x| Scalar::Float(x.into()))
            .map_err(|_| invalid()),
        xsd::DECIMAL | xsd::DOUBLE => text
            .parse::<f64>()
            .map(Scalar::Float)
            .map_err(|_| invalid()),
        _ => text.parse::<i128>().map(Scalar::Int).map_err(|_| invalid()),
    }
}

/// The current numeric value can differ from an original observation.
/// Keep origin typed so no label supplied by a user can impersonate a fill.
#[derive(Clone)]
enum Origin {
    Relation(String),
    Observation(String),
    Fill(String),
}

impl Origin {
    fn description(&self) -> &str {
        match self {
            Self::Relation(s) | Self::Observation(s) | Self::Fill(s) => s,
        }
    }
}

#[derive(Clone)]
struct Cell {
    state: State,
    evidence: Vec<Rc<Traversal>>,
    /// Optional observation or explicit fill, separate from graph evidence.
    origin: Option<Origin>,
}
impl Cell {
    fn imputed(&self) -> bool {
        matches!(self.origin, Some(Origin::Fill(_)))
    }
    fn observed(value: Value, mut evidence: Vec<Rc<Traversal>>) -> Self {
        if let Value::Traversal(path) = &value
            && !evidence.iter().any(|d| Rc::ptr_eq(d, path))
        {
            evidence.push(path.clone())
        }
        Self {
            state: State::observed(value),
            evidence,
            origin: None,
        }
    }
}

/// A bounded row-major observation table. Both dimensions carry semantic keys.
#[derive(Clone)]
pub struct Cells {
    axes: [Rc<Axis>; 2],
    view: Rc<View>,
    cells: Vec<Cell>,
    dtype: Option<DType>,
    changes: Vec<(Ground, Ground)>,
    computed: Option<Rc<compute::Columns>>,
}
impl Traversal {
    pub(in crate::program) fn axis(&self) -> Checked<Rc<Axis>> {
        if !self.complete() || !self.valid() || self.operation.is_some() {
            return Err(format!("incomplete driving keys at {}", self.label));
        }
        self.keys.keys().try_for_each(ordered::stable)?;
        Axis::new(
            "rdf",
            self.keys.keys().cloned().collect(),
            self.view.identity(),
        )
        .and_then(|a| a.in_view(&self.view))
        .map(Rc::new)
        .map_err(|e| e.message)
    }
}
impl Cells {
    pub fn axis_values(&self) -> Value {
        Value::List(self.axes.iter().cloned().map(Value::Axis).collect())
    }
    pub fn shape(&self) -> [usize; 2] {
        self.axes.each_ref().map(|a| a.keys().len())
    }
    pub fn dtype(&self) -> Option<DType> {
        self.dtype
    }
    pub(in crate::program) fn scoring_context(&self) -> serde_json::Value {
        self.view.coverage()
    }
    /// Stable input identity for training artifacts. RDF keys, source order,
    /// the selected observation profile and per-cell imputation survive a
    /// checkout move. Local scope handles themselves never leave the process.
    pub(in crate::program) fn input_revision(&self) -> Checked<String> {
        use ebo_modules::content_id;
        let asserted = content_id(self.view.data.dataset.to_ebo().as_bytes());
        let axes = self.axes.each_ref().map(|a| {
            (
                a.space(),
                a.keys().iter().map(Ground::text).collect::<Vec<_>>(),
            )
        });
        let origins = self
            .cells
            .iter()
            .map(|c| c.origin.as_ref().map(Origin::description))
            .collect::<Vec<_>>();
        super::session::digest(&(
            "ebo-feature-input/1",
            asserted,
            self.view.coverage(),
            axes,
            origins,
        ))
    }
    pub fn snapshot(&self) -> &str {
        self.view.identity()
    }
    pub fn entries(&self) -> impl Iterator<Item = (&'static str, Option<&Value>, Option<&str>)> {
        self.cells.iter().map(|c| match &c.state {
            State::Known(x) => ("present", Some(x), None),
            State::Absent => ("absent", None, None),
            State::Pending(issue, msg) => (issue.name(), None, Some(msg.as_str())),
        })
    }
    fn new(axes: [Rc<Axis>; 2], view: Rc<View>, cells: Vec<Cell>) -> Checked<Self> {
        let len = capacity(&axes)?;
        if cells.len() != len {
            return Err(format!("expected {len} cells, got {}", cells.len()));
        }
        Ok(Self {
            axes,
            view,
            cells,
            dtype: None,
            changes: Vec::new(),
            computed: None,
        })
    }
    fn key(&self, i: usize) -> (&Ground, &Ground) {
        let n = self.axes[1].keys().len();
        (&self.axes[0].keys()[i / n], &self.axes[1].keys()[i % n])
    }
    fn describe(&self, i: usize, reason: &str) -> String {
        let (r, c) = self.key(i);
        let paths = self.cells[i]
            .evidence
            .iter()
            .map(|x| x.label.as_str())
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "row {}, field {} at {} ({paths}): {reason}",
            r.text(),
            c.text(),
            self.view.identity()
        )
    }
    fn position(&self, keys: &[Value]) -> Checked<usize> {
        if keys.len() != 2 {
            return Err("select a feature using [rowKey, fieldKey]".into());
        }
        let mut index = 0;
        for (k, a) in keys.iter().zip(&self.axes) {
            let key = k.as_ground().ok_or("expected RDF key")?;
            index = index * a.keys().len()
                + a.keys()
                    .iter()
                    .position(|t| *t == key)
                    .ok_or_else(|| format!("missing key {}", key.text()))?;
        }
        Ok(index)
    }
    fn value(&self, i: usize) -> Checked<Value> {
        match &self.cells[i].state {
            State::Known(x) => Ok(x.clone()),
            State::Absent => Err(self.describe(
                i,
                "proven absence. Supply an explicit fill or filter the row",
            )),
            State::Pending(k, msg) => Err(self.describe(i, &format!("{}: {msg}", k.name()))),
        }
    }
    pub(in crate::program) fn index(&self, keys: &[Value]) -> Checked<Value> {
        self.value(self.position(keys)?)
    }
    pub(in crate::program) fn unsettled(&self) -> String {
        (0..self.cells.len())
            .find_map(|i| self.value(i).err())
            .unwrap_or_else(|| "keyed scoring requires a strict tensor or explicit fill".into())
    }
    fn dense(self) -> Checked<Value> {
        let dtype = self.dtype.ok_or("missing tensor element type")?;
        let shape = self.shape().to_vec();
        let axes = self.axes.iter().cloned().map(Some).collect();
        let values = (0..self.cells.len())
            .map(|i| self.value(i))
            .collect::<Checked<Vec<_>>>()?;
        if ad::tracked(&values) {
            return ad::feature_stack(&values, shape, axes);
        }
        let scalars = values
            .iter()
            .map(binary::scalar)
            .collect::<Checked<Vec<_>>>()?;
        let tensor = Tensor::from_values(dtype, shape, &scalars)?;
        let Value::Labeled(mut x) = labeled::wrap(tensor, axes)? else {
            unreachable!()
        };
        Rc::make_mut(&mut x).features = Some(Rc::new(self));
        Ok(Value::Labeled(x))
    }
    fn settle(self) -> Checked<Value> {
        if self
            .cells
            .iter()
            .all(|c| matches!(c.state, State::Known(_)))
        {
            self.dense()
        } else {
            Ok(Value::Cells(Rc::new(self)))
        }
    }
    fn evidence(&self, keys: &[Value]) -> Checked<Value> {
        let i = self.position(keys)?;
        let cell = &self.cells[i];
        let mut record = BTreeMap::from([
            ("status".to_owned(), Value::String(cell.state.name().into())),
            ("snapshot".into(), Value::String(self.snapshot().into())),
            ("row".into(), keys[0].clone()),
            ("field".into(), keys[1].clone()),
            (
                "paths".into(),
                Value::List(
                    cell.evidence
                        .iter()
                        .map(|p| {
                            let mut q = p.clone();
                            Rc::make_mut(&mut q).explain = true;
                            Value::Traversal(q)
                        })
                        .collect(),
                ),
            ),
        ]);
        if let Some(source) = &cell.origin {
            record.insert("source".into(), Value::String(source.description().into()));
            record.insert("imputed".into(), Value::Bool(cell.imputed()));
        }
        if let State::Pending(_, why) = &cell.state {
            record.insert("reason".into(), Value::String(why.clone().into()));
        }
        Ok(Value::Record(record.into()))
    }
}
fn capacity(axes: &[Rc<Axis>; 2]) -> Checked<usize> {
    let size = axes[0].keys().len().saturating_mul(axes[1].keys().len());
    if size > super::neural::LIMIT {
        return Err("feature materialization exceeds the element budget".into());
    }
    Ok(size)
}
