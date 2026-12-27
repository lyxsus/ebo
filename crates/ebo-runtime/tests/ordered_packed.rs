use ebo_binary::{BlockCodec, BlockPolicy, Bytes, Tensor};
use ebo_modules::{Program, Source};
use ebo_runtime::program::{Packed, Value, compress_packed, offline_call, pack_column};

fn packed_cells(codes: Vec<u8>) -> Value {
    let count = codes.len();
    let Value::Record(mut fields) = pack_column(&[]).unwrap() else {
        panic!()
    };
    let values = Tensor::new(
        "UInt8".parse().unwrap(),
        vec![0],
        Bytes::from(Vec::<u8>::new()),
    )
    .unwrap();
    let cells = Tensor::new("UInt8".parse().unwrap(), vec![count], Bytes::from(codes)).unwrap();
    fields.insert("count".into(), Value::Integer(count as i64));
    fields.insert("base".into(), Value::Integer(0));
    fields.insert("split".into(), Value::Integer(-1));
    fields.insert("values".into(), Value::Dense(Box::new(values)));
    fields.remove("starts");
    fields.insert("cells".into(), Value::Dense(Box::new(cells)));
    Value::Record(fields)
}

fn full_width_all(cells: &[i64]) -> Value {
    let Value::Record(mut fields) = pack_column(&[]).unwrap() else {
        panic!()
    };
    let codes: Vec<u64> = cells
        .iter()
        .map(|value| value.wrapping_sub(i64::MIN) as u64)
        .collect();
    let bytes: Vec<u8> = codes.iter().flat_map(|code| code.to_le_bytes()).collect();
    let codes = Tensor::new(
        "Int64".parse().unwrap(),
        vec![cells.len()],
        Bytes::from(bytes),
    )
    .unwrap();
    let values = Tensor::new(
        "UInt8".parse().unwrap(),
        vec![0],
        Bytes::from(Vec::<u8>::new()),
    )
    .unwrap();
    fields.insert("count".into(), Value::Integer(cells.len() as i64));
    fields.insert("base".into(), Value::Integer(i64::MIN));
    fields.insert("split".into(), Value::Integer(-1));
    fields.insert("values".into(), Value::Dense(Box::new(values)));
    fields.remove("starts");
    fields.insert("cells".into(), Value::Dense(Box::new(codes)));
    Value::Record(fields)
}

fn columns_program() -> Program {
    Program::link(
        Source::new(
            "ordered-packed-test.ebo",
            "...std::columns.\nread(column) = columnValues(column).",
        ),
        |_, _| Err("unexpected import".into()),
    )
    .unwrap()
}

fn read_i64(value: Value) -> Vec<i64> {
    let Value::Dense(tensor) = value else {
        panic!("expected a dense vector")
    };
    tensor
        .bytes()
        .as_slice()
        .chunks_exact(8)
        .map(|bytes| i64::from_le_bytes(bytes.try_into().unwrap()))
        .collect()
}

#[test]
fn bounded_batches_match_adjacent_key_oracle_across_shapes() {
    let cases = [
        vec![],
        vec![4],
        vec![i64::MIN, i64::MIN, 0, i64::MAX, i64::MAX],
        vec![-9; 8193],
        (0..8193).collect(),
        (0..8193).map(|i| (i / 19) as i64 - 215).collect(),
        (0..8193).map(|i| (i * 97 % 401) as i64 - 200).collect(),
    ];
    for input in cases {
        let mut sorted = input;
        sorted.sort_unstable();
        let mut oracle = sorted.clone();
        oracle.dedup();
        let packed = pack_column(&sorted).unwrap();
        let column = Packed::read(&packed).unwrap();
        assert_eq!(
            column
                .keys()
                .unwrap()
                .into_iter()
                .map(i64::from_le_bytes)
                .collect::<Vec<_>>(),
            oracle
        );
        for batch in [1, 64, 256, 1024, 16384] {
            let mut got = Vec::new();
            let completed = column
                .for_each_key_bounded(
                    batch,
                    || true,
                    |key| {
                        got.push(key);
                        true
                    },
                )
                .unwrap();
            assert!(completed);
            assert_eq!(got, oracle);
        }
    }
}

#[test]
fn cursor_seek_advance_exhaustion_and_group_carry_work() {
    let sorted = [i64::MIN, -2, -2, -2, 0, 7, 7, i64::MAX];
    let packed = pack_column(&sorted).unwrap();
    let column = Packed::read(&packed).unwrap();
    let mut cursor = column.cursor();
    assert_eq!(cursor.seek(-2).unwrap(), 1);
    cursor.advance(2);
    let mut batch = [0; 2];
    assert_eq!(cursor.read_batch(&mut batch).unwrap(), 2);
    assert_eq!(batch, [-2, 0]);
    assert_eq!(cursor.seek(i64::MAX).unwrap(), 7);
    assert_eq!(cursor.read_batch(&mut batch).unwrap(), 1);
    assert_eq!(batch[0], i64::MAX);
    assert_eq!(cursor.read_batch(&mut batch).unwrap(), 0);
    assert!(cursor.is_empty());

    let repeated = vec![11; 4097];
    let packed = pack_column(&repeated).unwrap();
    let column = Packed::read(&packed).unwrap();
    let mut emitted = Vec::new();
    assert!(
        column
            .for_each_key_bounded(
                1,
                || true,
                |x| {
                    emitted.push(x);
                    true
                }
            )
            .unwrap()
    );
    assert_eq!(emitted, [11]);
}

#[test]
fn plain_signed_int64_seek_matches_signed_order_oracle() {
    let sorted = [i64::MIN, -3, -2, -1, 0, 2, i64::MAX];
    let bytes: Vec<u8> = sorted
        .iter()
        .flat_map(|value| value.to_le_bytes())
        .collect();
    let tensor = Tensor::new(
        "Int64".parse().unwrap(),
        vec![sorted.len()],
        Bytes::from(bytes),
    )
    .unwrap();
    let column = Packed::read(&Value::Dense(Box::new(tensor))).unwrap();
    assert_eq!(
        (0..sorted.len())
            .map(|row| column.at_checked(row).unwrap())
            .collect::<Vec<_>>(),
        sorted
    );
    let targets = [i64::MIN, -4, -3, -2, -1, 0, 1, 2, i64::MAX];
    for target in targets {
        let expected = sorted.partition_point(|value| *value < target);
        assert_eq!(column.cursor().seek(target).unwrap(), expected, "{target}");
        let end = sorted.partition_point(|value| *value <= target);
        assert_eq!(
            column.find_checked(target, 0, sorted.len()).unwrap(),
            (expected, end)
        );
    }
}

#[test]
fn all_offset_keeps_the_full_width_max_code_and_rejects_bad_dictionary_codes() {
    let sorted = [i64::MIN, 0, 1, 2, 3, 4, 5, 6, 7, i64::MAX];
    let packed = pack_column(&sorted).unwrap();
    let Value::Record(fields) = &packed else {
        panic!("expected packed record")
    };
    assert!(matches!(fields.get("split"), Some(Value::Integer(-1))));
    let Value::Dense(cells) = fields.get("cells").unwrap() else {
        panic!("expected cells")
    };
    assert_eq!(cells.byte_len(), 80);
    let column = Packed::read(&packed).unwrap();
    for (row, value) in sorted.iter().enumerate() {
        assert_eq!(column.at_checked(row).unwrap(), *value);
    }
    for target in [i64::MIN, -1, 0, 1, 4, 7, 8, i64::MAX] {
        let low = sorted.partition_point(|value| *value < target);
        let high = sorted.partition_point(|value| *value <= target);
        assert_eq!(
            column.find_checked(target, 0, sorted.len()).unwrap(),
            (low, high)
        );
        assert_eq!(column.cursor().seek(target).unwrap(), low);
    }
    let mut cursor = column.cursor();
    let mut batch = [0; 10];
    assert_eq!(cursor.read_batch(&mut batch).unwrap(), sorted.len());
    assert_eq!(batch, sorted);
    assert_eq!(
        column
            .keys()
            .unwrap()
            .into_iter()
            .map(i64::from_le_bytes)
            .collect::<Vec<_>>(),
        sorted
    );
    assert_eq!(
        read_i64(offline_call(&columns_program(), "read", vec![packed]).unwrap()),
        sorted
    );

    let invalid = packed_cells(vec![2]);
    let Value::Record(mut fields) = invalid else {
        panic!()
    };
    let values = Tensor::new("UInt8".parse().unwrap(), vec![1], Bytes::from(vec![17u8])).unwrap();
    fields.insert("split".into(), Value::Integer(1));
    fields.insert("values".into(), Value::Dense(Box::new(values)));
    assert!(
        Packed::read(&Value::Record(fields))
            .unwrap()
            .at_checked(0)
            .is_err()
    );
}

#[test]
fn compressed_all_offset_cells_decode_the_u64_max_code() {
    let distinct = [i64::MIN, 0, 1, 2, 3, 4, 5, 6, 7, i64::MAX];
    let sorted: Vec<i64> = distinct
        .iter()
        .flat_map(|value| std::iter::repeat(*value).take(100))
        .collect();
    let packed = full_width_all(&sorted);
    let compressed = compress_packed(
        &packed,
        BlockPolicy {
            codec: BlockCodec::Lz4,
            block_bytes: 4096,
            min_bytes: 0,
        },
    )
    .unwrap();
    let Value::Record(fields) = &compressed else {
        panic!()
    };
    assert!(fields.contains_key("cellsBlocks"));
    let column = Packed::read(&compressed).unwrap();
    assert_eq!(column.at_checked(sorted.len() - 1).unwrap(), i64::MAX);
    assert_eq!(
        column.find_checked(i64::MAX, 0, sorted.len()).unwrap(),
        (900, 1000)
    );
    let actual = offline_call(&columns_program(), "read", vec![compressed]).unwrap();
    assert_eq!(read_i64(actual), distinct);
}

#[test]
fn starts_directory_handles_a_huge_logical_duplicate_run() {
    let count = 1_000_000_000_000u64;
    let Value::Record(mut fields) = pack_column(&[]).unwrap() else {
        panic!()
    };
    let starts = Tensor::new(
        "Int64".parse().unwrap(),
        vec![2],
        Bytes::from([0u64.to_le_bytes(), count.to_le_bytes()].concat()),
    )
    .unwrap();
    fields.insert("count".into(), Value::Integer(count as i64));
    fields.insert("base".into(), Value::Integer(17));
    fields.insert("split".into(), Value::Integer(1));
    fields.insert("starts".into(), Value::Dense(Box::new(starts)));
    let column = Packed::read(&Value::Record(fields.clone())).unwrap();
    assert_eq!(
        column
            .keys()
            .unwrap()
            .into_iter()
            .map(i64::from_le_bytes)
            .collect::<Vec<_>>(),
        [17]
    );
    let mut keys = Vec::new();
    assert!(
        column
            .for_each_key_bounded(
                usize::MAX,
                || true,
                |key| {
                    keys.push(key);
                    true
                }
            )
            .unwrap()
    );
    assert_eq!(keys, [17]);
}

#[test]
fn cancellation_is_checked_before_and_during_a_long_duplicate_group() {
    let packed = packed_cells(vec![3; 10_000]);
    let column = Packed::read(&packed).unwrap();
    let mut emitted = Vec::new();
    assert!(
        !column
            .for_each_key_bounded(
                64,
                || false,
                |x| {
                    emitted.push(x);
                    true
                }
            )
            .unwrap()
    );
    assert!(emitted.is_empty());

    let checks = std::cell::Cell::new(0);
    assert!(
        !column
            .for_each_key_bounded(
                64,
                || {
                    let n = checks.get() + 1;
                    checks.set(n);
                    n < 4
                },
                |x| {
                    emitted.push(x);
                    true
                }
            )
            .unwrap()
    );
    assert_eq!(checks.get(), 4);
    assert_eq!(emitted, [3]);
}

#[test]
fn compressed_decode_errors_reach_the_bounded_consumer() {
    let count = 20_000usize;
    let codes: Vec<u8> = (0..count).map(|i| (i % 200) as u8).collect();
    let plain = packed_cells(codes);
    let policy = BlockPolicy {
        codec: BlockCodec::Lz4,
        block_bytes: 4096,
        min_bytes: 0,
    };
    let compressed = compress_packed(&plain, policy).unwrap();
    let Value::Record(mut fields) = compressed else {
        panic!("expected record")
    };
    let Value::Dense(encoded) = fields.remove("cellsBlocks").unwrap() else {
        panic!("expected bytes")
    };
    let mut bytes = encoded.bytes().as_slice().to_vec();
    let middle = bytes.len() / 2;
    bytes[middle] ^= 0x40;
    let damaged = Tensor::new(
        "UInt8".parse().unwrap(),
        vec![bytes.len()],
        Bytes::from(bytes),
    )
    .unwrap();
    fields.insert("cellsBlocks".into(), Value::Dense(Box::new(damaged)));
    let column = Packed::read(&Value::Record(fields.clone())).unwrap();
    let error = column
        .for_each_key_bounded(64, || true, |_| true)
        .unwrap_err();
    assert!(
        error.contains("damaged") || error.contains("compressed"),
        "{error}"
    );
    assert!(offline_call(&columns_program(), "read", vec![Value::Record(fields)]).is_err());
}

#[test]
fn compressed_sorted_cells_cross_frames_and_batches_through_public_column_values() {
    let mut codes = vec![0; 4_095];
    codes.extend(vec![1; 8_193]);
    codes.extend(vec![2; 101]);
    let input: Vec<i64> = codes.iter().map(|code| i64::from(*code)).collect();
    let plain = packed_cells(codes);
    let policy = BlockPolicy {
        codec: BlockCodec::Lz4,
        block_bytes: 4096,
        min_bytes: 0,
    };
    let compressed = compress_packed(&plain, policy).unwrap();
    let column = Packed::read(&compressed).unwrap();
    let mut expected = input;
    expected.dedup();
    let mut keys = Vec::new();
    assert!(
        column
            .for_each_key_bounded(
                64,
                || true,
                |key| {
                    keys.push(key);
                    true
                }
            )
            .unwrap()
    );
    assert_eq!(keys, expected);
    let actual = offline_call(&columns_program(), "read", vec![compressed]).unwrap();
    assert_eq!(read_i64(actual), expected);
}

#[test]
fn empty_and_nonempty_batches_clamp_extreme_requested_scratch() {
    for (packed, expected) in [
        (packed_cells(vec![]), vec![]),
        (packed_cells(vec![0, 1, 2]), vec![0, 1, 2]),
    ] {
        let column = Packed::read(&packed).unwrap();
        let mut keys = Vec::new();
        assert!(
            column
                .for_each_key_bounded(
                    usize::MAX,
                    || true,
                    |key| {
                        keys.push(key);
                        true
                    }
                )
                .unwrap()
        );
        assert_eq!(keys, expected);
    }
}
