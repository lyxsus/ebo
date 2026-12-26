use ebo_numeric::{Matrix, product};

#[test]
fn products_preserve_float64_and_compact_storage() {
    let mut z = [0.0f64; 4];
    product(
        &[1., 2., 3., 4.],
        Matrix {
            cells: &[5., 6., 7., 8.],
            k: 2,
            transposed: false,
        },
        &mut z,
    );
    assert_eq!(z, [19., 22., 43., 50.]);

    let compact = [5.0f32, 6., 7., 8.].map(f32::to_le_bytes);
    let mut z = [0.0f32; 4];
    product(
        &[1., 2., 3., 4.],
        Matrix {
            cells: &compact,
            k: 2,
            transposed: false,
        },
        &mut z,
    );
    assert_eq!(z, [19., 22., 43., 50.]);

    let mut transposed = [0.0f32; 4];
    product(
        &[1., 2., 3., 4.],
        Matrix {
            cells: &compact,
            k: 2,
            transposed: true,
        },
        &mut transposed,
    );
    assert_eq!(transposed, [17., 23., 39., 53.]);
}

#[test]
#[should_panic(expected = "incompatible dense product dimensions")]
fn malformed_output_refuses_before_native_dispatch() {
    product(
        &[1.0f64, 2.],
        Matrix {
            cells: &[3., 4., 5., 6.],
            k: 2,
            transposed: false,
        },
        &mut [0.],
    );
}

#[test]
#[should_panic(expected = "nonempty contraction requires a positive width")]
fn zero_width_of_nonempty_buffers_refuses() {
    product(
        &[1.0f32],
        Matrix {
            cells: &[1.0f32],
            k: 0,
            transposed: false,
        },
        &mut [0.],
    );
}
