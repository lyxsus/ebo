use ebo_runtime::program::fast_rp::embed;

#[test]
fn original_ids_follow_rows_and_zero_hops_still_propagate() {
    // 0 -> 1 -> 2 (sink). Row 0 at hop two equals row 2's normalized seed.
    let run = |offsets: &[u64], targets: &[u32], ids: &[u64], hops: &[f32], own| {
        embed(
            offsets, targets, None, ids, 17, 64, hops, own, 0., 4096, 4096,
        )
        .unwrap()
    };
    let initial = run(&[0, 1, 2, 2], &[1, 2], &[700, 20, 35], &[0.], 1.);
    let result = run(&[0, 1, 2, 2], &[1, 2], &[700, 20, 35], &[0., 1.], 0.);
    assert_eq!(&result[..64], &initial[128..]);
    assert!(result[..64].iter().any(|&x| x != 0.));
    assert_eq!(&result[64..], &[0.; 128]);
    let reversed = run(&[0, 0, 1, 2], &[0, 1], &[35, 20, 700], &[0., 1.], 0.);
    assert_eq!(&reversed[128..], &result[..64]);
}

#[test]
fn validates_before_dense_allocation() {
    let run = |offsets: &[u64],
               targets: &[u32],
               weights: Option<&[f64]>,
               ids: &[u64],
               width,
               bytes,
               work| {
        embed(
            offsets,
            targets,
            weights,
            ids,
            7,
            width,
            &[1.],
            0.,
            0.,
            bytes,
            work,
        )
    };
    let ids = &[9, 12];
    let offsets = &[0, 1, 1];
    // 2*32*3 floats, 7 validation + 64 initial + 97 propagation units.
    assert!(run(offsets, &[1], None, ids, 32, 768, 168).is_ok());
    assert!(run(offsets, &[1], None, ids, 32, 767, 168).is_err());
    assert!(run(offsets, &[1], None, ids, 32, 768, 167).is_err());
    assert!(run(offsets, &[1], None, ids, usize::MAX, usize::MAX, usize::MAX).is_err());
    assert!(run(offsets, &[1], None, ids, 0, 768, 168).is_err());
    assert!(run(&[0, 2, 1], &[1], None, ids, 32, 768, 168).is_err());
    assert!(run(offsets, &[2], None, ids, 32, 768, 168).is_err());
    assert!(run(offsets, &[1], None, &[9, 9], 32, 768, 168).is_err());
    for w in [&[][..], &[f64::NAN], &[f64::MAX], &[1e30]] {
        assert!(run(offsets, &[1], Some(w), ids, 32, 768, 168).is_err());
    }
}

#[test]
fn rejects_missing_or_nonfinite_parameters() {
    for (hops, own, strength) in [
        (&[][..], 0., 0.),
        (&[f32::NAN], 0., 0.),
        (&[1.], f32::INFINITY, 0.),
        (&[1.], 0., f32::NAN),
    ] {
        assert!(embed(
            &[0, 0],
            &[],
            None,
            &[0],
            0,
            32,
            hops,
            own,
            strength,
            4096,
            4096
        )
        .is_err());
    }
}
