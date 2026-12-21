use rdfx_data::Dataset;
use rdfx_runtime::{neural::*, tensor::Precision};
use std::io::Cursor;

const SOURCE: &str = include_str!("../../../examples/neural/frame.rdfx");
const MODEL: &str = include_str!("../../../examples/neural/scorer.json");
fn model() -> Model {
    serde_json::from_str(MODEL).unwrap()
}
fn frame() -> Frame {
    Frame::from_dataset(&Dataset::parse(SOURCE).unwrap()).unwrap()
}
fn grant() -> Grant {
    Grant::for_route("https://example.org/review/backward7")
}
fn grads(model: &Model, scores: &Frame) -> Frame {
    Frame::new(
        model.cotangent_header(scores).unwrap(),
        vec![1., 2., 3., 4.],
    )
    .unwrap()
}

#[test]
fn inert_rdf_frame_is_a_closed_typed_dataset() {
    let input = frame();
    input.header().require(&model().expected).unwrap();
    assert_eq!(input.values(), [1., 2., 1., 1., 1., 1., 1., 1.]);
    for text in [
        SOURCE.replace("nn::version 1", "nn::version 2"),
        SOURCE.replace("nn::snapshot s7", "nn::snapshot s7,s8"),
        SOURCE.replace("nn::dimensions [4, 2]", "nn::dimensions [4, 3]"),
        SOURCE.replace("[bo, cy, di, eli]", "[bo, cy, di, di]"),
        SOURCE.replace("nn::forwardFrame frame7", "nn::forwardFrame frame9"),
        SOURCE.replace("nn::dtype nn::Int32", "nn::dtype nn::Bytes"),
        SOURCE.replace("[1, 2]", "[1, 2.1]"),
        SOURCE.replace("true, true, true, true", "true, true, true"),
        format!("{SOURCE}\ngraph hidden {{}}."),
        format!("{SOURCE}\nbo a b."),
    ] {
        let data = Dataset::parse(&text).unwrap();
        assert!(Frame::from_dataset(&data).is_err(), "{text}");
    }
    let no_route = SOURCE
        .replace(";\n    nn::returnPath backward7", "")
        .lines()
        .filter(|s| !s.starts_with("backward7:"))
        .collect::<Vec<_>>()
        .join("\n");
    let f = Frame::from_dataset(&Dataset::parse(&no_route).unwrap()).unwrap();
    let mut m = model();
    m.expected = f.header().clone();
    assert!(m.forward(&f, Execution::Full).is_ok());
    assert!(m.authorize(&grant()).is_err());
}

#[test]
fn streamed_and_split_buffers_round_trip_and_detect_bad_bytes() {
    for dtype in [Dtype::Int32, Dtype::Float32, Dtype::Float64] {
        let mut h = model().expected;
        h.dtype = dtype;
        let mut values = frame().values().to_vec();
        if dtype != Dtype::Int32 {
            values[3] = -0.0;
            values[6] = 1.0 / 3.0;
        }
        let input = Frame::new(h.clone(), values).unwrap();
        let packet = input.encode().unwrap();
        assert_eq!(packet.traffic().payload_bytes, 8 * dtype.width());
        let split =
            Packet::from_parts(packet.metadata().to_vec(), packet.payload().to_vec()).unwrap();
        assert_eq!(split.decode(Some(&h)).unwrap(), input);
        let mut bytes = vec![];
        packet.write(&mut bytes).unwrap();
        assert_eq!(bytes.len(), packet.traffic().total());
        let mut one = Cursor::new([bytes.clone(), bytes.clone()].concat());
        for _ in 0..2 {
            let restored = Packet::read(&mut one, Some(&h)).unwrap();
            assert_eq!(restored.id(), packet.id());
            assert_eq!(
                restored
                    .decode(Some(&h))
                    .unwrap()
                    .encode()
                    .unwrap()
                    .payload(),
                packet.payload()
            );
        }
        for at in [0, 8, 12, 16, bytes.len() - 33, bytes.len() - 1] {
            let mut broken = bytes.clone();
            broken[at] ^= 0x40;
            assert!(Packet::read(&broken[..], None).is_err());
            assert!(Packet::read(&bytes[..at], None).is_err());
        }
        let mut wrong = h.clone();
        wrong.snapshot.push('x');
        let mut rx = Cursor::new(&bytes);
        assert_eq!(
            Packet::read(&mut rx, Some(&wrong)).unwrap_err().code,
            "N002"
        );
        assert_eq!(rx.position() as usize, 16 + packet.metadata().len());
        let mut invalid = bytes.clone();
        invalid[12..16].copy_from_slice(&u32::MAX.to_le_bytes());
        let mut rx = Cursor::new(invalid);
        assert!(Packet::read(&mut rx, None).is_err());
        assert_eq!(rx.position(), 16);
        assert!(Packet::from_parts(packet.metadata().to_vec(), vec![]).is_err());
        assert!(Frame::new(h.clone(), vec![f64::NAN; 8]).is_err());
        if dtype != Dtype::Int32 {
            let mut bad = packet.payload().to_vec();
            match dtype {
                Dtype::Float32 => bad[..4].copy_from_slice(&f32::INFINITY.to_le_bytes()),
                _ => bad[..8].copy_from_slice(&f64::NAN.to_le_bytes()),
            }
            assert!(
                Packet::from_parts(packet.metadata().to_vec(), bad)
                    .unwrap()
                    .decode(None)
                    .is_err()
            );
        }
    }
}

#[test]
fn model_is_an_independent_contract_checked_before_computation() {
    let input = frame();
    for field in 0..11 {
        let mut m = model();
        let h = &mut m.expected;
        match field {
            0 => h.snapshot.push('x'),
            1 => h.revision.push('x'),
            2 => h.model.push('x'),
            3 => h.axes[0].swap(0, 1),
            4 => h.axes[1][0].push('x'),
            5 => h.query.push('x'),
            6 => h.mask[1] = false,
            7 => h.draw.push('x'),
            8 => h.dtype = Dtype::Float32,
            9 => h.return_path = None,
            _ => {
                h.space.push('x');
                h.return_path.as_mut().unwrap().space.push('x');
            }
        }
        assert_eq!(
            m.forward(&input, Execution::Reuse).unwrap_err().code,
            "N002"
        );
    }
    let mut m = model();
    m.weights.pop();
    assert!(m.forward(&input, Execution::Full).is_err());
}

#[test]
fn shared_rows_pool_gradients_without_merging_recipients() {
    let m = model();
    let input = frame();
    let full = m.forward(&input, Execution::Full).unwrap();
    let reused = m.forward(&input, Execution::Reuse).unwrap();
    assert_eq!(reused.route(), [Some(0), Some(1), Some(1), Some(1)]);
    assert_eq!((full.evaluated(), reused.evaluated()), (4, 2));
    assert_eq!(reused.scores().values(), [5., 3., 3., 3.]);
    assert_eq!(full.scores(), reused.scores());
    let dy = grads(&m, full.scores());
    let a = full.backward(&dy, &grant()).unwrap();
    let b = reused.backward(&dy, &grant()).unwrap();
    assert_eq!(a.features, b.features);
    assert_eq!(a.parameters, b.parameters);
    assert_eq!(b.pooled, [1., 9.]);
    assert_eq!(b.features.values(), [1., 2., 2., 4., 3., 6., 4., 8.]);
    assert_eq!(b.parameters.values(), [10., 11., 10.]);
}

#[test]
fn cotangents_are_bound_to_actual_inputs_choices_and_weights() {
    let m = model();
    let x = frame();
    let f = m.forward(&x, Execution::Full).unwrap();
    let dy = grads(&m, f.scores());
    assert_eq!(
        f.backward(&dy, &Grant::for_route("urn:other"))
            .unwrap_err()
            .code,
        "N004"
    );
    for change in 0..3 {
        let mut changed = model();
        let mut values = x.values().to_vec();
        match change {
            0 => values[2] += 1.,
            1 => changed.weights[0] += 1.,
            _ => changed.multipliers[0] = 0.,
        }
        let input = Frame::new(x.header().clone(), values).unwrap();
        let tape = changed.forward(&input, Execution::Reuse).unwrap();
        assert_eq!(tape.backward(&dy, &grant()).unwrap_err().code, "N002");
    }
}

#[test]
fn independent_draws_and_masks_disable_unsafe_reuse() {
    let mut m = model();
    m.expected.mask[0] = false;
    m.choice_scope = ChoiceScope::PerRow;
    m.multipliers = vec![2., 0., 2., 2.];
    let input = Frame::new(m.expected.clone(), frame().values().to_vec()).unwrap();
    let tape = m.forward(&input, Execution::Reuse).unwrap();
    assert_eq!(tape.route(), [None, Some(0), Some(1), Some(2)]);
    assert_eq!(tape.scores().values(), [0., 0., 6., 6.]);
    let dy = grads(&m, tape.scores());
    let back = tape.backward(&dy, &grant()).unwrap();
    assert_eq!(back.features.values(), [0., 0., 0., 0., 6., 12., 8., 16.]);
    assert_eq!(back.parameters.values(), [14., 14., 14.]);
}

#[test]
fn shared_random_gate_and_tanh_match_finite_differences() {
    let mut m = model();
    m.precision = Precision::Float64;
    m.activation = Activation::Tanh;
    m.weights = vec![0.25, -0.125];
    m.bias = 0.1;
    m.multipliers = vec![1.25];
    let input = frame();
    let tape = m.forward(&input, Execution::Reuse).unwrap();
    let dy = grads(&m, tape.scores());
    let back = tape.backward(&dy, &grant()).unwrap();
    let loss = |model: &Model| {
        model
            .forward(&input, Execution::Full)
            .unwrap()
            .scores()
            .values()
            .iter()
            .zip(dy.values())
            .map(|(v, g)| v * g)
            .sum::<f64>()
    };
    for i in 0..3 {
        let probe = |step: f64| {
            let mut perturbed = m.clone();
            if i == 2 {
                perturbed.bias += step;
            } else {
                perturbed.weights[i] += step;
            }
            loss(&perturbed)
        };
        let dx = (probe(1e-5) - probe(-1e-5)) / 2e-5;
        assert!((dx - back.parameters.values()[i]).abs() < 1e-7);
    }
}

#[test]
fn compact_rows_are_bit_exact_and_never_expand_a_message() {
    let mut m = model();
    m.expected.dtype = Dtype::Float32;
    m.choice_scope = ChoiceScope::PerRow;
    m.multipliers = vec![0., 1., 2., 3.];
    let input = Frame::new(m.expected.clone(), vec![0., 1., -0., 1., 0., 1., -0., 1.]).unwrap();
    let dense = input.encode().unwrap();
    let small = input.encode_with(Encoding::RowDictionary).unwrap();
    assert_eq!(small.encoding(), Encoding::RowDictionary);
    assert_eq!(small.payload().len(), 28);
    let mut bytes = vec![];
    small.write(&mut bytes).unwrap();
    let p = Packet::read(&bytes[..], Some(&m.expected)).unwrap();
    let decoded = p.decode(Some(&m.expected)).unwrap();
    assert_eq!(decoded.encode().unwrap().payload(), dense.payload());
    let output = m.forward(&decoded, Execution::Reuse).unwrap();
    assert_eq!(output.scores().values(), [0., 2., 4., 6.]);
    assert_eq!(output.evaluated(), 4);
    let distinct = Frame::new(m.expected.clone(), vec![0., 1., 0., 2., 0., 3., 0., 4.]).unwrap();
    assert_eq!(
        distinct
            .encode_with(Encoding::RowDictionary)
            .unwrap()
            .encoding(),
        Encoding::Plain
    );
    for problem in 0..6 {
        let mut d = small.payload().to_vec();
        match problem {
            0 => d[0] = 0,
            1 => d[4] = 1,
            2 => d[4] = 3,
            3 => d.copy_within(12..20, 20),
            4 => d[4..12].fill(0),
            _ => {
                d.pop();
            }
        }
        let value = Packet::from_buffers(Encoding::RowDictionary, small.metadata().to_vec(), d)
            .and_then(|p| p.decode(Some(&m.expected)));
        assert!(
            value.is_err(),
            "accepted malformed dictionary case {problem}"
        );
    }
}

#[test]
fn cancellation_outside_tolerance_withholds_both_gradient_packets() {
    // In f32 the full bias sum loses the 1, while pooling equal rows
    // cancels the two large contributions first. The primal is unaffected.
    let m = model();
    let input = Frame::new(m.expected.clone(), vec![1., 0., 0., 1., 1., 0., 0., 1.]).unwrap();
    let full = m.forward(&input, Execution::Full).unwrap();
    let reused = m.forward(&input, Execution::Reuse).unwrap();
    assert_eq!(full.scores(), reused.scores());
    let incoming = Frame::new(
        m.cotangent_header(full.scores()).unwrap(),
        vec![16_777_216., 1., -16_777_216., 0.],
    )
    .unwrap();
    let scores = full.scores().clone();
    let a = full.backward(&incoming, &grant()).unwrap();
    let b = reused.backward(&incoming, &grant()).unwrap();
    assert_eq!(a.features, b.features);
    assert_eq!(a.parameters.values(), [0., 1., 0.]);
    assert_eq!(b.parameters.values(), [0., 1., 1.]);

    for encoding in [Encoding::Plain, Encoding::RowDictionary] {
        let mut request = vec![];
        input
            .encode_with(encoding)
            .unwrap()
            .write(&mut request)
            .unwrap();
        incoming
            .encode_with(encoding)
            .unwrap()
            .write(&mut request)
            .unwrap();
        let mut reply = vec![];
        let failure = serve(&m, Some(&grant()), encoding, &request[..], &mut reply).unwrap_err();
        assert_eq!(failure.code, "N003");
        let mut reader = &reply[..];
        let response = Packet::read(&mut reader, Some(scores.header())).unwrap();
        assert_eq!(response.decode(Some(scores.header())).unwrap(), scores);
        assert!(
            reader.is_empty(),
            "sent a gradient despite a failed comparison"
        );
    }
}
