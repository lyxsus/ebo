//! Independent, seekable lossless blocks. A block stream never masquerades as
//! a contiguous Bytes value: callers explicitly ask for logical byte ranges.
//! The directory is checked before use; each frame is checked before decoding
//! results can be consumed. An immutable backing allocation keys the bounded
//! process-local read cache.
use crate::{
    Bytes, Result,
    adaptive::{
        BlockAccess, BlockIdentity, CodecTrial, adaptive_cache_enabled, record_block,
        telemetry_enabled,
    },
    buffer::BufferIdentity,
};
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
const RECENT_SCANS: usize = 1024;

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

/// Current physical representation of one immutable logical block.
#[derive(Clone, Copy, Debug)]
pub struct BlockInfo {
    pub identity: BlockIdentity,
    pub codec: BlockCodec,
    pub raw_bytes: u32,
    /// Encoded frame payload bytes, not the directory entry.
    pub encoded_bytes: u32,
}

#[derive(Clone)]
pub struct BlockBytes {
    source: Bytes,
    length: usize,
    block: usize,
    width: usize,
    entries: std::sync::Arc<Vec<Entry>>,
    stream: [u8; 32],
}
struct Cached {
    source: BufferIdentity,
    block: usize,
    bytes: Bytes,
}
struct Seen {
    source: BufferIdentity,
    block: usize,
}
#[derive(Default)]
struct Cache {
    bytes: usize,
    pages: VecDeque<Cached>,
    recent: VecDeque<Seen>,
}
impl Cache {
    fn admit(&mut self, source: &Bytes, block: usize, access: BlockAccess, adaptive: bool) -> bool {
        if !adaptive {
            return true;
        }
        if access == BlockAccess::Verification {
            return false;
        }
        self.recent.retain(|page| page.source.alive());
        let seen = self
            .recent
            .iter()
            .position(|p| p.block == block && p.source.matches(source));
        if let Some(i) = seen {
            self.recent.remove(i);
        }
        if access == BlockAccess::Point || seen.is_some() {
            return true;
        }
        if self.recent.len() >= RECENT_SCANS {
            self.recent.pop_back();
        }
        self.recent.push_front(Seen {
            source: source.cache_identity(),
            block,
        });
        false
    }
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
        let stream = data[base..payload].try_into().map_err(|_| bad())?;
        Ok(Self {
            source,
            length,
            block,
            width,
            entries: std::sync::Arc::new(entries),
            stream,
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

    pub fn block_count(&self) -> usize {
        self.entries.len()
    }
    pub fn block_info(&self, index: usize) -> Result<BlockInfo> {
        let entry = self.entries.get(index).ok_or_else(bad)?;
        let codec = match entry.codec {
            0 => BlockCodec::Raw,
            1 => BlockCodec::Lz4,
            2 => BlockCodec::Zstd,
            _ => return Err(bad()),
        };
        Ok(BlockInfo {
            identity: BlockIdentity {
                stream: self.stream,
                ordinal: index as u64,
                content: entry.checksum,
            },
            codec,
            raw_bytes: entry.raw as u32,
            encoded_bytes: entry.encoded as u32,
        })
    }

    /// Bounded real codec trials on a verified logical frame. Timing includes
    /// native allocations/codec calls, excludes separate correctness compares,
    /// and reports checksum separately. No physical storage is changed.
    pub fn trial_codecs(&self, index: usize, repeats: usize) -> Result<[CodecTrial; 3]> {
        if !(3..=31).contains(&repeats) {
            return Err("codec trial repeats must be 3..31".into());
        }
        let raw = self.page(index, BlockAccess::Verification, 0)?;
        let bytes = raw.as_slice();
        fn median(mut t: Vec<u64>) -> u64 {
            t.sort_unstable();
            t[t.len() / 2]
        }
        fn timed<T>(f: impl FnOnce() -> Result<T>) -> Result<(T, u64)> {
            let start = std::time::Instant::now();
            let result = f()?;
            Ok((
                result,
                start.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64,
            ))
        }
        let mut hashes = Vec::with_capacity(repeats);
        for _ in 0..repeats {
            let (hash, ns) = timed(|| Ok(Sha256::digest(std::hint::black_box(bytes))))?;
            if hash.as_slice() != self.entries[index].checksum {
                return Err(bad());
            }
            hashes.push(ns);
        }
        let checksum_ns = median(hashes);
        let trial = |codec: BlockCodec| -> Result<CodecTrial> {
            let mut encode = Vec::with_capacity(repeats);
            let mut decode = Vec::with_capacity(repeats);
            let mut encoded = Vec::new();
            for _ in 0..repeats {
                let (next, ns) = timed(|| {
                    Ok(match codec {
                        BlockCodec::Raw => bytes.to_vec(),
                        BlockCodec::Lz4 => lz4_flex::block::compress(bytes),
                        BlockCodec::Zstd => {
                            #[cfg(not(target_family = "wasm"))]
                            {
                                zstd::bulk::compress(bytes, 3).map_err(|e| e.to_string())?
                            }
                            #[cfg(target_family = "wasm")]
                            return Err("Zstd compression is not enabled on this target".into());
                        }
                        BlockCodec::Auto => return Err(bad()),
                    })
                })?;
                encoded = next;
                encode.push(ns);
                if codec == BlockCodec::Raw {
                    continue;
                }
                let (decoded, ns) = timed(|| {
                    Ok(match codec {
                        BlockCodec::Lz4 => {
                            lz4_flex::block::decompress(&encoded, bytes.len()).map_err(|_| bad())?
                        }
                        BlockCodec::Zstd => {
                            #[cfg(not(target_family = "wasm"))]
                            {
                                let mut decoder =
                                    zstd::bulk::Decompressor::new().map_err(|_| bad())?;
                                decoder
                                    .set_parameter(zstd::zstd_safe::DParameter::WindowLogMax(20))
                                    .map_err(|_| bad())?;
                                decoder
                                    .decompress(&encoded, bytes.len())
                                    .map_err(|_| bad())?
                            }
                            #[cfg(target_family = "wasm")]
                            return Err("Zstd decoding is not enabled on this target".into());
                        }
                        _ => return Err(bad()),
                    })
                })?;
                if decoded.as_slice() != bytes {
                    return Err(bad());
                }
                decode.push(ns);
            }
            Ok(CodecTrial {
                codec,
                bytes: (encoded.len() + ENTRY) as u64,
                decode_ns: if decode.is_empty() { 0 } else { median(decode) },
                checksum_ns,
                encode_ns: median(encode),
                point_hit_ns: 0,
                scan_hit_ns: 0,
                raw_frame: codec == BlockCodec::Raw,
                eligible: codec == BlockCodec::Raw || encoded.len() < bytes.len(),
            })
        };
        Ok([
            trial(BlockCodec::Raw)?,
            trial(BlockCodec::Lz4)?,
            trial(BlockCodec::Zstd)?,
        ])
    }

    /// Re-encode exactly one selected frame. The caller must publish the new
    /// immutable bytes transactionally and only then acknowledge a policy
    /// change. A stale identity, no-op, unsupported codec or compressed frame
    /// that cannot beat raw bytes is refused. All old frames are checked
    /// sequentially; untouched encoded payload bytes are copied exactly.
    /// Input and output stream sizes must both fit the explicit cap.
    pub fn reencode_selected(
        &self,
        identity: BlockIdentity,
        desired: BlockCodec,
        max_encoded_bytes: usize,
    ) -> Result<Bytes> {
        let index = usize::try_from(identity.ordinal).map_err(|_| bad())?;
        let info = self.block_info(index)?;
        if identity != info.identity || desired == BlockCodec::Auto || desired == info.codec {
            return Err("stale, ambiguous or unchanged compression proposal".into());
        }
        if self.source.len() > max_encoded_bytes {
            return Err("old compressed stream exceeds rewrite cap".into());
        }
        let mut selected = None;
        for i in 0..self.entries.len() {
            let raw = self.page(i, BlockAccess::Verification, 0)?;
            if i == index {
                selected = Some(raw);
            }
        }
        let raw = selected.ok_or_else(bad)?;
        let (codec, replacement) = match desired {
            BlockCodec::Raw => (0, raw.as_slice().to_vec()),
            BlockCodec::Lz4 => (1, lz4_flex::block::compress(raw.as_slice())),
            BlockCodec::Zstd => {
                #[cfg(not(target_family = "wasm"))]
                {
                    (
                        2,
                        zstd::bulk::compress(raw.as_slice(), 3).map_err(|e| e.to_string())?,
                    )
                }
                #[cfg(target_family = "wasm")]
                return Err("Zstd compression is not enabled on this target".into());
            }
            BlockCodec::Auto => unreachable!(),
        };
        if codec != 0 && replacement.len() >= raw.len() {
            return Err("requested compression would not improve the raw frame".into());
        }
        let old = self.entries[index];
        let total = self
            .source
            .len()
            .checked_sub(old.encoded)
            .and_then(|n| n.checked_add(replacement.len()))
            .filter(|n| *n <= max_encoded_bytes)
            .ok_or("new compressed stream exceeds rewrite cap")?;
        let base = HEADER + self.entries.len() * ENTRY;
        let payload = base + HASH;
        let source = self.source.as_slice();
        let mut out = Vec::new();
        out.try_reserve_exact(total)
            .map_err(|_| "compressed rewrite allocation failed".to_owned())?;
        out.extend_from_slice(&source[..payload]);
        for (i, entry) in self.entries.iter().enumerate() {
            let at = HEADER + i * ENTRY;
            let offset = out.len();
            out[at..at + 8].copy_from_slice(&(offset as u64).to_le_bytes());
            if i == index {
                out[at + 8..at + 12].copy_from_slice(&(replacement.len() as u32).to_le_bytes());
                out[at + 16] = codec;
                out.extend_from_slice(&replacement);
            } else {
                out.extend_from_slice(&source[entry.offset..entry.offset + entry.encoded]);
            }
        }
        if out.len() != total {
            return Err(bad());
        }
        let digest = Sha256::digest(&out[..base]);
        out[base..payload].copy_from_slice(&digest);
        let bytes: Bytes = out.into();
        Self::read(bytes.clone())?.verify()?;
        Ok(bytes)
    }

    fn page(&self, i: usize, access: BlockAccess, requested: usize) -> Result<Bytes> {
        let entry = self.entries.get(i).ok_or_else(bad)?;
        let enabled = telemetry_enabled(access);
        let adaptive = adaptive_cache_enabled();
        let verifying = access == BlockAccess::Verification;
        let codec = match entry.codec {
            0 => BlockCodec::Raw,
            1 => BlockCodec::Lz4,
            2 => BlockCodec::Zstd,
            _ => return Err(bad()),
        };
        let observe = |hit, ns, admitted, bypassed| {
            if enabled {
                record_block(
                    BlockIdentity {
                        stream: self.stream,
                        ordinal: i as u64,
                        content: entry.checksum,
                    },
                    codec,
                    entry.raw as u32,
                    entry.encoded as u32,
                    access,
                    hit,
                    requested,
                    ns,
                    admitted,
                    bypassed,
                );
            }
        };
        let cache = CACHE.get_or_init(Default::default);
        if !verifying {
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
                drop(cache);
                observe(true, 0, false, false);
                return Ok(bytes);
            }
        }
        let started = enabled.then(std::time::Instant::now);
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
        let decode_ns = started.map_or(0, |t| {
            t.elapsed().as_nanos().min(u128::from(u64::MAX)) as u64
        });
        let mut admitted = false;
        let mut bypassed = false;
        // Raw slices are already mapped. In adaptive mode verification also
        // bypasses the read cache, and first-touch scan pages cannot evict hot
        // point data until they demonstrate reuse.
        if entry.codec != 0 && !verifying {
            let mut cache = cache.lock().map_err(|_| bad())?;
            if let Some(p) = cache
                .pages
                .iter()
                .find(|p| p.block == i && p.source.matches(&self.source))
            {
                let bytes = p.bytes.clone();
                drop(cache);
                // A concurrent reader won admission; this read still decoded.
                observe(false, decode_ns, false, false);
                return Ok(bytes);
            }
            if cache.admit(&self.source, i, access, adaptive) {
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
                admitted = true;
            } else {
                bypassed = true;
            }
        }
        observe(false, decode_ns, admitted, bypassed);
        Ok(raw)
    }

    /// Checked random access, with no inflation outside the touched blocks.
    pub fn range(&self, range: Range<usize>) -> Result<Bytes> {
        let access = if range.len() <= self.block / 8 {
            BlockAccess::Point
        } else {
            BlockAccess::Scan
        };
        self.range_as(range, access)
    }
    pub fn range_as(&self, range: Range<usize>, access: BlockAccess) -> Result<Bytes> {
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
                .page(first, access, range.len())?
                .slice(range.start % self.block..(range.end - 1) % self.block + 1);
        }
        let mut out = Vec::new();
        out.try_reserve_exact(range.len())
            .map_err(|_| "compressed range allocation failed".to_owned())?;
        for i in first..=last {
            let base = i * self.block;
            let start = range.start.saturating_sub(base);
            let end = (range.end - base).min(self.entries[i].raw);
            let page = self.page(i, access, end - start)?;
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
            self.page(i, BlockAccess::Verification, 0)?;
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
    #[test]
    fn block_observations_distinguish_points_scans_and_cache_hits() {
        use crate::{
            BlockAccess, enable_adaptive_block_cache, enable_block_telemetry,
            take_block_observations,
        };
        let raw = (0..8192).map(|i| ((i / 71) + 17) as u8).collect::<Vec<_>>();
        let policy = BlockPolicy {
            codec: BlockCodec::Lz4,
            block_bytes: 4096,
            min_bytes: 0,
        };
        let source = BlockBytes::encode(&raw, 1, policy).unwrap().unwrap();
        let store = BlockBytes::read(source).unwrap();
        enable_block_telemetry(true);
        take_block_observations();
        enable_adaptive_block_cache(true);
        assert_eq!(
            store
                .range_as(3..11, BlockAccess::Point)
                .unwrap()
                .as_slice(),
            &raw[3..11]
        );
        assert_eq!(
            store
                .range_as(3..11, BlockAccess::Point)
                .unwrap()
                .as_slice(),
            &raw[3..11]
        );
        assert_eq!(
            store
                .range_as(4090..4102, BlockAccess::Scan)
                .unwrap()
                .as_slice(),
            &raw[4090..4102]
        );
        // Block 1 was only touched during the crossing scan: first miss
        // bypassed, second promotes, then the next access hits.
        store.range_as(4096..4102, BlockAccess::Scan).unwrap();
        store.range_as(4096..4102, BlockAccess::Scan).unwrap();
        store.verify().unwrap();
        enable_adaptive_block_cache(false);
        enable_block_telemetry(false);
        let window = take_block_observations();
        let rows: Vec<_> = window
            .blocks
            .into_iter()
            .filter(|row| row.id.stream == store.stream)
            .collect();
        assert_eq!(rows.len(), 2);
        assert_eq!((rows[0].cache_admissions, rows[0].cache_bypasses), (1, 0));
        assert_eq!((rows[1].cache_admissions, rows[1].cache_bypasses), (1, 1));
        assert_eq!(
            (
                rows[0].point_misses,
                rows[0].point_hits,
                rows[0].scan_hits,
                rows[0].scan_misses
            ),
            (1, 1, 1, 0)
        );
        assert_eq!(
            (
                rows[1].point_misses,
                rows[1].point_hits,
                rows[1].scan_hits,
                rows[1].scan_misses
            ),
            (0, 0, 1, 2)
        );
        assert_eq!((rows[0].requested_bytes, rows[1].requested_bytes), (22, 18));
        assert_eq!((rows[0].decoded_bytes, rows[1].decoded_bytes), (4096, 8192));
    }
    #[test]
    fn one_frame_rewrite_preserves_logical_bytes_and_other_payloads() {
        let raw = (0..16384).map(|i| (i / 17) as u8).collect::<Vec<_>>();
        let policy = BlockPolicy {
            codec: BlockCodec::Lz4,
            block_bytes: 4096,
            min_bytes: 0,
        };
        let original = BlockBytes::encode(&raw, 1, policy).unwrap().unwrap();
        let before = BlockBytes::read(original).unwrap();
        let selected = before.block_info(1).unwrap();
        assert_eq!(before.block_count(), 4);
        let trials = before.trial_codecs(1, 3).unwrap();
        assert!(trials[0].raw_frame && trials[0].eligible);
        assert!(trials[1].eligible && trials[2].eligible);
        assert!(before.trial_codecs(1, 32).is_err());
        assert!(
            before
                .reencode_selected(selected.identity, BlockCodec::Raw, 1)
                .is_err()
        );
        let rewritten = before
            .reencode_selected(selected.identity, BlockCodec::Raw, 32768)
            .unwrap();
        let after = BlockBytes::read(rewritten).unwrap();
        assert_eq!(after.block_info(1).unwrap().codec, BlockCodec::Raw);
        assert_eq!(
            before.block_info(1).unwrap().identity.content,
            after.block_info(1).unwrap().identity.content
        );
        assert_ne!(
            before.block_info(1).unwrap().identity.stream,
            after.block_info(1).unwrap().identity.stream
        );
        assert!(
            after
                .reencode_selected(selected.identity, BlockCodec::Lz4, 32768)
                .is_err()
        );
        for i in [0, 2, 3] {
            let a = before.entries[i];
            let b = after.entries[i];
            assert_eq!(
                &before.source.as_slice()[a.offset..a.offset + a.encoded],
                &after.source.as_slice()[b.offset..b.offset + b.encoded]
            );
        }
        assert_eq!(
            after.range(0..raw.len()).unwrap().as_slice(),
            raw.as_slice()
        );
        let back = after
            .reencode_selected(
                after.block_info(1).unwrap().identity,
                BlockCodec::Zstd,
                32768,
            )
            .unwrap();
        let back = BlockBytes::read(back).unwrap();
        assert_eq!(back.block_info(1).unwrap().codec, BlockCodec::Zstd);
        assert_eq!(back.range(0..raw.len()).unwrap().as_slice(), raw.as_slice());
    }
}
