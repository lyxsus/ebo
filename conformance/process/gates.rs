//! Bitwise host primitive for the finite encoding check. Emit one minimum
//! expression-tree gate count per four-input truth table in u16 order.
use std::io::{self, Write};

fn main() -> io::Result<()> {
    let mut costs = [u8::MAX; 65536];
    let mut layers = vec![vec![0usize, 0xffff, 0xaaaa, 0xcccc, 0xf0f0, 0xff00]];
    for &input in &layers[0] {
        costs[input] = 0;
    }
    let mut remaining = costs.len() - layers[0].len();
    while remaining > 0 {
        let cost = layers.len();
        let mut next = Vec::new();
        for i in 0..cost.div_ceil(2) {
            let j = cost - 1 - i;
            for (k, &a) in layers[i].iter().enumerate() {
                let first = if i == j { k } else { 0 };
                for &b in &layers[j][first..] {
                    for value in [a & b, a | b, a ^ b] {
                        if costs[value] == u8::MAX {
                            costs[value] = u8::try_from(cost).unwrap();
                            next.push(value);
                        }
                    }
                }
            }
        }
        assert!(!next.is_empty(), "incomplete gate enumeration");
        remaining -= next.len();
        layers.push(next);
    }
    io::stdout().write_all(&costs)
}
