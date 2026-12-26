//! CPU kernels for dense products. Several output columns advance side by
//! side, but every element still adds its terms from left to right, starting
//! at zero, with a separate rounding after each product and each sum. The
//! bits therefore match the scalar loop on every machine, vector width and
//! thread count. A host that asks for fast math also gets fused
//! multiply-adds, whose bits differ, where the processor has them.
use super::hands;
use rayon::prelude::*;
use std::{
    ops::{Add, Mul, Range},
    sync::{Mutex, OnceLock},
};

mod sealed {
    use super::{Add, Mul, TILE};

    pub trait Real: Copy + Default + Send + Sync + Add<Output = Self> + Mul<Output = Self> {
        /// self * b + c with one rounding.
        fn fused(self, b: Self, c: Self) -> Self;
        /// The vendor library's product, if the host asked for one.
        fn vendor(x: &[Self], w: &[Self], k: usize, transposed: bool, z: &mut [Self]) -> bool;
    }

    pub trait Cell<T: super::Real>: Copy + Send + Sync {
        fn get(self) -> T;
        /// The same cells as numbers in memory, if they already are.
        fn plain(_: &[Self]) -> Option<&[T]> {
            None
        }
        /// Four rows to columns, widened to the result type.
        #[inline(always)]
        fn tile(rows: [&[Self; TILE]; 4]) -> [[T; 4]; TILE] {
            std::array::from_fn(|h| rows.map(|row| row[h].get()))
        }
    }
}
/// Supported computation types: Float32 and Float64.
pub trait Real: sealed::Real {}
impl Real for f32 {}
impl Real for f64 {}

/// Supported stored cells: native floats or the exact compact byte formats.
pub trait Cell<T: Real>: sealed::Cell<T> {}
impl<T: Real, C: sealed::Cell<T>> Cell<T> for C {}

impl sealed::Real for f32 {
    #[inline(always)]
    fn fused(self, b: Self, c: Self) -> Self {
        self.mul_add(b, c)
    }
    fn vendor(x: &[Self], w: &[Self], k: usize, transposed: bool, z: &mut [Self]) -> bool {
        super::vendor::single(x, w, k, transposed, z)
    }
}
impl sealed::Real for f64 {
    #[inline(always)]
    fn fused(self, b: Self, c: Self) -> Self {
        self.mul_add(b, c)
    }
    fn vendor(x: &[Self], w: &[Self], k: usize, transposed: bool, z: &mut [Self]) -> bool {
        super::vendor::double(x, w, k, transposed, z)
    }
}

/// A stored element. Checkpoint bytes need no alignment and no copy.
impl sealed::Cell<f64> for f64 {
    fn plain(cells: &[f64]) -> Option<&[f64]> {
        Some(cells)
    }
    #[inline(always)]
    fn get(self) -> f64 {
        self
    }
}
/// Compilers do not recover the shuffles from a scalar transpose, so the
/// FP32 storage formats name them where 128-bit vectors always exist.
macro_rules! cell {
    ($cell:ty, $shuffle:ident, |$c:ident| $value:expr, |$s:ident| $plain:expr) => {
        impl sealed::Cell<f32> for $cell {
            fn plain($s: &[Self]) -> Option<&[f32]> {
                $plain
            }
            #[inline(always)]
            fn get(self) -> f32 {
                let $c = self;
                $value
            }
            #[cfg(any(target_arch = "x86_64", target_arch = "aarch64"))]
            #[inline(always)]
            fn tile(rows: [&[Self; TILE]; 4]) -> [[f32; 4]; TILE] {
                // SAFETY: SSE2 and NEON are part of their base architectures.
                // Each pointer covers exactly TILE elements and loads accept
                // any alignment. Eight vectors and the result have one size.
                unsafe { std::mem::transmute(shuffle::$shuffle(rows.map(|r| r.as_ptr().cast()))) }
            }
        }
    };
}
cell!(f32, words, |c| c, |cells| Some(cells));
// Little-endian FP32, BF16 (the upper half of an FP32) and signed bytes.
cell!([u8; 4], words, |c| f32::from_le_bytes(c), |cells| {
    // SAFETY: any four bytes are an FP32 number.
    let (before, numbers, _) = unsafe { cells.align_to::<f32>() };
    (cfg!(target_endian = "little") && before.is_empty()).then_some(numbers)
});
cell!(
    [u8; 2],
    halves,
    |c| f32::from_le_bytes([0, 0, c[0], c[1]]),
    |_cells| None
);
cell!([u8; 1], bytes, |c| c[0] as i8 as f32, |_cells| None);

#[cfg(target_arch = "x86_64")]
mod shuffle {
    use std::arch::x86_64::*;
    #[inline(always)]
    unsafe fn four(p: [*const f32; 4], at: usize) -> [__m128; 4] {
        unsafe {
            let [a, b, c, d] = p.map(|p| _mm_loadu_ps(p.add(at)));
            let (e, f) = (_mm_unpacklo_ps(a, c), _mm_unpackhi_ps(a, c));
            let (g, h) = (_mm_unpacklo_ps(b, d), _mm_unpackhi_ps(b, d));
            [
                _mm_unpacklo_ps(e, g),
                _mm_unpackhi_ps(e, g),
                _mm_unpacklo_ps(f, h),
                _mm_unpackhi_ps(f, h),
            ]
        }
    }
    #[inline(always)]
    pub unsafe fn words(p: [*const f32; 4]) -> [[__m128; 4]; 2] {
        unsafe { [four(p, 0), four(p, 4)] }
    }
    #[inline(always)]
    unsafe fn interleave([a, b, c, d]: [__m128i; 4]) -> [__m128i; 4] {
        unsafe {
            let (e, f) = (_mm_unpacklo_epi16(a, c), _mm_unpackhi_epi16(a, c));
            let (g, h) = (_mm_unpacklo_epi16(b, d), _mm_unpackhi_epi16(b, d));
            [
                _mm_unpacklo_epi16(e, g),
                _mm_unpackhi_epi16(e, g),
                _mm_unpacklo_epi16(f, h),
                _mm_unpackhi_epi16(f, h),
            ]
        }
    }
    #[inline(always)]
    pub unsafe fn halves(p: [*const __m128i; 4]) -> [[__m128; 2]; 4] {
        unsafe {
            let zero = _mm_setzero_si128();
            interleave(p.map(|p| _mm_loadu_si128(p))).map(|v| {
                [
                    _mm_castsi128_ps(_mm_unpacklo_epi16(zero, v)),
                    _mm_castsi128_ps(_mm_unpackhi_epi16(zero, v)),
                ]
            })
        }
    }
    #[inline(always)]
    pub unsafe fn bytes(p: [*const __m128i; 4]) -> [[__m128; 2]; 4] {
        unsafe {
            let zero = _mm_setzero_si128();
            // A byte in the top quarter of a word keeps its sign when shifted.
            let wide = p.map(|p| _mm_unpacklo_epi8(zero, _mm_loadl_epi64(p)));
            interleave(wide).map(|v| {
                [
                    _mm_cvtepi32_ps(_mm_srai_epi32::<24>(_mm_unpacklo_epi16(zero, v))),
                    _mm_cvtepi32_ps(_mm_srai_epi32::<24>(_mm_unpackhi_epi16(zero, v))),
                ]
            })
        }
    }
}
#[cfg(target_arch = "aarch64")]
mod shuffle {
    use std::arch::aarch64::*;
    #[inline(always)]
    unsafe fn four(p: [*const f32; 4], at: usize) -> [float32x4_t; 4] {
        unsafe {
            let [a, b, c, d] = p.map(|p| vld1q_f32(p.add(at)));
            let (e, f) = (vzip1q_f32(a, c), vzip2q_f32(a, c));
            let (g, h) = (vzip1q_f32(b, d), vzip2q_f32(b, d));
            [
                vzip1q_f32(e, g),
                vzip2q_f32(e, g),
                vzip1q_f32(f, h),
                vzip2q_f32(f, h),
            ]
        }
    }
    #[inline(always)]
    pub unsafe fn words(p: [*const f32; 4]) -> [[float32x4_t; 4]; 2] {
        unsafe { [four(p, 0), four(p, 4)] }
    }
    #[inline(always)]
    unsafe fn interleave([a, b, c, d]: [int16x8_t; 4]) -> [int16x8_t; 4] {
        unsafe {
            let (e, f) = (vzip1q_s16(a, c), vzip2q_s16(a, c));
            let (g, h) = (vzip1q_s16(b, d), vzip2q_s16(b, d));
            [
                vzip1q_s16(e, g),
                vzip2q_s16(e, g),
                vzip1q_s16(f, h),
                vzip2q_s16(f, h),
            ]
        }
    }
    #[inline(always)]
    pub unsafe fn halves(p: [*const i8; 4]) -> [[float32x4_t; 2]; 4] {
        unsafe {
            interleave(p.map(|p| vreinterpretq_s16_s8(vld1q_s8(p)))).map(|v| {
                [
                    vreinterpretq_f32_s32(vshll_n_s16::<16>(vget_low_s16(v))),
                    vreinterpretq_f32_s32(vshll_high_n_s16::<16>(v)),
                ]
            })
        }
    }
    #[inline(always)]
    pub unsafe fn bytes(p: [*const i8; 4]) -> [[float32x4_t; 2]; 4] {
        unsafe {
            interleave(p.map(|p| vmovl_s8(vld1_s8(p)))).map(|v| {
                [
                    vcvtq_f32_s32(vmovl_s16(vget_low_s16(v))),
                    vcvtq_f32_s32(vmovl_high_s16(v)),
                ]
            })
        }
    }
}

/// A matrix with `k` contraction entries per output column. Stored [k, n],
/// or [n, k] when transposed.
#[derive(Clone, Copy)]
pub struct Matrix<'a, C> {
    pub cells: &'a [C],
    pub k: usize,
    pub transposed: bool,
}

/// Output columns per panel, contraction entries per packed block and
/// input rows per kernel call.
const LANES: usize = 16;
const DEPTH: usize = 128;
const ROWS: usize = 4;
const TILE: usize = 8;
/// Multiply-adds worth handing to another thread.
const GRAIN: usize = 1 << 17;
const STREAM: usize = 256;

/// Host threads for one kernel. RAYON_NUM_THREADS lowers it.
#[inline]
pub fn threads() -> usize {
    static COUNT: OnceLock<usize> = OnceLock::new();
    if cfg!(target_family = "wasm") {
        return 1;
    }
    *COUNT.get_or_init(rayon::current_num_threads)
}

/// Compile the body once for the baseline and once for AVX2, and with fused
/// multiply-adds for fast math. `F` is true only where those are one
/// instruction.
macro_rules! vectorized {
    (fn $name:ident<$t:ident, $c:ident, const $f:ident>($($arg:ident: $ty:ty),* $(,)?) $(-> $out:ty)? $body:block) => {
        fn $name<$t: Real, $c: Cell<$t>>($($arg: $ty),*) $(-> $out)? {
            #[inline(always)]
            fn body<$t: Real, $c: Cell<$t>, const $f: bool>($($arg: $ty),*) $(-> $out)? $body
            #[cfg(target_arch = "x86_64")]
            {
                #[target_feature(enable = "avx512f,avx2,fma")]
                fn widest<$t: Real, $c: Cell<$t>>($($arg: $ty),*) $(-> $out)? {
                    body::<$t, $c, true>($($arg),*)
                }
                #[target_feature(enable = "avx2,fma")]
                fn fused<$t: Real, $c: Cell<$t>>($($arg: $ty),*) $(-> $out)? {
                    body::<$t, $c, true>($($arg),*)
                }
                #[target_feature(enable = "avx2")]
                fn wide<$t: Real, $c: Cell<$t>>($($arg: $ty),*) $(-> $out)? {
                    body::<$t, $c, false>($($arg),*)
                }
                if super::vendor::fast_math_enabled() && std::is_x86_feature_detected!("fma") {
                    if std::is_x86_feature_detected!("avx512f") {
                        // SAFETY: The processor supports these features.
                        return unsafe { widest::<$t, $c>($($arg),*) };
                    }
                    if std::is_x86_feature_detected!("avx2") {
                        // SAFETY: The processor supports these features.
                        return unsafe { fused::<$t, $c>($($arg),*) };
                    }
                }
                if std::is_x86_feature_detected!("avx2") {
                    // SAFETY: The processor supports AVX2.
                    return unsafe { wide::<$t, $c>($($arg),*) };
                }
            }
            if cfg!(target_arch = "aarch64") && super::vendor::fast_math_enabled() {
                return body::<$t, $c, true>($($arg),*);
            }
            body::<$t, $c, false>($($arg),*)
        }
    };
}

#[inline(always)]
fn step<T: Real, const F: bool>(sum: T, a: T, b: T) -> T {
    if F { a.fused(b, sum) } else { sum + a * b }
}

/// Do something with each part, on several threads.
fn spread<P: Send>(parts: Vec<P>, work: impl Fn(P) + Sync) {
    let parts: Vec<_> = parts.into_iter().map(|p| Mutex::new(Some(p))).collect();
    let one = |i: usize| {
        let part = parts[i].lock().ok().and_then(|mut part| part.take());
        work(part.expect("a part that nobody took"))
    };
    if !hands::share(threads(), parts.len(), &one) {
        (0..parts.len()).into_par_iter().for_each(one)
    }
}

/// How many numbers one thread computes a function of at once.
const RUN: usize = 512;

/// Replace each number by a function of it.
pub fn each(values: &mut [f32], f: impl Fn(f32) -> f32 + Sync) {
    let one = |part: &mut [f32]| part.iter_mut().for_each(|v| *v = f(*v));
    let run = RUN.max(values.len().div_ceil(threads() * 4));
    if values.len() < 2 * RUN || threads() == 1 {
        one(values)
    } else {
        spread(values.chunks_mut(run).collect(), one)
    }
}

/// z = x @ w for row-major x[m, k] and z[m, n].
/// Empty contractions produce zero. Nonempty buffers must have compatible
/// dimensions; malformed shapes panic before a native math library runs.
pub fn product<T: Real, C: Cell<T>>(x: &[T], w: Matrix<'_, C>, z: &mut [T]) {
    if x.is_empty() || w.cells.is_empty() || z.is_empty() {
        z.fill(T::default());
        return;
    }
    assert!(w.k > 0, "nonempty contraction requires a positive width");
    let (m, n) = (x.len() / w.k, w.cells.len() / w.k);
    assert!(
        x.len() == m * w.k && w.cells.len() == n * w.k && m.checked_mul(n) == Some(z.len()),
        "incompatible dense product dimensions"
    );
    if let Some(cells) = C::plain(w.cells)
        && T::vendor(x, cells, w.k, w.transposed, z)
    {
        return;
    }
    let work = m * w.cells.len();
    let panels = n.div_ceil(LANES);
    // Without packing, a task streams a slice of every stored row. Keep the
    // slices long.
    let streams = !w.transposed && m < ROWS;
    let tasks = (work / GRAIN)
        .min(threads() * 4)
        .min(if streams { n / STREAM } else { panels });
    if tasks < 2 || threads() == 1 {
        return columns(x, w, 0..n, z);
    }
    let edge = |i: usize| (panels * i / tasks * LANES).min(n);
    if m == 1 {
        let mut parts = Vec::with_capacity(tasks);
        let mut rest = z;
        for i in 0..tasks {
            let (part, tail) = rest.split_at_mut(edge(i + 1) - edge(i));
            parts.push((edge(i)..edge(i + 1), part));
            rest = tail;
        }
        spread(parts, |(range, part)| columns(x, w, range, part));
        return;
    }
    let mut parts: Vec<_> = (0..tasks).map(|i| (edge(i)..edge(i + 1), vec![])).collect();
    spread(parts.iter_mut().collect(), |(range, part)| {
        part.resize(m * range.len(), T::default());
        columns(x, w, range.clone(), part);
    });
    for (range, part) in parts {
        for (row, values) in z.chunks_exact_mut(n).zip(part.chunks_exact(range.len())) {
            row[range.clone()].copy_from_slice(values)
        }
    }
}

// The selected output columns, written densely to z[m, range].
vectorized! {
fn columns<T, C, const F>(x: &[T], w: Matrix<'_, C>, range: Range<usize>, z: &mut [T]) {
    let (k, width) = (w.k, range.len());
    z.fill(T::default());
    if !w.transposed && x.len() < ROWS * k {
        for (x, z) in x.chunks_exact(k).zip(z.chunks_exact_mut(width)) {
            accumulate::<T, C, F>(x, w, range.clone(), z)
        }
        return;
    }
    let mut panel = [[T::default(); LANES]; DEPTH];
    // Follow the stored rows, so that memory arrives in sequence.
    if w.transposed {
        for first in (0..width).step_by(LANES) {
            for start in (0..k).step_by(DEPTH) {
                block::<T, C, F>(x, w, &range, z, &mut panel, start, first)
            }
        }
    } else {
        for start in (0..k).step_by(DEPTH) {
            for first in (0..width).step_by(LANES) {
                block::<T, C, F>(x, w, &range, z, &mut panel, start, first)
            }
        }
    }
}
}

/// Pack one block of weights and continue every input row through it.
#[inline(always)]
fn block<T: Real, C: Cell<T>, const F: bool>(
    x: &[T],
    w: Matrix<'_, C>,
    range: &Range<usize>,
    z: &mut [T],
    panel: &mut [[T; LANES]; DEPTH],
    start: usize,
    first: usize,
) {
    let (k, width) = (w.k, range.len());
    let lanes = LANES.min(width - first);
    let panel = &mut panel[..DEPTH.min(k - start)];
    let column = range.start + first;
    if w.transposed {
        gather(w, start, column, lanes, panel)
    } else {
        let n = w.cells.len() / k;
        for (row, out) in w.cells[start * n..].chunks_exact(n).zip(panel.iter_mut()) {
            for (slot, c) in out.iter_mut().zip(&row[column..][..lanes]) {
                *slot = c.get()
            }
        }
    }
    for (x, z) in x.chunks(ROWS * k).zip(z.chunks_mut(ROWS * width)) {
        if x.len() == ROWS * k {
            kernel::<T, ROWS, F>(x, z, start, first, lanes, panel)
        } else {
            for (x, z) in x.chunks_exact(k).zip(z.chunks_exact_mut(width)) {
                kernel::<T, 1, F>(x, z, start, first, lanes, panel)
            }
        }
    }
}

/// Transpose stored rows into contraction order, one square tile at a time.
#[inline(always)]
fn gather<T: Real, C: Cell<T>>(
    w: Matrix<'_, C>,
    start: usize,
    column: usize,
    lanes: usize,
    panel: &mut [[T; LANES]],
) {
    let depth = panel.len();
    let row = |j: usize| &w.cells[(column + j) * w.k + start..][..depth];
    let mut done = 0;
    if lanes == LANES {
        let rows: [&[[C; TILE]]; LANES] = std::array::from_fn(|j| row(j).as_chunks().0);
        for (i, block) in panel.as_chunks_mut::<TILE>().0.iter_mut().enumerate() {
            for (group, rows) in rows.as_chunks::<4>().0.iter().enumerate() {
                let tile = C::tile(rows.map(|row| &row[i]));
                for (out, line) in block.iter_mut().zip(tile) {
                    out[group * 4..][..4].copy_from_slice(&line);
                }
            }
        }
        done = depth / TILE * TILE;
    }
    for j in 0..lanes {
        for (out, c) in panel[done..].iter_mut().zip(&row(j)[done..]) {
            out[j] = c.get()
        }
    }
}
/// Continue R rows of partial sums through one packed block.
#[inline(always)]
fn kernel<T: Real, const R: usize, const F: bool>(
    x: &[T],
    z: &mut [T],
    start: usize,
    first: usize,
    lanes: usize,
    panel: &[[T; LANES]],
) {
    let (k, width) = (x.len() / R, z.len() / R);
    let rows: [&[T]; R] = std::array::from_fn(|r| &x[r * k + start..][..panel.len()]);
    let mut acc = [[T::default(); LANES]; R];
    for (r, acc) in acc.iter_mut().enumerate() {
        acc[..lanes].copy_from_slice(&z[r * width + first..][..lanes])
    }
    for (h, line) in panel.iter().enumerate() {
        for (acc, row) in acc.iter_mut().zip(&rows) {
            let c = row[h];
            for (slot, &v) in acc.iter_mut().zip(line) {
                *slot = step::<T, F>(*slot, c, v)
            }
        }
    }
    for (r, acc) in acc.iter().enumerate() {
        z[r * width + first..][..lanes].copy_from_slice(&acc[..lanes])
    }
}

/// A single row against [k, n] storage reads the weights in file order.
#[inline(always)]
fn accumulate<T: Real, C: Cell<T>, const F: bool>(
    x: &[T],
    w: Matrix<'_, C>,
    range: Range<usize>,
    z: &mut [T],
) {
    let n = w.cells.len() / w.k;
    let row = |h: usize| &w.cells[h * n..][range.clone()];
    let (fours, rest) = x.as_chunks::<4>();
    for (i, c) in fours.iter().enumerate() {
        let rows: [&[C]; 4] = std::array::from_fn(|j| row(4 * i + j));
        let [p, q, r, s] = rows;
        for ((((z, p), q), r), s) in z.iter_mut().zip(p).zip(q).zip(r).zip(s) {
            let v = [p, q, r, s].map(|c| c.get());
            for (&c, v) in c.iter().zip(v) {
                *z = step::<T, F>(*z, c, v)
            }
        }
    }
    for (i, &c) in rest.iter().enumerate() {
        for (z, w) in z.iter_mut().zip(row(4 * fours.len() + i)) {
            *z = step::<T, F>(*z, c, w.get())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbers(n: usize, seed: u32) -> Vec<f32> {
        let mut s = seed | 1;
        (0..n)
            .map(|_| {
                s ^= s << 13;
                s ^= s >> 17;
                s ^= s << 5;
                // Wide exponents make every change of order visible.
                (s as f32 / u32::MAX as f32 - 0.5) * 2f32.powi((s % 24) as i32 - 12)
            })
            .collect()
    }
    #[test]
    fn a_function_of_each_number_reaches_all_of_them() {
        for n in [0, 1, 2 * RUN - 1, 2 * RUN, 3072, 40_001] {
            let mut z = numbers(n, 3);
            let expected: Vec<_> = z.iter().map(|v| (v * 3. + 1.).to_bits()).collect();
            each(&mut z, |v| v * 3. + 1.);
            assert!(z.iter().map(|v| v.to_bits()).eq(expected), "{n}");
        }
    }
    fn scalar<T: Real, C: Cell<T>>(x: &[T], w: Matrix<'_, C>, n: usize) -> Vec<T> {
        let mut out = vec![];
        for x in x.chunks(w.k) {
            for j in 0..n {
                let mut sum = T::default();
                for (h, &c) in x.iter().enumerate() {
                    let i = if w.transposed { j * w.k + h } else { h * n + j };
                    sum = sum + c * w.cells[i].get()
                }
                out.push(sum)
            }
        }
        out
    }
    fn check<C: Cell<f32>>(cells: &[C], m: usize, k: usize, n: usize) {
        let x = numbers(m * k, 7);
        for transposed in [false, true] {
            let w = Matrix {
                cells,
                k,
                transposed,
            };
            let mut z = vec![f32::NAN; m * n];
            product(&x, w, &mut z);
            let expected = scalar(&x, w, n);
            assert!(
                z.iter()
                    .zip(&expected)
                    .all(|(a, b)| a.to_bits() == b.to_bits()),
                "{m}x{k}x{n} {transposed}"
            );
        }
    }
    #[test]
    fn every_shape_and_storage_keeps_the_bits_of_the_scalar_loop() {
        for (m, k, n) in [
            (1, 1, 1),
            (1, 7, 17),
            (2, 9, 16),
            (3, 130, 33),
            (4, 16, 8),
            (5, 129, 47),
            (9, 257, 31),
            // Large enough to run on several threads.
            (1, 520, 1031),
            (6, 300, 517),
        ] {
            let w = numbers(k * n, 99);
            check(&w, m, k, n);
            let bytes: Vec<u8> = w.iter().flat_map(|v| v.to_le_bytes()).collect();
            check(bytes.as_chunks::<4>().0, m, k, n);
            let upper: Vec<u8> = w
                .iter()
                .flat_map(|v| [v.to_le_bytes()[2], v.to_le_bytes()[3]])
                .collect();
            check(upper.as_chunks::<2>().0, m, k, n);
            check(&bytes.as_chunks::<1>().0[..k * n], m, k, n);
        }
    }
    #[test]
    fn empty_contractions_are_zero() {
        let mut z = [1f64; 6];
        let w = Matrix::<f64> {
            cells: &[],
            k: 0,
            transposed: false,
        };
        product(&[], w, &mut z);
        assert_eq!(z, [0.; 6]);
    }
    /// cargo test --release -p ebo-numeric dense::tests::speed -- --ignored --nocapture
    #[test]
    #[ignore = "timing only"]
    fn speed() {
        for (m, k, n, transposed) in [
            (1, 1024, 65536, true),
            (1, 768, 3072, false),
            (5, 1024, 4096, true),
            (512, 512, 512, false),
        ] {
            let w = numbers(k * n, 5);
            let bytes: Vec<u8> = w.iter().flat_map(|v| v.to_le_bytes()).collect();
            let upper: Vec<u8> = bytes
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|v| [v[2], v[3]])
                .collect();
            let x = numbers(m * k, 3);
            let mut z = vec![0f32; m * n];
            let mut time = |name: &str, f: &mut dyn FnMut(&mut [f32])| {
                let best = (0..20)
                    .map(|_| {
                        let t = std::time::Instant::now();
                        f(&mut z);
                        t.elapsed().as_secs_f64()
                    })
                    .fold(f64::MAX, f64::min);
                println!(
                    "{m}x{k}x{n} {name}: {:.1} G/s",
                    (m * k * n) as f64 / best / 1e9
                );
            };
            let single = Matrix {
                cells: bytes.as_chunks::<4>().0,
                k,
                transposed,
            };
            let half = Matrix {
                cells: upper.as_chunks::<2>().0,
                k,
                transposed,
            };
            time("fp32 one thread", &mut |z| columns(&x, single, 0..n, z));
            time("fp32", &mut |z| product(&x, single, z));
            time("bf16 one thread", &mut |z| columns(&x, half, 0..n, z));
            time("bf16", &mut |z| product(&x, half, z));
        }
    }
}
