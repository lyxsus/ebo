//! One-use host authorization. The host reconstructs the exact expected
//! statement from current local state. Only the detached proof comes from
//! the claimant. This module never chooses an issuer, key, clock or store.
use super::receipt::Selection;

/// One bounded operation, with every field fixed by the host.
/// Use the map-bound selection for sparse ordinal domains.
#[derive(Clone, Copy)]
pub struct Grant<'a> {
    pub selection: Selection<'a>,
    pub scope: &'a str,
    pub operation: &'a str,
    /// Commitment to the exact ordered action plan and artifact bindings.
    pub action: [u8; 32],
    pub actions: u64,
    pub valid_from: u64,
    pub expires: u64,
    pub nonce: [u8; 32],
    pub permit: bool,
}

#[derive(Debug, PartialEq, Eq)]
pub enum Refusal {
    Denied,
    Limit,
    Stale,
    Revoked,
    Unauthenticated,
    Replayed,
    Unavailable,
}

/// Independently selected local constraints. Times are Unix seconds.
pub struct Policy {
    pub enabled: bool,
    pub max_actions: u64,
    pub now: u64,
}

impl Grant<'_> {
    /// Compact, fixed-position UTF-8 JSON. Byte arrays are integer arrays.
    /// The issuer and verifier must use the same version and encoding.
    pub fn statement(&self) -> Result<Vec<u8>, Refusal> {
        let s = self.selection;
        if [
            s.authority,
            s.source,
            s.revision,
            s.selector,
            s.mode,
            self.scope,
            self.operation,
        ]
        .iter()
        .any(|text| text.is_empty())
        {
            return Err(Refusal::Denied);
        }
        serde_json::to_vec(&(
            "ebo:host-grant:1",
            (
                s.authority,
                s.source,
                s.revision,
                s.selector,
                s.mode,
                s.policy,
                s.observation,
                s.count,
            ),
            self.scope,
            self.operation,
            self.action,
            self.actions,
            self.valid_from,
            self.expires,
            self.nonce,
            self.permit,
        ))
        .map_err(|_| Refusal::Unavailable)
    }

    /// The host supplies both callbacks. Authenticate using a preconfigured
    /// issuer key only. The final callback must recheck live authority and
    /// validity and atomically consume (authority, nonce) before returning Ok.
    /// Do not retry a consumed grant after an uncertain application outcome.
    pub fn verify_once(
        &self,
        policy: &Policy,
        proof: &[u8],
        authenticate: impl FnOnce(&str, &[u8], &[u8]) -> bool,
        consume: impl FnOnce(&Grant<'_>) -> Result<(), Refusal>,
    ) -> Result<(), Refusal> {
        if !self.permit {
            return Err(Refusal::Denied);
        }
        if !policy.enabled {
            return Err(Refusal::Revoked);
        }
        if self.actions == 0 || self.actions > policy.max_actions {
            return Err(Refusal::Limit);
        }
        if policy.now < self.valid_from || policy.now >= self.expires {
            return Err(Refusal::Stale);
        }
        let statement = self.statement()?;
        if proof.is_empty() || !authenticate(self.selection.authority, &statement, proof) {
            return Err(Refusal::Unauthenticated);
        }
        consume(self)
    }
}
