//! Lossless byte-level row dictionary. The receiver expands every logical
//! occurrence before applying masks or stochastic choices.
use super::{Header, Result, invalid};
use std::collections::{HashMap, HashSet};

fn layout(h: &Header) -> (usize, usize) {
    let [m, n] = h.dimensions;
    (4 + 2 * m, n * h.dtype.width())
}
pub(super) fn check_length(h: &Header, bytes: usize) -> Result<()> {
    let (offset, width) = layout(h);
    if bytes >= h.payload_bytes()?
        || bytes < offset + width
        || !(bytes - offset).is_multiple_of(width)
    {
        return Err(invalid("invalid row dictionary size"));
    }
    Ok(())
}

pub(super) fn compress(h: &Header, plain: &[u8]) -> Option<Vec<u8>> {
    let (offset, width) = layout(h);
    if offset + width >= plain.len() {
        return None;
    }
    let mut payload = vec![0u8; offset];
    let mut indices = HashMap::new();
    for (i, row) in plain.chunks_exact(width).enumerate() {
        let index = if let Some(&index) = indices.get(row) {
            index
        } else {
            // Axes have at most 65536 rows. Check the byte budget before
            // copying a new row, since the final dictionary can only grow.
            if payload.len() + width >= plain.len() {
                return None;
            }
            let index = u16::try_from(indices.len()).ok()?;
            indices.insert(row, index);
            payload.extend_from_slice(row);
            index
        };
        payload[4 + 2 * i..6 + 2 * i].copy_from_slice(&index.to_le_bytes());
    }
    payload[..4].copy_from_slice(&(indices.len() as u32).to_le_bytes());
    Some(payload)
}

pub(super) fn expand(h: &Header, payload: &[u8]) -> Result<Vec<u8>> {
    check_length(h, payload.len())?;
    let (offset, width) = layout(h);
    let count = u32::from_le_bytes(payload[..4].try_into().unwrap()) as usize;
    let table = &payload[offset..];
    if count != (table.len() / width) || count > h.dimensions[0] {
        return Err(invalid("invalid row dictionary count"));
    }
    let mut rows = HashSet::new();
    for row in table.chunks_exact(width) {
        if !rows.insert(row) {
            return Err(invalid("duplicate dictionary row"));
        }
    }
    let mut out = Vec::with_capacity(h.payload_bytes()?);
    let mut next = 0;
    for pair in payload[4..offset].chunks_exact(2) {
        let i = u16::from_le_bytes(pair.try_into().unwrap()) as usize;
        if i >= count || i > next {
            return Err(invalid("out-of-range or unordered row dictionary index"));
        }
        if i == next {
            next += 1;
        }
        out.extend_from_slice(&table[i * width..(i + 1) * width]);
    }
    if next != count {
        return Err(invalid("unreferenced dictionary row"));
    }
    Ok(out)
}
