use rdfx_runtime::{
    Ground,
    exact::Number,
    tensor::{
        Algebra::{Boolean, Natural, Provenance},
        Axis, Kernel, Keyed,
        Permission::{Exact, ReferenceOnly},
        Precision::{Float32, Float64},
        Relation,
    },
};

fn key(i: usize) -> Ground {
    Ground::Other(format!("\"k{i}\"").into())
}
fn axis(n: usize) -> Axis {
    Axis::new("space", (0..n).map(key).collect(), "s1").unwrap()
}
fn q(x: i64) -> Number {
    Number::from_integer(x.into())
}
fn binary(m: usize, n: usize, bits: usize) -> Relation {
    Relation::new(
        axis(m),
        Some(axis(n)),
        Boolean,
        (0..m * n)
            .filter(|i| bits & (1 << i) != 0)
            .map(|i| ((i / n, i % n), 1)),
    )
    .unwrap()
}

#[test]
fn exhaustive_boolean_existence_paths_and_distinct_works() {
    for mask in 0..512 {
        let left = binary(1, 3, mask);
        let right = binary(3, 2, mask >> 3);
        let exists = left.compare(&right, Boolean, 1).unwrap();
        let paths = left.compare(&right, Natural, 1).unwrap();
        assert_eq!((exists.checked, paths.checked), (5, 5));
        for j in 0..2 {
            let expected = (0..3)
                .filter(|i| mask & (1 << i) != 0 && mask & (8 << (2 * i + j)) != 0)
                .count() as u64;
            assert_eq!(exists.output.get(0, j), Some(expected.min(1)));
            assert_eq!(paths.output.get(0, j), Some(expected));
        }
        let works = right.any_over(&axis(2)).unwrap().as_natural().unwrap();
        let count = left
            .as_natural()
            .unwrap()
            .compare(&works, Natural, 1)
            .unwrap();
        let expected = (0..3)
            .filter(|i| mask & (1 << i) != 0 && mask & (24 << (2 * i)) != 0)
            .count() as u64;
        assert_eq!(count.output.get(0, 0), Some(expected));
    }
}

#[test]
fn zero_dimensions_word_boundaries_and_noncanonical_orders() {
    for k in [0, 1, 63, 64, 65, 127, 128, 129] {
        let lhs = Relation::new(
            axis(2),
            Some(axis(k)),
            Boolean,
            (0..k).map(|j| ((j % 2, j), 1)),
        )
        .unwrap();
        let rhs = lhs.transpose().unwrap();
        let check = lhs.compare(&rhs, Natural, 2).unwrap();
        assert_eq!(check.checked, 10);
        assert_eq!(check.output.get(0, 0), Some(k.div_ceil(2) as u64));
        assert_eq!(check.output.get(1, 1), Some((k / 2) as u64));
        assert_eq!(check.output.get(1, 0), Some(0));
        assert_eq!(check.output.get(2, 0), None);
        let reverse = Axis::new("space", (0..k).rev().map(key).collect(), "s1").unwrap();
        let permuted = rhs.align(&reverse).unwrap();
        if k > 1 {
            assert!(lhs.contract(&permuted, Natural, Exact).is_err());
        }
        assert!(permuted.align(&axis(k)).unwrap().equivalent(&rhs));
        let transposed = rhs.compare(&lhs, Boolean, 1).unwrap();
        assert_eq!(transposed.output.dimensions(), (k, k));
    }
}

#[test]
fn refuses_illegal_plans_and_overflow_without_saturating() {
    let left = binary(1, 2, 3);
    let rhs = |a, b| Relation::new(axis(2), None, Natural, [((0, 0), a), ((1, 0), b)]).unwrap();
    let right = rhs(5, 4);
    let check = left.compare(&right, Natural, 1).unwrap();
    assert_eq!(check.checked, 4);
    assert_eq!(check.output.get(0, 0), Some(9));
    assert!(
        check
            .output
            .plan()
            .iter()
            .any(|p| p.kernel == Kernel::Bitset && p.refused.is_some() && p.measured_ns.is_empty())
    );
    let fallback = left.contract(&right, Natural, ReferenceOnly).unwrap();
    assert_eq!(
        fallback
            .plan()
            .iter()
            .filter(|p| p.refused.is_none())
            .count(),
        1
    );
    assert!(
        fallback
            .plan()
            .iter()
            .any(|p| p.kernel == Kernel::Reference && p.selected)
    );
    assert!(fallback.equivalent(&check.output));
    assert!(left.contract(&right, Boolean, Exact).is_err());
    assert!(left.contract(&right, Provenance, Exact).is_err());
    assert!(left.compare(&right, Natural, 0).is_err());
    assert!(left.compare(&right, Natural, 33).is_err());
    for permission in [Exact, ReferenceOnly] {
        let err = left
            .contract(&rhs(1, u64::MAX), Natural, permission)
            .unwrap_err();
        assert_eq!(err.code, "A002");
        let a = Relation::new(axis(1), Some(axis(2)), Natural, [((0, 0), u64::MAX)]).unwrap();
        assert!(a.contract(&right, Natural, permission).is_err());
    }
}

#[test]
fn refuses_unsafe_cached_intermediate_even_when_input_is_zero() {
    let left = Relation::new(axis(1), Some(axis(2)), Natural, [((0, 0), u64::MAX)]).unwrap();
    let right = Relation::new(axis(2), Some(axis(1)), Natural, [((0, 0), 2)]).unwrap();
    let zero = Relation::new(axis(1), None, Natural, []).unwrap();
    let result = left
        .apply_many(&right, &[zero.clone(), zero], Exact)
        .unwrap();
    assert!(result.direct_work > result.cached_work);
    assert!(!result.cached && result.refused.unwrap().contains("fit u64"));
    assert!(result.outputs.iter().all(|v| v.get(0, 0) == Some(0)));
}

#[test]
fn wide_sparse_product_never_needs_a_dense_or_bitset_allocation() {
    let n = 12_000;
    let a = Relation::new(axis(n), Some(axis(n)), Boolean, [((n - 1, n - 1), 1)]).unwrap();
    let result = a.contract(&a, Boolean, Exact).unwrap();
    assert!(result.equivalent(&a));
    assert!(
        result
            .plan()
            .iter()
            .filter(|p| matches!(p.kernel, Kernel::Dense | Kernel::Bitset))
            .all(|p| p.refused.is_some())
    );
    let diag = Relation::new(axis(n), Some(axis(n)), Boolean, (0..n).map(|i| ((i, i), 1))).unwrap();
    assert!(diag.contract(&diag, Boolean, ReferenceOnly).is_err());
    assert!(diag.compare(&diag, Boolean, 1).is_err());
    let result = diag.contract(&diag, Boolean, Exact).unwrap();
    assert!(result.equivalent(&diag));
    assert!(
        result
            .plan()
            .iter()
            .any(|p| p.kernel == Kernel::Sparse && p.selected)
    );
}

#[test]
fn invalid_axes_and_coordinates_are_not_implicit_conversions() {
    assert!(Axis::new("s", vec![key(0), key(0)], "v").is_err());
    let a = axis(2);
    let v = Keyed::new(a.clone(), vec![q(1), q(2)]).unwrap();
    assert!(Keyed::new(a.clone(), vec![q(1)]).is_err());
    for invalid in [
        axis(1),
        Axis::new("space", vec![key(0), key(2)], "s1").unwrap(),
        Axis::new("space", a.keys().to_vec(), "s2").unwrap(),
        Axis::new("other", a.keys().to_vec(), "s1").unwrap(),
    ] {
        assert!(v.align(&invalid).is_err());
    }
    for cells in [
        vec![((0, 1), 1)],
        vec![((2, 0), 1)],
        vec![((0, 0), 1), ((0, 0), 1)],
        vec![((1, 0), 0)],
        vec![((1, 0), 2)],
    ] {
        assert!(Relation::new(a.clone(), None, Boolean, cells).is_err());
    }
    let reverse = Axis::new("space", vec![key(1), key(0)], "s1").unwrap();
    let w = Keyed::new(reverse, vec![q(2), q(1)]).unwrap();
    assert!(v.dot(&w).is_err());
    assert_eq!(v.dot(&w.align(&a).unwrap()).unwrap(), q(5));
}

#[test]
fn tolerance_covers_input_conversion_and_accumulation() {
    let v = Keyed::new(axis(3), vec![q(1 << 24), q(1), q(-(1 << 24))]).unwrap();
    let u = Keyed::new(axis(3), vec![q(1); 3]).unwrap();
    let strict = v.check_dot(&u, Float32, &q(0), &q(0)).unwrap();
    assert_eq!(strict.reference, q(1));
    assert_eq!(strict.error, q(1));
    assert_eq!(strict.accepted(), None);
    assert_eq!(
        v.check_dot(&u, Float64, &q(0), &q(0)).unwrap().accepted(),
        Some(1.0)
    );
    assert_eq!(
        v.check_dot(&u, Float32, &q(0), &q(1)).unwrap().accepted(),
        Some(0.0)
    );
    assert!(v.check_dot(&u, Float32, &q(-1), &q(1)).is_err());
    let third = Keyed::new(axis(1), vec![q(1) / q(3)]).unwrap();
    assert!(
        !third
            .check_dot(&third, Float64, &q(0), &q(0))
            .unwrap()
            .within_tolerance()
    );
    let huge = Keyed::new(axis(1), vec![q(2).pow(100)]).unwrap();
    assert!(huge.check_dot(&huge, Float32, &q(0), &q(0)).is_err());
}
