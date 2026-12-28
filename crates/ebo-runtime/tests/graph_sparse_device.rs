#![cfg(all(feature = "metal", target_os = "macos"))]

use ebo_runtime::{
    neural::device::graph_sparse::{Limits, SparseMetal},
    tensor::sparse_graph::{Csr, Reduction},
};

fn limits() -> Limits {
    Limits {
        bytes: 1 << 20,
        work: 1 << 16,
        row_degree: 8192,
    }
}

#[test]
#[ignore = "requires a Metal device"]
fn rectangular_masked_propagation_and_resident_chain() {
    let device = SparseMetal::new(limits()).unwrap();
    let graph = Csr::new(4, &[0, 3, 4, 4], &[0, 1, 3, 2], &[2., 1., 0., 1.]).unwrap();
    let reversed = graph.transpose(1024).unwrap();
    let (gpu, _) = device.upload_graph("g", graph).unwrap();
    let (reverse_gpu, _) = device.upload_graph("g", reversed.as_csr()).unwrap();
    let features = [0., f64::NAN, 3., 8., -2., 5., 99., 99.];
    let mask = [true, false, true, true, true, true, true, true];
    let (input, _) = device
        .upload_features("g", "input", 4, 2, &features, Some(&mask))
        .unwrap();
    for reduction in [Reduction::Sum, Reduction::WeightedMean] {
        let first = graph
            .propagate(&features, Some(&mask), 2, reduction, 1024, limits().work)
            .unwrap();
        let expected = reversed
            .as_csr()
            .propagate(
                &first.values,
                Some(&first.present),
                2,
                reduction,
                1024,
                limits().work,
            )
            .unwrap();
        let (first_gpu, _) = device.hop(&gpu, &input, "hop1", reduction).unwrap();
        let (second_gpu, _) = device
            .hop(&reverse_gpu, &first_gpu, "hop2", reduction)
            .unwrap();
        assert_eq!(second_gpu.revision(), "hop2");
        let (actual, _) = device.readback(&second_gpu).unwrap();
        assert_eq!(actual.present, expected.present);
        for (&actual, expected) in actual.values.iter().zip(expected.values) {
            assert!((f64::from(actual) - expected).abs() <= 1e-6);
        }
    }
}

#[test]
#[ignore = "requires a Metal device"]
fn high_degree_bounds_and_numeric_failures() {
    let count = 4096u32;
    let destinations: Vec<_> = (0..count).collect();
    let weights = vec![1.; count as usize];
    let offsets = [0, u64::from(count)];
    let graph = Csr::new(
        count as usize,
        &offsets,
        &destinations,
        &weights,
    )
    .unwrap();
    let device = SparseMetal::new(limits()).unwrap();
    let (resident, _) = device.upload_graph("g", graph).unwrap();
    let upload = |revision, values: &[f64]| {
        device.upload_features(revision, "x", count as usize, 1, values, None)
    };
    let ones = vec![1.; count as usize];
    let (input, _) = upload("g", &ones).unwrap();
    let (result, _) = device
        .hop(&resident, &input, "out", Reduction::Sum)
        .unwrap();
    let (actual, _) = device.readback(&result).unwrap();
    assert_eq!(actual.values, vec![count as f32]);
    assert_eq!(actual.present, vec![true]);
    let (stale, _) = upload("stale", &ones).unwrap();
    assert!(
        device
            .hop(&resident, &stale, "out", Reduction::Sum)
            .is_err()
    );
    assert!(upload("g", &vec![f64::NAN; count as usize]).is_err());
    let (huge, _) = upload("g", &vec![f64::from(f32::MAX); count as usize]).unwrap();
    assert!(device.hop(&resident, &huge, "out", Reduction::Sum).is_err());

    let bounded = SparseMetal::new(Limits {
        row_degree: 32,
        ..limits()
    })
    .unwrap();
    let (resident, _) = bounded.upload_graph("g", graph).unwrap();
    let (input, _) = bounded
        .upload_features("g", "x", count as usize, 1, &ones, None)
        .unwrap();
    assert!(
        bounded
            .hop(&resident, &input, "out", Reduction::Sum)
            .is_err()
    );
}

#[test]
#[ignore = "requires a Metal device"]
fn signed_cancellation_remains_present_and_zero_edges_do_not_contribute() {
    let device = SparseMetal::new(limits()).unwrap();
    let graph = Csr::new(2, &[0, 2, 3], &[0, 1, 1], &[1., -1., 0.]).unwrap();
    let (resident, _) = device.upload_graph("g", graph).unwrap();
    let (input, _) = device
        .upload_features("g", "x", 2, 1, &[3., 3.], None)
        .unwrap();
    let (result, _) = device
        .hop(&resident, &input, "out", Reduction::Sum)
        .unwrap();
    let (actual, _) = device.readback(&result).unwrap();
    assert_eq!(actual.values, vec![0., 0.]);
    assert_eq!(actual.present, vec![true, false]);
    assert!(
        device
            .hop(&resident, &input, "out", Reduction::WeightedMean)
            .is_err()
    );
}

#[test]
#[ignore = "requires a Metal device"]
fn unit_weights_cancellation_and_aggregate_residency() {
    use ebo_runtime::{
        neural::device::graph_sparse::SparseMetalError,
        tensor::sparse_graph::{CsrTopology, Weights},
    };
    use std::sync::atomic::{AtomicBool, Ordering};

    let device = SparseMetal::new(Limits {
        bytes: 48,
        ..limits()
    })
    .unwrap();
    let graph = CsrTopology::new(1, &[0, 1], &[0])
        .unwrap()
        .with_weights(Weights::Unit)
        .unwrap();
    assert!(matches!(
        device.upload_graph(" ", graph),
        Err(SparseMetalError::Invalid(_))
    ));
    let (resident, _) = device.upload_graph("g", graph).unwrap();
    let (input, _) = device.upload_features("g", "x", 1, 1, &[3.], None).unwrap();
    assert_eq!(device.resident_bytes(), 24);
    let cancelled = AtomicBool::new(true);
    assert!(matches!(
        device.hop_cancellable(&resident, &input, "out", Reduction::Sum, Some(&cancelled)),
        Err(SparseMetalError::Cancelled)
    ));
    assert_eq!(device.resident_bytes(), 24);

    cancelled.store(false, Ordering::Relaxed);
    let (result, _) = device
        .hop_cancellable(&resident, &input, "out", Reduction::Sum, Some(&cancelled))
        .unwrap();
    assert_eq!(device.resident_bytes(), 32);
    let (actual, _) = device.readback(&result).unwrap();
    let expected = graph
        .propagate(&[3.], None, 1, Reduction::Sum, 16, 1)
        .unwrap();
    assert_eq!(actual.values, vec![expected.values[0] as f32]);
    assert_eq!(actual.present, expected.present);
    assert!(matches!(
        device.hop(&resident, &result, "next", Reduction::WeightedMean),
        Err(SparseMetalError::RetryCpu(_))
    ));
    drop(input);
    let (next, _) = device
        .hop(&resident, &result, "next", Reduction::WeightedMean)
        .unwrap();
    assert_eq!(device.readback(&next).unwrap().0.values, vec![3.]);
}
