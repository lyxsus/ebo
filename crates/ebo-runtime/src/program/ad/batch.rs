//! A scalar row-mean is a sum of weighted chunk means. Save input handles,
//! the small first partials and a replay recipe. Never keep a chunk tape in
//! the enclosing arena. Reverse-over-reverse uses the transposed action of
//! the actual gradient program, without assuming a symmetric derivative.
use super::{
    super::{
        Instance,
        array::{Array, Result},
        binary, labeled,
    },
    Args, Engine, Env, Tape, Tree, Value, Var,
    graph::Rule,
    propagate::Mode,
};
use crate::tensor::{Axis, Precision};
use ebo_binary::Tensor;
use ebo_modules::BindingId;
use ebo_syntax::Node;
use std::{collections::BTreeMap, ops::Range, rc::Rc};

type Keys = Option<Rc<Axis>>;

/// Slice positional inputs by reference. Move only the requested rows if
/// storage is keyed differently. All fields share a single logical row order.
enum Rows {
    Leaf {
        data: Tensor,
        axes: labeled::Axes,
        order: Option<Vec<usize>>,
        physical: labeled::Axes,
    },
    Record(BTreeMap<String, Rows>),
    List(Vec<Rows>),
}
impl Rows {
    fn read(x: &Value, rows: &mut Option<(usize, Keys)>) -> Result<Self> {
        let (data, mut axes, physical) = match x {
            Value::Record(xs) => {
                return xs
                    .iter()
                    .map(|(k, v)| Ok((k.clone(), Self::read(v, rows)?)))
                    .collect::<Result<_>>()
                    .map(Self::Record);
            }
            Value::List(xs) => {
                return xs
                    .iter()
                    .map(|v| Self::read(v, rows))
                    .collect::<Result<_>>()
                    .map(Self::List);
            }
            Value::Dense(t) => (
                &**t,
                vec![None; t.shape().len()],
                vec![None; t.shape().len()],
            ),
            Value::Labeled(a) => {
                let (t, storage) = a.storage();
                (t, a.axes().clone(), storage.clone())
            }
            _ => {
                return Err(
                    "batchMean data must be fixed tensors, records or lists of tensors".into(),
                );
            }
        };
        let n = *data
            .shape()
            .first()
            .filter(|&&n| n > 0)
            .ok_or("batchMean requires a nonempty row axis")?;
        let (count, keys) = rows.get_or_insert_with(|| (n, axes[0].clone()));
        if n != *count {
            return Err("batchMean fields must have the same row count".into());
        }
        let order = labeled::permutation(&physical[0], keys)?;
        axes[0] = keys.clone();
        Ok(Self::Leaf {
            data: data.clone(),
            axes,
            order,
            physical,
        })
    }
    fn window(&self, r: Range<usize>) -> Result<Value> {
        Ok(match self {
            Self::Record(xs) => Value::Record(
                xs.iter()
                    .map(|(k, v)| Ok((k.clone(), v.window(r.clone())?)))
                    .collect::<Result<_>>()?,
            ),
            Self::List(xs) => Value::List(
                xs.iter()
                    .map(|v| v.window(r.clone()))
                    .collect::<Result<_>>()?,
            ),
            Self::Leaf {
                data,
                axes,
                physical,
                order,
            } => {
                let mut shape = data.shape().to_vec();
                shape[0] = r.len();
                if ebo_binary::elements(&shape)? > super::super::tensor_cells() {
                    return Err(
                        "batchMean chunk exceeds the tensor budget. Reduce chunkSize".into(),
                    );
                }
                let mut t = match order {
                    Some(ids) => data.gather(0, &ids[r.clone()])?,
                    None => data.slice(0, r.clone())?,
                };
                let mut axes = axes.clone();
                if let Some(keys) = &axes[0] {
                    axes[0] = Some(Rc::new(
                        keys.for_keys(keys.keys()[r].to_vec())
                            .map_err(|e| e.message)?,
                    ));
                }
                for i in 1..axes.len() {
                    if let Some(ids) = labeled::permutation(&physical[i], &axes[i])? {
                        t = t.gather(i, &ids)?;
                    }
                }
                labeled::wrap(t, axes)?
            }
        })
    }
}

struct Call {
    rows: Rows,
    n: usize,
    size: usize,
    loss: (Instance, BindingId),
    tree: Tree,
    leaves: Vec<Parameter>,
    site: Node,
    caller: Instance,
}
/// The gradient leaves are contiguous and share a single second-order
/// action. Only store integer node ids here, never an Rc to the outer tape.
pub(super) struct Block {
    pub(super) inputs: Vec<usize>,
    pub(super) start: usize,
    call: Call,
}

struct Mean {
    layout: super::array::Layout,
    data: Vec<f64>,
}
impl Mean {
    fn new(a: &Array) -> Self {
        Self {
            layout: a.layout.clone(),
            data: vec![0.; a.data.len()],
        }
    }
    fn add(&mut self, a: &Array, weight: f64) -> Result<()> {
        if self.layout != a.layout {
            return Err("batchMean chunk output dtype, shape or axis changed".into());
        }
        for (out, v) in self.data.iter_mut().zip(a.data.iter()) {
            *out += weight * v;
        }
        Ok(())
    }
    fn finish(self) -> Result<Array> {
        Array::new(self.layout, self.data)
    }
}

impl Call {
    /// A direction requests the linearization of the partials. No direction
    /// computes the value and (if needed) its first partials.
    fn sweep(
        &self,
        engine: &mut Engine,
        args: &[Array],
        direction: Option<(Mode, &[Array])>,
    ) -> Result<Vec<Array>> {
        let mut means: Vec<Mean> = Vec::new();
        let mut count = 0;
        for first in (0..self.n).step_by(self.size) {
            let end = first.saturating_add(self.size).min(self.n);
            let rows = self.rows.window(first..end)?;
            let mark = engine.ad_frames.len();
            let tape = Tape::new(engine.kernels.clone());
            let old = engine.tape.replace(tape.clone());
            engine.ad_depth += 1;
            engine.in_batch = true;
            engine.kernels.chunk();
            let result = self.chunk(engine, &tape, args, direction, rows);
            engine.in_batch = false;
            engine.ad_depth -= 1;
            engine.tape = old;
            engine.release_frames(mark);
            let result = result.map_err(|e| format!("batchMean rows {first}..{end}: {e}"))?;
            if means.is_empty() {
                means = result.iter().map(Mean::new).collect();
            }
            let weight = (end - first) as f64 / self.n as f64;
            for (acc, val) in means.iter_mut().zip(result.iter()) {
                acc.add(val, weight)?;
            }
            count += end - first;
        }
        debug_assert_eq!(count, self.n);
        means.into_iter().map(Mean::finish).collect()
    }

    fn chunk(
        &self,
        engine: &mut Engine,
        tape: &Tape,
        args: &[Array],
        direction: Option<(Mode, &[Array])>,
        rows: Value,
    ) -> Result<Vec<Array>> {
        let xs = args
            .iter()
            .cloned()
            .map(|a| tape.literal(a))
            .collect::<Result<Vec<_>>>()?;
        let params = self.tree.build_with(&|i| {
            Ok(match &self.leaves[i] {
                Parameter::Active(j) => Value::Tracked(Box::new(xs[*j].clone())),
                Parameter::Fixed(v) => v.clone(),
            })
        })?;
        let args = Args {
            positional: vec![self.site.clone(), self.site.clone()],
            named: BTreeMap::new(),
        };
        let frame = Env {
            instance: self.caller,
            ..Env::default()
        };
        let f = Value::Function(self.loss.0, self.loss.1);
        let y = engine
            .invoke(&frame, &self.site, f, &args, Some(vec![params, rows]))
            .map_err(|e| e.to_string())?;
        let y = tape.read(&y, xs.first().map_or(Precision::Float64, |x| x.layout().p))?;
        if y.layout().rank() != 0 {
            return Err("batchMean loss must return a scalar mean".into());
        }
        if xs.is_empty() {
            return Ok(vec![y.array()]);
        }
        let g = tape.propagate(
            &xs,
            std::slice::from_ref(&y),
            &[y.full(1.)?],
            Mode::Reverse,
            engine,
        )?;
        if let Some((mode, v)) = direction {
            let dirs = v
                .iter()
                .cloned()
                .map(|a| tape.literal(a))
                .collect::<Result<Vec<_>>>()?;
            let h = tape.propagate(&xs, &g, &dirs, mode, engine)?;
            return Ok(h.iter().map(Var::array).collect());
        }
        Ok(std::iter::once(y.array())
            .chain(g.iter().map(Var::array))
            .collect())
    }
}

impl Block {
    pub(super) fn action(
        &self,
        engine: &mut Engine,
        tape: &Tape,
        mode: Mode,
        d: &[Option<Var>],
    ) -> Result<Vec<Var>> {
        let args = self
            .inputs
            .iter()
            .map(|&i| tape.get(i).array())
            .collect::<Vec<_>>();
        let mut origins = self.inputs.clone();
        let direction = self
            .inputs
            .iter()
            .enumerate()
            .map(|(i, &id)| {
                let index = match mode {
                    Mode::Forward => id,
                    Mode::Reverse => self.start + i,
                };
                match d.get(index).and_then(Option::as_ref) {
                    Some(seed) => {
                        origins.push(seed.id);
                        Ok(seed.array())
                    }
                    None => args[i].map(|_| 0.),
                }
            })
            .collect::<Result<Vec<_>>>()?;
        let result = self.call.sweep(engine, &args, Some((mode, &direction)))?;
        let origins: Rc<[usize]> = origins.into();
        result
            .into_iter()
            .map(|x| tape.push(x, Rule::Second(origins.clone())))
            .collect()
    }
}

// Replaying a tuple containing one active leaf must not differentiate
// its other fields. Holding a tracked value here would also create an
// outer tape -> block -> tape cycle.
enum Parameter {
    Active(usize),
    Fixed(Value),
}

impl Engine<'_> {
    /// Drop lexical block caches retaining a temporary tape after its
    /// numerical outputs have been read. Keep closed module constants.
    pub(super) fn release_frames(&mut self, mark: usize) {
        let frames = &self.ad_frames[mark..];
        if frames.is_empty() {
            return;
        }
        let drop = |id: &Instance| frames.binary_search(id).is_ok();
        self.captures.retain(|id, _| !drop(id));
        self.datasets.retain(|id, _| !drop(id));
        self.cache.retain(|(id, _), _| !drop(id));
        self.opened.retain(|(id, _), _| !drop(id));
        while self.instances.len() > self.program.modules().len()
            && drop(&(self.instances.len() - 1))
        {
            self.instances.pop();
        }
        self.ad_frames.truncate(mark);
    }

    pub(super) fn batch_mean(
        &mut self,
        env: &Env,
        site: &Node,
        xs: &[Value],
        size: &Value,
    ) -> Result<Value> {
        if self.in_batch || self.differentiating {
            return Err("batchMean cannot nest chunk schedulers or use a scalar probe".into());
        }
        let Value::Function(instance, id) = xs[0] else {
            return Err("batchMean expects a declared binary loss(params, rows)".into());
        };
        if self
            .program
            .module(self.module_of(instance))
            .parent
            .is_some()
        {
            return Err(
                "batchMean requires a module-level loss. Pass active captures in params".into(),
            );
        }
        let size = binary::integer(size)?;
        if size == 0 {
            return Err("batchMean requires positive chunkSize".into());
        }
        let mut rows = None;
        let data = Rows::read(&xs[2], &mut rows)?;
        let n = rows.ok_or("batchMean data has no row axis")?.0;
        if n.div_ceil(size) > 65536 {
            return Err("batchMean exceeds 65536 chunks".into());
        }
        let tape = self.tape.clone().unwrap_or_default();
        let mut params = Vec::new();
        let mut leaves = Vec::new();
        let tree = Tree::from_value(&xs[1], &mut |x| {
            let idx = leaves.len();
            leaves.push(match x {
                Value::Tracked(v) => {
                    if !tape.same(&v.tape) {
                        return Err("differentiation scope mismatch".into());
                    }
                    let j = params.len();
                    params.push(v.clone());
                    Parameter::Active(j)
                }
                Value::Quantized(_) | Value::Dense(_) => Parameter::Fixed(x.clone()),
                Value::Labeled(a) => {
                    Parameter::Fixed(labeled::wrap(a.positional()?, a.axes().clone())?)
                }
                _ => {
                    Array::read(x, Precision::Float64)?;
                    Parameter::Fixed(x.clone())
                }
            });
            Ok(idx)
        })?;
        if leaves.is_empty() {
            return Err("batchMean requires nonempty parameters".into());
        }
        let call = Call {
            rows: data,
            n,
            size,
            loss: (instance, id),
            tree,
            leaves,
            site: site.clone(),
            caller: self.module_of(env.instance),
        };
        let arrays = params.iter().map(|p| p.array()).collect::<Vec<_>>();
        let mut result = call.sweep(self, &arrays, None)?.into_iter();
        let value = result.next().unwrap();
        if params.is_empty() {
            return value.value();
        }
        let block = Rc::new(Block {
            inputs: params.iter().map(|v| v.id).collect(),
            start: tape.next(),
            call,
        });
        for g in result {
            tape.push(g, Rule::Partial(block.clone()))?;
        }
        tape.push(value, Rule::Mean(block))
            .map(|v| Value::Tracked(Box::new(v)))
    }
}
