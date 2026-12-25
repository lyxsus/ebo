use ebo_modules::{Program, Source};
use ebo_runtime::{
    neural::{
        Activation, ChoiceScope, Frame, Grant, Model,
        device::{Device, Pass, Runner},
    },
    program::{Engine, Value},
    reason::Regime,
    tensor::Precision,
    view::{Data, View},
};
use oxrdf::GraphName;

fn fixture() -> (Model, Frame, Grant) {
    let model: Model =
        serde_json::from_str(include_str!("../../../examples/neural/scorer.json")).unwrap();
    let data = Data::load(
        "frame.ebo",
        include_bytes!("../../../examples/neural/frame.ebo"),
    )
    .unwrap();
    let frame = Frame::from_dataset(&data.dataset).unwrap();
    let grant = Grant::for_route(model.expected.return_path.as_ref().unwrap().id.clone());
    (model, frame, grant)
}

fn exercise(device: Device) {
    let (mut model, input, grant) = fixture();
    let runner = Runner::new(device);
    let graph = Data::load("review.ttl", include_bytes!("../../../examples/review.ttl")).unwrap();
    let view = View::new(
        graph.into(),
        Regime::Subclass,
        GraphName::DefaultGraph,
        Default::default(),
    )
    .unwrap();
    let src = ":: = <https://example.org/review/>. x=pattern(?r,?t){?w {author ?r; topic ?t}.}.";
    let program = Program::link(Source::new("test.ebo", src), |_, _| panic!()).unwrap();
    let Value::Pattern(plan) = Engine::new(&program, &mut |_, _| panic!())
        .select("x")
        .unwrap()
    else {
        panic!()
    };
    let result = runner
        .graph(
            &model,
            &view,
            &plan,
            &model.expected.snapshot,
            Pass::Backward {
                grant: &grant,
                cotangents: &[1., 2., 3., 4.],
            },
        )
        .unwrap();
    assert_eq!(result.input, input);
    assert_eq!(result.scores.values(), [5., 3., 3., 3.]);
    let grad = result.backward.unwrap();
    assert_eq!(grad.parameters.values(), [10., 11., 10.]);
    assert_eq!(grad.features.values(), [1., 2., 2., 4., 3., 6., 4., 8.]);
    assert!(
        runner
            .graph(&model, &view, &plan, "urn:stale", Pass::Forward)
            .is_err()
    );
    let step = runner
        .graph(
            &model,
            &view,
            &plan,
            &model.expected.snapshot,
            Pass::Train {
                grant: &grant,
                targets: &[2., 1., 1., 1.],
                rate: 0.03125,
            },
        )
        .unwrap()
        .training
        .unwrap();
    assert_eq!(step.gradients.parameters.values(), [9., 12., 9.]);
    assert_eq!(step.before, 10.5);
    assert!(step.after < step.before);
    assert_ne!(model.expected.revision, step.model.expected.revision);
    model.activation = Activation::Tanh;
    model.expected.mask[1] = false;
    model.choice_scope = ChoiceScope::PerRow;
    model.multipliers = vec![1.5, 5., 0., -0.5];
    model.weights = vec![0.125, 0.5];
    let features = Frame::new(model.expected.clone(), input.values().to_vec()).unwrap();
    let res = runner
        .run(
            &model,
            &features,
            Pass::Train {
                grant: &grant,
                targets: &[1., 100., 0., 0.],
                rate: 0.0625,
            },
        )
        .unwrap();
    assert_eq!(res.scores.values()[1], 0.);
    let train = res.training.unwrap();
    assert_eq!(&train.gradients.features.values()[2..6], &[0., 0., 0., 0.]);
    assert_eq!(runner.receipts().len(), 3);
    if device == Device::Metal {
        for report in runner.receipts() {
            eprintln!("hardware {report}");
            assert_eq!(report["actual"], "metal");
        }
    }
}

#[test]
fn cpu_contract() {
    exercise(Device::Cpu);
}

#[test]
#[ignore = "requires a live Metal device, refuses CPU fallback"]
fn physical_device() {
    exercise(Device::Metal);
}

#[test]
fn unsupported_precision_requires_a_legal_fallback_and_authority_is_checked_first() {
    let (mut model, input, _) = fixture();
    model.precision = Precision::Float64;
    let strict = Runner::new(Device::Metal);
    let wrong = Grant::for_route("urn:other");
    let error = strict
        .run(
            &model,
            &input,
            Pass::Backward {
                grant: &wrong,
                cotangents: &[1.; 4],
            },
        )
        .unwrap_err();
    assert_eq!(error.code, "N004");
    assert!(strict.run(&model, &input, Pass::Forward).is_err());
    assert!(strict.receipts().is_empty());
    let automatic = Runner::new(Device::Auto);
    let output = automatic.run(&model, &input, Pass::Forward).unwrap();
    assert_eq!(output.scores.values(), [5., 3., 3., 3.]);
    assert_eq!(automatic.receipts()[0]["actual"], "cpu");
    assert!(
        automatic.receipts()[0]["fallback"]
            .as_str()
            .unwrap()
            .contains("Float32")
    );
}

fn boundaries(device: Device) {
    use ebo_runtime::neural::Dtype;
    let (template, _, grant) = fixture();
    let runner = Runner::new(device);
    for (m, n) in [(1, 1), (7, 33), (33, 7), (65, 64), (64, 65), (129, 17)] {
        let keys = |len, kind| (0..len).map(|i| format!("urn:test:{kind}:{i}")).collect();
        let mut model = template.clone();
        let h = &mut model.expected;
        h.dimensions = [m, n];
        h.axes = [keys(m, "row"), keys(n, "col")];
        h.dtype = Dtype::Float32;
        h.mask = (0..m).map(|i| m != 7 && i % 4 != 2).collect();
        model.choice_scope = ChoiceScope::PerRow;
        model.multipliers = (0..m).map(|i| ((i % 5) as f64 - 2.) / 2.).collect();
        model.weights = (0..n).map(|i| ((i % 9) as f64 - 4.) / 32.).collect();
        model.bias = -0.25;
        let input = Frame::new(
            h.clone(),
            (0..m * n).map(|i| ((i % 13) as f64 - 6.) / 8.).collect(),
        )
        .unwrap();
        let targets = (0..m)
            .map(|i| ((i % 7) as f64 - 3.) / 4.)
            .collect::<Vec<_>>();
        let step = runner
            .run(
                &model,
                &input,
                Pass::Train {
                    grant: &grant,
                    targets: &targets,
                    rate: 1. / 256.,
                },
            )
            .unwrap()
            .training
            .unwrap();
        assert_eq!(step.gradients.features.values().len(), m * n);
        assert_eq!(step.gradients.parameters.values().len(), n + 1);
        if m == 7 {
            assert_eq!(step.before, 0.);
            assert_eq!(step.after, 0.);
            assert_eq!(step.model.weights, model.weights);
        }
        let next = Frame::new(step.model.expected.clone(), input.values().to_owned()).unwrap();
        let carried = runner.run(&step.model, &next, Pass::Forward).unwrap();
        assert_eq!(step.scores, carried.scores);
        assert!(runner.run(&step.model, &input, Pass::Forward).is_err());
        for report in runner.take_receipts() {
            assert_eq!(report["actual"], serde_json::to_value(device).unwrap());
            assert_eq!(report["maxAbsError"], 0.);
        }
        assert!(runner.receipts().is_empty());
    }
}

#[test]
fn rows_columns_masking_and_updated_model_handoff() {
    boundaries(Device::Cpu);
}

#[test]
#[ignore = "requires a live Metal device, refuses CPU fallback"]
fn device_workgroups_and_updated_model_handoff() {
    boundaries(Device::Metal);
}

#[test]
fn invalid_training_requests_never_reach_a_device() {
    let (model, input, grant) = fixture();
    let runner = Runner::new(Device::Metal);
    for (rate, targets) in [
        (0., vec![1.; 4]),
        (-0.5, vec![1.; 4]),
        (f64::NAN, vec![1.; 4]),
        (f64::MIN_POSITIVE, vec![1.; 4]),
        (1., vec![f64::INFINITY; 4]),
        (1., vec![]),
        (1., vec![1.; 5]),
    ] {
        assert!(
            runner
                .run(
                    &model,
                    &input,
                    Pass::Train {
                        grant: &grant,
                        targets: &targets,
                        rate
                    }
                )
                .is_err()
        );
        assert!(runner.receipts().is_empty());
        runner.check().unwrap();
    }
}

#[cfg(not(feature = "metal"))]
#[test]
fn omitted_metal_is_refused_explicitly_and_auto_records_cpu() {
    let (model, input, _) = fixture();
    let strict = Runner::new(Device::Metal);
    let error = strict.run(&model, &input, Pass::Forward).unwrap_err();
    assert!(error.message.contains("not enabled in this build"));
    assert!(strict.receipts().is_empty());

    let automatic = Runner::new(Device::Auto);
    let output = automatic.run(&model, &input, Pass::Forward).unwrap();
    assert_eq!(output.scores.values(), [5., 3., 3., 3.]);
    let receipts = automatic.receipts();
    assert_eq!(receipts[0]["actual"], "cpu");
    assert!(
        receipts[0]["fallback"]
            .as_str()
            .unwrap()
            .contains("not enabled in this build")
    );
}
