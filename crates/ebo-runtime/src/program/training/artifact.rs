//! Portable named weights. The receiving Ebo program supplies the code,
//! expected semantic contract and allocation template. A bundle cannot
//! deserialize a closure, host grant, optimizer or graph handle.
use super::{Bytes, Params, Result, Value, content_id, session, take};
use ebo_modules::{ModuleId, Program, standard};
use serde::{Deserialize, Serialize};
use serde_json::{Value as Json, json};
use std::collections::BTreeMap;

const PREFIX: &[u8] = b"ebo-inference/1/le\0";
const MAX_HEADER: usize = 1 << 20;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    stdlib: String,
    layout: Json,
    contract: Json,
    provenance: Json,
    bytes: usize,
}

pub(super) fn revision(program: &Program, start: ModuleId) -> Result<String> {
    if program.module(start).parent.is_some() {
        return Err("inline closures have no portable module revision".into());
    }
    let mut order = vec![start];
    let mut indices = BTreeMap::from([(start, 0)]);
    let mut pins = Vec::new();
    // Canonical encounter order starts at the requested module. Its callers,
    // physical locations and unrelated imports cannot alter this identity.
    while let Some(&id) = order.get(pins.len()) {
        let m = program.module(id);
        let mut sites = m
            .imports
            .iter()
            .map(|(r, i)| (u32::from(r.start()), *i))
            .collect::<Vec<_>>();
        sites.sort_unstable();
        let edges = sites
            .into_iter()
            .map(|(n, child)| {
                let index = *indices.entry(child).or_insert_with(|| {
                    order.push(child);
                    order.len() - 1
                });
                (n, index)
            })
            .collect::<Vec<_>>();
        pins.push((&m.digest, m.explicit(), edges));
    }
    session::digest(&(standard::REVISION, pins))
}

fn portable(v: &Value) -> Result<Json> {
    match v {
        Value::Record(fields) => {
            let entries = fields
                .iter()
                .map(|(k, v)| Ok((k.clone(), portable(v)?)))
                .collect::<Result<BTreeMap<_, _>>>()?;
            Ok(json!({"record":entries}))
        }
        Value::List(values) => values
            .iter()
            .map(portable)
            .collect::<Result<Vec<_>>>()
            .map(Json::Array),
        Value::Float(f) => {
            Ok(json!({"precision":format!("{:?}",f.precision()),"bits":f.value().to_bits()}))
        }
        Value::Iri(_) | Value::Integer(_) | Value::String(_) | Value::Bool(_) => session::wire(v),
        Value::Exact(atom) if matches!(**atom, crate::exact::Atom::Num(_)) => session::wire(v),
        _ => Err(format!(
            "{} is not portable in a model contract. Supply explicit data and source revisions",
            v.kind()
        )),
    }
}
fn layout(p: &Params) -> Result<Json> {
    Ok(match p {
        Params::Record(xs) => {
            let fields = xs
                .iter()
                .map(|(k, x)| Ok((k.clone(), layout(x)?)))
                .collect::<Result<BTreeMap<_, _>>>()?;
            json!({"record":fields})
        }
        Params::List(xs) => Json::Array(xs.iter().map(layout).collect::<Result<_>>()?),
        Params::Leaf(x) => {
            let l = &x[0].layout;
            let axes=l.axes.iter().map(|axis|{
                let Some(a)=axis else{return Ok(Json::Null)};
                if a.snapshot()!="local"{return Err("inference parameter axes require portable keys, not a live graph revision".into())}
                session::wire(&Value::Axis(a.clone()))
            }).collect::<Result<Vec<_>>>()?;
            json!({"dtype":format!("{:?}",l.p),"shape":l.shape,"axes":axes})
        }
    })
}
pub(super) fn bundle(
    parameters: &Value,
    contract: &Value,
    provenance: Option<&Value>,
) -> Result<Bytes> {
    let p = Params::new(parameters)?;
    let mut payload = vec![];
    p.encode(&mut payload, false);
    let header = Header {
        stdlib: standard::REVISION.into(),
        layout: layout(&p)?,
        contract: portable(contract)?,
        provenance: provenance.map(portable).transpose()?.unwrap_or(Json::Null),
        bytes: payload.len(),
    };
    let header = serde_json::to_vec(&header).map_err(|e| e.to_string())?;
    if header.len() > MAX_HEADER {
        return Err("model metadata exceeds 1 MiB".into());
    }
    let mut blob = PREFIX.to_vec();
    blob.extend((header.len() as u32).to_le_bytes());
    blob.extend(header);
    blob.extend(payload);
    blob.extend(content_id(&blob).as_bytes());
    Ok(blob.into())
}
fn parse(blob: &Bytes) -> Result<(Header, &[u8])> {
    if blob.len() < PREFIX.len() + 68 || blob.len() > session::MAX_BYTES {
        return Err("invalid model bundle size".into());
    }
    let (body, checksum) = blob.as_slice().split_at(blob.len() - 64);
    if content_id(body).as_bytes() != checksum {
        return Err("model bundle checksum mismatch".into());
    }
    let mut body = body
        .strip_prefix(PREFIX)
        .ok_or("unsupported inference profile")?;
    let n = u32::from_le_bytes(take(&mut body)?) as usize;
    if n > MAX_HEADER || n > body.len() {
        return Err("invalid model header size".into());
    }
    let (header, payload) = body.split_at(n);
    let header: Header = serde_json::from_slice(header).map_err(|e| e.to_string())?;
    if header.bytes != payload.len() || header.stdlib != standard::REVISION {
        return Err("incompatible bundle length or standard library".into());
    }
    Ok((header, payload))
}
pub fn inspect(blob: &Bytes) -> Result<Json> {
    let (h, _) = parse(blob)?;
    Ok(
        json!({"kind":"inference bundle","profile":"ebo-inference/1/le","sha256":content_id(blob.as_slice()),"metadata":h}),
    )
}
pub(super) fn restore(template: &Value, contract: &Value, blob: &Bytes) -> Result<Value> {
    let (header, mut bytes) = parse(blob)?;
    if header.contract != portable(contract)? {
        return Err(
            "incompatible model contract (feature definitions, defaults, code or numerical policy)"
                .into(),
        );
    }
    let p = Params::new(template)?;
    if header.layout != layout(&p)? {
        return Err("incompatible model parameter names, precision, shape or axes".into());
    }
    let restored = p.decode(&mut bytes, None)?.value(0)?;
    if !bytes.is_empty() {
        return Err("extra model weights".into());
    }
    Ok(restored)
}
