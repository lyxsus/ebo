//! Local, exact-order verification against a host-owned observation.
//!
//! This only compares bindings. The host must independently resolve the
//! current selection, authenticate its decision and reconstruct the record
//! from the pinned observation. A matching packet cannot establish origin.
use sha2::{Digest, Sha256};

/// Out-of-band lookup key. Text fields are opaque exact identifiers.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Selection<'a> {
    pub authority: &'a str,
    pub source: &'a str,
    pub revision: &'a str,
    pub selector: &'a str,
    pub mode: &'a str,
    /// Commits to the versioned policy, implementation and limits.
    pub policy: [u8; 32],
    /// Commits to the immutable event, reader output, scopes and ordinal map.
    pub observation: [u8; 32],
    pub count: usize,
}

/// The issuer's exact accepted decision, obtained outside the candidate.
pub struct Binding<'a> {
    pub selection: Selection<'a>,
    /// Original ordinal for each output rank.
    pub order: &'a [usize],
    pub record_sha256: [u8; 32],
    pub packet_sha256: [u8; 32],
}

/// The host must reject incomplete, conflicting or unauthenticated lookups.
pub enum Decision<'a> {
    Accepted(Binding<'a>),
    Refused,
    Unavailable,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    Selection,
    Refused,
    Unavailable,
    Limit,
    Order,
    Record,
    Packet,
}

/// Check one local receipt without acquiring a source or granting access.
/// Only the host supplies the expected selection, lookup and resource bounds.
/// The record must be the verified reconstruction, never a submitted digest.
/// A successful comparison has no lifetime beyond the pinned host snapshot.
pub fn verify<'a>(
    expected: Selection<'_>,
    lookup: impl FnOnce(Selection<'_>) -> Decision<'a>,
    claimed: Selection<'_>,
    order: &[usize],
    record: &[u8],
    packet: &[u8],
    limits: Limits,
) -> Result<(), Error> {
    if expected != claimed
        || [
            expected.authority,
            expected.source,
            expected.revision,
            expected.selector,
            expected.mode,
        ]
        .iter()
        .any(|s| s.is_empty())
    {
        return Err(Error::Selection);
    }
    if expected.count > limits.ordinals
        || record.len() > limits.record_bytes
        || packet.len() > limits.packet_bytes
    {
        return Err(Error::Limit);
    }
    let binding = match lookup(expected) {
        Decision::Accepted(binding) => binding,
        Decision::Refused => return Err(Error::Refused),
        Decision::Unavailable => return Err(Error::Unavailable),
    };
    if binding.selection != expected {
        return Err(Error::Selection);
    }
    if order.len() != expected.count || order != binding.order {
        return Err(Error::Order);
    }
    let mut seen = Vec::new();
    seen.try_reserve_exact(order.len())
        .map_err(|_| Error::Limit)?;
    seen.resize(order.len(), false);
    for &ordinal in order {
        let slot = seen.get_mut(ordinal).ok_or(Error::Order)?;
        if std::mem::replace(slot, true) {
            return Err(Error::Order);
        }
    }
    if <[u8; 32]>::from(Sha256::digest(record)) != binding.record_sha256 {
        return Err(Error::Record);
    }
    if <[u8; 32]>::from(Sha256::digest(packet)) != binding.packet_sha256 {
        return Err(Error::Packet);
    }
    Ok(())
}

#[derive(Clone, Copy)]
pub struct Limits {
    pub ordinals: usize,
    pub record_bytes: usize,
    pub packet_bytes: usize,
}

/// A single ordered domain of original, possibly wider-than-machine ordinals.
/// Construct from the independently captured inventory, never from rank order.
pub struct OrdinalMap<'a> {
    table: &'a [&'a str],
    digest: [u8; 32],
}

impl<'a> OrdinalMap<'a> {
    /// Hash compact JSON [scheme, [decimal strings...]]. The host pins the
    /// scheme and both bounds. The restricted alphabet needs no JSON escapes.
    pub fn new(
        scheme: &str,
        table: &'a [&'a str],
        max_count: usize,
        max_digits: usize,
    ) -> Result<Self, Error> {
        if scheme.is_empty()
            || !scheme
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.:".contains(&b))
        {
            return Err(Error::Selection);
        }
        if table.len() > max_count {
            return Err(Error::Limit);
        }
        let mut hash = Sha256::new();
        hash.update(b"[\"");
        hash.update(scheme);
        hash.update(b"\",[");
        for (i, &id) in table.iter().enumerate() {
            if id.len() > max_digits {
                return Err(Error::Limit);
            }
            if id.is_empty()
                || (id.len() > 1 && id.starts_with('0'))
                || !id.bytes().all(|b| b.is_ascii_digit())
            {
                return Err(Error::Order);
            }
            if i != 0 {
                let prev = table[i - 1];
                if (prev.len(), prev) >= (id.len(), id) {
                    return Err(Error::Order);
                }
                hash.update(b",");
            }
            hash.update(b"\"");
            hash.update(id);
            hash.update(b"\"");
        }
        hash.update(b"]]");
        Ok(Self {
            table,
            digest: hash.finalize().into(),
        })
    }

    pub fn digest(&self) -> [u8; 32] {
        self.digest
    }

    /// Bind once to the base observation. The authenticated decision must
    /// already carry this combined commitment before any candidate arrives.
    pub fn bind<'s>(&self, mut base: Selection<'s>) -> Result<Selection<'s>, Error> {
        if base.count != self.table.len() {
            return Err(Error::Selection);
        }
        base.observation = Sha256::new()
            .chain_update(b"ebo:ordered-observation:v1\0")
            .chain_update(base.observation)
            .chain_update(self.digest)
            .finalize()
            .into();
        Ok(base)
    }

    /// Return the exact rank-to-source permutation, without parsing an ID
    /// into a machine integer. Exact string lookup also rejects numeric aliases.
    pub fn dense(&self, original: &[&str]) -> Result<Vec<usize>, Error> {
        if original.len() != self.table.len() {
            return Err(Error::Order);
        }
        let mut order = Vec::new();
        order
            .try_reserve_exact(original.len())
            .map_err(|_| Error::Limit)?;
        let mut seen = vec![false; original.len()];
        for &id in original {
            let i = self
                .table
                .binary_search_by(|&s| (s.len(), s).cmp(&(id.len(), id)))
                .map_err(|_| Error::Order)?;
            if std::mem::replace(&mut seen[i], true) {
                return Err(Error::Order);
            }
            order.push(i);
        }
        Ok(order)
    }
}
