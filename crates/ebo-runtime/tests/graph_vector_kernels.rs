use ebo_runtime::program::vector::{
    Centroid, CosineScale, DenseVectors, Neighbor, VectorError, VectorLimits, difference,
    exact_cosine, hadamard, l2_centroid, l2_distance, l2_normalize,
};

const LIMITS: VectorLimits = VectorLimits {
    max_rows: 8,
    max_components: 16,
    max_top_k: 8,
    max_scan_components: 16,
};

#[test]
fn top_k_is_exhaustive_across_tiles_with_stable_ties_and_eligibility() {
    let ids = [1, 2, 4, 8, 16, 32, 64, 128];
    let rows = [
        1.,
        0.,
        -1.,
        0.,
        2.,
        0.,
        0.,
        -1.,
        3.,
        0.,
        0.,
        0.,
        f64::NAN,
        0.,
        4.,
        0.,
    ];
    let present = [true, true, true, true, true, true, false, true];
    let eligible = [true, true, true, true, true, true, true, false];
    let view = DenseVectors::new(&ids, &rows, 2, Some(&present), LIMITS).unwrap();
    for tile in [1, 3, usize::MAX] {
        assert_eq!(
            view.exact_top_k(1, Some(&eligible), 2, tile, CosineScale::Raw),
            Ok(vec![
                Neighbor { id: 4, score: 1. },
                Neighbor { id: 16, score: 1. }
            ]),
        );
    }
    let scaled = view
        .exact_top_k(1, Some(&eligible), 8, 2, CosineScale::UnitInterval)
        .unwrap();
    assert_eq!(
        scaled.iter().map(|n| (n.id, n.score)).collect::<Vec<_>>(),
        [(4, 1.), (16, 1.), (8, 0.5), (2, 0.)]
    );
    for absent_query in [32, 64] {
        assert!(
            view.exact_top_k(absent_query, None, 1, 1, CosineScale::Raw)
                .unwrap()
                .is_empty()
        );
    }
    assert_eq!(
        view.exact_top_k(3, None, 1, 1, CosineScale::Raw),
        Err(VectorError::InvalidRow)
    );
}

#[test]
fn bounds_and_shapes_fail_before_indexing() {
    let tiny = VectorLimits {
        max_scan_components: 1,
        ..LIMITS
    };
    let view = DenseVectors::new(&[1, 2], &[1., 2.], 1, None, tiny).unwrap();
    assert_eq!(
        view.exact_top_k(1, None, 1, 1, CosineScale::Raw),
        Err(VectorError::LimitExceeded)
    );
    assert_eq!(
        view.exact_top_k(1, Some(&[true]), 1, 1, CosineScale::Raw),
        Err(VectorError::Shape)
    );
    assert_eq!(
        view.exact_top_k(1, None, 1, 0, CosineScale::Raw),
        Err(VectorError::InvalidOption)
    );
    assert_eq!(
        view.exact_top_k(1, None, 9, 1, CosineScale::Raw),
        Err(VectorError::LimitExceeded)
    );
    assert_eq!(
        DenseVectors::new(&[1, 1], &[1., 2.], 1, None, LIMITS).err(),
        Some(VectorError::Shape)
    );
    assert_eq!(
        DenseVectors::new(&[1, 2], &[], usize::MAX, None, LIMITS).err(),
        Some(VectorError::LimitExceeded)
    );
    assert_eq!(
        DenseVectors::new(&[1], &[f64::INFINITY], 1, None, LIMITS).err(),
        Some(VectorError::NonFinite)
    );
}

#[test]
fn centroid_normalizes_the_mean_of_raw_rows() {
    let view = DenseVectors::new(
        &[1, 2, 3, 4],
        &[3., 0., 0., 4., -3., 0., f64::NAN, f64::NAN],
        2,
        Some(&[true, true, true, false]),
        LIMITS,
    )
    .unwrap();
    let unit = l2_centroid(&view, &[1, 4, 2]).unwrap().normalized.unwrap();
    assert!((unit[0] - 0.6).abs() < 1e-15);
    assert!((unit[1] - 0.8).abs() < 1e-15);
    assert_eq!(
        l2_centroid(&view, &[1, 3]),
        Ok(Centroid {
            support: 2,
            normalized: Some(vec![0., 0.])
        })
    );
    assert_eq!(l2_centroid(&view, &[4, 5]), Err(VectorError::InvalidRow));
}

#[test]
fn pairs_handle_extreme_magnitudes_and_nonfinite_values() {
    let tiny = f64::from_bits(1);
    assert_eq!(l2_normalize(&[tiny, 0.], 2), Ok(Some(vec![1., 0.])));
    assert_eq!(exact_cosine(&[tiny], &[-f64::MAX], 1), Ok(Some(-1.)));
    assert_eq!(
        exact_cosine(&[0.], &[f64::NAN], 1),
        Err(VectorError::NonFinite)
    );
    assert_eq!(exact_cosine(&[0.], &[1.], 1), Ok(None));
    assert_eq!(hadamard(&[2., -3.], &[4., 5.], 2), Ok(vec![8., -15.]));
    assert_eq!(hadamard(&[f64::MAX], &[2.], 1), Err(VectorError::NonFinite));
    assert_eq!(difference(&[0., 0.], &[3., 4.], 2), Ok(vec![-3., -4.]));
    assert_eq!(l2_distance(&[0., 0.], &[3., 4.], 2), Ok(5.));
    assert_eq!(l2_distance(&[f64::MAX], &[0.], 1), Ok(f64::MAX));
    assert_eq!(
        l2_distance(&[f64::MAX], &[-f64::MAX], 1),
        Err(VectorError::NonFinite)
    );
}

#[test]
fn centroid_counts_duplicates_and_present_zeros_and_compensates_cancellation() {
    let view = DenseVectors::new(
        &[1, 2, 3, 4, 5],
        &[1e20, 1., -1e20, 0., f64::NAN],
        1,
        Some(&[true, true, true, true, false]),
        LIMITS,
    )
    .unwrap();
    assert_eq!(
        l2_centroid(&view, &[5]),
        Ok(Centroid {
            support: 0,
            normalized: None
        })
    );
    assert_eq!(
        l2_centroid(&view, &[4, 4]),
        Ok(Centroid {
            support: 2,
            normalized: Some(vec![0.])
        })
    );
    assert_eq!(
        l2_centroid(&view, &[1, 2, 3, 4, 5]),
        Ok(Centroid {
            support: 4,
            normalized: Some(vec![1.])
        })
    );
    assert_eq!(
        l2_centroid(&view, &[1, 3, 3]),
        Ok(Centroid {
            support: 3,
            normalized: Some(vec![-1.])
        })
    );
}
