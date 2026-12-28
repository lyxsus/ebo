use ebo_runtime::neural::device::graph_vectors::{Error, Fallback, Limits, Resident};

const LIMITS: Limits = Limits {
    bytes: 1 << 20,
    work: 1 << 20,
};

#[test]
fn validates_resident_shape_budget_and_present_values_before_dispatch() {
    assert!(matches!(
        Resident::upload("", &[9], &[1.0], 1, None, LIMITS),
        Err(Error::Shape)
    ));
    assert!(matches!(
        Resident::upload("v1", &[9, 9], &[1.0, 2.0], 1, None, LIMITS),
        Err(Error::Shape)
    ));
    assert!(matches!(
        Resident::upload("v1", &[9], &[f32::INFINITY], 1, None, LIMITS),
        Err(Error::NonFinite)
    ));
    assert!(matches!(
        Resident::upload(
            "v1",
            &[9],
            &[1.0],
            1,
            None,
            Limits {
                bytes: 29,
                ..LIMITS
            }
        ),
        Err(Error::LimitExceeded)
    ));
}

#[test]
fn original_f64_cutoff_bridge_requires_cpu_for_small_and_large_k() {
    for k in [1, 3, 4] {
        let cutoff = 0.5;
        let mut narrowed_bridge = None;
        for bridge in [0.499_999_999_f64, 0.500_000_001_f64] {
            let bridge_y = (1.0 - bridge * bridge).sqrt();
            // The bridge is the best candidate even at k=1. The additional
            // candidates stay below cutoff, and k>=3 keeps the entire set.
            let ids = [10, 20, 30, 40];
            let source = [1.0, 0.0, bridge, bridge_y, 0.0, 1.0, -1.0, 0.0];
            let original_cosine = bridge / bridge.hypot(bridge_y);
            let narrowed = [bridge as f32, bridge_y as f32];
            if let Some(previous) = narrowed_bridge {
                assert_eq!(narrowed, previous);
            }
            narrowed_bridge = Some(narrowed);

            let original_hits: Vec<_> = [(20, original_cosine), (30, 0.0), (40, -1.0)]
                .into_iter()
                .take(k)
                .filter(|&(_, cosine)| cosine >= cutoff)
                .map(|(id, _)| id)
                .collect();
            assert_eq!(
                original_hits,
                if bridge < cutoff { vec![] } else { vec![20] }
            );
            assert!(matches!(
                Resident::upload_f64_exact("bridge", &ids, &source, 2, None, LIMITS),
                Err(Error::CpuRequired(Fallback::SourcePrecisionLoss))
            ));
        }
    }
}

#[cfg(not(all(feature = "metal", target_os = "macos")))]
#[test]
fn unsupported_backend_requests_cpu_fallback() {
    assert!(matches!(
        Resident::upload("v1", &[9], &[1.0], 1, None, LIMITS),
        Err(Error::CpuRequired(Fallback::Unavailable))
    ));
}

#[cfg(all(feature = "metal", target_os = "macos"))]
#[test]
fn metal_tiles_merge_with_stable_ids_and_exact_cutoff() {
    use ebo_runtime::neural::device::graph_vectors::{Neighbor, Query, Scale};

    let ids: Vec<u32> = (0..70).map(|index| index * 10).collect();
    let mut values = vec![0.0; ids.len() * 2];
    for row in [0, 2, 68, 69] {
        values[row * 2] = 1.0;
    }
    values[3 * 2 + 1] = 1.0;
    values[4 * 2] = -1.0;
    values[67 * 2] = f32::NAN;
    let mut present = vec![true; ids.len()];
    present[67] = false;
    let mut eligible = vec![true; ids.len()];
    eligible[69] = false;

    let resident = match Resident::upload("v1", &ids, &values, 2, Some(&present), LIMITS) {
        Ok(resident) => resident,
        Err(error) => panic!("Metal upload failed: {error:?}"),
    };

    assert_eq!(
        resident.resident_payload_bytes(),
        12 * (values.len() + ids.len()) + "v1".len()
    );
    let polls = std::cell::Cell::new(0);
    let cancel_query = Query {
        revision: "v1",
        id: 0,
        eligible: Some(&eligible),
        k: 2,
        tile_rows: 1,
        cutoff: None,
        scale: Scale::Raw,
    };
    assert!(matches!(
        resident.search_with_cancel(cancel_query, || {
            polls.set(polls.get() + 1);
            polls.get() == 3
        }),
        Err(Error::Cancelled)
    ));

    for tile_rows in [1, 3, 32, 128] {
        let query = Query {
            revision: "v1",
            id: 0,
            eligible: Some(&eligible),
            k: 2,
            tile_rows,
            cutoff: Some(1.0),
            scale: Scale::UnitInterval,
        };
        assert_eq!(
            resident.search(query).unwrap().neighbors,
            [
                Neighbor { id: 20, score: 1.0 },
                Neighbor {
                    id: 680,
                    score: 1.0
                }
            ]
        );
        assert!(matches!(
            resident.search(Query { k: 1, ..query }),
            Err(Error::CpuRequired(Fallback::AmbiguousBoundary))
        ));
        assert!(matches!(
            resident.search(Query {
                revision: "v2",
                ..query
            }),
            Err(Error::RevisionMismatch)
        ));
        assert!(matches!(
            resident.search(Query {
                tile_rows: 0,
                ..query
            }),
            Err(Error::InvalidOption)
        ));

        let query = Query {
            k: 4,
            cutoff: Some(0.0),
            scale: Scale::Raw,
            ..query
        };
        let hits = resident.search(query).unwrap().neighbors;
        assert_eq!(hits.len(), 3);
        assert_eq!(hits[2], Neighbor { id: 30, score: 0.0 });
        assert_eq!(
            resident
                .search(Query {
                    cutoff: Some(f64::EPSILON),
                    ..query
                })
                .unwrap()
                .neighbors,
            hits[..2]
        );
    }
}
