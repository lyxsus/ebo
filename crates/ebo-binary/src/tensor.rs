use super::{Bytes, DType, Result, Scalar};
use std::{ops::Range, sync::Arc};

/// The shape product is one for a scalar. Check nonzero factors even on
/// empty tensors, since the view operations also need representable strides.
pub fn elements(shape: &[usize]) -> Result<usize> {
    let mut length = 1usize;
    for &axis in shape {
        length = length
            .checked_mul(axis.max(1))
            .filter(|&v| v <= isize::MAX as usize)
            .ok_or("tensor shape overflow")?;
    }
    Ok(if shape.contains(&0) { 0 } else { length })
}

#[derive(Clone, Debug)]
pub struct Tensor {
    dtype: DType,
    shape: Arc<[usize]>,
    data: Bytes,
    bit: usize,
    len: usize,
}

impl PartialEq for Tensor {
    fn eq(&self, b: &Self) -> bool {
        self.dtype == b.dtype && self.shape == b.shape && self.bytes() == b.bytes()
    }
}
impl Eq for Tensor {}

// Little endian, least significant bit first. A 64-bit unaligned field can
// span nine bytes. Widen before shifting and never reinterpret unaligned data.
fn read(data: &[u8], bit: usize, width: usize) -> u64 {
    let mut chunk = [0u8; 16];
    let raw = &data[bit / 8..(bit + width).div_ceil(8)];
    chunk[..raw.len()].copy_from_slice(raw);
    ((u128::from_le_bytes(chunk) >> (bit % 8)) & ((1u128 << width) - 1)) as u64
}
fn write(out: &mut [u8], bit: usize, width: usize, value: u64) {
    let bytes = ((value as u128) << (bit % 8)).to_le_bytes();
    for (b, v) in out[bit / 8..(bit + width).div_ceil(8)]
        .iter_mut()
        .zip(bytes)
    {
        *b |= v;
    }
}
fn allocate(n: usize) -> Result<Vec<u8>> {
    let mut v = Vec::new();
    v.try_reserve_exact(n)
        .map_err(|_| "tensor allocation too large")?;
    v.resize(n, 0);
    Ok(v)
}

impl Tensor {
    pub fn new(dtype: DType, shape: Vec<usize>, data: Bytes) -> Result<Self> {
        let len = elements(&shape)?;
        let expected = dtype.byte_len(len)?;
        if data.len() != expected {
            return Err(format!(
                "{dtype}{shape:?} needs {expected} bytes, got {}",
                data.len()
            ));
        }
        let trailing = len * dtype.bits() % 8;
        if trailing != 0 && data.as_slice()[expected - 1] >> trailing != 0 {
            return Err("nonzero padding in last tensor byte".into());
        }
        if dtype.is_bool_byte() && data.as_slice().iter().any(|&v| v > 1) {
            return Err("Bool bytes must be zero or one".into());
        }
        Ok(Self {
            dtype,
            shape: shape.into(),
            data,
            bit: 0,
            len,
        })
    }
    pub fn from_values(dtype: DType, shape: Vec<usize>, values: &[Scalar]) -> Result<Self> {
        if elements(&shape)? != values.len() {
            return Err("value count does not match tensor shape".into());
        }
        let mut data = allocate(dtype.byte_len(values.len())?)?;
        for (i, &v) in values.iter().enumerate() {
            let bits = dtype.encode(v).map_err(|e| format!("element {i}: {e}"))?;
            write(&mut data, i * dtype.bits(), dtype.bits(), bits);
        }
        Self::new(dtype, shape, data.into())
    }
    /// O(rank) identity for two views into one immutable archive.
    pub fn same_view(&self, other: &Self) -> bool {
        self.dtype == other.dtype
            && self.bit == other.bit
            && self.shape == other.shape
            && self.data.same_region(&other.data)
    }
    pub fn backed_by(&self, archive: &Bytes) -> bool {
        self.data.shares_storage(archive)
    }
    pub fn dtype(&self) -> DType {
        self.dtype
    }
    pub fn shape(&self) -> &[usize] {
        &self.shape
    }
    pub fn len(&self) -> usize {
        self.len
    }
    pub fn is_empty(&self) -> bool {
        self.len == 0
    }
    pub fn mapped(&self) -> bool {
        self.data.mapped()
    }
    pub fn byte_len(&self) -> usize {
        (self.len * self.dtype.bits()).div_ceil(8)
    }
    fn bits_at(&self, index: usize) -> u64 {
        read(
            self.data.as_slice(),
            self.bit + index * self.dtype.bits(),
            self.dtype.bits(),
        )
    }
    /// Byte-aligned views reuse the same storage. Unaligned views export
    /// canonical bytes without leaking a neighbouring field in the padding.
    pub fn bytes(&self) -> Bytes {
        if self.bit.is_multiple_of(8) && (self.len * self.dtype.bits()).is_multiple_of(8) {
            let start = self.bit / 8;
            return self.data.slice(start..start + self.byte_len()).unwrap();
        }
        let mut out = vec![0; self.byte_len()];
        for i in 0..self.len {
            write(
                &mut out,
                i * self.dtype.bits(),
                self.dtype.bits(),
                self.bits_at(i),
            )
        }
        out.into()
    }
    pub fn get(&self, index: usize) -> Result<Scalar> {
        if index >= self.len {
            return Err(format!(
                "flat index {index} out of bounds for {} elements",
                self.len
            ));
        }
        Ok(self.dtype.decode(self.bits_at(index)))
    }
    pub fn reshape(&self, shape: Vec<usize>) -> Result<Self> {
        if elements(&shape)? != self.len {
            return Err("reshape changes the number of elements".into());
        }
        Ok(Self {
            shape: shape.into(),
            ..self.clone()
        })
    }
    pub fn prefix(&self, indices: &[usize]) -> Result<Self> {
        let mut len = self.len;
        let mut bit = self.bit;
        if indices.len() > self.shape.len() {
            return Err("too many tensor indices".into());
        }
        for (axis, (&i, &n)) in indices.iter().zip(self.shape.iter()).enumerate() {
            if i >= n {
                return Err(format!(
                    "index {i} out of bounds for axis {axis} of size {n}"
                ));
            }
            len /= n;
            bit += len * i * self.dtype.bits();
        }
        Ok(Self {
            shape: self.shape[indices.len()..].into(),
            bit,
            len,
            ..self.clone()
        })
    }
    pub fn slice(&self, axis: usize, range: Range<usize>) -> Result<Self> {
        let &n = self.shape.get(axis).ok_or("slice axis out of bounds")?;
        if range.start > range.end || range.end > n {
            return Err("tensor slice out of bounds".into());
        }
        let mut shape = self.shape.to_vec();
        shape[axis] = range.len();
        if axis == 0 || self.is_empty() {
            let stride = self.len / n.max(1);
            return Ok(Self {
                shape: shape.into(),
                bit: self.bit + range.start * stride * self.dtype.bits(),
                len: range.len() * stride,
                ..self.clone()
            });
        }
        self.select(axis, range.len(), |i| range.start + i)
    }
    pub fn gather(&self, axis: usize, indices: &[usize]) -> Result<Self> {
        let &n = self.shape.get(axis).ok_or("gather axis out of bounds")?;
        if let Some(i) = indices.iter().find(|&&i| i >= n) {
            return Err(format!(
                "gather index {i} out of bounds for axis {axis} of size {n}"
            ));
        }
        self.select(axis, indices.len(), |i| indices[i])
    }
    // Slice ranges are implicit. Avoid building a potentially much larger
    // usize index array for a contiguous range of packed bits.
    fn select(&self, axis: usize, size: usize, index: impl Fn(usize) -> usize) -> Result<Self> {
        let n = self.shape[axis];
        let mut shape = self.shape.to_vec();
        shape[axis] = size;
        let count = elements(&shape)?;
        let width = self.dtype.bits();
        let mut out = allocate(self.dtype.byte_len(count)?)?;
        let stride = elements(&shape[axis + 1..])?;
        if count != 0 && width.is_multiple_of(8) && self.bit.is_multiple_of(8) {
            // Whole bytes. Neighbours that stay neighbours are copied at once.
            let bytes = self.bytes();
            let step = stride * width / 8;
            let blocks = bytes.as_slice().chunks_exact(n * step);
            for (from, to) in blocks.zip(out.chunks_exact_mut(size * step)) {
                let mut i = 0;
                while i < size {
                    let (start, first) = (i, index(i));
                    i += 1;
                    while i < size && index(i) == first + i - start {
                        i += 1;
                    }
                    let run = first * step..(first + i - start) * step;
                    to[start * step..i * step].copy_from_slice(&from[run]);
                }
            }
        } else if count != 0 {
            for i in 0..count {
                let block = i / stride;
                let source = (block / size * n + index(block % size)) * stride + i % stride;
                write(&mut out, i * width, width, self.bits_at(source));
            }
        }
        Self::new(self.dtype, shape, out.into())
    }
    pub fn concat(parts: &[&Self]) -> Result<Self> {
        let first = parts.first().ok_or("expected tensors")?;
        let mut shape = first.shape.to_vec();
        if shape.is_empty() {
            return Err("cannot concatenate scalars".into());
        }
        shape[0] = 0;
        for p in parts {
            if p.dtype != first.dtype || p.shape.is_empty() || p.shape[1..] != shape[1..] {
                return Err("concat needs matching tensor dtype and trailing shape".into());
            }
            shape[0] = shape[0]
                .checked_add(p.shape[0])
                .ok_or("concatenated length overflow")?;
        }
        // Whole bytes can be copied. Packed fields have to be shifted.
        if first.dtype.bits().is_multiple_of(8) {
            let mut out = Vec::new();
            out.try_reserve_exact(first.dtype.byte_len(elements(&shape)?)?)
                .map_err(|_| "tensor allocation too large")?;
            for p in parts {
                out.extend_from_slice(p.bytes().as_slice());
            }
            return Self::new(first.dtype, shape, out.into());
        }
        let mut out = allocate(first.dtype.byte_len(elements(&shape)?)?)?;
        let mut bit = 0;
        for p in parts {
            for i in 0..p.len {
                write(&mut out, bit, first.dtype.bits(), p.bits_at(i));
                bit += first.dtype.bits();
            }
        }
        Self::new(first.dtype, shape, out.into())
    }
}
