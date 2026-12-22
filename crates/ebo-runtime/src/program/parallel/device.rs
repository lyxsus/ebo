//! A worker owns its device and receipt. The evaluator supplies the checked
//! CPU contraction and compares the returned relation before publishing it.
use super::Policy;
use crate::{
    program::vm::ContractKernel,
    tensor::{Algebra, DeviceSession, Relation},
};
use std::{cell::RefCell, rc::Rc};

#[derive(Clone)]
pub(super) struct Receipt {
    pub(super) backend: &'static str,
    pub(super) note: Option<String>,
}

fn eligible(a: &Relation, b: &Relation) -> Result<(), String> {
    let (m, k) = a.dimensions();
    let n = b.dimensions().1;
    if a.columns() != Some(b.rows()) || b.columns().is_none() {
        return Err("Metal requires two matrices with identical shared axes".into());
    }
    if [m, k, n].iter().any(|d| !(1..=256).contains(d)) {
        return Err("Metal requires each dimension in 1..=256".into());
    }
    if a.entries()
        .values()
        .chain(b.entries().values())
        .any(|&v| v != 1)
    {
        return Err("Metal requires binary matrix entries".into());
    }
    Ok(())
}

fn dense(matrix: &Relation) -> Vec<u32> {
    let (m, n) = matrix.dimensions();
    let mut data = vec![0; m * n];
    for &(r, c) in matrix.entries().keys() {
        data[r * n + c] = 1;
    }
    data
}

fn unpack(expected: &Relation, data: Vec<u32>, depth: usize) -> Result<Relation, String> {
    let (m, n) = expected.dimensions();
    if data.len() != m * n || data.iter().any(|&v| v as usize > depth) {
        return Err("invalid Metal contraction result".into());
    }
    let algebra = expected.algebra();
    let cells = data.into_iter().enumerate().filter_map(|(i, v)| {
        let weight = if algebra == Algebra::Boolean {
            1
        } else {
            u64::from(v)
        };
        (v != 0).then_some(((i / n, i % n), weight))
    });
    Relation::new(
        expected.rows().clone(),
        expected.columns().cloned(),
        algebra,
        cells,
    )
    .map_err(|fault| fault.message)
}

pub(super) fn kernel(policy: Policy) -> (ContractKernel, Rc<RefCell<Receipt>>) {
    let receipt = Rc::new(RefCell::new(Receipt {
        backend: "cpu",
        note: None,
    }));
    let observed = receipt.clone();
    let mut device = DeviceSession::default();
    let run: ContractKernel = Box::new(move |a, b, expected| {
        if matches!(policy, Policy::Cpu) {
            return Ok(expected.clone());
        }
        let depth = a.dimensions().1;
        let result = eligible(a, b).and_then(|()| device.metal_counts(&dense(a), &dense(b), depth));
        match result {
            Ok(data) => {
                let computed = unpack(expected, data, depth)?;
                observed.borrow_mut().backend = "metal";
                Ok(computed)
            }
            // Invalid output and disagreements with the reference are fatal.
            Err(reason) if matches!(policy, Policy::Auto) && reason != "invalid Metal count" => {
                observed.borrow_mut().note = Some(reason);
                Ok(expected.clone())
            }
            Err(reason) => Err(reason),
        }
    });
    (run, receipt)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Ground,
        tensor::{Axis, Permission},
    };

    fn axis(n: usize) -> Axis {
        Axis::new(
            "keys",
            (0..n)
                .map(|i| Ground::Other(format!("\"k{i}\"").into()))
                .collect(),
            "v1",
        )
        .unwrap()
    }

    #[test]
    fn admission_bounds_all_three_dimensions_before_materialization() {
        let matrix = |m, n| Relation::new(axis(m), Some(axis(n)), Algebra::Boolean, []).unwrap();
        let unit = matrix(1, 1);
        for n in [0, 1, 256, 257] {
            let column = matrix(n, 1);
            let row = matrix(1, n);
            let accepted = matches!(n, 1 | 256);
            assert_eq!(eligible(&column, &unit).is_ok(), accepted);
            assert_eq!(eligible(&unit, &row).is_ok(), accepted);
            assert_eq!(eligible(&row, &column).is_ok(), accepted);
        }
    }

    #[test]
    fn nonbinary_weights_refuse_strict_metal_and_explain_auto_fallback() {
        let a = Relation::new(axis(1), Some(axis(1)), Algebra::Natural, [((0, 0), 2)]).unwrap();
        let expected = a
            .contract(&a, Algebra::Natural, Permission::ReferenceOnly)
            .unwrap();
        assert!(
            kernel(Policy::Metal).0(&a, &a, &expected)
                .unwrap_err()
                .contains("binary")
        );
        for policy in [Policy::Auto, Policy::Cpu] {
            let (mut run, receipt) = kernel(policy);
            assert!(run(&a, &a, &expected).unwrap().equivalent(&expected));
            assert_eq!(receipt.borrow().backend, "cpu");
            assert_eq!(
                receipt.borrow().note.is_some(),
                matches!(policy, Policy::Auto)
            );
        }
    }

    #[test]
    fn binary_product_preserves_axes_and_boolean_support() {
        let a = Relation::new(
            axis(1),
            Some(axis(2)),
            Algebra::Boolean,
            [((0, 0), 1), ((0, 1), 1)],
        )
        .unwrap();
        let b = a.transpose().unwrap();
        eligible(&a, &b).unwrap();
        assert!(eligible(&a, &a).is_err());
        assert_eq!(dense(&a), [1, 1]);
        for algebra in [Algebra::Natural, Algebra::Boolean] {
            let expected = a.contract(&b, algebra, Permission::ReferenceOnly).unwrap();
            assert!(unpack(&expected, vec![2], 2).unwrap().equivalent(&expected));
            assert!(!unpack(&expected, vec![0], 2).unwrap().equivalent(&expected));
            assert!(unpack(&expected, vec![3], 2).is_err());
            assert!(unpack(&expected, vec![], 2).is_err());
        }
    }
}
