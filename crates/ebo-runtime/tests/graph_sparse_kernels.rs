use ebo_runtime::tensor::sparse_graph::{Csr, CsrTopology, Reduction, SparseError, Weights};

#[test]
fn transpose_reverses_rectangular_orientation_and_preserves_loops_and_zero_edges() {
    let graph = Csr::new(4, &[0, 2, 2, 3], &[0, 3, 0], &[0.0, 2.5, -1.0]).unwrap();
    let transposed = graph.transpose(108).unwrap();
    let reverse = transposed.as_csr();
    assert_eq!((reverse.rows(), reverse.columns()), (4, 3));
    assert_eq!(reverse.row(0).unwrap().destinations, &[0, 2]);
    assert_eq!(
        reverse.row(0).unwrap().weights,
        Weights::Dense(&[0.0, -1.0])
    );
    assert_eq!(reverse.row(1).unwrap().degree(), 0);
    assert_eq!(reverse.row(2).unwrap().degree(), 0);
    assert_eq!(reverse.row(3).unwrap().destinations, &[0]);
    assert_eq!(reverse.row(3).unwrap().weight_sum().unwrap(), 2.5);
    let round_trip = reverse.transpose(108).unwrap();
    for source in 0..3 {
        let expected = graph.row(source).unwrap();
        let actual = round_trip.as_csr().row(source).unwrap();
        assert_eq!(actual.destinations, expected.destinations);
        assert_eq!(actual.weights, expected.weights);
    }
}

#[test]
fn propagation_matches_float64_reference_with_feature_masks() {
    let graph = Csr::new(3, &[0, 3, 4, 4], &[0, 1, 2, 0], &[2.0, 1.0, 0.0, 1.0]).unwrap();
    let features = [0.0, f64::NAN, 3.0, 8.0, 99.0, 5.0];
    let mask = [true, false, true, true, true, true];
    // Compute this fixture's reference from its dense adjacency.
    let adjacency = [[2.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0; 3]];
    for reduction in [Reduction::Sum, Reduction::WeightedMean] {
        let output = graph
            .propagate(&features, Some(&mask), 2, reduction, 70, usize::MAX)
            .unwrap();
        for (source, row) in adjacency.iter().enumerate() {
            for feature in 0..2 {
                let (mut sum, mut mass) = (0.0, 0.0);
                for (destination, &weight) in row.iter().enumerate() {
                    let index = destination * 2 + feature;
                    if weight != 0.0 && mask[index] {
                        sum += features[index] * weight;
                        mass += weight;
                    }
                }
                let index = source * 2 + feature;
                let expected = if mass > 0.0 && reduction == Reduction::WeightedMean {
                    sum / mass
                } else {
                    sum
                };
                assert_eq!(output.values[index].to_bits(), expected.to_bits());
                assert_eq!(output.present[index], mass > 0.0);
            }
        }
        assert!(output.present[2]);
        assert_eq!(output.values[2], 0.0);
        assert!(!output.present[3]);
    }
}

#[test]
fn high_degree_accumulates_in_destination_order() {
    let destinations: Vec<u32> = (0..65_536).collect();
    let weights = vec![1.0; destinations.len()];
    let mut features = vec![1.0; destinations.len()];
    features[0] = 1e16;
    features[1] = -1e16;
    let graph = Csr::new(weights.len(), &[0, 65_536], &destinations, &weights).unwrap();
    assert_eq!(graph.row(0).unwrap().degree(), 65_536);
    assert_eq!(graph.row(0).unwrap().weight_sum().unwrap(), 65_536.0);
    let result = graph
        .propagate(&features, None, 1, Reduction::Sum, 9, usize::MAX)
        .unwrap();
    assert_eq!(result.values, [65_534.0]);
}

#[test]
fn empty_graph_and_zero_width_have_defined_shapes() {
    let empty = Csr::new(0, &[0], &[], &[]).unwrap();
    assert_eq!(empty.transpose(8).unwrap().as_csr().rows(), 0);
    assert!(
        empty
            .propagate(
                &[],
                None,
                usize::MAX,
                Reduction::WeightedMean,
                0,
                usize::MAX
            )
            .unwrap()
            .values
            .is_empty()
    );
    let graph = Csr::new(1, &[0, 1], &[0], &[0.0]).unwrap();
    assert!(
        graph
            .propagate(&[], None, 0, Reduction::Sum, 0, usize::MAX)
            .unwrap()
            .values
            .is_empty()
    );
    let output = graph
        .propagate(&[4.0], None, 1, Reduction::WeightedMean, 17, usize::MAX)
        .unwrap();
    assert_eq!(output.values, [0.0]);
    assert_eq!(output.present, [false]);
}

#[test]
fn rejects_invalid_csr_and_features() {
    assert_eq!(
        Csr::new(0, &[], &[], &[]).unwrap_err(),
        SparseError::Offsets
    );
    assert_eq!(
        Csr::new(1, &[0, u64::MAX, 0], &[], &[]).unwrap_err(),
        SparseError::Offsets
    );
    assert_eq!(
        Csr::new(1, &[0, 1], &[0], &[]).unwrap_err(),
        SparseError::Shape
    );
    assert_eq!(
        Csr::new(1, &[0, 2], &[0, 0], &[1.0, 1.0]).unwrap_err(),
        SparseError::DestinationOrder
    );
    assert_eq!(
        Csr::new(2, &[0, 2], &[1, 0], &[1.0, 1.0]).unwrap_err(),
        SparseError::DestinationOrder
    );
    assert_eq!(
        Csr::new(1, &[0, 1], &[1], &[1.0]).unwrap_err(),
        SparseError::Index
    );
    assert_eq!(
        Csr::new(1, &[0, 1], &[0], &[f64::INFINITY]).unwrap_err(),
        SparseError::Weight
    );

    let graph = Csr::new(1, &[0, 1], &[0], &[-1.0]).unwrap();
    assert_eq!(graph.row(1).unwrap_err(), SparseError::Index);
    assert_eq!(
        graph
            .propagate(&[], None, 1, Reduction::Sum, 9, usize::MAX)
            .unwrap_err(),
        SparseError::Shape
    );
    assert_eq!(
        graph
            .propagate(&[1.0], Some(&[]), 1, Reduction::Sum, 9, usize::MAX)
            .unwrap_err(),
        SparseError::Shape
    );
    assert_eq!(
        graph
            .propagate(&[f64::NAN], None, 1, Reduction::Sum, 9, usize::MAX)
            .unwrap_err(),
        SparseError::Feature
    );
    assert_eq!(
        graph
            .propagate(&[1.0], None, 1, Reduction::WeightedMean, 17, usize::MAX)
            .unwrap_err(),
        SparseError::Weight
    );
    assert_eq!(
        graph
            .propagate(&[1.5], None, 1, Reduction::Sum, 9, usize::MAX)
            .unwrap()
            .values,
        [-1.5]
    );
}

#[test]
fn checks_budget_and_overflow_before_returning_partial_results() {
    let graph = Csr::new(1, &[0, 1], &[0], &[f64::MAX]).unwrap();
    assert_eq!(graph.transpose(27).unwrap_err(), SparseError::Budget);
    assert_eq!(
        graph
            .propagate(&[2.0], None, 1, Reduction::Sum, 8, usize::MAX)
            .unwrap_err(),
        SparseError::Budget
    );
    assert_eq!(
        graph
            .propagate(&[2.0], None, 1, Reduction::Sum, 9, usize::MAX)
            .unwrap_err(),
        SparseError::Overflow
    );
    let wide = Csr::new(2, &[0], &[], &[]).unwrap();
    assert_eq!(
        wide.propagate(&[], None, usize::MAX, Reduction::Sum, 0, usize::MAX)
            .unwrap_err(),
        SparseError::Overflow
    );
    let large = Csr::new(2, &[0, 2], &[0, 1], &[f64::MAX; 2]).unwrap();
    assert_eq!(
        large.row(0).unwrap().weight_sum().unwrap_err(),
        SparseError::Overflow
    );
    assert_eq!(
        large
            .propagate(
                &[0.0, 0.0],
                None,
                1,
                Reduction::WeightedMean,
                17,
                usize::MAX
            )
            .unwrap_err(),
        SparseError::Overflow
    );
}

#[test]
fn topology_borrows_unit_weights_and_preserves_weight_mode_on_transpose() {
    let offsets = [0, 2, 2];
    let destinations = [0, 1];
    let topology = CsrTopology::new(2, &offsets, &destinations).unwrap();
    assert!(std::ptr::eq(topology.offsets().as_ptr(), offsets.as_ptr()));
    assert!(std::ptr::eq(
        topology.destinations().as_ptr(),
        destinations.as_ptr()
    ));
    assert_eq!(topology.row(0).unwrap(), &[0, 1]);

    let unit = topology.with_weights(Weights::Unit).unwrap();
    assert_eq!(unit.row(0).unwrap().weight_sum().unwrap(), 2.0);
    let transpose_bytes = 3 * size_of::<u64>() + 2 * size_of::<usize>() + 2 * size_of::<u32>();
    assert_eq!(
        unit.transpose(transpose_bytes).unwrap().as_csr().weights(),
        Weights::Unit
    );
    let dense = topology.with_weights(Weights::Dense(&[1.0, 1.0])).unwrap();
    assert_eq!(
        dense.transpose(transpose_bytes).unwrap_err(),
        SparseError::Budget
    );

    let features = [0.0, 2.0, 4.0, f64::NAN];
    let mask = [true, true, true, false];
    for graph in [unit, dense] {
        let output = graph
            .propagate(&features, Some(&mask), 2, Reduction::WeightedMean, 52, 4)
            .unwrap();
        assert_eq!(output.values, [2.0, 2.0, 0.0, 0.0]);
        assert_eq!(output.present, [true, true, false, false]);
    }
}

#[test]
fn masked_edge_weights_require_explicit_resolution() {
    let topology = CsrTopology::new(1, &[0, 1], &[0]).unwrap();
    assert_eq!(
        topology.with_masked_weights(&[0.0], &[false]).unwrap_err(),
        SparseError::MissingWeight
    );
    assert_eq!(
        topology
            .with_masked_weights(&[0.0], &[true])
            .unwrap()
            .weights(),
        Weights::Dense(&[0.0])
    );
}

#[test]
fn work_limit_counts_edges_times_width_before_mask_and_zero_skips() {
    let graph = Csr::new(2, &[0, 2], &[0, 1], &[0.0, 0.0]).unwrap();
    let features = [f64::NAN; 4];
    let mask = [false; 4];
    assert_eq!(
        graph
            .propagate(&features, Some(&mask), 2, Reduction::Sum, 18, 3)
            .unwrap_err(),
        SparseError::WorkBudget
    );
    assert_eq!(
        graph
            .propagate(&features, Some(&mask), 2, Reduction::Sum, 18, 4)
            .unwrap()
            .present,
        [false, false]
    );
    let graph = CsrTopology::new(2, &[0, 2, 4], &[0, 1, 0, 1])
        .unwrap()
        .with_weights(Weights::Unit)
        .unwrap();
    // Input and output areas fit, but the edge-feature work area overflows.
    assert_eq!(
        graph
            .propagate(
                &[],
                None,
                usize::MAX / 2,
                Reduction::Sum,
                usize::MAX,
                usize::MAX
            )
            .unwrap_err(),
        SparseError::Overflow
    );
}
