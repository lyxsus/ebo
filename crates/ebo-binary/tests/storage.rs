use ebo_binary::{Archive, Bytes, DType, Scalar, Tensor, digest};
use std::collections::BTreeMap;

fn ty(s: &str) -> DType {
    s.parse().unwrap()
}

#[test]
fn all_integer_widths_and_cross_byte_offsets_match_an_independent_bit_writer() {
    for width in 1..=64 {
        for signed in [false, true] {
            let dtype = ty(&format!("{}Int{width}", if signed { "" } else { "U" }));
            let min = if signed { -(1i128 << (width - 1)) } else { 0 };
            let span = 1i128 << width;
            let max = min + span - 1;
            assert!(dtype.encode(Scalar::Int(min - 1)).is_err());
            assert!(dtype.encode(Scalar::Int(max + 1)).is_err());
            let values: Vec<_> = (0..77)
                .map(|i| {
                    Scalar::Int(match i % 5 {
                        0 => min,
                        1 => max,
                        2 => 0,
                        _ => min + (i as i128 * 7919) % span,
                    })
                })
                .collect();
            let tensor = Tensor::from_values(dtype, vec![7, 11], &values).unwrap();
            let mut bytes = vec![0; (77usize * width).div_ceil(8)];
            for (i, &v) in values.iter().enumerate() {
                let Scalar::Int(n) = v else { panic!() };
                for j in 0..width {
                    let k = i * width + j;
                    bytes[k / 8] |= (((n >> j) & 1) as u8) << (k % 8);
                }
                assert_eq!(tensor.get(i).unwrap(), v);
            }
            assert_eq!(bytes, tensor.bytes().as_slice());
            for i in 0..7 {
                let row = tensor.prefix(&[i]).unwrap();
                assert_eq!(
                    row,
                    Tensor::from_values(dtype, vec![11], &values[i * 11..(i + 1) * 11]).unwrap()
                );
                assert_eq!(row, Tensor::new(dtype, vec![11], row.bytes()).unwrap());
            }
            assert_eq!(
                tensor,
                Tensor::concat(&[
                    &tensor.slice(0, 0..3).unwrap(),
                    &tensor.slice(0, 3..7).unwrap()
                ])
                .unwrap()
            );
        }
    }
}

#[test]
fn arbitrary_rank_empty_and_scalar_shapes() {
    let shape = vec![1; 256];
    let t = Tensor::new(ty("UInt8"), shape, vec![5].into()).unwrap();
    let s = t.prefix(&[0; 256]).unwrap();
    assert_eq!(s.shape().len(), 0);
    assert_eq!(s.get(0).unwrap(), Scalar::Int(5));
    assert!(s.prefix(&[0]).is_err());
    assert!(s.reshape(vec![2]).is_err());
    let empty = Tensor::new(ty("Int64"), vec![3, 0, 5], vec![].into()).unwrap();
    assert!(empty.prefix(&[3]).is_err());
    assert!(empty.prefix(&[0, 0]).is_err());
    assert_eq!(empty.gather(2, &[3, 0]).unwrap().shape(), [3, 0, 2]);
    assert!(Tensor::new(ty("UInt3"), vec![1], vec![0x80].into()).is_err());
    assert!(Tensor::new(ty("Bool"), vec![1], vec![2].into()).is_err());
    assert!(Tensor::new(ty("UInt64"), vec![0, usize::MAX, 2], vec![].into()).is_err());
    for s in ["UInt0", "Int65", "UInt01", "Float8", "UInt+2"] {
        assert!(s.parse::<DType>().is_err())
    }
}

#[test]
fn whole_byte_and_packed_values_are_picked_alike() {
    for name in ["UInt7", "UInt8", "Int16", "Int32", "UInt64"] {
        // Start inside a larger tensor.
        let values: Vec<_> = (0..48).map(Scalar::Int).collect();
        let all = Tensor::from_values(ty(name), vec![2, 2, 3, 4], &values).unwrap();
        let t = all.prefix(&[1]).unwrap();
        for axis in 0..3 {
            let (n, stride) = (t.shape()[axis], [12, 4, 1][axis]);
            for picked in [vec![1, 0, 1], vec![0, 1], vec![1], vec![n - 1, 0, 1, n - 1]] {
                let g = t.gather(axis, &picked).unwrap();
                for i in 0..g.len() {
                    let (block, inner) = (i / stride, i % stride);
                    let (outer, k) = (block / picked.len(), block % picked.len());
                    let from = (outer * n + picked[k]) * stride + inner;
                    assert_eq!(g.get(i).unwrap(), t.get(from).unwrap(), "{name} {axis}");
                }
            }
            let end = t.gather(axis, &(1..n).collect::<Vec<_>>()).unwrap();
            assert_eq!(t.slice(axis, 1..n).unwrap(), end);
        }
    }
}

#[test]
fn interior_slices_gather_repetitions_and_nonfinite_patterns() {
    let t = Tensor::from_values(
        ty("UInt5"),
        vec![2, 3, 4],
        &(0..24).map(Scalar::Int).collect::<Vec<_>>(),
    )
    .unwrap();
    let g = t.gather(1, &[2, 0, 2]).unwrap();
    assert_eq!(g.shape(), [2, 3, 4]);
    for i in 0..24 {
        assert_eq!(
            g.get(i).unwrap(),
            t.get(i / 12 * 12 + [2, 0, 2][i / 4 % 3] * 4 + i % 4)
                .unwrap()
        )
    }
    assert_eq!(t.slice(2, 1..3).unwrap(), t.gather(2, &[1, 2]).unwrap());
    assert!(t.gather(0, &[0, 1, 2]).is_err());
    assert_eq!(t.gather(2, &[]).unwrap().shape(), [2, 3, 0]);
    for dtype in ["Float16", "BFloat16", "Float32", "Float64"].map(ty) {
        let width = dtype.bits() / 8;
        let mut bytes = vec![255; 2 * width];
        bytes[..width].fill(0);
        bytes[width - 1] = 128;
        let t = Tensor::new(dtype, vec![2], bytes.clone().into()).unwrap();
        assert!(matches!(t.get(0),Ok(Scalar::Float(x)) if x.to_bits()==(-0.0f64).to_bits()));
        assert!(matches!(t.get(1),Ok(Scalar::Float(x)) if x.is_nan()));
        assert_eq!(t.gather(0, &[0, 1]).unwrap().bytes().as_slice(), bytes);
        assert!(Tensor::from_values(dtype, vec![1], &[Scalar::Float(f64::INFINITY)]).is_err());
    }
}

#[test]
fn packed_and_standard_archives_are_lossless() {
    let mut tensors = BTreeMap::new();
    for s in [
        "Bit", "Bool", "UInt3", "Int7", "Int64", "UInt64", "Float16", "BFloat16", "Float32",
        "Float64",
    ] {
        let dtype = ty(s);
        let v = if dtype.float() {
            Scalar::Float(-0.25)
        } else if dtype.integer() {
            Scalar::Int(1)
        } else {
            Scalar::Bool(true)
        };
        tensors.insert(
            s.into(),
            Tensor::from_values(dtype, vec![3], &[v; 3]).unwrap(),
        );
    }
    let raw =
        Archive::encode(&tensors, BTreeMap::from([("author".into(), "test".into())])).unwrap();
    let archive = Archive::decode(raw.clone()).unwrap();
    assert_eq!(archive.raw(), &raw);
    assert_eq!(archive.tensors(), &tensors);
    assert_eq!(archive.metadata()["author"], "test");
    assert_eq!(Bytes::from_base64(&raw.base64()).unwrap(), raw);
    assert_eq!(Bytes::from_hex(&raw.hex()).unwrap(), raw);
    assert!(Bytes::from_hex("+f").is_err());
    assert!(Bytes::from_base64("aB==").is_err());
}

#[test]
fn invalid_archive_headers_and_payloads_are_rejected() {
    for header in [
        r#"{}"#,
        r#"{"a":{"dtype":"U8","shape":[1],"data_offsets":[0,1]},"a":{"dtype":"U8","shape":[1],"data_offsets":[1,2]}}"#,
        r#"{"a":{"dtype":"U8","dtype":"I8","shape":[2],"data_offsets":[0,2]}}"#,
        r#"{"a":{"dtype":"U8","shape":[1],"data_offsets":[1,2]}}"#,
        r#"{"a":{"dtype":"U8","shape":[1],"data_offsets":[0,1]},"b":{"dtype":"U8","shape":[2],"data_offsets":[0,2]}}"#,
        r#"{"a":{"dtype":"U8","shape":[18446744073709551615,2],"data_offsets":[0,2]}}"#,
        r#"{"a":{"dtype":"U8","shape":[3],"data_offsets":[0,3]}}"#,
        r#"{"a":{"dtype":"U8","shape":[3],"data_offsets":[0,2]}}"#,
        r#"{"a":{"dtype":"U3","shape":[2],"data_offsets":[0,2]}}"#,
        r#"{"a":{"dtype":"U8","shape":[2],"data_offsets":[0,2]},"__metadata__":{"ebo.packed.v1":"{\"x\":{\"dtype\":\"UInt3\",\"shape\":[5]}}"}}"#,
    ] {
        let mut bytes = (header.len() as u64).to_le_bytes().to_vec();
        bytes.extend_from_slice(header.as_bytes());
        bytes.extend([0, 0]);
        assert!(Archive::decode(bytes.into()).is_err(), "{header}");
    }
    for n in 0..=8 {
        assert!(Archive::decode(vec![255; n].into()).is_err())
    }
}

#[test]
fn mapped_views_keep_their_own_snapshot() {
    let path = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(&path, [1, 2, 3, 4]).unwrap();
    let bytes = Bytes::snapshot(path.path()).unwrap();
    let view = bytes.slice(1..4).unwrap();
    assert_eq!(bytes.sha256(), digest(&[1, 2, 3, 4]));
    drop(bytes);
    std::fs::write(&path, []).unwrap();
    assert!(view.mapped());
    assert_eq!(view.as_slice(), [2, 3, 4]);
    assert_eq!(view.sha256(), digest(&[2, 3, 4]));
}
