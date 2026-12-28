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
        let last = Neighbor { id: 680, score: 1.0 };
        assert_eq!(result.len(), queries.len());
        assert_eq!(result[0], [first, last]);
        assert_eq!(result[1], [last, Neighbor { id: 690, score: 0.6 }]);
        assert_eq!(
            result[2],
            [Neighbor { id: 690, score: 0.9 }, Neighbor { id: 0, score: 0.5 }]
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
    assert_eq!(batch.neighbors, vec![vec![Neighbor { id: 690, score: 0.8 }]; MAX_BATCH_QUERIES]);
}

#[test]
fn metal_batch_checks_combined_limits_and_rejects_invalid_lanes() {
    let x = query(0);
    // One search costs 988 work units. Two exceed the aggregate limit.
    for limits in [Limits { work: 1000, ..LIMITS }, Limits { bytes: 4000, ..LIMITS }] {
        let resident = fixture(limits);
        assert!(resident.search(x).is_ok());
        assert_eq!(resident.search_batch(&[x, x]).unwrap_err(), Error::LimitExceeded);
        assert_eq!(
            resident.search_batch(&[x; MAX_BATCH_QUERIES + 1]).unwrap_err(),
            Error::LimitExceeded
        );
        assert_eq!(
            resident.search_batch(&[x, Query { id: 1, ..x }]).unwrap_err(),
            Error::UnknownQuery
        );
        assert_eq!(
            resident.search_batch(&[x, Query { k: 1, ..x }]).unwrap_err(),
            Error::InvalidOption
        );
    }
}
