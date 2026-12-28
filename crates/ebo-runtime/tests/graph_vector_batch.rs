//! Hardware qualification. Missing device or shader compilation failure fails the test.
#![cfg(all(feature = "metal", target_os = "macos"))]

use ebo_runtime::neural::device::graph_vectors::{
    Error, Fallback, Limits, MAX_BATCH_QUERIES, Neighbor, Query, Resident, Scale,
};
use std::cell::Cell;

const LIMITS: Limits = Limits {
    bytes: 1 << 20,
    work: 1 << 20,
};

fn fixture(limits: Limits) -> Resident {
    let ids: Vec<u32> = (0..70).map(|row| row * 10).collect();
    let mut values = [0.0_f32; 140];
    values[0] = 1.0;
    values[3] = 1.0;
    values[4] = 1.0;
    values[134] = f32::NAN;
    values[136] = 1.0;
    values[138..].copy_from_slice(&[3.0, 4.0]);
    let mut present = [true; 70];
    present[67] = false;
    Resident::upload("batch", &ids, &values, 2, Some(&present), limits).unwrap()
}

fn query<'a>(id: u32) -> Query<'a> {
    Query {
        revision: "batch",
        id,
        eligible: None,
        k: 2,
        tile_rows: 1,
        cutoff: None,
        scale: Scale::Raw,
    }
}

#[test]
fn metal_batch_isolates_masks_and_merges_short_final_window() {
    let resident = fixture(LIMITS);
    let mut mask = [true; 70];
    mask[2] = false;
    let mut other = [false; 70];
    other[0] = true;
    other[69] = true;
    for tile_rows in [1, 2, 32, 128] {
        let x = Query {
            tile_rows,
            ..query(0)
        };
        let y = Query {
            eligible: Some(&other),
            scale: Scale::UnitInterval,
            cutoff: Some(0.5),
            tile_rows,
            ..query(10)
        };
        let masked = Query {
            eligible: Some(&mask),
            cutoff: Some(0.6),
            ..x
        };
        let queries = [
            x,
            masked,
            y,
            Query { id: 670, ..x },
            Query { id: 30, ..x },
            Query {
                cutoff: Some(0.6 + f64::EPSILON),
                ..masked
            },
            x,
        ];
        let result = resident.search_batch(&queries).unwrap().neighbors;
        let first = Neighbor { id: 20, score: 1.0 };
        let last = Neighbor {
            id: 680,
            score: 1.0,
        };
        assert_eq!(result.len(), queries.len());
        assert_eq!(result[0], [first, last]);
        assert_eq!(
            result[1],
            [
                last,
                Neighbor {
                    id: 690,
                    score: 0.6
                }
            ]
        );
        assert_eq!(
            result[2],
            [
                Neighbor {
                    id: 690,
                    score: 0.9
                },
                Neighbor { id: 0, score: 0.5 }
            ]
        );
        assert!(result[3].is_empty() && result[4].is_empty());
        assert_eq!(result[5], [last]);
        assert_eq!(result[6], result[0]);
    }
}

#[test]
fn metal_batch_discards_ambiguous_or_cancelled_results_and_reuses_resident() {
    let resident = fixture(LIMITS);
    let x = Query { k: 1, ..query(0) };
    let y = Query { k: 1, ..query(10) };
    assert_eq!(
        resident.search_batch(&[y, x]).unwrap_err(),
        Error::CpuRequired(Fallback::AmbiguousBoundary)
    );
    for stop in [1, 3] {
        let polls = Cell::new(0);
        let result = resident.search_batch_with_cancel(&[y, y], || {
            polls.set(polls.get() + 1);
            polls.get() == stop
        });
        assert_eq!(result.unwrap_err(), Error::Cancelled);
    }
    let batch = resident.search_batch(&[y; MAX_BATCH_QUERIES]).unwrap();
    assert_eq!(
        batch.neighbors,
        vec![
            vec![Neighbor {
                id: 690,
                score: 0.8
            }];
            MAX_BATCH_QUERIES
        ]
    );
}

#[test]
fn metal_batch_checks_combined_limits_and_rejects_invalid_lanes() {
    let x = query(0);
    // One search costs 988 work units. Two exceed the aggregate limit.
    for limits in [
        Limits {
            work: 1000,
            ..LIMITS
        },
        Limits {
            bytes: 4000,
            ..LIMITS
        },
    ] {
        let resident = fixture(limits);
        assert!(resident.search(x).is_ok());
        assert_eq!(
            resident.search_batch(&[x, x]).unwrap_err(),
            Error::LimitExceeded
        );
        assert_eq!(
            resident
                .search_batch(&[x; MAX_BATCH_QUERIES + 1])
                .unwrap_err(),
            Error::LimitExceeded
        );
        assert_eq!(
            resident
                .search_batch(&[x, Query { id: 1, ..x }])
                .unwrap_err(),
            Error::UnknownQuery
        );
        assert_eq!(
            resident
                .search_batch(&[x, Query { k: 1, ..x }])
                .unwrap_err(),
            Error::InvalidOption
        );
    }
}

#[test]
fn recovery_preserves_certified_lanes_masks_duplicates_and_cutoffs() {
    use ebo_runtime::neural::device::graph_vectors::Recovery;
    let resident = fixture(LIMITS);
    let x = Query {
        k: 1,
        scale: Scale::UnitInterval,
        cutoff: Some(1.0),
        ..query(0)
    };
    let y = Query { k: 1, ..query(10) };
    let mut mask = [true; 70];
    mask[2] = false;
    let mut requests = [y; MAX_BATCH_QUERIES];
    requests[1] = x;
    requests[2] = Query {
        eligible: Some(&mask),
        ..x
    };
    requests[3] = Query { id: 670, ..x };
    requests[4] = Query { id: 30, ..x };
    requests[5] = Query {
        cutoff: Some(0.81),
        ..y
    };
    requests[31] = x;
    let selective = resident
        .search_batch_recover(&requests, Recovery::AmbiguousOnly, || false)
        .unwrap();
    let all = resident
        .search_batch_recover(&requests, Recovery::WholeBatch, || false)
        .unwrap();
    assert_eq!(selective.ambiguous_mask, 0x8000_0002);
    assert_eq!(all.ambiguous_mask, selective.ambiguous_mask);
    assert_eq!(selective.rescanned_mask, selective.ambiguous_mask);
    assert_eq!(all.rescanned_mask, u32::MAX);
    let hits = selective.batch.neighbors;
    assert_eq!(hits, all.batch.neighbors);
    assert_eq!(
        hits[0],
        [Neighbor {
            id: 690,
            score: 0.8
        }]
    );
    assert_eq!(hits[1], [Neighbor { id: 20, score: 1.0 }]);
    assert_eq!(
        hits[2],
        [Neighbor {
            id: 680,
            score: 1.0
        }]
    );
    assert!(hits[3..6].iter().all(Vec::is_empty));
    assert_eq!(hits[31], hits[1]);
}

#[test]
fn recovery_admits_worst_case_and_cancels_during_rescan() {
    use ebo_runtime::neural::device::graph_vectors::Recovery;
    let x = Query { k: 1, ..query(0) };
    // Per lane 70*4 + 70*4 + 3 + 70*3 = 773 units including rescan.
    let too_small = fixture(Limits {
        work: 1545,
        ..LIMITS
    });
    assert_eq!(
        too_small
            .search_batch_recover(&[x, x], Recovery::AmbiguousOnly, || false)
            .unwrap_err(),
        Error::LimitExceeded
    );
    let resident = fixture(Limits {
        work: 1546,
        ..LIMITS
    });
    let polls = Cell::new(0);
    let cancelled = resident.search_batch_recover(&[x, x], Recovery::AmbiguousOnly, || {
        polls.set(polls.get() + 1);
        polls.get() == 40
    });
    assert_eq!(cancelled.unwrap_err(), Error::Cancelled);
    let retry = resident
        .search_batch_recover(&[x, x], Recovery::AmbiguousOnly, || false)
        .unwrap();
    assert_eq!(retry.rescanned_mask, 3);
    assert_eq!(retry.batch.neighbors[0], retry.batch.neighbors[1]);
}

#[test]
fn recovery_resolves_f32_tie_by_original_f64_score_before_cutoff() {
    use ebo_runtime::neural::device::graph_vectors::Recovery;
    let ids = [10, 20, 30];
    let values = [1.0_f64, 0.0, 1.0, 1.0 / 8192.0, 1.0, 0.0];
    let resident = Resident::upload_f64_exact("batch", &ids, &values, 2, None, LIMITS).unwrap();
    let q = Query {
        k: 1,
        cutoff: Some(1.0),
        ..query(10)
    };
    let result = resident
        .search_batch_recover(&[q], Recovery::AmbiguousOnly, || false)
        .unwrap();
    assert_eq!(result.rescanned_mask, 1);
    assert_eq!(result.batch.neighbors[0], [Neighbor { id: 30, score: 1.0 }]);
}
