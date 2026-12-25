//! Per-evaluator dispatch and counters. A tape inherits the caller's
//! device, including the linear maps created by forward/reverse sweeps.
use super::super::{
    Engine,
    array::{self, Array, Layout, Result},
};
use crate::tensor::Precision;
use serde_json::{Value as Json, json};
use std::{cell::Cell, rc::Rc};

#[derive(Default)]
struct Counts {
    cpu: Cell<usize>,
    metal: Cell<usize>,
    packed: Cell<usize>,
    uploads: Cell<usize>,
    peak_metal_scratch: Cell<usize>,
    live_cells: Cell<usize>,
    peak_cells: Cell<usize>,
    chunks: Cell<usize>,
}
#[derive(Clone, Default)]
pub(in crate::program) struct Kernels {
    pub(super) metal: bool,
    counts: Rc<Counts>,
    pub(in crate::program) weights: Option<super::super::weights::ModelCache>,
}
impl Engine<'_> {
    /// Actual work on dense derivative tapes and adapter projections.
    /// This excludes unrelated inference kernels, host code and driver memory.
    pub fn differentiation_report(&self) -> Json {
        self.kernels.report()
    }
}
impl Kernels {
    pub(in crate::program) fn report(&self) -> Json {
        let c = &self.counts;
        let mut report = json!({
            "kind": "tensorKernels",
            "cpuProducts": c.cpu.get(), "metalProducts": c.metal.get(),
            "packedProducts": c.packed.get(), "packedUploads": c.uploads.get(),
            "peakMetalScratchBytes": c.peak_metal_scratch.get(),
            "peakTapeCells": c.peak_cells.get(), "chunks": c.chunks.get()
        });
        if let Some(pool) = &self.weights {
            report["handles"] = pool.report();
        }
        report
    }
    pub(in crate::program) fn enable_metal(&mut self) {
        self.metal = true;
    }
    pub(super) fn reserve(&self, n: usize) -> Result<()> {
        let total = self.counts.live_cells.get() + n;
        if total > super::super::gradient_cells() {
            return Err(super::graph::full());
        }
        self.counts.live_cells.set(total);
        self.counts
            .peak_cells
            .set(total.max(self.counts.peak_cells.get()));
        Ok(())
    }
    pub(super) fn release(&self, n: usize) {
        self.counts.live_cells.set(self.counts.live_cells.get() - n);
    }
    pub(super) fn upload(&self) {
        self.counts.uploads.set(self.counts.uploads.get() + 1);
    }
    pub(super) fn chunk(&self) {
        self.counts.chunks.set(self.counts.chunks.get() + 1);
    }
    pub(super) fn note(&self, metal_scratch: Option<usize>, packed: bool) {
        let c = if let Some(bytes) = metal_scratch {
            let peak = &self.counts.peak_metal_scratch;
            peak.set(peak.get().max(bytes));
            &self.counts.metal
        } else {
            &self.counts.cpu
        };
        c.set(c.get() + 1);
        if packed {
            self.counts.packed.set(self.counts.packed.get() + 1)
        }
    }
    pub(super) fn matmul(&self, a: &Array, b: &Array, out: Layout) -> Result<Array> {
        if !self.metal
            || out.p != Precision::Float32
            || a.data.is_empty()
            || b.data.is_empty()
            || out.len() == 0
        {
            let x = array::multiply(a, b, out)?;
            self.note(None, false);
            return Ok(x);
        }
        #[cfg(not(all(feature = "metal", target_os = "macos")))]
        return Err(crate::neural::device::metal_unavailable("Metal requires macOS").into());
        #[cfg(all(feature = "metal", target_os = "macos"))]
        {
            let r = a.layout.rank();
            if r < 2
                || r != b.layout.rank()
                || a.layout.shape[..r - 2] != b.layout.shape[..r - 2]
                || a.layout.shape[r - 1] != b.layout.shape[r - 2]
            {
                return Err("unaligned Metal matrix operands".into());
            }
            let (m, k, n) = (
                a.layout.shape[r - 2],
                a.layout.shape[r - 1],
                b.layout.shape[r - 1],
            );
            let (array::Data::Single(left), array::Data::Single(right)) = (&a.data, &b.data) else {
                return Err("floating dtype mismatch".into());
            };
            let mut y = vec![0f32; out.len()];
            for ((x, w), z) in left
                .chunks_exact(m * k)
                .zip(right.chunks_exact(k * n))
                .zip(y.chunks_exact_mut(m * n))
            {
                let bytes = crate::neural::device::dense(x, w, z, k, false)?;
                self.note(Some(bytes), false);
            }
            Array::new(out, y.into_iter().map(f64::from).collect())
        }
    }
}
