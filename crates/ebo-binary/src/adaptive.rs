//! Opt-in bounded block observations and deterministic compression proposals.
//! Telemetry contains content identities and counters, not query strings or
//! raw values. A proposal is not a write: physical migration is only allowed
//! after the database's immutable replacement is durably published.
use crate::BlockCodec;
use std::{
    collections::BTreeMap,
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

const MAX_TRACKED: usize = 4096;
static ENABLED: AtomicBool = AtomicBool::new(false);
static ADAPTIVE_CACHE: AtomicBool = AtomicBool::new(false);
static OBSERVATIONS: OnceLock<Mutex<Measurements>> = OnceLock::new();

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockAccess {
    Point,
    Scan,
    Verification,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct BlockIdentity {
    pub stream: [u8; 32],
    pub ordinal: u64,
    pub content: [u8; 32],
}
#[derive(Clone, Debug)]
pub struct BlockObservation {
    pub id: BlockIdentity,
    pub codec: BlockCodec,
    pub raw_bytes: u32,
    pub encoded_bytes: u32,
    pub point_hits: u64,
    pub point_misses: u64,
    pub scan_hits: u64,
    pub scan_misses: u64,
    pub requested_bytes: u64,
    pub decoded_bytes: u64,
    pub decode_ns: u64,
    pub cache_admissions: u64,
    pub cache_bypasses: u64,
}
impl BlockObservation {
    fn new(id: BlockIdentity, codec: BlockCodec, raw_bytes: u32, encoded_bytes: u32) -> Self {
        Self {
            id,
            codec,
            raw_bytes,
            encoded_bytes,
            point_hits: 0,
            point_misses: 0,
            scan_hits: 0,
            scan_misses: 0,
            requested_bytes: 0,
            decoded_bytes: 0,
            decode_ns: 0,
            cache_admissions: 0,
            cache_bypasses: 0,
        }
    }
    pub fn workload(&self) -> Workload {
        Workload {
            observed: true,
            point_hits: self.point_hits,
            point_misses: self.point_misses,
            scan_hits: self.scan_hits,
            scan_misses: self.scan_misses,
        }
    }
}
#[derive(Default)]
struct Measurements {
    blocks: BTreeMap<BlockIdentity, BlockObservation>,
    dropped: u64,
}
#[derive(Default)]
pub struct BlockObservationWindow {
    pub blocks: Vec<BlockObservation>,
    /// Events omitted because the table was full or metadata conflicted.
    pub dropped_events: u64,
}
/// Consumers enable observations explicitly. Ordinary reads incur only a
/// relaxed atomic branch, no locks or clock calls while disabled.
pub fn enable_block_telemetry(enabled: bool) {
    ENABLED.store(enabled, Ordering::Relaxed);
}
/// Acquire an otherwise-disabled process telemetry window. Embedders must
/// coordinate ownership and release with enable_block_telemetry(false).
pub fn try_enable_block_telemetry() -> bool {
    ENABLED
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
}
pub fn block_telemetry_is_enabled() -> bool {
    ENABLED.load(Ordering::Acquire)
}
/// Opt-in scan-resistant read-cache admission. Point reads are admitted on a
/// miss, scan-only blocks only after a recent repeated access. This changes
/// read-cache residency, not the encoding or persistent database files.
pub fn enable_adaptive_block_cache(enabled: bool) {
    ADAPTIVE_CACHE.store(enabled, Ordering::Relaxed);
}
pub(crate) fn adaptive_cache_enabled() -> bool {
    ADAPTIVE_CACHE.load(Ordering::Relaxed)
}

pub(crate) fn telemetry_enabled(kind: BlockAccess) -> bool {
    kind != BlockAccess::Verification && ENABLED.load(Ordering::Relaxed)
}
/// A completed measurement window takes the accumulated counters atomically.
/// An empty/missing record is not evidence an immutable block was cold.
pub fn take_block_observations() -> BlockObservationWindow {
    let Some(lock) = OBSERVATIONS.get() else {
        return BlockObservationWindow::default();
    };
    let Ok(mut values) = lock.lock() else {
        return BlockObservationWindow::default();
    };
    let old = std::mem::take(&mut *values);
    BlockObservationWindow {
        blocks: old.blocks.into_values().collect(),
        dropped_events: old.dropped,
    }
}
pub(crate) fn record_block(
    id: BlockIdentity,
    codec: BlockCodec,
    raw: u32,
    encoded: u32,
    access: BlockAccess,
    hit: bool,
    requested: usize,
    decode_ns: u64,
    admitted: bool,
    bypassed: bool,
) {
    if !telemetry_enabled(access) {
        return;
    }
    let Ok(mut table) = OBSERVATIONS.get_or_init(Default::default).lock() else {
        return;
    };
    if !table.blocks.contains_key(&id) && table.blocks.len() >= MAX_TRACKED {
        table.dropped = table.dropped.saturating_add(1);
        return;
    }
    let row = table
        .blocks
        .entry(id)
        .or_insert_with(|| BlockObservation::new(id, codec, raw, encoded));
    if row.codec != codec || row.raw_bytes != raw || row.encoded_bytes != encoded {
        table.dropped = table.dropped.saturating_add(1);
        return;
    }
    let called = match (access, hit) {
        (BlockAccess::Point, true) => &mut row.point_hits,
        (BlockAccess::Point, false) => &mut row.point_misses,
        (BlockAccess::Scan, true) => &mut row.scan_hits,
        (BlockAccess::Scan, false) => &mut row.scan_misses,
        (BlockAccess::Verification, _) => return,
    };
    *called = called.saturating_add(1);
    row.requested_bytes = row.requested_bytes.saturating_add(requested as u64);
    row.cache_admissions = row.cache_admissions.saturating_add(u64::from(admitted));
    row.cache_bypasses = row.cache_bypasses.saturating_add(u64::from(bypassed));
    if !hit {
        row.decoded_bytes = row.decoded_bytes.saturating_add(raw as u64);
        row.decode_ns = row.decode_ns.saturating_add(decode_ns);
    }
}

/// Device/workload coefficients are explicit. They are not inferred from
/// compression ratio. Sizes include directory overhead; codec costs come
/// from a bounded trial on real data and the actual execution environment.
#[derive(Clone, Copy, Debug)]
pub struct CodecTrial {
    pub codec: BlockCodec,
    pub bytes: u64,
    pub decode_ns: u64,
    pub checksum_ns: u64,
    pub encode_ns: u64,
    pub point_hit_ns: u64,
    pub scan_hit_ns: u64,
    /// Raw bytes in a checked frame, not an ordinary mapped tensor. Such a
    /// frame must verify the full block on every access.
    pub raw_frame: bool,
    /// A compressed candidate that cannot beat the raw frame is not a writer option.
    pub eligible: bool,
}
#[derive(Clone, Copy, Debug, Default)]
pub struct Workload {
    /// False means unknown/no complete observation window, not idle.
    pub observed: bool,
    pub point_hits: u64,
    pub point_misses: u64,
    pub scan_hits: u64,
    pub scan_misses: u64,
}
#[derive(Clone, Copy, Debug)]
pub struct AdaptiveCost {
    pub storage_ns_per_kib_window: u64,
    pub read_ns_per_kib: u64,
    pub write_ns_per_kib: u64,
    pub raw_point_bytes: u64,
    pub rewrite_amortization_windows: u32,
    /// Unchanged physical bytes also copied/read by the enclosing COW commit.
    pub rewrite_extra_bytes: u64,
    pub min_residency_windows: u32,
    pub improvement_percent: u32,
    pub consecutive_windows: u32,
}
impl Default for AdaptiveCost {
    fn default() -> Self {
        Self {
            storage_ns_per_kib_window: 100_000,
            read_ns_per_kib: 1_000,
            write_ns_per_kib: 2_000,
            raw_point_bytes: 4096,
            rewrite_amortization_windows: 4,
            rewrite_extra_bytes: 0,
            min_residency_windows: 3,
            improvement_percent: 15,
            consecutive_windows: 2,
        }
    }
}
fn kib(n: u64) -> u128 {
    u128::from(n.div_ceil(1024))
}
fn term(n: u64, k: u128) -> u128 {
    u128::from(n).saturating_mul(k)
}
fn rank(codec: BlockCodec) -> u8 {
    match codec {
        BlockCodec::Raw => 0,
        BlockCodec::Lz4 => 1,
        BlockCodec::Zstd => 2,
        BlockCodec::Auto => 3,
    }
}
impl AdaptiveCost {
    pub fn score(&self, trial: CodecTrial, w: Workload) -> u128 {
        let mapped_raw = trial.codec == BlockCodec::Raw && !trial.raw_frame;
        let framed_raw = trial.codec == BlockCodec::Raw && trial.raw_frame;
        let point = if mapped_raw {
            trial.bytes.min(self.raw_point_bytes)
        } else {
            trial.bytes
        };
        let decode = if mapped_raw {
            0
        } else {
            u128::from(trial.decode_ns) + u128::from(trial.checksum_ns)
        };
        let point_miss = kib(point) * u128::from(self.read_ns_per_kib) + decode;
        let scan_miss = kib(trial.bytes) * u128::from(self.read_ns_per_kib) + decode;
        let point_misses = if framed_raw {
            w.point_misses.saturating_add(w.point_hits)
        } else {
            w.point_misses
        };
        let scan_misses = if framed_raw {
            w.scan_misses.saturating_add(w.scan_hits)
        } else {
            w.scan_misses
        };
        let point_hits = if framed_raw { 0 } else { w.point_hits };
        let scan_hits = if framed_raw { 0 } else { w.scan_hits };
        kib(trial.bytes)
            .saturating_mul(u128::from(self.storage_ns_per_kib_window))
            .saturating_add(term(point_misses, point_miss))
            .saturating_add(term(scan_misses, scan_miss))
            .saturating_add(term(point_hits, u128::from(trial.point_hit_ns)))
            .saturating_add(term(scan_hits, u128::from(trial.scan_hit_ns)))
    }
    fn rewrite(&self, old: CodecTrial, new: CodecTrial) -> u128 {
        let source = if old.codec == BlockCodec::Raw && !old.raw_frame {
            0
        } else {
            u128::from(old.decode_ns) + u128::from(old.checksum_ns)
        };
        (source
            + u128::from(new.encode_ns)
            + kib(old.bytes) * u128::from(self.read_ns_per_kib)
            + kib(new.bytes) * u128::from(self.write_ns_per_kib)
            + kib(self.rewrite_extra_bytes)
                * (u128::from(self.read_ns_per_kib) + u128::from(self.write_ns_per_kib)))
            / u128::from(self.rewrite_amortization_windows.max(1))
    }
}
#[derive(Clone, Copy, Debug)]
pub struct AdaptiveState {
    pub current: BlockCodec,
    pub resident_windows: u32,
    candidate: Option<BlockCodec>,
    streak: u32,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Proposal {
    Keep,
    Unknown,
    Reencode(BlockCodec),
}
impl AdaptiveState {
    pub fn new(current: BlockCodec) -> Self {
        Self {
            current,
            resident_windows: 0,
            candidate: None,
            streak: 0,
        }
    }
    /// The returned proposal never changes current physical encoding. After
    /// actual copy-on-write publication succeeds, the caller must call
    /// published(). Missing windows and failed publications do not advance
    /// an imagined storage migration.
    pub fn observe(
        &mut self,
        policy: AdaptiveCost,
        trials: &[CodecTrial],
        window: Workload,
    ) -> Proposal {
        if !window.observed {
            self.candidate = None;
            self.streak = 0;
            return Proposal::Unknown;
        }
        if trials.len() != 3
            || [BlockCodec::Raw, BlockCodec::Lz4, BlockCodec::Zstd]
                .iter()
                .any(|codec| trials.iter().filter(|t| t.codec == *codec).count() != 1)
        {
            self.candidate = None;
            self.streak = 0;
            return Proposal::Unknown;
        }
        let Some(old) = trials.iter().find(|t| t.codec == self.current).copied() else {
            return Proposal::Unknown;
        };
        self.resident_windows = self.resident_windows.saturating_add(1);
        let baseline = policy.score(old, window);
        let (best, cost) = trials
            .iter()
            .copied()
            .filter(|trial| trial.eligible || trial.codec == self.current)
            .map(|trial| {
                let score = policy.score(trial, window);
                let cost = if trial.codec == self.current {
                    score
                } else {
                    score.saturating_add(policy.rewrite(old, trial))
                };
                (trial, cost)
            })
            .min_by_key(|(t, c)| (*c, rank(t.codec)))
            .unwrap();
        let improvement = 100u128.saturating_sub(u128::from(policy.improvement_percent.min(100)));
        if best.codec == self.current
            || baseline == 0
            || cost.saturating_mul(100) > baseline.saturating_mul(improvement)
        {
            self.candidate = None;
            self.streak = 0;
            return Proposal::Keep;
        }
        if self.candidate == Some(best.codec) {
            self.streak = self.streak.saturating_add(1);
        } else {
            self.candidate = Some(best.codec);
            self.streak = 1;
        }
        if self.resident_windows >= policy.min_residency_windows
            && self.streak >= policy.consecutive_windows.max(1)
        {
            Proposal::Reencode(best.codec)
        } else {
            Proposal::Keep
        }
    }
    /// Call only after the new immutable part is durably named by CURRENT.
    pub fn published(&mut self, codec: BlockCodec) {
        self.current = codec;
        self.resident_windows = 0;
        self.candidate = None;
        self.streak = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn trials() -> [CodecTrial; 3] {
        [
            CodecTrial {
                codec: BlockCodec::Raw,
                bytes: 65536,
                decode_ns: 0,
                checksum_ns: 0,
                encode_ns: 0,
                point_hit_ns: 0,
                scan_hit_ns: 0,
                raw_frame: false,
                eligible: true,
            },
            CodecTrial {
                codec: BlockCodec::Lz4,
                bytes: 32768,
                decode_ns: 5000,
                checksum_ns: 15000,
                encode_ns: 30000,
                point_hit_ns: 0,
                scan_hit_ns: 0,
                raw_frame: false,
                eligible: true,
            },
            CodecTrial {
                codec: BlockCodec::Zstd,
                bytes: 16384,
                decode_ns: 40000,
                checksum_ns: 15000,
                encode_ns: 200000,
                point_hit_ns: 0,
                scan_hit_ns: 0,
                raw_frame: false,
                eligible: true,
            },
        ]
    }
    #[test]
    fn hysteresis_and_publication() {
        let mut state = AdaptiveState::new(BlockCodec::Raw);
        let p = AdaptiveCost::default();
        let c = trials();
        let cold = Workload {
            observed: true,
            ..Default::default()
        };
        assert_eq!(state.observe(p, &c, cold), Proposal::Keep);
        assert_eq!(state.observe(p, &c, cold), Proposal::Keep);
        assert_eq!(
            state.observe(p, &c, cold),
            Proposal::Reencode(BlockCodec::Zstd)
        );
        assert_eq!(state.current, BlockCodec::Raw);
        state.published(BlockCodec::Zstd);
        let hot = Workload {
            observed: true,
            point_misses: 1000,
            ..Default::default()
        };
        for _ in 0..2 {
            assert_eq!(state.observe(p, &c, hot), Proposal::Keep);
        }
        assert_eq!(
            state.observe(p, &c, hot),
            Proposal::Reencode(BlockCodec::Raw)
        );
        assert_eq!(state.current, BlockCodec::Zstd);
        // Missing observations cannot be interpreted as a zero-access period.
        assert_eq!(state.observe(p, &c, Workload::default()), Proposal::Unknown);
        assert_eq!(state.current, BlockCodec::Zstd);
    }
}
