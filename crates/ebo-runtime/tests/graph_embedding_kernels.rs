//! Source fixtures for the embedding kernels. Run after module registration.
use ebo_runtime::program::graph_embedding::{
    DeviceExecutor, Distribution, Error, Execution, Features, Limits, Precision, Problem, Seed,
    Snapshot, embed,
};
use ebo_runtime::tensor::sparse_graph::{Csr, CsrTopology, Reduction, SparseError, Weights};

const LIMITS: Limits = Limits {
    max_bytes: 4096,
    max_work: 4096,
};

fn fixture<'a>(graph: Csr<'a>, coefficients: &'a [f64]) -> Problem<'a> {
    Problem {
        graph,
        snapshot: Snapshot {
            graph_revision: 7,
            feature_revision: None,
        },
        width: 1,
        seed: Seed {
            value: 42,
            distribution: Distribution::UniformSigned,
            scale: 0.0,
        },
        features: None,
        coefficients,
        reduction: Reduction::Sum,
    }
}

fn cpu(problem: Problem<'_>) -> Vec<f64> {
    embed(problem, LIMITS, Execution::CpuF64, None)
        .unwrap()
        .values
}

#[test]
fn directed_weighted_hops_with_feature_input_and_isolates() {
    let graph = Csr::new(4, &[0, 2, 3, 3, 4], &[1, 2, 2, 0], &[2.0, 1.0, 4.0, 0.0]).unwrap();
    let mut problem = fixture(graph, &[1.0, 0.0, 0.5]);
    problem.snapshot.feature_revision = Some(3);
    problem.features = Some(Features {
        values: &[2.0, 3.0, 6.0, 8.0],
        coefficient: 0.5,
    });
    // H0=[1,1.5,3,4], H1=[6,12,0,0], H2=[24,0,0,0].
    assert_eq!(cpu(problem), [13.0, 1.5, 3.0, 4.0]);
    problem.reduction = Reduction::WeightedMean;
    // H1=[2,3,0,0], H2=[2,0,0,0].
    assert_eq!(cpu(problem), [2.0, 1.5, 3.0, 4.0]);
}

#[test]
fn symmetric_projection_uses_both_directions_and_preserves_f64_precision() {
    let graph = Csr::new(2, &[0, 1, 2], &[1, 0], &[2.0, 2.0]).unwrap();
    let perturbed = 1.0 + f64::EPSILON;
    let mut problem = fixture(graph, &[0.0, 1.0]);
    problem.width = 2;
    problem.snapshot.feature_revision = Some(1);
    let features = [perturbed, 2.0, 3.0, 4.0];
    problem.features = Some(Features {
        values: &features,
        coefficient: 1.0,
    });
    assert_eq!(cpu(problem), [6.0, 8.0, 2.0 * perturbed, 4.0]);
    problem.reduction = Reduction::WeightedMean;
    assert_eq!(cpu(problem), [3.0, 4.0, perturbed, 2.0]);
}

#[test]
fn empty_graph_and_repeatable_seed() {
    let empty = Csr::new(0, &[0], &[], &[]).unwrap();
    assert!(cpu(fixture(empty, &[1.0, 1.0])).is_empty());
    let isolated = Csr::new(2, &[0, 0, 0], &[], &[]).unwrap();
    let mut problem = fixture(isolated, &[1.0, 1.0]);
    problem.width = 8;
    problem.seed.scale = 1.0;
    let first = cpu(problem);
    assert_eq!(first, cpu(problem));
    assert!(first.iter().all(|sample| (-1.0..1.0).contains(sample)));
    problem.seed.value += 1;
    assert_ne!(first, cpu(problem));
    problem.seed.distribution = Distribution::Rademacher;
    assert!(cpu(problem).iter().all(|x| x.abs() == 1.0));
}

#[test]
fn rejects_invalid_options_weights_and_limits() {
    let graph = Csr::new(1, &[0, 1], &[0], &[-2.0]).unwrap();
    let mut problem = fixture(graph, &[1.0, 1.0]);
    let run = |problem, limits| embed(problem, limits, Execution::CpuF64, None);
    problem.reduction = Reduction::WeightedMean;
    assert_eq!(
        run(problem, LIMITS).unwrap_err(),
        Error::Sparse(SparseError::Weight)
    );
    problem.reduction = Reduction::Sum;
    problem.seed.scale = 1.0;
    problem.seed.distribution = Distribution::Rademacher;
    assert_eq!(cpu(problem)[0].abs(), 1.0);
    assert_eq!(
        run(
            problem,
            Limits {
                max_bytes: 24,
                ..LIMITS
            }
        )
        .unwrap_err(),
        Error::Bytes
    );
    assert!(
        run(
            problem,
            Limits {
                max_bytes: 25,
                ..LIMITS
            }
        )
        .is_ok()
    );
    assert_eq!(
        run(
            problem,
            Limits {
                max_work: 5,
                ..LIMITS
            }
        )
        .unwrap_err(),
        Error::Work
    );
    assert!(
        run(
            problem,
            Limits {
                max_work: 6,
                ..LIMITS
            }
        )
        .is_ok()
    );
    for invalid in [
        Problem {
            width: 0,
            ..problem
        },
        Problem {
            coefficients: &[],
            ..problem
        },
        Problem {
            coefficients: &[f64::NAN],
            ..problem
        },
        Problem {
            seed: Seed {
                scale: -1.0,
                ..problem.seed
            },
            ..problem
        },
        Problem {
            features: Some(Features {
                values: &[0.0],
                coefficient: 1.0,
            }),
            ..problem
        },
    ] {
        assert_eq!(run(invalid, LIMITS).unwrap_err(), Error::Options);
    }
}

struct Device(Result<Vec<f64>, Error>);

impl DeviceExecutor for Device {
    fn execute_f32(&self, problem: Problem<'_>, limits: Limits) -> Result<Vec<f64>, Error> {
        assert_eq!(problem.snapshot.graph_revision, 7);
        assert_eq!(limits.max_bytes, LIMITS.max_bytes);
        self.0.clone()
    }
}

#[test]
fn device_precision_and_unavailability_are_explicit() {
    let graph = Csr::new(1, &[0, 0], &[], &[]).unwrap();
    let problem = fixture(graph, &[1.0]);
    let run = |device: Option<&dyn DeviceExecutor>, fallback_to_cpu| {
        embed(
            problem,
            LIMITS,
            Execution::DeviceF32 { fallback_to_cpu },
            device,
        )
    };
    let result = run(Some(&Device(Ok(vec![0.0]))), false).unwrap();
    assert_eq!(result.precision, Precision::F32);
    assert_eq!(result.snapshot, problem.snapshot);
    assert_eq!(run(None, true).unwrap().precision, Precision::F64);
    assert_eq!(run(None, false).unwrap_err(), Error::DeviceUnavailable);
    assert_eq!(
        run(Some(&Device(Err(Error::Bytes))), true).unwrap_err(),
        Error::Bytes
    );
    assert_eq!(
        run(Some(&Device(Ok(vec![0.1]))), true).unwrap_err(),
        Error::DeviceFailed
    );
}

#[test]
fn unit_and_dense_weights_zero_fill_isolates_between_hops() {
    let topology = CsrTopology::new(3, &[0, 2, 3, 3], &[1, 2, 1]).unwrap();
    for weights in [Weights::Unit, Weights::Dense(&[1.0; 3])] {
        let graph = topology.with_weights(weights).unwrap();
        let input = [0.0, 8.0, 0.0];
        let mut problem = fixture(graph, &[0.0, 0.0, 1.0]);
        problem.reduction = Reduction::WeightedMean;
        problem.snapshot.feature_revision = Some(1);
        problem.features = Some(Features {
            values: &input,
            coefficient: 1.0,
        });

        let first = graph
            .propagate(&input, None, 1, problem.reduction, 4096, 3)
            .unwrap();
        assert_eq!(first.values, [4.0, 8.0, 0.0]);
        assert_eq!(first.present, [true, true, false]);
        let masked = graph
            .propagate(
                &first.values,
                Some(&first.present),
                1,
                problem.reduction,
                4096,
                3,
            )
            .unwrap();
        assert_eq!(masked.values, [8.0, 8.0, 0.0]);

        let run = |max_work| {
            embed(
                problem,
                Limits { max_work, ..LIMITS },
                Execution::CpuF64,
                None,
            )
        };
        assert_eq!(run(20).unwrap_err(), Error::Work);
        assert_eq!(run(21).unwrap().values, [4.0, 8.0, 0.0]);
    }
}
