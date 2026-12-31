//! Compare raw tensor carriers independently of Ebo's decoder.
use super::*;
pub(super) struct Archive {
    header: Value,
    bytes: Vec<u8>,
}
impl Archive {
    pub(super) fn open(path: &Path) -> Result<Self> {
        let mut bytes = fs::read(path)?;
        let n = usize::try_from(u64::from_le_bytes(
            bytes.get(..8).context("archive length")?.try_into()?,
        ))?;
        ensure!(n <= bytes.len() - 8, "invalid header length");
        let header: Value = serde_json::from_slice(&bytes[8..8 + n])?;
        let mut spans = Vec::new();
        for (key, field) in header.as_object().context("expected a tensor directory")? {
            if key == "__metadata__" {
                ensure!(
                    field
                        .as_object()
                        .is_some_and(|m| m.values().all(Value::is_string)),
                    "invalid metadata"
                );
                continue;
            }
            let width: usize = match field["dtype"].as_str().context("missing tensor dtype")? {
                "BOOL" | "U8" | "I8" => 1,
                "U16" | "I16" | "F16" | "BF16" => 2,
                "U32" | "I32" | "F32" => 4,
                "U64" | "I64" | "F64" => 8,
                _ => bail!("unexpected test dtype for {key}"),
            };
            let shape: Vec<usize> = serde_json::from_value(field["shape"].clone())?;
            let size = shape
                .into_iter()
                .try_fold(width, usize::checked_mul)
                .context("tensor size overflow")?;
            let [start, end]: [usize; 2] = serde_json::from_value(field["data_offsets"].clone())?;
            ensure!(
                start.checked_add(size) == Some(end),
                "wrong byte count for {key}"
            );
            spans.push((start, end));
        }
        spans.sort_unstable();
        let mut position = 0;
        for (start, end) in spans {
            ensure!(start == position, "tensor gap or overlap");
            position = end;
        }
        ensure!(
            position == bytes.len() - 8 - n,
            "unreferenced or missing payload bytes"
        );
        Ok(Self {
            header,
            bytes: bytes.split_off(8 + n),
        })
    }
    pub(super) fn tensor(&self, name: &str) -> Result<(&Value, &Value, &[u8])> {
        let h = &self.header[name];
        let [start, end]: [usize; 2] = serde_json::from_value(h["data_offsets"].clone())?;
        Ok((
            &h["dtype"],
            &h["shape"],
            self.bytes.get(start..end).context("invalid offsets")?,
        ))
    }
}
#[test]
fn malformed_payload_is_not_accepted() -> Result<()> {
    let mut bytes = fs::read(Path::new(BASE).join("fixtures/source.safetensors"))?;
    let tmp = tempfile::tempdir()?;
    let file = tmp.path().join("test.safetensors");
    bytes.push(0);
    fs::write(&file, &bytes)?;
    assert!(Archive::open(&file).is_err());
    fs::write(&file, &bytes[..bytes.len() - 2])?;
    assert!(Archive::open(&file).is_err());
    Ok(())
}
fn pack(rows: &Value, bits: usize, buf: &mut Vec<u8>, i: &mut usize) -> Result<()> {
    if let Some(list) = rows.as_array() {
        for row in list {
            pack(row, bits, buf, i)?;
        }
    } else {
        let code = rows.as_u64().context("integer code")?;
        ensure!(code < 1 << bits, "code width exceeded");
        for j in 0..bits {
            if (*i).is_multiple_of(8) {
                buf.push(0);
            }
            buf[*i / 8] |= (((code >> j) & 1) as u8) << (*i % 8);
            *i += 1;
        }
    }
    Ok(())
}
pub(super) fn check(cli: &Path, names: &[Value]) -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let dir = tmp.path();
    let cmd = || {
        let mut c = Command::new(cli);
        c.current_dir(dir).args(["model", "tensor"]);
        c
    };
    let src = dir.join("source.safetensors");
    fs::copy(Path::new(BASE).join("fixtures/source.safetensors"), &src)?;
    run(cmd().args(["roundtrip", "source.safetensors", "copy.safetensors"]))?;
    ensure!(
        fs::read(&src)? == fs::read(dir.join("copy.safetensors"))?,
        "roundtrip changed bytes"
    );
    let mut code = "a=import(\"source.safetensors\").\n".to_string();
    let mut export = cmd();
    export.args(["export", "forward.ebo", "out.safetensors"]);
    for (i, k) in names.iter().enumerate() {
        writeln!(code, "t{i}=a::({k}).")?;
        export.arg(format!("t{i}"));
    }
    fs::write(dir.join("forward.ebo"), code)?;
    run(&mut export)?;
    let expected = Archive::open(&src)?;
    let got = Archive::open(&dir.join("out.safetensors"))?;
    for (i, k) in names.iter().enumerate() {
        ensure!(
            expected.tensor(k.as_str().context("name")?)? == got.tensor(&format!("t{i}"))?,
            "{k} changed"
        );
    }
    run(cmd()
        .arg("export")
        .arg(root().join("examples/binary/controller.ebo"))
        .args(["skill.safetensors", "states", "orders", "identifiers"]))?;
    let skill = Archive::open(&dir.join("skill.safetensors"))?;
    let source = fs::read_to_string(root().join("crates/ebo-cli/tests/fixtures/e183/skill.ebo"))?;
    let constant = |name: &str| -> Result<Value> {
        let raw = source
            .lines()
            .find_map(|line| line.strip_prefix(&format!("{name} = ")))
            .context("missing E183 table")?;
        Ok(serde_json::from_str(
            raw.strip_suffix('.').context("missing terminator")?,
        )?)
    };
    for (name, bits) in [("states", 2), ("orders", 3), ("identifiers", 16)] {
        let data = if bits == 16 {
            constant(name)?
        } else {
            json!([
                constant(&format!("{name}A"))?,
                constant(&format!("{name}B"))?
            ])
        };
        let mut bytes = vec![];
        pack(&data, bits, &mut bytes, &mut 0)?;
        let (dtype, shape, raw) = skill.tensor(name)?;
        let ty = if bits == 16 { "U16" } else { "U8" };
        ensure!(
            *dtype == ty && *shape == json!([bytes.len() / (bits / 8).max(1)]) && raw == bytes,
            "{name} packed payload changed"
        );
    }
    Ok(())
}
