//! MLX affine Q4, group size 32 or 64. Preserve the raw metadata for export,
//! including its dtype. Validate once, decode only a group at a time.
use super::{
    Array, Encoding, Json, Layout, Precision, Result, Scalar, Tensor, Value, Weight, json, labeled,
    session,
};
use crate::program::neural::LIMIT;
use std::cell::OnceCell;

/// MLX CPU and Metal differ on some halfway cases. Keep file creation
/// reproducible by making the tie policy independent of device selection.
#[derive(Clone, Copy)]
pub(in crate::program) enum Rounding {
    NearestEven,
    NearestAway,
}
impl Rounding {
    pub(in crate::program) fn parse(value: Option<&Value>) -> Result<Self> {
        match value {
            None => Ok(Self::NearestEven),
            Some(Value::String(s)) if s == "nearestEven" => Ok(Self::NearestEven),
            Some(Value::String(s)) if s == "nearestAway" => Ok(Self::NearestAway),
            _ => Err("affine rounding expects nearestEven or nearestAway".into()),
        }
    }
    fn round(self, v: f32) -> f32 {
        match self {
            Self::NearestEven => v.round_ties_even(),
            Self::NearestAway => v.round(),
        }
    }
}

pub(super) struct Affine {
    pub(super) group: usize,
    pub(super) scales: Tensor,
    pub(super) offsets: Tensor,
    params: Vec<[f32; 2]>,
    identity: OnceCell<Json>,
    #[cfg(all(feature = "metal", target_os = "macos"))]
    gpu: OnceCell<crate::neural::device::Packed4>,
    // The archive holding the codes and their byte position in it.
    #[cfg(all(feature = "metal", target_os = "macos"))]
    home: Option<(Shared, usize)>,
}
/// One archive's bytes as Metal sees them, opened on first use and shared by
/// every weight inside it. None records storage Metal cannot read in place.
#[cfg(all(feature = "metal", target_os = "macos"))]
#[derive(Clone)]
struct Shared {
    file: ebo_binary::Bytes,
    view: Rc<OnceCell<Option<Rc<crate::neural::device::Mapped>>>>,
}
#[cfg(all(feature = "metal", target_os = "macos"))]
impl Shared {
    fn open(&self) -> Result<Option<Rc<crate::neural::device::Mapped>>> {
        if let Some(view) = self.view.get() {
            return Ok(view.clone());
        }
        let view = crate::neural::device::Mapped::open(&self.file)?.map(Rc::new);
        Ok(self.view.get_or_init(|| view).clone())
    }
}

fn floating(t: &Tensor) -> bool {
    t.dtype().float() && t.dtype().bits() <= 32
}
fn scalar(t: &Tensor, i: usize) -> Result<f32> {
    match t.get(i)? {
        Scalar::Float(x) if x.is_finite() => Ok(x as f32),
        _ => Err(format!("requires finite floating values at index {i}")),
    }
}

fn logical(group: usize, n: usize, k: usize, axes: labeled::Axes) -> Result<Layout> {
    if n == 0 || k == 0 || !k.is_multiple_of(group) || n > LIMIT || k > LIMIT {
        return Err("affine Int4 expects [out,in] with nonzero axes and in divisible by 32 or 64 according to groupSize".into());
    }
    // This describes an external packed matrix. No Array is constructed
    // from this layout until the dense element guard is checked separately.
    let shape = vec![n, k];
    ebo_binary::elements(&shape)?;
    Ok(Layout {
        shape,
        axes,
        p: Precision::Float32,
    })
}

impl Weight {
    pub(in crate::program) fn affine(&self) -> bool {
        matches!(self.encoding, Encoding::Affine(_))
    }

    pub(in crate::program) fn load_affine(
        codes: &Tensor,
        scales: &Value,
        offsets: &Value,
        axes: Option<&Value>,
        group: usize,
    ) -> Result<Self> {
        let (&[n, words], Value::Dense(scales), Value::Dense(offsets)) =
            (codes.shape(), scales, offsets)
        else {
            return Err(
                "expected packed UInt32 matrix, scales and offsets as frozen tensors".into(),
            );
        };
        if codes.dtype() != "UInt32".parse()? || !words.is_multiple_of(group / 8) {
            return Err(
                "affine Int4 requires UInt32[out,in/8] with four or eight words per group of 32 or 64".into(),
            );
        }
        let k = words.checked_mul(8).ok_or("affine column count overflow")?;
        let axes = match axes {
            None => vec![None; 2],
            Some(Value::List(xs)) => {
                let (dims, axes) = labeled::dimensions(xs)?;
                if dims != [n, k] {
                    return Err("affine axes must match the logical [out,in] shape".into());
                }
                axes
            }
            _ => return Err("expected weight axes".into()),
        };
        let layout = logical(group, n, k, axes)?;
        if !floating(scales)
            || scales.dtype() != offsets.dtype()
            || scales.shape() != [n, k / group]
            || offsets.shape() != scales.shape()
        {
            return Err("affine scales and offsets must share shape [out,in/groupSize] (32 or 64) and dtype Float32, Float16 or BFloat16".into());
        }
        let mut params = Vec::new();
        params
            .try_reserve_exact(scales.len())
            .map_err(|_| "affine metadata too large")?;
        for i in 0..scales.len() {
            let s = scalar(scales, i)?;
            let b = scalar(offsets, i)?;
            // Signed scales are valid. In particular MLX often stores a
            // negative scale. Both endpoints must be safe in compute dtype.
            if !(15.0 * s + b).is_finite() {
                return Err(format!("nonfinite affine value in group {i}"));
            }
            params.push([s, b]);
        }
        Ok(Self {
            codes: codes.clone(),
            layout,
            encoding: Encoding::Affine(Box::new(Affine {
                group,
                scales: *scales.clone(),
                offsets: *offsets.clone(),
                params,
                identity: OnceCell::new(),
                #[cfg(all(feature = "metal", target_os = "macos"))]
                gpu: OnceCell::new(),
                #[cfg(all(feature = "metal", target_os = "macos"))]
                home: None,
            })),
        })
    }

    /// Encode the finite input group by anchoring the larger-magnitude
    /// endpoint, shifting the scale so a code can represent zero.
    pub(in crate::program) fn pack_affine(
        value: &Value,
        rounding: Rounding,
        group: usize,
    ) -> Result<Self> {
        let t;
        let (x, axes) = match value {
            Value::Dense(x) => (&**x, vec![None; 2]),
            Value::Labeled(a) => {
                t = a.positional()?;
                (&t, a.axes().clone())
            }
            _ => return Err("expected a frozen floating matrix".into()),
        };
        let &[n, k] = x.shape() else {
            return Err("affine quantization needs a matrix".into());
        };
        let layout = logical(group, n, k, axes)?;
        if !floating(x) {
            return Err("affine input dtype must be Float32, Float16 or BFloat16".into());
        }
        let mut codes = Vec::new();
        codes
            .try_reserve_exact(x.len() / 2)
            .map_err(|_| "affine codes too large")?;
        let mut scales = Vec::with_capacity(x.len() / group);
        let mut offsets = Vec::with_capacity(x.len() / group);
        let mut values = vec![0f32; group];
        for base in (0..x.len()).step_by(group) {
            for (i, v) in values.iter_mut().enumerate() {
                *v = scalar(x, base + i)?;
            }
            let lo = values.iter().copied().fold(f32::INFINITY, f32::min);
            let hi = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            let step = ((hi - lo) / 15.).max(1e-7);
            if !step.is_finite() {
                return Err("affine quantization range overflow".into());
            }
            let (edge, initial) = if lo.abs() > hi.abs() {
                (lo, step)
            } else {
                (hi, -step)
            };
            let zero = rounding.round(edge / initial);
            let (s, b) = if zero == 0. {
                (initial, 0.)
            } else {
                (edge / zero, edge)
            };
            if !s.is_finite() || s == 0. {
                return Err("affine quantization scale overflow".into());
            }
            let nibble = |v: f32| rounding.round((v - b) / s).clamp(0., 15.) as u8;
            codes.extend(
                values
                    .chunks_exact(2)
                    .map(|pair| nibble(pair[0]) | (nibble(pair[1]) << 4)),
            );
            scales.push(Scalar::Float(s.into()));
            offsets.push(Scalar::Float(b.into()));
        }
        let metadata = |values: &[Scalar]| {
            Tensor::from_values(x.dtype(), vec![n, k / group], values)
                .map(|v| Value::Dense(Box::new(v)))
        };
        let words = Tensor::new("UInt32".parse()?, vec![n, k / 8], codes.into())?;
        let mut result = Self::load_affine(
            &words,
            &metadata(&scales)?,
            &metadata(&offsets)?,
            None,
            group,
        )?;
        result.layout = layout;
        Ok(result)
    }

    pub(super) fn affine_identity(&self) -> Result<Json> {
        let Encoding::Affine(a) = &self.encoding else {
            unreachable!()
        };
        if let Some(id) = a.identity.get() {
            return Ok(id.clone());
        }
        let axes = session::wire(&self.axes())?;
        Ok(a.identity.get_or_init(|| json!({
            "weight": self.describe(), "axes": axes, "codesSha256":self.codes.bytes().sha256(),
            "scalesSha256":a.scales.bytes().sha256(), "offsetsSha256":a.offsets.bytes().sha256(),
        })).clone())
    }
    /// Frozen embedding lookup. The route denotes output positions and
    /// may repeat. Only the demanded affine rows are decoded.
    pub(in crate::program) fn gather(&self, ids: &[usize]) -> Result<Value> {
        let (rows, width) = (self.layout.shape[0], self.layout.shape[1]);
        if self.layout.axes[0].is_some() {
            return Err("packed gather requires a positional row axis".into());
        }
        if ids.iter().any(|&i| i >= rows) {
            return Err("gather index out of bounds".into());
        }
        let layout = Layout::new(
            vec![ids.len(), width],
            self.layout.axes.clone(),
            self.layout.p,
        )?;
        let mut values = Vec::with_capacity(layout.len());
        match &self.encoding {
            Encoding::Affine(a) => {
                let raw = self.codes.bytes();
                for i in ids {
                    let group = a.group;
                    let start = i * width / group;
                    for index in start..start + width / group {
                        let packed = &raw.as_slice()[index * group / 2..(index + 1) * group / 2];
                        values.extend(decode(packed, a.params[index]).map(f64::from));
                    }
                }
            }
            Encoding::Symmetric(scales) => {
                for &i in ids {
                    for j in i * width..(i + 1) * width {
                        let Scalar::Int(code) = self.codes.get(j)? else {
                            unreachable!()
                        };
                        values.push(code as f64 * scales.data.at(i));
                    }
                }
            }
        }
        Array::new(layout, values)?.value()
    }

    pub(super) fn expand_affine(&self) -> Result<Array> {
        let Encoding::Affine(a) = &self.encoding else {
            unreachable!()
        };
        let out = Layout::new(self.layout.shape.clone(), self.layout.axes.clone(), self.layout.p)
            .map_err(|_| "dense dequantization exceeds element budget. Use linear or lora on the packed weight")?;
        let mut values = Vec::with_capacity(out.len());
        let bytes = self.codes.bytes();
        let group = a.group;
        for (codes, &params) in bytes.as_slice().chunks_exact(group / 2).zip(&a.params) {
            values.extend(decode(codes, params).map(f64::from));
        }
        Array::new(out, values)
    }

    pub(in crate::program) fn affine_product(
        &self,
        x: &Array,
        reverse: bool,
        metal: bool,
    ) -> Result<(Array, bool, Option<usize>)> {
        let Encoding::Affine(a) = &self.encoding else {
            return Err("expected a groupwise affine matrix".into());
        };
        let i = usize::from(!reverse);
        let l = &self.layout;
        let (k, n) = (l.shape[i], l.shape[1 - i]);
        if x.layout.p != l.p
            || x.layout.shape.last() != Some(&k)
            || x.layout.axes.last() != Some(&l.axes[i])
        {
            return Err(format!(
                "affine projection expects aligned Float32 input with last axis {k}"
            ));
        }
        let mut dims = x.layout.shape.clone();
        let mut axes = x.layout.axes.clone();
        *dims.last_mut().unwrap() = n;
        *axes.last_mut().unwrap() = l.axes[1 - i].clone();
        let out = Layout::new(dims, axes, l.p)?;
        if out.len().saturating_mul(k) > 1usize << 31 {
            return Err("packed matrix product exceeds work budget. Split the input batch".into());
        }
        let bytes = self.codes.bytes();
        let input = x.data.narrow();
        let mut output = vec![0f32; out.len()];
        let (uploaded, scratch) = if metal && !output.is_empty() {
            #[cfg(all(feature = "metal", target_os = "macos"))]
            {
                let fresh = a.gpu.get().is_none();
                if fresh {
                    let packed = crate::neural::device::Packed4::upload(
                        l.shape[0],
                        l.shape[1],
                        bytes.as_slice(),
                        &a.params,
                        match &a.home {
                            Some((shared, offset)) => shared.open()?.map(|file| (file, *offset)),
                            None => None,
                        },
                    )?;
                    let _ = a.gpu.set(packed);
                }
                let bytes = a.gpu.get().unwrap().project(&input, &mut output, reverse)?;
                (fresh, Some(bytes))
            }
            #[cfg(not(all(feature = "metal", target_os = "macos")))]
            return Err(crate::neural::device::metal_unavailable("Metal requires macOS").into());
        } else {
            for (xrow, yrow) in input.chunks_exact(k).zip(output.chunks_exact_mut(n)) {
                let group = a.group;
                let groups = l.shape[1] / group;
                for (index, (packed, &params)) in bytes
                    .as_slice()
                    .chunks_exact(group / 2)
                    .zip(&a.params)
                    .enumerate()
                {
                    let row = index / groups;
                    let start = (index % groups) * group;
                    let w = decode(packed, params);
                    if reverse {
                        for (y, v) in yrow[start..start + group].iter_mut().zip(w) {
                            *y += xrow[row] * v;
                        }
                    } else {
                        let mut sum = yrow[row];
                        for (x, v) in xrow[start..start + group].iter().zip(w) {
                            sum += x * v;
                        }
                        yrow[row] = sum;
                    }
                }
            }
            (false, None)
        };
        Ok((
            Array::new(out, output.into_iter().map(f64::from).collect())?,
            uploaded,
            scratch,
        ))
    }
}

#[inline]
fn decode(packed: &[u8], [s, b]: [f32; 2]) -> impl Iterator<Item = f32> + '_ {
    packed
        .iter()
        .flat_map(move |&c| [f32::from(c & 15) * s + b, f32::from(c >> 4) * s + b])
}
// Cache only handles whose three arrays are views into this linked
// program's immutable archives. Never retain observations, trainable
// parameters or dynamic key identities across independent trajectories.
use std::{cell::RefCell, collections::VecDeque, rc::Rc};
// Cap cross-session retention, including a possible Metal copy. The
// immutable archive mapping itself belongs to the linked program.
/// A bounded cache of validated packed weights from immutable archives.
/// It stores no activation, gradient, observation or authorization.
#[derive(Clone)]
pub struct ModelCache(Rc<RefCell<Pool>>);
struct Pool {
    archives: Vec<ebo_binary::Bytes>,
    loaded: VecDeque<(Rc<Weight>, usize)>,
    reserved: usize,
    limit: usize,
    hits: usize,
    misses: usize,
    // One entry per archive, in the same order.
    #[cfg(all(feature = "metal", target_os = "macos"))]
    mapped: Vec<Shared>,
    // Matrices that Metal cannot address in the file, uploaded once. Their
    // bytes count toward the limit.
    #[cfg(all(feature = "metal", target_os = "macos"))]
    copies: Vec<(Tensor, crate::neural::device::Mapped)>,
    in_place: usize,
    from_copies: usize,
}
impl super::super::Engine<'_> {
    pub fn use_model_cache(&mut self, pool: &ModelCache) {
        self.kernels.weights = Some(pool.clone());
    }
}
impl ModelCache {
    pub fn for_program(program: &ebo_modules::Program, bytes: usize) -> Self {
        Self::new(
            program.modules().iter().filter_map(|m| m.source.archive()),
            bytes,
        )
    }
    /// Limit the sum of decoded metadata and possible device copies.
    /// Snapshots already held by the calling host are excluded.
    pub fn new<'a>(files: impl IntoIterator<Item = &'a ebo_binary::Archive>, limit: usize) -> Self {
        let archives: Vec<_> = files
            .into_iter()
            .flat_map(|a| a.storage().cloned())
            .collect();
        Self(Rc::new(RefCell::new(Pool {
            #[cfg(all(feature = "metal", target_os = "macos"))]
            mapped: archives
                .iter()
                .map(|file| Shared {
                    file: file.clone(),
                    view: Rc::default(),
                })
                .collect(),
            archives,
            limit,
            loaded: VecDeque::new(),
            reserved: 0,
            hits: 0,
            misses: 0,
            #[cfg(all(feature = "metal", target_os = "macos"))]
            copies: Vec::new(),
            in_place: 0,
            from_copies: 0,
        })))
    }
    pub(in crate::program) fn report(&self) -> Json {
        let pool = self.0.borrow();
        json!({
            "resident": pool.loaded.len(),
            "reservedBytes": pool.reserved,
            "limitBytes": pool.limit,
            "created": pool.misses,
            "reused": pool.hits,
            "projectedInPlace": pool.in_place,
            "projectedFromCopies": pool.from_copies
        })
    }
    /// Multiply by a checkpoint matrix that stays on the device between calls.
    /// It is read inside the mapped file when Metal can address it there, and
    /// otherwise uploaded once within the limit. Returns false for any tensor
    /// that is not an FP32 or BF16 matrix from the archive or does not fit.
    #[cfg(all(feature = "metal", target_os = "macos"))]
    pub(in crate::program) fn project(
        &self,
        w: &Tensor,
        x: &[f32],
        y: &mut [f32],
        transposed: bool,
    ) -> Result<bool> {
        use crate::neural::device::{Mapped, Matrix};
        let &[rows, cols] = w.shape() else {
            return Ok(false);
        };
        let half = match w.dtype().to_string().as_str() {
            "Float32" => false,
            "BFloat16" => true,
            _ => return Ok(false),
        };
        let pool = &mut *self.0.borrow_mut();
        let Some(index) = pool.archives.iter().position(|file| w.backed_by(file)) else {
            return Ok(false);
        };
        let file = &pool.archives[index];
        let Some(offset) = w.bytes().offset_in(file) else {
            return Ok(false);
        };
        let matrix = |offset| Matrix {
            offset,
            rows,
            cols,
            half,
            transposed,
        };
        if let Some(weights) = pool.mapped[index].open()?
            && weights.aligned(offset, if half { 2 } else { 4 })
        {
            weights.project(&matrix(offset), x, y)?;
            pool.in_place += 1;
            return Ok(true);
        }
        let found = pool.copies.iter().position(|(t, _)| t.same_view(w));
        let index = match found {
            Some(index) => index,
            None => {
                let cost = w.byte_len();
                if cost > pool.limit.saturating_sub(pool.reserved) {
                    return Ok(false);
                }
                let copy = Mapped::copy(w.bytes().as_slice())?;
                pool.reserved += cost;
                pool.copies.push((w.clone(), copy));
                pool.copies.len() - 1
            }
        };
        pool.copies[index].1.project(&matrix(0), x, y)?;
        pool.from_copies += 1;
        Ok(true)
    }
    #[cfg(not(all(feature = "metal", target_os = "macos")))]
    pub(in crate::program) fn project(
        &self,
        _: &Tensor,
        _: &[f32],
        _: &mut [f32],
        _: bool,
    ) -> Result<bool> {
        Ok(false)
    }
    pub(in crate::program) fn load(
        &self,
        codes: &Tensor,
        scales: &Value,
        offsets: &Value,
        axes: Option<&Value>,
        group: usize,
    ) -> Result<Value> {
        if let (None, Value::Dense(s), Value::Dense(b)) = (axes, scales, offsets) {
            let mut pool = self.0.borrow_mut();
            if [codes, s, b]
                .iter()
                .all(|t| pool.archives.iter().any(|file| t.backed_by(file)))
            {
                if let Some(q) = pool
                    .loaded
                    .iter()
                    .map(|(q, _)| q)
                    .find(|q| {
                        matches!(&q.encoding, Encoding::Affine(a)
                            if group==a.group && q.codes.same_view(codes)
                                && a.scales.same_view(s)
                                && a.offsets.same_view(b))
                    })
                    .cloned()
                {
                    pool.hits += 1;
                    return Ok(Value::Quantized(q));
                }
                #[cfg_attr(not(all(feature = "metal", target_os = "macos")), allow(unused_mut))]
                let mut weight = Weight::load_affine(codes, scales, offsets, None, group)?;
                #[cfg(all(feature = "metal", target_os = "macos"))]
                if let Encoding::Affine(a) = &mut weight.encoding {
                    a.home = pool.mapped.iter().find_map(|shared| {
                        let offset = codes.bytes().offset_in(&shared.file)?;
                        Some((shared.clone(), offset))
                    });
                }
                let q = Rc::new(weight);
                pool.misses += 1;
                // A program can slice the same archive in many ways.
                // Reserve eight bytes per group for the host pair and
                // eight bytes plus packed words for a possible Metal copy.
                let cost = codes.byte_len().saturating_add(s.len().saturating_mul(16));
                if cost <= pool.limit {
                    while pool.loaded.len() >= 512 || pool.reserved > pool.limit - cost {
                        // Uploaded dense weights also hold part of the budget.
                        let Some((_, bytes)) = pool.loaded.pop_front() else {
                            return Ok(Value::Quantized(q));
                        };
                        pool.reserved -= bytes;
                    }
                    pool.reserved += cost;
                    pool.loaded.push_back((q.clone(), cost));
                }
                return Ok(Value::Quantized(q));
            }
        }
        Weight::load_affine(codes, scales, offsets, axes, group).map(Weight::value)
    }
}
