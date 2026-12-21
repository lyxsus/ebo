//! Independent decoder for finite functions. The producer supplies grouped
//! fields and retained input axes. These choices are never trusted.
use crate::Result;
use ebo_binary::Bytes;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Block {
    pub axes: Vec<usize>,
    pub fields: Vec<usize>,
    pub widths: Vec<usize>,
    pub hex: String,
}

#[derive(Debug)]
struct Decoder {
    axes: Vec<usize>,
    fields: Vec<(usize, usize)>,
    stride: usize,
    bytes: Bytes,
}

#[derive(Debug)]
pub struct CheckedLayout {
    shape: Vec<usize>,
    fields: usize,
    blocks: Vec<Decoder>,
}

pub(super) fn bits(n: usize) -> usize {
    // Deliberately independent of the producer's leading-zero calculation.
    let mut capacity = 1;
    let mut width = 0;
    while capacity < n {
        capacity *= 2;
        width += 1
    }
    width
}

pub(super) fn unpack(hex: &str, len: usize) -> Result<Bytes> {
    if hex.len() != len.div_ceil(8) * 2 || hex.bytes().any(|b| b.is_ascii_uppercase()) {
        return Err("noncanonical packed byte length or case".into());
    }
    let bytes = Bytes::from_hex(hex)?;
    if !len.is_multiple_of(8) && bytes.as_slice()[len / 8] >> (len % 8) != 0 {
        return Err("invalid packed padding".into());
    }
    Ok(bytes)
}

pub(super) fn read(bytes: &Bytes, start: usize, width: usize) -> usize {
    let mut value = 0;
    for k in 0..width {
        let bit = start + k;
        let digit = (bytes.as_slice()[bit / 8] >> (bit % 8)) & 1;
        value |= usize::from(digit) << k;
    }
    value
}

fn count(dims: &[usize]) -> Result<usize> {
    if dims.is_empty() || dims.len() > 17 || dims.contains(&0) {
        return Err("invalid finite axes".into());
    }
    dims.iter().try_fold(1usize, |n, &x| {
        n.checked_mul(x)
            .filter(|&n| n <= 65536)
            .ok_or_else(|| "finite input exceeds 65536 cases".to_owned())
    })
}

impl CheckedLayout {
    /// Check each output in every input cell. This proves both the selected
    /// projections and the actual encoded bytes, including constant fields.
    pub fn verify(
        shape: &[usize],
        ranges: &[usize],
        expected: &[Vec<usize>],
        blocks: &[Block],
    ) -> Result<Self> {
        if count(shape)? != expected.len()
            || ranges.is_empty()
            || ranges.len() > 80
            || ranges.iter().any(|n| !(1..=65536).contains(n))
            || blocks.len() > ranges.len()
        {
            return Err("invalid finite function dimensions".into());
        }
        let mut covered = vec![false; ranges.len()];
        let mut parsed = Vec::new();
        for block in blocks {
            if block.axes.iter().any(|&i| i >= shape.len())
                || block.axes.windows(2).any(|v| v[0] >= v[1])
                || block.fields.is_empty()
                || block.widths.len() != block.fields.len()
            {
                return Err("invalid packed axes or fields".into());
            }
            let mut fields = Vec::new();
            let mut stride = 0;
            for (&i, &width) in block.fields.iter().zip(&block.widths) {
                if i >= ranges.len() || covered[i] || width != bits(ranges[i]) {
                    return Err("duplicate or invalid field, or width differs from domain".into());
                }
                covered[i] = true;
                stride += width;
                fields.push((i, width))
            }
            let records: usize = block.axes.iter().map(|&i| shape[i]).product();
            let bytes = unpack(&block.hex, records * stride)?;
            parsed.push(Decoder {
                axes: block.axes.clone(),
                fields,
                stride,
                bytes,
            });
        }
        if covered.contains(&false) {
            return Err("missing packed output field".into());
        }
        let layout = Self {
            shape: shape.to_vec(),
            fields: ranges.len(),
            blocks: parsed,
        };
        let mut input = vec![0; shape.len()];
        for reference in expected {
            if reference.len() != ranges.len() || reference.iter().zip(ranges).any(|(x, n)| x >= n)
            {
                return Err(format!("out-of-domain reference at {input:?}"));
            }
            let decoded = layout.lookup(&input)?;
            if reference != &decoded {
                return Err(format!(
                    "decoder mismatch at {input:?}, expected {reference:?}, got {decoded:?}"
                ));
            }
            for (v, n) in input.iter_mut().zip(shape).rev() {
                *v += 1;
                if *v < *n {
                    break;
                }
                *v = 0;
            }
        }
        Ok(layout)
    }

    pub fn lookup(&self, input: &[usize]) -> Result<Vec<usize>> {
        if input.len() != self.shape.len() || input.iter().zip(&self.shape).any(|(i, n)| i >= n) {
            return Err("lookup outside finite axes".into());
        }
        let mut values = vec![0; self.fields];
        for block in &self.blocks {
            let row = block
                .axes
                .iter()
                .fold(0, |k, &i| k * self.shape[i] + input[i]);
            let mut pos = row * block.stride;
            for &(field, width) in &block.fields {
                values[field] = read(&block.bytes, pos, width);
                pos += width
            }
        }
        Ok(values)
    }
    pub fn byte_len(&self) -> usize {
        self.blocks.iter().map(|b| b.bytes.len()).sum()
    }
    pub fn bytes(&self) -> Bytes {
        let mut data = Vec::with_capacity(self.byte_len());
        for b in &self.blocks {
            data.extend(b.bytes.as_slice())
        }
        data.into()
    }
}
