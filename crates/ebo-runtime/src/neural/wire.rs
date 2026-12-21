//! One packet is an eight-byte magic, two little endian lengths, JSON
//! header, numeric payload, then a SHA-256 checksum of the preceding bytes.
use super::{Dtype, Frame, Header, Result, frame::ELEMENTS, invalid, rows, transport};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::io::{Read, Write};

const MAGIC: &[u8; 8] = b"EBO-NN1\n";
const COMPACT: &[u8; 8] = b"EBO-NR1\n";
#[derive(Debug, Clone, Copy, Default, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Encoding {
    #[default]
    Plain,
    /// Prefer a row dictionary only when it saves bytes.
    RowDictionary,
}
const MAX_HEADER: usize = 1 << 20;
const MAX_PAYLOAD: usize = 8 * ELEMENTS;
const FRAMING: usize = 8 + 4 + 4 + 32;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Traffic {
    pub metadata_bytes: usize,
    pub payload_bytes: usize,
    pub framing_bytes: usize,
}
impl Traffic {
    pub fn total(self) -> usize {
        self.metadata_bytes + self.payload_bytes + self.framing_bytes
    }
}
impl std::ops::AddAssign for Traffic {
    fn add_assign(&mut self, rhs: Self) {
        self.metadata_bytes += rhs.metadata_bytes;
        self.payload_bytes += rhs.payload_bytes;
        self.framing_bytes += rhs.framing_bytes;
    }
}

#[derive(Clone, Debug)]
pub struct Packet {
    encoding: Encoding,
    metadata: Vec<u8>,
    payload: Vec<u8>,
}
fn parse(
    encoding: Encoding,
    header: &[u8],
    bytes: usize,
    expected: Option<&Header>,
) -> Result<Header> {
    if header.is_empty() || header.len() > MAX_HEADER || bytes > MAX_PAYLOAD {
        return Err(invalid("neural packet exceeds size bounds"));
    }
    let value: Header = serde_json::from_slice(header).map_err(invalid)?;
    value.validate()?;
    match encoding {
        Encoding::Plain if value.payload_bytes()? != bytes => {
            return Err(invalid("incorrect neural payload byte count"));
        }
        Encoding::RowDictionary => rows::check_length(&value, bytes)?,
        _ => (),
    }
    if let Some(target) = expected {
        value.require(target)?;
    }
    Ok(value)
}
impl Packet {
    /// For transports with separate metadata and tensor buffers. The host
    /// handles integrity in this form. The stream format includes a checksum.
    pub fn from_parts(metadata: Vec<u8>, payload: Vec<u8>) -> Result<Self> {
        Self::from_buffers(Encoding::Plain, metadata, payload)
    }
    pub fn from_buffers(encoding: Encoding, metadata: Vec<u8>, payload: Vec<u8>) -> Result<Self> {
        parse(encoding, &metadata, payload.len(), None)?;
        Ok(Self {
            encoding,
            metadata,
            payload,
        })
    }
    pub fn encoding(&self) -> Encoding {
        self.encoding
    }
    pub fn metadata(&self) -> &[u8] {
        &self.metadata
    }
    pub fn payload(&self) -> &[u8] {
        &self.payload
    }
    pub fn traffic(&self) -> Traffic {
        Traffic {
            metadata_bytes: self.metadata.len(),
            payload_bytes: self.payload.len(),
            framing_bytes: FRAMING,
        }
    }
    pub fn buffer_bytes(&self) -> usize {
        self.metadata.capacity() + self.payload.capacity()
    }
    fn prefix(&self) -> [u8; 16] {
        let mut p = [0; 16];
        p[..8].copy_from_slice(match self.encoding {
            Encoding::Plain => MAGIC,
            Encoding::RowDictionary => COMPACT,
        });
        p[8..12].copy_from_slice(&(self.metadata.len() as u32).to_le_bytes());
        p[12..].copy_from_slice(&(self.payload.len() as u32).to_le_bytes());
        p
    }
    fn checksum(&self) -> [u8; 32] {
        Sha256::new()
            .chain_update(self.prefix())
            .chain_update(&self.metadata)
            .chain_update(&self.payload)
            .finalize()
            .into()
    }
    pub fn id(&self) -> String {
        use std::fmt::Write as _;
        let mut out = String::with_capacity(64);
        for byte in self.checksum() {
            write!(out, "{byte:02x}").unwrap();
        }
        out
    }
    pub fn write(&self, mut out: impl Write) -> Result<()> {
        for bytes in [
            &self.prefix()[..],
            &self.metadata,
            &self.payload,
            &self.checksum(),
        ] {
            out.write_all(bytes).map_err(transport)?;
        }
        out.flush().map_err(transport)
    }
    /// Exactly one packet from a possibly longer session. Read and check the
    /// header before allocating the payload. Reject a mismatch before compute.
    pub fn read(mut input: impl Read, expected: Option<&Header>) -> Result<Self> {
        let mut prefix = [0; 16];
        input.read_exact(&mut prefix).map_err(transport)?;
        let encoding = if &prefix[..8] == MAGIC {
            Encoding::Plain
        } else if &prefix[..8] == COMPACT {
            Encoding::RowDictionary
        } else {
            return Err(transport("expected an EBO-NN1 or EBO-NR1 packet"));
        };
        let meta = u32::from_le_bytes(prefix[8..12].try_into().unwrap()) as usize;
        let size = u32::from_le_bytes(prefix[12..].try_into().unwrap()) as usize;
        if meta == 0 || meta > MAX_HEADER || size > MAX_PAYLOAD {
            return Err(invalid("packet length outside bounds"));
        }
        let mut metadata = vec![0u8; meta];
        input.read_exact(&mut metadata).map_err(transport)?;
        parse(encoding, &metadata, size, expected)?;
        let mut packet = Self {
            encoding,
            metadata,
            payload: vec![0u8; size],
        };
        input.read_exact(&mut packet.payload).map_err(transport)?;
        let mut expected_sum = [0; 32];
        input.read_exact(&mut expected_sum).map_err(transport)?;
        if packet.checksum() != expected_sum {
            return Err(transport("frame checksum mismatch"));
        }
        Ok(packet)
    }
    pub fn decode(&self, expected: Option<&Header>) -> Result<Frame> {
        let h = parse(self.encoding, &self.metadata, self.payload.len(), expected)?;
        let expanded;
        let data = match self.encoding {
            Encoding::Plain => &self.payload,
            Encoding::RowDictionary => {
                expanded = rows::expand(&h, &self.payload)?;
                &expanded
            }
        };
        let values = data
            .chunks_exact(h.dtype.width())
            .map(|bytes| match h.dtype {
                Dtype::Float32 => f64::from(f32::from_le_bytes(bytes.try_into().unwrap())),
                Dtype::Float64 => f64::from_le_bytes(bytes.try_into().unwrap()),
                Dtype::Int32 => f64::from(i32::from_le_bytes(bytes.try_into().unwrap())),
            })
            .collect();
        Frame::new(h, values)
    }
}
impl Frame {
    pub fn encode(&self) -> Result<Packet> {
        self.encode_with(Encoding::Plain)
    }
    pub fn encode_with(&self, preference: Encoding) -> Result<Packet> {
        let metadata = serde_json::to_vec(self.header()).map_err(invalid)?;
        if metadata.len() > MAX_HEADER {
            return Err(invalid("metadata exceeds 1 MiB"));
        }
        let mut payload = Vec::with_capacity(self.header().payload_bytes()?);
        for &x in self.values() {
            match self.header().dtype {
                Dtype::Float32 => payload.extend_from_slice(&(x as f32).to_le_bytes()),
                Dtype::Float64 => payload.extend_from_slice(&x.to_le_bytes()),
                Dtype::Int32 => payload.extend_from_slice(&(x as i32).to_le_bytes()),
            }
        }
        if preference == Encoding::RowDictionary
            && let Some(smaller) = rows::compress(self.header(), &payload)
        {
            return Ok(Packet {
                encoding: preference,
                metadata,
                payload: smaller,
            });
        }
        Ok(Packet {
            encoding: Encoding::Plain,
            metadata,
            payload,
        })
    }
}
