//! Strict, non-executable SafeTensors files. Nonstandard packed types use a
//! portable U8 carrier plus a versioned string in the file's metadata.
use super::{Bytes, DType, Result, Tensor, elements};
use serde::{
    Deserialize, Deserializer, Serialize,
    de::{self, MapAccess, Visitor},
};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    marker::PhantomData,
};

const PACKED: &str = "ebo.packed.v1";
const METADATA: &str = "__metadata__";
const MAX_HEADER: usize = 100_000_000;

struct Unique<T>(BTreeMap<String, T>);
impl<'de, T: Deserialize<'de>> Deserialize<'de> for Unique<T> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> std::result::Result<Self, D::Error> {
        struct Entries<T>(PhantomData<T>);
        impl<'de, T: Deserialize<'de>> Visitor<'de> for Entries<T> {
            type Value = Unique<T>;
            fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
                f.write_str("an object with unique keys")
            }
            fn visit_map<M: MapAccess<'de>>(
                self,
                mut map: M,
            ) -> std::result::Result<Self::Value, M::Error> {
                let mut out = BTreeMap::new();
                while let Some((key, value)) = map.next_entry::<String, T>()? {
                    if out.insert(key, value).is_some() {
                        return Err(de::Error::custom("duplicate key in tensor archive"));
                    }
                }
                Ok(Unique(out))
            }
        }
        d.deserialize_map(Entries(PhantomData))
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Descriptor {
    dtype: String,
    shape: Vec<usize>,
    data_offsets: [usize; 2],
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Packed {
    dtype: String,
    shape: Vec<usize>,
}

/// The raw file is retained for byte-exact forwarding, including unknown
/// metadata, header whitespace, key order and NaN payloads.
#[derive(Debug)]
pub struct Archive {
    raw: Bytes,
    shards: Vec<Bytes>,
    tensors: BTreeMap<String, Tensor>,
    metadata: BTreeMap<String, String>,
}

impl Archive {
    pub fn storage(&self) -> impl Iterator<Item = &Bytes> {
        std::iter::once(&self.raw).chain(self.shards.iter())
    }
    /// The file of each weight in the index of a model in several files.
    fn weights(index: &str) -> Result<BTreeMap<String, String>> {
        #[derive(Deserialize)]
        struct Index {
            weight_map: Unique<String>,
        }
        let map = serde_json::from_str::<Index>(index)
            .map_err(|e| e.to_string())?
            .weight_map
            .0;
        if map.is_empty() {
            return Err("empty weight map".into());
        }
        let known = |f: &String| !f.contains(['/', '\\', ':']) && f.ends_with(".safetensors");
        if !map.values().all(known) {
            return Err("invalid shard filename".into());
        }
        Ok(map)
    }

    /// The files that an index names.
    pub fn shards(index: &str) -> Result<BTreeSet<String>> {
        Ok(Self::weights(index)?.into_values().collect())
    }

    /// Indexed archives expose a manifest identity and retain the private
    /// snapshots behind their tensor views. No joined payload is allocated.
    pub fn indexed(index: &str, mut read: impl FnMut(&str) -> Result<Bytes>) -> Result<Self> {
        let map = Self::weights(index)?;
        let mut shards = vec![];
        let mut tensors = BTreeMap::new();
        let mut identity = vec![];
        for file in map.values().collect::<BTreeSet<_>>() {
            let part = Self::decode(read(file)?)?;
            for (key, t) in part.tensors {
                if map.get(&key) != Some(file) || tensors.insert(key, t).is_some() {
                    return Err("misassigned shard parameter".into());
                }
            }
            identity.push((file, part.raw.sha256()));
            shards.push(part.raw);
        }
        if tensors.len() != map.len() {
            return Err("incomplete weight map".into());
        }
        Ok(Self {
            raw: serde_json::to_vec(&(index, identity))
                .map_err(|e| e.to_string())?
                .into(),
            shards,
            tensors,
            metadata: BTreeMap::new(),
        })
    }
    pub fn raw(&self) -> &Bytes {
        &self.raw
    }
    pub fn tensors(&self) -> &BTreeMap<String, Tensor> {
        &self.tensors
    }
    pub fn metadata(&self) -> &BTreeMap<String, String> {
        &self.metadata
    }
    pub fn decode(raw: Bytes) -> Result<Self> {
        let data = raw.as_slice();
        let size = u64::from_le_bytes(
            data.get(..8)
                .ok_or("truncated SafeTensors header")?
                .try_into()
                .unwrap(),
        );
        if size > MAX_HEADER as u64 {
            return Err("oversized SafeTensors header".into());
        }
        let end = 8 + size as usize;
        let header = data
            .get(8..end)
            .filter(|v| v.first() == Some(&b'{'))
            .ok_or("invalid SafeTensors header")?;
        let mut entries: Unique<&serde_json::value::RawValue> =
            serde_json::from_slice(header).map_err(|e| e.to_string())?;
        let metadata = match entries.0.remove(METADATA) {
            Some(value) => {
                serde_json::from_str::<Unique<String>>(value.get())
                    .map_err(|e| e.to_string())?
                    .0
            }
            None => BTreeMap::new(),
        };
        let mut packed = match metadata.get(PACKED) {
            Some(value) => {
                serde_json::from_str::<Unique<Packed>>(value)
                    .map_err(|e| e.to_string())?
                    .0
            }
            None => BTreeMap::new(),
        };
        let mut tensors = BTreeMap::new();
        let mut regions = Vec::new();
        for (name, desc) in entries.0 {
            let Descriptor {
                dtype,
                mut shape,
                data_offsets: [start, stop],
            } = serde_json::from_str(desc.get()).map_err(|e| format!("{name}: {e}"))?;
            let mut dtype = DType::from_safe(&dtype)?;
            if start > stop
                || stop > data.len() - end
                || dtype.byte_len(elements(&shape)?)? != stop - start
            {
                return Err(format!("invalid SafeTensors shape or offsets for {name}"));
            }
            if let Some(spec) = packed.remove(&name) {
                if dtype.to_string() != "UInt8" || shape != [stop - start] {
                    return Err(format!("{name}: packed storage needs a U8 vector"));
                }
                dtype = spec.dtype.parse()?;
                if dtype.safe().is_some() {
                    return Err(format!("{name}: redundant packed declaration"));
                }
                shape = spec.shape;
            }
            let tensor = Tensor::new(dtype, shape, raw.slice(end + start..end + stop)?)
                .map_err(|e| format!("{name}: {e}"))?;
            tensors.insert(name, tensor);
            regions.push((start, stop));
        }
        if !packed.is_empty() {
            return Err("packed metadata names a missing tensor".into());
        }
        regions.sort_unstable();
        let mut next = 0;
        for (start, stop) in regions {
            if start != next {
                return Err("gaps or overlapping SafeTensors data".into());
            }
            next = stop;
        }
        if next != data.len() - end {
            return Err("unclaimed SafeTensors data".into());
        }
        Ok(Self {
            raw,
            shards: vec![],
            tensors,
            metadata,
        })
    }

    pub fn encode(
        tensors: &BTreeMap<String, Tensor>,
        metadata: BTreeMap<String, String>,
    ) -> Result<Bytes> {
        let (mut out, parts) = Self::plan(tensors, metadata)?;
        out.try_reserve_exact(parts.iter().map(|t| t.byte_len()).sum())
            .map_err(|_| "tensor archive size overflow")?;
        for t in parts {
            out.extend_from_slice(t.bytes().as_slice());
        }
        Ok(out.into())
    }

    /// Write the same bytes as `encode` without holding them all in memory.
    pub fn write(
        tensors: &BTreeMap<String, Tensor>,
        metadata: BTreeMap<String, String>,
        out: &mut impl std::io::Write,
    ) -> Result<()> {
        let (head, parts) = Self::plan(tensors, metadata)?;
        out.write_all(&head).map_err(|e| e.to_string())?;
        for t in parts {
            out.write_all(t.bytes().as_slice())
                .map_err(|e| e.to_string())?;
        }
        Ok(())
    }

    /// The length and header, and the tensors in the order they follow.
    fn plan(
        tensors: &BTreeMap<String, Tensor>,
        mut metadata: BTreeMap<String, String>,
    ) -> Result<(Vec<u8>, Vec<&Tensor>)> {
        if metadata.contains_key(PACKED) {
            return Err("reserved packed tensor metadata key".into());
        }
        let mut header = BTreeMap::new();
        let mut packed = BTreeMap::new();
        let mut offset = 0usize;
        // Larger alignments first. A zero-length tensor occupies the current boundary.
        let mut order = tensors.iter().collect::<Vec<_>>();
        order.sort_by_key(|(_, t)| {
            std::cmp::Reverse(if t.dtype().safe().is_some() {
                t.dtype().bits()
            } else {
                8
            })
        });
        for (name, t) in &order {
            if *name == METADATA {
                return Err("reserved SafeTensors name".into());
            }
            let (dtype, shape) = if let Some(dtype) = t.dtype().safe() {
                (dtype, t.shape().to_vec())
            } else {
                packed.insert(
                    *name,
                    Packed {
                        dtype: t.dtype().to_string(),
                        shape: t.shape().to_vec(),
                    },
                );
                ("U8".into(), vec![t.byte_len()])
            };
            let stop = offset
                .checked_add(t.byte_len())
                .ok_or("tensor archive size overflow")?;
            header.insert(
                name.as_str(),
                serde_json::to_value(Descriptor {
                    dtype,
                    shape,
                    data_offsets: [offset, stop],
                })
                .map_err(|e| e.to_string())?,
            );
            offset = stop;
        }
        if !packed.is_empty() {
            metadata.insert(
                PACKED.into(),
                serde_json::to_string(&packed).map_err(|e| e.to_string())?,
            );
        }
        if !metadata.is_empty() {
            header.insert(
                METADATA,
                serde_json::to_value(metadata).map_err(|e| e.to_string())?,
            );
        }
        let mut out = vec![0; 8];
        serde_json::to_writer(&mut out, &header).map_err(|e| e.to_string())?;
        if out.len() - 8 > MAX_HEADER {
            return Err("oversized SafeTensors header".into());
        }
        out.resize(out.len().next_multiple_of(8), b' ');
        let size = (out.len() - 8) as u64;
        out[..8].copy_from_slice(&size.to_le_bytes());
        Ok((out, order.into_iter().map(|(_, t)| t).collect()))
    }
}
