//! Explicit, versioned identities for source and authority-bearing artifacts.
//!
//! Identity constructors hash the representation supplied by the caller. They
//! do not normalize syntax or infer semantic/graph equivalence. No digest
//! establishes review, admission, or current authority.
use sha2::{Digest, Sha256};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdentityError {
    UnsupportedCanonicalization,
    EmptyField,
    UnsupportedRepresentation,
    InvalidRepresentation,
    WrongRole,
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Identity {
    contract: &'static str,
    digest: [u8; 32],
}

impl Identity {
    fn derive(contract: &'static str, fields: &[&[u8]]) -> Self {
        let mut hash = Sha256::new();
        hash.update(b"ebo-identity/1\0");
        put(&mut hash, contract.as_bytes());
        for field in fields {
            put(&mut hash, field);
        }
        Self {
            contract,
            digest: hash.finalize().into(),
        }
    }

    pub fn contract(&self) -> &'static str {
        self.contract
    }

    pub fn digest(&self) -> &[u8; 32] {
        &self.digest
    }

    pub fn hex(&self) -> String {
        self.digest.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Identity of exact artifact bytes.
    pub fn artifact(bytes: &[u8]) -> Self {
        Self::derive("artifact-bytes/1", &[bytes])
    }

    /// Identity of the exact source representation, including whitespace.
    pub fn source(source: &[u8]) -> Self {
        Self::derive("source-bytes/1", &[source])
    }

    /// Exact verified scalar program wire. Verification checks the source pin
    /// and ABI policy. Even equivalent JSON encodings retain distinct identities.
    pub fn semantic_expression(
        contract: &str,
        source: &str,
        representation: &[u8],
    ) -> Result<Self, IdentityError> {
        if contract != ebo_code::FORMAT {
            return Err(IdentityError::UnsupportedRepresentation);
        }
        ebo_code::verify(source, representation)
            .map_err(|_| IdentityError::InvalidRepresentation)?;
        Ok(Self::derive(ebo_code::FORMAT, &[representation]))
    }

    /// No graph canonicalizer is currently verified by this module.
    pub fn graph(_contract: &str, _representation: &[u8]) -> Result<Self, IdentityError> {
        Err(IdentityError::UnsupportedCanonicalization)
    }

    /// Stable identity for a reviewed skill family and its contract. Learned
    /// artifact bytes are deliberately excluded.
    pub fn skill(
        family: &str,
        contract_revision: &str,
        reviewed_contract: &[u8],
    ) -> Result<Self, IdentityError> {
        if family.trim().is_empty()
            || contract_revision.trim().is_empty()
            || reviewed_contract.is_empty()
        {
            return Err(IdentityError::EmptyField);
        }
        Ok(Self::derive(
            "skill-contract/2",
            &[
                family.as_bytes(),
                contract_revision.as_bytes(),
                reviewed_contract,
            ],
        ))
    }

    /// Concrete artifact identity scoped to the approved skill contract.
    pub fn skill_artifact(skill: &Identity, artifact_bytes: &[u8]) -> Result<Self, IdentityError> {
        if skill.contract != "skill-contract/2" {
            return Err(IdentityError::WrongRole);
        }
        Ok(Self::derive(
            "skill-artifact/1",
            &[skill.contract.as_bytes(), &skill.digest, artifact_bytes],
        ))
    }

    /// Grant binds authority, scope, revision, and the particular artifact.
    pub fn grant(
        authority: &str,
        scope: &str,
        revision: &str,
        artifact: &Identity,
    ) -> Result<Self, IdentityError> {
        if !matches!(artifact.contract, "artifact-bytes/1" | "skill-artifact/1") {
            return Err(IdentityError::WrongRole);
        }
        if authority.trim().is_empty() || scope.trim().is_empty() || revision.trim().is_empty() {
            return Err(IdentityError::EmptyField);
        }
        Ok(Self::derive(
            "grant/1",
            &[
                authority.as_bytes(),
                scope.as_bytes(),
                revision.as_bytes(),
                artifact.contract.as_bytes(),
                &artifact.digest,
            ],
        ))
    }

    /// Receipt binds one invocation and its ordered dependency identities.
    pub fn receipt(invocation: &[u8], dependencies: &[Identity]) -> Self {
        let mut hash = Sha256::new();
        hash.update(b"ebo-identity/1\0");
        put(&mut hash, b"receipt/1");
        put(&mut hash, invocation);
        for dependency in dependencies {
            put(&mut hash, dependency.contract.as_bytes());
            put(&mut hash, &dependency.digest);
        }
        Self {
            contract: "receipt/1",
            digest: hash.finalize().into(),
        }
    }
}

fn put(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_le_bytes());
    hash.update(bytes);
}
