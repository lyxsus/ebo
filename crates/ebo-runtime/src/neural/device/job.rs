//! Prepare a static, typed kernel invocation. All buffer and loop bounds
//! are rechecked before entering the platform layer.
use super::{Activation, ChoiceScope, Frame, Model, Sparse};

pub(super) struct Job<'a> {
    pub shape: [u32; 4],
    pub x: Vec<f32>,
    pub enabled: Vec<u32>,
    pub params: Vec<f32>,
    pub gates: Vec<f32>,
    pub sparse: Option<&'a Sparse>,
    pub incoming: Option<Vec<f32>>,
    pub rate: Option<f32>,
}

fn valid_axis(starts: &[u32], index: &[u32], n: usize) -> bool {
    starts.len() == n + 1
        && starts.first() == Some(&0)
        && starts.last().is_some_and(|&i| i as usize == index.len())
        && starts.windows(2).all(|a| a[0] <= a[1])
        && index.len() <= 1 << 20
}

impl<'a> Job<'a> {
    pub fn new(
        model: &Model,
        input: &Frame,
        sparse: Option<&'a Sparse>,
        incoming: Option<&[f64]>,
        rate: Option<f64>,
    ) -> Self {
        let [rows, cols] = model.expected.dimensions;
        let params = model
            .weights
            .iter()
            .chain([&model.bias])
            .map(|&v| v as f32)
            .collect();
        let gates = (0..rows)
            .map(|i| {
                model.multipliers[if model.choice_scope == ChoiceScope::Shared {
                    0
                } else {
                    i
                }] as f32
            })
            .collect();
        Self {
            shape: [
                rows as u32,
                cols as u32,
                u32::from(model.activation == Activation::Tanh),
                u32::from(rate.is_some()),
            ],
            x: if sparse.is_none() {
                input.values().iter().map(|&x| x as f32).collect()
            } else {
                vec![]
            },
            params,
            gates,
            enabled: model.expected.mask.iter().map(|&v| u32::from(v)).collect(),
            sparse,
            incoming: incoming.map(|v| v.iter().map(|&x| x as f32).collect()),
            rate: rate.map(|x| x as f32),
        }
    }
    pub fn validate(&self) -> std::result::Result<(), String> {
        let [m, n, activation, train] = self.shape;
        let (m, n) = (m as usize, n as usize);
        if m == 0
            || n == 0
            || m > 65536
            || n > 65536
            || m * n > 1 << 20
            || activation > 1
            || train != u32::from(self.rate.is_some())
            || self.params.len() != n + 1
            || self.gates.len() != m
            || self.enabled.len() != m
            || self.incoming.as_ref().is_some_and(|v| v.len() != m)
            || (self.rate.is_some() && self.incoming.is_none())
            || self
                .params
                .iter()
                .chain(&self.gates)
                .chain(&self.x)
                .chain(self.incoming.iter().flatten())
                .chain(&self.rate)
                .any(|x| !x.is_finite())
        {
            return Err("invalid or nonfinite Metal buffers".into());
        }
        if let Some(s) = self.sparse {
            if !valid_axis(&s.rows, &s.left, m)
                || !valid_axis(&s.cols, &s.right, n)
                || s.left.len() * n + s.right.len() * m > 1 << 26
            {
                return Err("Metal sparse request exceeds limits".into());
            }
        } else if self.x.len() != m * n {
            return Err("Metal feature length mismatch".into());
        }
        Ok(())
    }
}
