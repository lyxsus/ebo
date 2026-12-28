use std::cell::Cell;

use ebo_runtime::program::vector::{CosineScale, DenseVectors, Neighbor, VectorError, VectorLimits};

const LIMITS: VectorLimits = VectorLimits {
    max_rows: 128,
    max_components: 16384,
    max_top_k: 128,
    max_scan_components: 16384,
};

fn cancel_at(poll: usize) -> impl Fn() -> bool {
    let count = Cell::new(0);
    move || {
        count.set(count.get() + 1);
        count.get() >= poll
    }
}

#[test]
fn skipped_rows_in_one_large_tile_still_poll() {
    let ids = std::array::from_fn::<_, 128, _>(|i| i as u32);
    let vectors = DenseVectors::new(&ids, &[1.0; 128], 1, None, LIMITS).unwrap();
    assert_eq!(
        vectors.exact_top_k_cancellable(
            0,
            Some(&[false; 128]),
            1,
            usize::MAX,
            CosineScale::Raw,
            &cancel_at(32),
        ),
        Err(VectorError::Cancelled)
    );
}

#[test]
fn wide_single_candidate_polls_inside_dot_product() {
    let rows = vec![1.0; 16384];
    let vectors = DenseVectors::new(&[1, 2], &rows, 8192, None, LIMITS).unwrap();
    assert_eq!(
        vectors.exact_top_k_cancellable(1, None, 1, 2, CosineScale::Raw, &cancel_at(8)),
        Err(VectorError::Cancelled)
    );
}

#[test]
fn cancellation_discards_partial_ranking_and_allows_reuse() {
    let vectors = DenseVectors::new(&[1, 2, 3, 4], &[1., -1., 1., 1.], 1, None, LIMITS).unwrap();
    let scale = CosineScale::UnitInterval;
    // One initial check, four rows, three dots and a pre-ranking check.
    for poll in [1, 6, 11] {
        assert_eq!(
            vectors.exact_top_k_cancellable(1, None, 3, 4, scale, &cancel_at(poll)),
            Err(VectorError::Cancelled)
        );
    }
    let ranked = vectors
        .exact_top_k_cancellable(1, None, 3, 4, scale, &|| false)
        .unwrap();
    assert_eq!(ranked, vectors.exact_top_k(1, None, 3, 1, scale).unwrap());
    assert_eq!(
        ranked,
        [
            Neighbor { id: 3, score: 1.0 },
            Neighbor { id: 4, score: 1.0 },
            Neighbor { id: 2, score: 0.0 },
        ]
    );
}

#[test]
fn payload_counts_and_overflow_are_checked() {
    let vectors = DenseVectors::new(&[1, 2], &[0., 1.], 1, None, LIMITS).unwrap();
    let slot = DenseVectors::norm_bytes(1).unwrap();
    assert!(slot >= 2 * size_of::<f64>());
    assert_eq!(DenseVectors::norm_bytes(0), Ok(0));
    assert_eq!(DenseVectors::norm_bytes(2), Ok(2 * slot));
    assert_eq!(vectors.allocated_bytes(), 2 * slot);
    assert_eq!(
        DenseVectors::norm_bytes(usize::MAX),
        Err(VectorError::LimitExceeded)
    );
    assert_eq!(DenseVectors::top_k_scratch_bytes(0, 4), Ok(0));
    assert_eq!(DenseVectors::top_k_scratch_bytes(1, 4), Ok(0));
    assert_eq!(
        DenseVectors::top_k_scratch_bytes(3, usize::MAX),
        Ok(4 * size_of::<Neighbor>())
    );
    assert_eq!(
        DenseVectors::top_k_scratch_bytes(usize::MAX, usize::MAX),
        Err(VectorError::LimitExceeded)
    );
}
