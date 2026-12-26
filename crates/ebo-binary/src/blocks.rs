//! Independent, seekable lossless blocks. A block stream never masquerades as
//! a contiguous Bytes value: callers explicitly ask for logical byte ranges.
//! The directory is checked before use; each frame is checked before decoding
//! results can be consumed. An immutable backing allocation keys the bounded
//! process-local read cache.
use crate::{Bytes, Result, buffer::BufferIdentity};
use sha2::{Digest, Sha256};
use std::{
    collections::VecDeque,
    ops::Range,
    sync::{Mutex, OnceLock},
};

const MAGIC: &[u8; 8] = b"EBOBLK01";
const HEADER: usize = 24;
const ENTRY: usize = 64;
const HASH: usize = 32;
const MIN_BLOCK: usize = 4096;
const MAX_BLOCK: usize = 1 << 20;
const CACHE_BYTES: usize = 32 << 20;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockCodec {
    Raw,
    Lz4,
    Zstd,
    Auto,
}

#[derive(Clone, Copy, Debug)]
pub struct BlockPolicy {
    pub codec: BlockCodec,
    pub block_bytes: usize,
    pub min_bytes: usize,
}
impl BlockPolicy {
    pub fn validate(self) -> Result<Self> {
        if !(MIN_BLOCK..=MAX_BLOCK).contains(&self.block_bytes)
            || !self.block_bytes.is_power_of_two()
        {
            return Err(
                "compression block size must be a power of two between 4 KiB and 1 MiB".into(),
            );
        }
        Ok(self)
    }
}
impl Default for BlockPolicy {
    fn default() -> Self {
        Self {
            codec: BlockCodec::Raw,
            block_bytes: 64 << 10,
            min_bytes: 64 << 10,
        }
    }
}
#[derive(Clone, Copy)]
struct Entry {
    offset: usize,
    encoded: usize,
    raw: usize,
    codec: u8,
    checksum: [u8; HASH],
    first: u64,
}

#[derive(Clone)]
pub struct BlockBytes {
    source: Bytes,
    length: usize,
    block: usize,
    width: usize,
    entries: std::sync::Arc<Vec<Entry>>,
}
struct Cached {
    source: BufferIdentity,
    block: usize,
    bytes: Bytes,
}
#[derive(Default)]
struct Cache {
    bytes: usize,
    pages: VecDeque<Cached>,
}
static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();

fn bad() -> String {
    "invalid or damaged compressed block stream".into()
}
fn u32_at(data: &[u8], at: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        data.get(at..at + 4)
            .ok_or_else(bad)?
            .try_into()
            .map_err(|_| bad())?,
    ))
}
fn u64_at(data: &[u8], at: usize) -> Result<u64> {
    Ok(u64::from_le_bytes(
        data.get(at..at + 8)
            .ok_or_else(bad)?
            .try_into()
            .map_err(|_| bad())?,
    ))
}
fn number(data: &[u8]) -> u64 {
    let mut bytes = [0; 8];
    bytes[..data.len()].copy_from_slice(data);
    u64::from_le_bytes(bytes)
}

impl BlockBytes {
    /// Encode independently, preserving the exact logical byte sequence.
    /// Return None if the full directory+payload cannot improve raw storage.
    /// width is the logical element width, or 1 for a byte heap.
    pub fn encode(raw: &[u8], width: usize, policy: BlockPolicy) -> Result<Option<Bytes>> {
        let policy = policy.validate()?;
        if !matches!(width, 1 | 2 | 4 | 8) || !raw.len().is_multiple_of(width) {
            return Err("compressed block input has an invalid element width".into());
        }
        if policy.codec == BlockCodec::Raw || raw.len() < policy.min_bytes || raw.is_empty() {
            return Ok(None);
        }
        let block = policy.block_bytes;
        let n = raw.len().div_ceil(block);
        let rows = n
            .checked_mul(ENTRY)
            .and_then(|n| n.checked_add(HEADER + HASH))
            .ok_or_else(bad)?;
        // Even all-zero blocks cannot cover directory overhead.
        if rows >= raw.len() {
            return Ok(None);
        }
        let mut result = vec![0; rows];
        result[..8].copy_from_slice(MAGIC);
        result[8..16].copy_from_slice(&(raw.len() as u64).to_le_bytes());
        result[16..20].copy_from_slice(&(block as u32).to_le_bytes());
        result[20] = width as u8;
        for (i, data) in raw.chunks(block).enumerate() {
            let mut codec = 0;
            let mut encoded = Vec::new();
            let mut choose = |kind: u8, candidate: Vec<u8>| {
                if candidate.len() < data.len() && (codec == 0 || candidate.len() < encoded.len()) {
                    codec = kind;
                    encoded = candidate;
                }
            };
            if matches!(policy.codec, BlockCodec::Lz4 | BlockCodec::Auto) {
                choose(1, lz4_flex::block::compress(data));
            }
            if matches!(policy.codec, BlockCodec::Zstd | BlockCodec::Auto) {
                #[cfg(not(target_family = "wasm"))]
                choose(2, zstd::bulk::compress(data, 3).map_err(|e| e.to_string())?);
                #[cfg(target_family = "wasm")]
                if policy.codec == BlockCodec::Zstd {
                    return Err("Zstd compression is not enabled on this target".into());
                }
            }
            let bytes = if codec == 0 { data } else { encoded.as_slice() };
            let offset = result.len();
            let at = HEADER + i * ENTRY;
            result[at..at + 8].copy_from_slice(&(offset as u64).to_le_bytes());
            result[at + 8..at + 12].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
            result[at + 12..at + 16].copy_from_slice(&(data.len() as u32).to_le_bytes());
            result[at + 16] = codec;
            result[at + 17..at + 49].copy_from_slice(&Sha256::digest(data));
            // The first value is a cheap restart fence for sorted columns.
            result[at + 49..at + 57].copy_from_slice(&number(&data[..width]).to_le_bytes());
            result.extend_from_slice(bytes);
            if result.len() >= raw.len() {
                return Ok(None);
            }
        }
        let digest = Sha256::digest(&result[..rows - HASH]);
        result[rows - HASH..rows].copy_from_slice(&digest);
        Ok(Some(result.into()))
    }

    pub fn read(source: Bytes) -> Result<Self> {
        let data = source.as_slice();
        if data.get(..8) != Some(MAGIC.as_slice()) {
            return Err(bad());
        }
        let length = usize::try_from(u64_at(data, 8)?).map_err(|_| bad())?;
        let block = u32_at(data, 16)? as usize;
        let width = *data.get(20).ok_or_else(bad)? as usize;
        if !(MIN_BLOCK..=MAX_BLOCK).contains(&block)
            || !block.is_power_of_two()
            || !matches!(width, 1 | 2 | 4 | 8)
            || length == 0
            || !length.is_multiple_of(width)
            || data.get(21..HEADER) != Some(&[0; 3])
        {
            return Err(bad());
        }
        let n = length.div_ceil(block);
        let base = n
            .checked_mul(ENTRY)
            .and_then(|n| n.checked_add(HEADER))
            .ok_or_else(bad)?;
        let payload = base
            .checked_add(HASH)
            .filter(|n| *n <= data.len())
            .ok_or_else(bad)?;
        if Sha256::digest(&data[..base]).as_slice() != &data[base..payload] {
            return Err(bad());
        }
        let mut entries = Vec::new();
        entries.try_reserve_exact(n).map_err(|_| bad())?;
        let mut next = payload;
        for i in 0..n {
            let at = HEADER + i * ENTRY;
            let offset = usize::try_from(u64_at(data, at)?).map_err(|_| bad())?;
            let encoded = u32_at(data, at + 8)? as usize;
            let raw = u32_at(data, at + 12)? as usize;
            let codec = data[at + 16];
            let checksum = data[at + 17..at + 49].try_into().map_err(|_| bad())?;
            let first = u64_at(data, at + 49)?;
            let expected = (length - i * block).min(block);
            if offset != next
                || encoded == 0
                || raw != expected
                || codec > 2
                || (codec == 0 && encoded != raw)
                || (codec != 0 && encoded >= raw)
                || data[at + 57..at + ENTRY] != [0; 7]
            {
                return Err(bad());
            }
            next = offset
                .checked_add(encoded)
                .filter(|n| *n <= data.len())
                .ok_or_else(bad)?;
            entries.push(Entry {
                offset,
                encoded,
                raw,
                codec,
                checksum,
                first,
            });
        }
        if next != data.len() {
            return Err(bad());
        }
        Ok(Self {
            source,
            length,
            block,
            width,
            entries: std::sync::Arc::new(entries),
        })
    }

    pub fn len(&self) -> usize {
        self.length
    }
    pub fn is_empty(&self) -> bool {
        self.length == 0
    }
    pub fn block_bytes(&self) -> usize {
        self.block
    }
    pub fn width(&self) -> usize {
        self.width
    }

    fn page(&self, i: usize) -> Result<Bytes> {
        let entry = self.entries.get(i).ok_or_else(bad)?;
        let cache = CACHE.get_or_init(Default::default);
        {
            let mut cache = cache.lock().map_err(|_| bad())?;
            let mut discarded = 0;
            cache.pages.retain(|page| {
                let live = page.source.alive();
                if !live {
                    discarded += page.bytes.len();
                }
                live
            });
            cache.bytes -= discarded;
            if let Some(at) = cache
                .pages
                .iter()
                .position(|p| p.block == i && p.source.matches(&self.source))
            {
                let page = cache.pages.remove(at).ok_or_else(bad)?;
                let bytes = page.bytes.clone();
                cache.pages.push_front(page);
                return Ok(bytes);
            }
        }
        let encoded = self
            .source
            .slice(entry.offset..entry.offset + entry.encoded)?;
        let raw: Bytes = match entry.codec {
            0 => encoded,
            1 => lz4_flex::block::decompress(encoded.as_slice(), entry.raw)
                .map_err(|_| bad())?
                .into(),
            2 => {
                #[cfg(not(target_family = "wasm"))]
                {
                    let mut decoder = zstd::bulk::Decompressor::new().map_err(|_| bad())?;
                    decoder
                        .set_parameter(zstd::zstd_safe::DParameter::WindowLogMax(20))
                        .map_err(|_| bad())?;
                    decoder
                        .decompress(encoded.as_slice(), entry.raw)
                        .map_err(|_| bad())?
                        .into()
                }
                #[cfg(target_family = "wasm")]
                return Err("Zstd decoding is not enabled on this target".into());
            }
            _ => return Err(bad()),
        };
        if raw.len() != entry.raw
            || Sha256::digest(raw.as_slice()).as_slice() != entry.checksum
            || number(&raw.as_slice()[..self.width]) != entry.first
        {
            return Err(bad());
        }
        // Never cache raw slices: they are already mapped and would merely
        // keep file mappings alive. Decompressed blocks have a byte budget.
        if entry.codec != 0 {
            let mut cache = cache.lock().map_err(|_| bad())?;
            if let Some(p) = cache
                .pages
                .iter()
                .find(|p| p.block == i && p.source.matches(&self.source))
            {
                return Ok(p.bytes.clone());
            }
            while cache.bytes + raw.len() > CACHE_BYTES {
                let p = cache.pages.pop_back().ok_or_else(bad)?;
                cache.bytes -= p.bytes.len();
            }
            cache.bytes += raw.len();
            cache.pages.push_front(Cached {
                source: self.source.cache_identity(),
                block: i,
                bytes: raw.clone(),
            });
        }
        Ok(raw)
    }

    /// Checked random access, with no inflation outside the touched blocks.
    pub fn range(&self, range: Range<usize>) -> Result<Bytes> {
        if range.start > range.end || range.end > self.length {
            return Err(bad());
        }
        if range.is_empty() {
            return Ok(Vec::new().into());
        }
        let first = range.start / self.block;
        let last = (range.end - 1) / self.block;
        if first == last {
            return self
                .page(first)?
                .slice(range.start % self.block..(range.end - 1) % self.block + 1);
        }
        let mut out = Vec::new();
        out.try_reserve_exact(range.len())
            .map_err(|_| "compressed range allocation failed".to_owned())?;
        for i in first..=last {
            let page = self.page(i)?;
            let base = i * self.block;
            let start = range.start.saturating_sub(base);
            let end = (range.end - base).min(page.len());
            out.extend_from_slice(&page.as_slice()[start..end]);
        }
        Ok(out.into())
    }
    /// Boundary values are read from the checked directory. A caller that
    /// knows its logical range is sorted can skip whole blocks.
    pub fn first(&self, block: usize) -> Option<u64> {
        self.entries.get(block).map(|e| e.first)
    }
    /// Verify each frame without constructing the whole logical stream.
    pub fn verify(&self) -> Result<()> {
        for i in 0..self.entries.len() {
            self.page(i)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn blocks_seek_and_reject_corruption() {
        let raw = (0..32768).map(|i| (i / 32) as u8).collect::<Vec<_>>();
        for codec in [BlockCodec::Lz4, BlockCodec::Zstd, BlockCodec::Auto] {
            let policy = BlockPolicy {
                codec,
                block_bytes: 4096,
                min_bytes: 0,
            };
            let packed = BlockBytes::encode(&raw, 1, policy).unwrap().unwrap();
            let b = BlockBytes::read(packed.clone()).unwrap();
            assert_eq!(b.range(4091..4101).unwrap().as_slice(), &raw[4091..4101]);
            assert_eq!(b.range(31..32).unwrap().as_slice(), &raw[31..32]);
            b.verify().unwrap();
            let mut damage = packed.as_slice().to_vec();
            damage[HEADER] ^= 1;
            assert!(BlockBytes::read(damage.into()).is_err());
            let mut damage = packed.as_slice().to_vec();
            let end = damage.len() - 1;
            damage[end] ^= 1;
            assert!(BlockBytes::read(damage.into()).unwrap().verify().is_err());
        }
    }
}
