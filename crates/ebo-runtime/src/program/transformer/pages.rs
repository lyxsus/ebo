//! Exact CPU attention. Pages are shared by handles, never by tenant or content.
//! K is [group, channel, token], V is [group, token, channel]. A dot product
//! advances along channels and a weighted sum along tokens, in reference order.
use super::{Array, KvCache, Result, Value, math32, size};
use std::{
    rc::Rc,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
};

const P: usize = 32;
const SCRATCH: usize = 4096;
const FORMAT: &[u8; 8] = b"EBOKV001";

#[derive(Default)]
struct Pool {
    live: AtomicUsize,
    peak: AtomicUsize,
    calls: AtomicUsize,
    copied: AtomicUsize,
    limit: usize,
}

/// A shared page-payload limit. Give independent workers clones of this value.
/// Heap limits still apply to page tables, decoded tensors and scratch.
#[derive(Clone)]
pub struct KvBudget(Arc<Pool>);
impl KvBudget {
    /// Host selection must also rule out device-backed attention.
    pub fn exact_cpu() -> bool {
        ebo_numeric::exact_products()
    }
    pub fn new(bytes: usize) -> Self {
        Self(Arc::new(Pool {
            limit: bytes,
            ..Default::default()
        }))
    }
    /// A new, independent root. Clone a returned cache to fork its history.
    pub fn cache(&self) -> KvCache {
        KvCache {
            paged: Some(Bank {
                budget: self.clone(),
                layers: vec![],
            }),
            ..Default::default()
        }
    }
    pub fn live_bytes(&self) -> usize {
        self.0.live.load(Relaxed)
    }
    pub fn peak_bytes(&self) -> usize {
        self.0.peak.load(Relaxed)
    }
    pub fn layer_calls(&self) -> usize {
        self.0.calls.load(Relaxed)
    }
    /// Bytes copied from retained partial pages, excluding new K/V.
    pub fn copied_bytes(&self) -> usize {
        self.0.copied.load(Relaxed)
    }
    fn reserve(&self, bytes: usize) -> Result<Charge> {
        if let Some(e) = ebo_memory::lacks(bytes) {
            return Err(e);
        }
        let mut old = self.0.live.load(Relaxed);
        loop {
            let next = old
                .checked_add(bytes)
                .filter(|n| *n <= self.0.limit)
                .ok_or("KV page budget exhausted")?;
            match self
                .0
                .live
                .compare_exchange_weak(old, next, Relaxed, Relaxed)
            {
                Ok(_) => break,
                Err(current) => old = current,
            }
        }
        self.0.peak.fetch_max(old + bytes, Relaxed);
        Ok(Charge(self.clone(), bytes))
    }
}
struct Charge(KvBudget, usize);
impl Drop for Charge {
    fn drop(&mut self) {
        self.0.0.live.fetch_sub(self.1, Relaxed);
    }
}
struct Page {
    bytes: Vec<f32>,
    _charge: Charge,
}
#[derive(Clone)]
pub(super) struct Bank {
    budget: KvBudget,
    layers: Vec<Store>,
}
#[derive(Clone)]
struct Store {
    g: usize,
    d: usize,
    t: usize,
    pages: Vec<Rc<Page>>,
}
impl Bank {
    pub(super) fn complete(&self, n: usize, end: usize) -> bool {
        self.layers.len() == n && self.layers.iter().all(|s| s.t == end)
    }
    pub(super) fn trim(&mut self, len: usize) {
        if len == 0 {
            self.layers.clear()
        }
        for s in &mut self.layers {
            s.pages.truncate(len.div_ceil(P));
            s.t = len;
        }
    }
    pub(super) fn run(
        &mut self,
        index: usize,
        start: usize,
        q: Array,
        k: Array,
        v: Array,
    ) -> Result<Value> {
        let (g, n, d) = (k.shape[0], k.shape[1], k.shape[2]);
        let end = start.checked_add(n).ok_or("KV position overflow")?;
        size(&[g, end, d])?;
        size(&[n, end])?;
        if start == 0 && index == self.layers.len() {
            self.layers
                .try_reserve(1)
                .map_err(|_| "KV layer allocation")?;
            self.layers.push(Store {
                g,
                d,
                t: 0,
                pages: vec![],
            });
        }
        let s = self
            .layers
            .get_mut(index)
            .ok_or("unexpected new cache layer")?;
        if (s.g, s.t, s.d) != (g, start, d) {
            return Err("stale cache shape".into());
        }
        s.append(&self.budget, &k, &v)?;
        let result = s.ordered(&q)?.output()?;
        self.budget.0.calls.fetch_add(1, Relaxed);
        Ok(result)
    }
}
impl Store {
    fn page(&self, pool: &KvBudget) -> Result<Rc<Page>> {
        let words = size(&[2, self.g, self.d, P])?;
        let charge = pool.reserve(words * 4)?;
        let mut bytes = Vec::new();
        bytes
            .try_reserve_exact(words)
            .map_err(|_| "KV page allocation")?;
        if bytes.capacity() != words {
            return Err("unexpected KV allocation size".into());
        }
        bytes.resize(words, 0.);
        Ok(Rc::new(Page {
            bytes,
            _charge: charge,
        }))
    }
    fn append(&mut self, pool: &KvBudget, k: &Array, v: &Array) -> Result<()> {
        let n = k.shape[1];
        let count = (self.t + n).div_ceil(P) - self.pages.len();
        self.pages
            .try_reserve(count)
            .map_err(|_| "KV page table allocation")?;
        let tail = self.t % P;
        if tail != 0 && Rc::strong_count(self.pages.last().unwrap()) > 1 {
            let mut copy = self.page(pool)?;
            let src = &self.pages.last().unwrap().bytes;
            let dst = &mut Rc::get_mut(&mut copy).unwrap().bytes;
            for j in 0..self.g * self.d {
                let off = j * P;
                dst[off..off + tail].copy_from_slice(&src[off..off + tail]);
            }
            for h in 0..self.g {
                let off = (self.g + h) * P * self.d;
                dst[off..off + tail * self.d].copy_from_slice(&src[off..off + tail * self.d]);
            }
            pool.0.copied.fetch_add(8 * self.g * self.d * tail, Relaxed);
            *self.pages.last_mut().unwrap() = copy;
        }
        for _ in 0..count {
            self.pages.push(self.page(pool)?);
        }
        for t in 0..n {
            let at = self.t + t;
            let dst = &mut Rc::get_mut(&mut self.pages[at / P]).unwrap().bytes;
            for h in 0..self.g {
                let src = (h * n + t) * self.d;
                for c in 0..self.d {
                    dst[(h * self.d + c) * P + at % P] = k.data[src + c]
                }
                let dest = ((self.g + h) * P + at % P) * self.d;
                dst[dest..dest + self.d].copy_from_slice(&v.data[src..src + self.d]);
            }
        }
        self.t += n;
        Ok(())
    }
}
// SIMD lanes are independent tokens. Each dot keeps the original channel order.
#[inline(always)]
fn scores<const P: usize>(query: &[f32], keys: &[f32], scale: f32, tmp: &mut [f32; P]) {
    let mut a = [0f32; P];
    for (&x, row) in query.iter().zip(keys.chunks_exact(P)) {
        for lane in 0..P {
            a[lane] += x * row[lane]
        }
    }
    for i in 0..P {
        tmp[i] = a[i] * scale
    }
}

#[inline(always)]
fn accumulate<const D: usize>(dst: &mut [f32], vals: &[f32], weights: &[f32]) {
    let a: &mut [f32; D] = dst.try_into().unwrap();
    for (&w, v) in weights.iter().zip(vals.chunks_exact(D)) {
        for j in 0..D {
            a[j] += w * v[j]
        }
    }
}
impl Store {
    fn ordered(&self, q: &Array) -> Result<Array> {
        #[cfg(target_arch = "x86_64")]
        if is_x86_feature_detected!("avx512f") && is_x86_feature_detected!("avx2") {
            // SAFETY: checked both required features above.
            unsafe { return self.vector_ordered(q) }
        }
        self.ordered_inner(q)
    }
    #[cfg(target_arch = "x86_64")]
    #[target_feature(enable = "avx512f,avx2")]
    unsafe fn vector_ordered(&self, q: &Array) -> Result<Array> {
        self.ordered_inner(q)
    }
    #[inline(always)]
    fn ordered_inner(&self, q: &Array) -> Result<Array> {
        let [h, n, d] = q.shape[..] else {
            unreachable!()
        };
        assert!(h % self.g == 0 && n > 0 && n <= self.t && d == self.d);
        let mut out = vec![0.; q.data.len()];
        let scale = (d as f32).sqrt().recip();
        let mut tmp = [0f32; P];
        // Keep the first 4096 scores, then their exponentials.
        let mut cache = vec![0f32; self.t.min(SCRATCH)];
        for (row, (query, dst)) in q
            .data
            .chunks_exact(d)
            .zip(out.chunks_exact_mut(d))
            .enumerate()
        {
            if row % 32 == 0
                && let Some(e) = ebo_memory::exceeded()
            {
                return Err(e);
            }
            let base = ((row / n) / (h / self.g)) * P * d;
            let vbase = base + self.g * P * d;
            let visible = self.t - n + row % n + 1;
            let pages = &self.pages[..visible.div_ceil(P)];
            // Each lane tracks a maximum, never a partial sum.
            let mut maxima = [f32::NEG_INFINITY; P];
            for (j, page) in pages.iter().enumerate() {
                if j % 128 == 0
                    && let Some(e) = ebo_memory::exceeded()
                {
                    return Err(e);
                }
                let len = P.min(visible - j * P);
                scores(query, &page.bytes[base..base + P * d], scale, &mut tmp);
                if j * P < cache.len() {
                    cache[j * P..j * P + len].copy_from_slice(&tmp[..len]);
                }
                if len < P {
                    tmp[len..].fill(f32::NEG_INFINITY);
                }
                for lane in 0..P {
                    if tmp[lane] > maxima[lane] {
                        maxima[lane] = tmp[lane]
                    }
                }
            }
            let m = maxima.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            let mut z = 0f32;
            for (j, page) in pages.iter().enumerate() {
                if j % 128 == 0
                    && let Some(e) = ebo_memory::exceeded()
                {
                    return Err(e);
                }
                let len = P.min(visible - j * P);
                let w = if j * P < cache.len() {
                    &mut cache[j * P..j * P + len]
                } else {
                    scores(query, &page.bytes[base..base + P * d], scale, &mut tmp);
                    &mut tmp[..len]
                };
                math32::exp_shifted(w, m);
                for &x in w.iter() {
                    z += x
                }
            }
            for (j, page) in pages.iter().enumerate() {
                if j % 128 == 0
                    && let Some(e) = ebo_memory::exceeded()
                {
                    return Err(e);
                }
                let len = P.min(visible - j * P);
                let w = if j * P < cache.len() {
                    &mut cache[j * P..j * P + len]
                } else {
                    scores(query, &page.bytes[base..base + P * d], scale, &mut tmp);
                    math32::exp_shifted(&mut tmp[..len], m);
                    &mut tmp[..len]
                };
                for x in w.iter_mut() {
                    *x /= z
                }
                let v = &page.bytes[vbase..vbase + len * d];
                match d {
                    8 => accumulate::<8>(dst, v, w),
                    16 => accumulate::<16>(dst, v, w),
                    64 => accumulate::<64>(dst, v, w),
                    128 => accumulate::<128>(dst, v, w),
                    _ => {
                        for (&a, b) in w.iter().zip(v.chunks_exact(d)) {
                            for (r, x) in dst.iter_mut().zip(b) {
                                *r += a * x
                            }
                        }
                    }
                }
            }
        }
        Ok(Array {
            shape: q.shape.clone(),
            data: out,
        })
    }
}

// The host authenticates and bounds each record before handing it to us.
// Only logical values are exported. A truncated suffix can still physically
// occupy a shared last page and must never be included in the artifact.
impl KvCache {
    /// Emit a header, layer descriptions and one compact K,V record per page.
    pub fn write_prefix(&self, mut emit: impl FnMut(&[u8]) -> Result<()>) -> Result<()> {
        let bank = self.paged.as_ref().ok_or("expected paged KV")?;
        if self.failed
            || self.position == 0
            || bank.layers.is_empty()
            || !bank.complete(bank.layers.len(), self.position)
        {
            return Err("no committed KV prefix".into());
        }
        let mut header = FORMAT.to_vec();
        for v in [self.position, bank.layers.len()] {
            header.extend((v as u64).to_le_bytes());
        }
        emit(&header)?;
        let mut data = vec![];
        for s in &bank.layers {
            let mut dims = [0; 16];
            dims[..8].copy_from_slice(&(s.g as u64).to_le_bytes());
            dims[8..].copy_from_slice(&(s.d as u64).to_le_bytes());
            emit(&dims)?;
            for (j, p) in s.pages.iter().enumerate() {
                if let Some(e) = ebo_memory::exceeded() {
                    return Err(e);
                }
                let n = P.min(self.position - j * P);
                let bytes = s.g * n * s.d * 8;
                if let Some(e) = ebo_memory::lacks(bytes) {
                    return Err(e);
                }
                data.clear();
                data.try_reserve(bytes)
                    .map_err(|_| "KV export allocation")?;
                for h in 0..s.g {
                    for t in 0..n {
                        for d in 0..s.d {
                            data.extend_from_slice(&p.bytes[(h * s.d + d) * P + t].to_le_bytes());
                        }
                    }
                }
                for h in 0..s.g {
                    let start = (s.g + h) * P * s.d;
                    for v in &p.bytes[start..start + n * s.d] {
                        data.extend_from_slice(&v.to_le_bytes());
                    }
                }
                emit(&data)?;
            }
        }
        Ok(())
    }
}

impl KvBudget {
    /// Decode only authenticated records. The argument to read is the exact
    /// uncompressed length. An error drops the entire unpublished cache.
    pub fn read_prefix(
        &self,
        expected: usize,
        mut read: impl FnMut(usize) -> Result<Vec<u8>>,
    ) -> Result<KvCache> {
        let number = |b: &[u8]| {
            usize::try_from(u64::from_le_bytes(b.try_into().unwrap())).map_err(|_| "KV dimension")
        };
        let h = read(24)?;
        if h.len() != 24 || &h[..8] != FORMAT || expected == 0 || number(&h[8..16])? != expected {
            return Err("invalid KV prefix".into());
        }
        let count = number(&h[16..])?;
        if count == 0 || count > self.0.limit / (P * 8) {
            return Err("invalid KV layer count".into());
        }
        let mut c = self.cache();
        let bank = c.paged.as_mut().unwrap();
        for _ in 0..count {
            let dims = read(16)?;
            if dims.len() != 16 {
                return Err("invalid KV dimensions".into());
            }
            let (g, d) = (number(&dims[..8])?, number(&dims[8..])?);
            size(&[g, expected, d])?;
            let mut s = Store {
                g,
                d,
                t: 0,
                pages: vec![],
            };
            for at in (0..expected).step_by(P) {
                let n = P.min(expected - at);
                let len = size(&[2, g, n, d])? * 4;
                if len > self.0.limit {
                    return Err("KV page exceeds budget".into());
                }
                if let Some(e) = ebo_memory::lacks(len.saturating_mul(2)) {
                    return Err(e);
                }
                let raw = read(len)?;
                if raw.len() != len {
                    return Err("invalid KV page size".into());
                }
                let array = |b: &[u8]| Array {
                    shape: vec![g, n, d],
                    data: b
                        .chunks_exact(4)
                        .map(|x| f32::from_le_bytes(x.try_into().unwrap()))
                        .collect(),
                };
                let k = array(&raw[..len / 2]);
                let v = array(&raw[len / 2..]);
                if !super::finite(&k.data) || !super::finite(&v.data) {
                    return Err("nonfinite KV".into());
                }
                s.append(self, &k, &v)?;
            }
            bank.layers
                .try_reserve(1)
                .map_err(|_| "KV layer allocation")?;
            bank.layers.push(s);
        }
        c.position = expected;
        Ok(c)
    }
}

#[cfg(test)]
mod tests;
