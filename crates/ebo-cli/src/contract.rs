//! Prepared keyed contractions shared by the command line and device workers.
//! The runtime compares each reconstructed relation against its exact result.
use ebo_modules::Program;
use ebo_runtime::{
    program::{Value, encode, vm::Prepared},
    tensor::{Algebra, DeviceSession, Relation},
};
use serde_json::{Value as Json, json};
use std::{cell::Cell, rc::Rc};

pub fn dense(r: &Relation) -> Vec<u32> {
    let (m, n) = r.dimensions();
    let mut out = vec![0; m * n];
    for (&(i, j), &v) in r.entries() {
        out[i * n + j] = v as u32
    }
    out
}

/// Count matches with plain CPU loops. Inputs are aligned binary matrices.
pub fn reference_counts(a: &[u32], b: &[u32], k: usize) -> Vec<u32> {
    let (m, n) = (a.len() / k, b.len() / k);
    let mut out = vec![0; m * n];
    for i in 0..m {
        for j in 0..n {
            out[i * n + j] = (0..k).map(|h| a[i * k + h] * b[h * n + j]).sum()
        }
    }
    out
}

fn block(v: &[u32], stride: usize, x: usize, y: usize, height: usize, width: usize) -> Vec<u32> {
    (x..x + height)
        .flat_map(|r| v[r * stride + y..r * stride + y + width].iter().copied())
        .collect()
}

#[derive(Default)]
struct Counts {
    tiles: Cell<usize>,
    contractions: Cell<usize>,
}

pub struct Session<'a> {
    vm: Prepared<'a>,
    device: String,
    counts: Rc<Counts>,
}

impl<'a> Session<'a> {
    /// Dispatch every tile to Metal. The hook runs only after the device
    /// completes the tile, before the next tile may be dispatched.
    pub fn metal(program: &'a Program, mut after_tile: impl FnMut() + 'static) -> Self {
        let mut device = DeviceSession::default();
        Self::new(program, "metal", move |[_, depth, _], left, right| {
            let values = device.metal_counts(left, right, depth)?;
            after_tile();
            Ok(values)
        })
    }
    pub fn new(
        program: &'a Program,
        device: &str,
        mut product: impl FnMut([usize; 3], &[u32], &[u32]) -> Result<Vec<u32>, String> + 'static,
    ) -> Self {
        let mut vm = Prepared::new(program);
        let counts = Rc::new(Counts::default());
        let observed = counts.clone();
        vm.install_contract(Box::new(move |a, b, expected| {
            let (m, k) = a.dimensions();
            let n = b.dimensions().1;
            if a.columns() != Some(b.rows())
                || b.columns().is_none()
                || [m, k, n].contains(&0)
                || m.saturating_mul(k).saturating_mul(n) > 1 << 27
                || [m * k, k * n, m * n].iter().any(|&v| v > 1 << 22)
                || a.entries()
                    .values()
                    .chain(b.entries().values())
                    .any(|&x| x != 1)
            {
                return Err("expected aligned binary matrices within device budget".into());
            }
            let left = dense(a);
            let right = dense(b);
            let mut data = vec![0; m * n];
            for i in (0..m).step_by(256) {
                let rows = (m - i).min(256);
                for j in (0..n).step_by(256) {
                    let cols = (n - j).min(256);
                    for h in (0..k).step_by(256) {
                        let depth = (k - h).min(256);
                        let l = block(&left, k, i, h, rows, depth);
                        let r = block(&right, n, h, j, depth, cols);
                        let partial = product([rows, depth, cols], &l, &r)?;
                        if partial.len() != rows * cols {
                            return Err("invalid tile".into());
                        }
                        observed.tiles.set(observed.tiles.get() + 1);
                        for (index, v) in partial.into_iter().enumerate() {
                            if v > depth as u32 {
                                return Err("invalid partial count".into());
                            }
                            data[(i + index / cols) * n + j + index % cols] += v;
                        }
                    }
                }
            }
            observed.contractions.set(observed.contractions.get() + 1);
            let alg = expected.algebra();
            let cells = data
                .into_iter()
                .enumerate()
                .filter(|(_, v)| *v != 0)
                .map(|(i, v)| {
                    (
                        (i / n, i % n),
                        if alg == Algebra::Boolean {
                            1
                        } else {
                            u64::from(v)
                        },
                    )
                });
            Relation::new(
                expected.rows().clone(),
                expected.columns().cloned(),
                alg,
                cells,
            )
            .map_err(|e| e.message)
        }));

        Self {
            vm,
            device: device.to_owned(),
            counts,
        }
    }

    /// Only instructions and the supplied device state survive between calls.
    pub fn call(&mut self, f: &str, args: Vec<Value>) -> Result<Json, String> {
        self.counts.tiles.set(0);
        self.counts.contractions.set(0);
        let (value, blocks) = self.vm.call(f, args).map_err(|e| e.to_string())?;
        if self.counts.contractions.get() == 0 {
            return Err("no eligible contractions ran".into());
        }
        Ok(json!({
            "value":encode(value)?,
            "device":self.device,
            "tiles":self.counts.tiles.get(),
            "contractions":self.counts.contractions.get(),
            "blocks":blocks,
        }))
    }
}
