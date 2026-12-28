//! Source fixtures for the graph kernels. Run after module registration.
use ebo_runtime::program::graph_similarity::{
    KernelError, KernelLimits, NeighborMetric, NeighborScore, PathCost, SquareGraph, TopKOptions,
};

use ebo_runtime::tensor::sparse_graph::{Csr, CsrTopology, SparseError, Weights};

fn square<'a>(offsets: &'a [u64], destinations: &'a [u32], weights: &'a [f64]) -> SquareGraph<'a> {
    SquareGraph::new(Csr::new(offsets.len() - 1, offsets, destinations, weights).unwrap()).unwrap()
}

const LIMITS: KernelLimits = KernelLimits {
    max_bytes: 4096,
    max_work: 4096,
};

#[test]
fn set_metrics_match_hand_calculated_values() {
    let graph = square(&[0, 3, 5, 6, 6], &[0, 1, 2, 1, 2, 3], &[1.0; 6]);
    assert_eq!(graph.similarity(0, 1, NeighborMetric::Overlap), Ok(1.0));
    assert_eq!(
        graph.similarity(0, 1, NeighborMetric::Jaccard),
        Ok(2.0 / 3.0)
    );
    assert_eq!(
        graph.similarity(0, 1, NeighborMetric::Cosine),
        Ok(2.0 / 6_f64.sqrt())
    );
    assert_eq!(graph.similarity(3, 3, NeighborMetric::Jaccard), Ok(0.0));
    assert_eq!(graph.similarity(0, 2, NeighborMetric::Overlap), Ok(0.0));
    assert_eq!(graph.neighbors(4), Err(KernelError::InvalidNode(4)));
}

#[test]
fn square_adapter_rejects_rectangular_csr() {
    let rectangular = Csr::new(2, &[0, 1], &[1], &[1.0]).unwrap();
    assert!(matches!(
        SquareGraph::new(rectangular),
        Err(KernelError::NonSquare)
    ));
}

#[test]
fn exact_top_k_orders_ties_and_applies_inclusive_filters() {
    let graph = square(
        &[0, 2, 3, 4, 5, 7, 7, 7, 7],
        &[5, 6, 5, 6, 7, 5, 6],
        &[1.0; 7],
    );
    let options = TopKOptions {
        metric: NeighborMetric::Jaccard,
        k: 2,
        min_degree: 1,
        max_degree: 1,
        cutoff: 0.5,
        max_pair_comparisons: 4096,
        limits: LIMITS,
    };
    assert!(
        graph
            .top_k(5, options, |_| panic!("ineligible source"))
            .unwrap()
            .is_empty()
    );
    assert_eq!(
        graph.top_k(0, options, |_| true).unwrap(),
        [
            NeighborScore {
                node: 1,
                score: 0.5
            },
            NeighborScore {
                node: 2,
                score: 0.5
            }
        ],
    );
    assert_eq!(
        graph
            .top_k(
                0,
                TopKOptions {
                    cutoff: 0.0,
                    ..options
                },
                |node| node != 1
            )
            .unwrap(),
        [
            NeighborScore {
                node: 2,
                score: 0.5
            },
            NeighborScore {
                node: 3,
                score: 0.0
            }
        ],
    );
    assert_eq!(
        graph
            .top_k(0, TopKOptions { k: 1, ..options }, |_| true)
            .unwrap(),
        [NeighborScore {
            node: 1,
            score: 0.5
        }],
    );
    assert_eq!(
        graph
            .top_k(
                0,
                TopKOptions {
                    max_degree: 2,
                    ..options
                },
                |_| true
            )
            .unwrap(),
        [
            NeighborScore {
                node: 4,
                score: 1.0
            },
            NeighborScore {
                node: 1,
                score: 0.5
            }
        ],
    );
}

#[test]
fn top_k_refuses_to_partially_score_a_hub() {
    let destinations: Vec<_> = (0..128).chain(0..128).collect();
    let mut offsets = vec![0, 128];
    offsets.resize(129, 256);
    let graph = square(&offsets, &destinations, &[1.0; 256]);
    let options = TopKOptions {
        metric: NeighborMetric::Cosine,
        k: 1,
        min_degree: 1,
        max_degree: usize::MAX,
        cutoff: 1.0,
        max_pair_comparisons: 127,
        limits: KernelLimits {
            max_work: 4096,
            ..LIMITS
        },
    };
    assert_eq!(
        graph.top_k(0, options, |_| true),
        Err(KernelError::WorkLimit)
    );
    assert_eq!(
        graph
            .top_k(
                0,
                TopKOptions {
                    max_pair_comparisons: 128,
                    ..options
                },
                |_| true
            )
            .unwrap(),
        [NeighborScore {
            node: 1,
            score: 1.0
        }],
    );
    let work_limit = KernelLimits {
        max_work: 130,
        ..LIMITS
    };
    assert_eq!(
        graph.top_k(
            0,
            TopKOptions {
                max_pair_comparisons: 128,
                limits: work_limit,
                ..options
            },
            |_| true
        ),
        Err(KernelError::WorkLimit)
    );
    let limits = KernelLimits {
        max_bytes: 0,
        ..LIMITS
    };
    assert_eq!(
        graph.top_k(0, TopKOptions { limits, ..options }, |_| true),
        Err(KernelError::AllocationLimit),
    );
}

#[test]
fn weighted_paths_use_cost_hops_and_predecessor_ties() {
    let graph = square(
        &[0, 2, 4, 6, 6, 6, 7, 7],
        &[2, 4, 2, 3, 3, 4, 5],
        &[2.0, 4.0, 2.0, 1.0, -1.0, 2.0, -1.0],
    );
    let expected = [
        Some(PathCost {
            cost: 0.0,
            hops: 0,
            predecessor: None,
        }),
        Some(PathCost {
            cost: 0.0,
            hops: 0,
            predecessor: None,
        }),
        Some(PathCost {
            cost: 2.0,
            hops: 1,
            predecessor: Some(0),
        }),
        Some(PathCost {
            cost: 1.0,
            hops: 1,
            predecessor: Some(1),
        }),
        Some(PathCost {
            cost: 4.0,
            hops: 1,
            predecessor: Some(0),
        }),
        None,
        None,
    ];
    assert_eq!(graph.bellman_ford(&[1, 0], LIMITS).unwrap(), expected);
    assert_eq!(graph.bellman_ford(&[0, 1], LIMITS).unwrap(), expected);
    assert_eq!(
        graph.bellman_ford(&[5, 0], LIMITS),
        Err(KernelError::NegativeCycle)
    );
    assert_eq!(
        graph.bellman_ford(
            &[0],
            KernelLimits {
                max_work: 7,
                ..LIMITS
            }
        ),
        Err(KernelError::WorkLimit),
    );
}

#[test]
fn weighted_paths_check_single_node_cycles_and_invalid_arithmetic() {
    let singleton = square(&[0, 1], &[0], &[-1.0]);
    assert_eq!(
        singleton.bellman_ford(&[0], LIMITS),
        Err(KernelError::NegativeCycle)
    );
    assert!(matches!(
        Csr::new(1, &[0, 1], &[0], &[f64::NAN]),
        Err(SparseError::Weight)
    ));
    let overflowing = square(&[0, 1, 2, 2], &[1, 2], &[f64::MAX, f64::MAX]);
    assert_eq!(
        overflowing.bellman_ford(&[0], LIMITS),
        Err(KernelError::NumericOverflow)
    );
    let chain = square(&[0, 1, 2, 2], &[1, 2], &[-3.0, 2.0]);
    assert_eq!(
        chain.bellman_ford(&[0, 1], LIMITS).unwrap()[1],
        Some(PathCost {
            cost: -3.0,
            hops: 1,
            predecessor: Some(0)
        }),
    );
}

#[test]
fn unit_and_dense_weights_produce_the_same_paths_and_work() {
    let offsets = [0, 2, 3, 4, 4];
    let destinations = [1, 2, 3, 3];
    let topology = CsrTopology::new(4, &offsets, &destinations).unwrap();
    let unit = SquareGraph::new(topology.with_weights(Weights::Unit).unwrap()).unwrap();
    let dense = square(&offsets, &destinations, &[1.0; 4]);

    // One source entry and three passes costing 10, 12, and 12 units.
    let limits = KernelLimits {
        max_work: 35,
        ..LIMITS
    };
    let unit_paths = unit.bellman_ford(&[0], limits).unwrap();
    assert_eq!(unit_paths, dense.bellman_ford(&[0], limits).unwrap());
    assert_eq!(
        unit_paths[3],
        Some(PathCost {
            cost: 2.0,
            hops: 2,
            predecessor: Some(1)
        })
    );
    let limits = KernelLimits {
        max_work: 34,
        ..LIMITS
    };
    assert_eq!(unit.bellman_ford(&[0], limits), Err(KernelError::WorkLimit));
    assert_eq!(
        dense.bellman_ford(&[0], limits),
        Err(KernelError::WorkLimit)
    );
}

#[test]
fn negative_cycle_fails_only_when_reachable_from_a_source() {
    // 0 → 1 is disconnected from 2 → 3 → 2, which has total cost -1.
    // Node 4 is downstream of the cycle.
    let graph = square(&[0, 1, 1, 2, 4, 4], &[1, 3, 2, 4], &[2.0, 1.0, -2.0, 1.0]);
    assert_eq!(
        graph.bellman_ford(&[0], LIMITS).unwrap(),
        [
            Some(PathCost {
                cost: 0.0,
                hops: 0,
                predecessor: None
            }),
            Some(PathCost {
                cost: 2.0,
                hops: 1,
                predecessor: Some(0)
            }),
            None,
            None,
            None,
        ],
    );
    assert_eq!(
        graph.bellman_ford(&[4], LIMITS).unwrap()[2..4],
        [None, None]
    );
    assert_eq!(
        graph.bellman_ford(&[0, 2], LIMITS),
        Err(KernelError::NegativeCycle)
    );
    assert_eq!(
        graph.bellman_ford(&[3], LIMITS),
        Err(KernelError::NegativeCycle)
    );
}
