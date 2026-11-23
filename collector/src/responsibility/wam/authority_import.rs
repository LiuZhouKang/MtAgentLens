// SPDX-License-Identifier: Apache-2.0 OR MIT
//!
//! Signed S2 authority-snapshot import.
//!
//! Passive S0/S1 capture cannot supply an authority snapshot. This module
//! accepts only an envelope whose HMAC-SHA256 signature verifies with a key
//! provisioned out-of-band; an unsigned or tampered file is rejected, never
//! treated as "no authority" silently.

use super::AuthoritySnapshot;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const AUTHORITY_ENVELOPE_SCHEMA: &str = "mtagentlens.authority-snapshot-envelope/v1";
pub const AUTHORITY_PATH_ENV: &str = "MTAGENTLENS_AUTHORITY_SNAPSHOT";
pub const AUTHORITY_KEY_ENV: &str = "MTAGENTLENS_AUTHORITY_KEY";
pub const AUTHORITY_KEY_ID_ENV: &str = "MTAGENTLENS_AUTHORITY_KEY_ID";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SignedAuthoritySnapshot {
    pub schema: String,
    #[serde(default)]
    pub key_id: Option<String>,
    pub snapshot: AuthoritySnapshot,
    /// Lowercase hex HMAC-SHA256 over the canonical `snapshot` JSON.
    pub signature_hex: String,
}

/// HMAC-SHA256 with the SHA-256 dependency already used by the collector.
pub fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut normalized = [0u8; BLOCK];
    if key.len() > BLOCK {
        let digest = Sha256::digest(key);
        normalized[..32].copy_from_slice(&digest);
    } else {
        normalized[..key.len()].copy_from_slice(key);
    }
    let mut inner_pad = [0x36u8; BLOCK];
    let mut outer_pad = [0x5cu8; BLOCK];
    for index in 0..BLOCK {
        inner_pad[index] ^= normalized[index];
        outer_pad[index] ^= normalized[index];
    }
    let mut inner = Sha256::new();
    inner.update(inner_pad);
    inner.update(message);
    let inner_digest = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(outer_pad);
    outer.update(inner_digest);
    outer.finalize().into()
}

fn decode_hex(value: &str) -> Result<Vec<u8>, String> {
    let value = value.trim();
    if value.len() % 2 != 0 {
        return Err("authority key has odd hex length".into());
    }
    let mut bytes = Vec::with_capacity(value.len() / 2);
    for pair in value.as_bytes().chunks(2) {
        let text = std::str::from_utf8(pair).map_err(|_| "authority key is not ASCII")?;
        let byte = u8::from_str_radix(text, 16).map_err(|_| "authority key is not hex")?;
        bytes.push(byte);
    }
    Ok(bytes)
}

fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    let mut diff = 0u8;
    for (a, b) in left.iter().zip(right) {
        diff |= a ^ b;
    }
    diff == 0
}

/// Verify a signed envelope and return the snapshot.
pub fn verify_signed_authority(
    envelope: &SignedAuthoritySnapshot,
    key: &[u8],
    expected_key_id: Option<&str>,
) -> Result<AuthoritySnapshot, String> {
    if envelope.schema != AUTHORITY_ENVELOPE_SCHEMA {
        return Err(format!(
            "unsupported authority envelope schema {}",
            envelope.schema
        ));
    }
    if let Some(expected) = expected_key_id
        && envelope.key_id.as_deref() != Some(expected)
    {
        return Err("authority key_id mismatch".into());
    }
    if envelope.snapshot.version.trim().is_empty() {
        return Err("authority snapshot has empty version".into());
    }
    let canonical = serde_json::to_vec(&envelope.snapshot)
        .map_err(|error| format!("authority snapshot is not serializable: {error}"))?;
    let expected = hmac_sha256(key, &canonical);
    let provided = decode_hex(&envelope.signature_hex)?;
    if !constant_time_eq(&provided, &expected) {
        return Err("authority snapshot signature mismatch".into());
    }
    Ok(envelope.snapshot.clone())
}

/// Build a signed envelope (used by tests and the signing runbook step).
pub fn sign_authority_snapshot(
    snapshot: &AuthoritySnapshot,
    key: &[u8],
    key_id: Option<&str>,
) -> Result<String, String> {
    let canonical = serde_json::to_vec(snapshot)
        .map_err(|error| format!("authority snapshot is not serializable: {error}"))?;
    let signature = hmac_sha256(key, &canonical);
    let envelope = SignedAuthoritySnapshot {
        schema: AUTHORITY_ENVELOPE_SCHEMA.into(),
        key_id: key_id.map(str::to_string),
        snapshot: snapshot.clone(),
        signature_hex: hex::encode(signature),
    };
    serde_json::to_string_pretty(&envelope)
        .map_err(|error| format!("authority envelope is not serializable: {error}"))
}

/// Load `MTAGENTLENS_AUTHORITY_SNAPSHOT` if configured.
///
/// A configured path with a missing/invalid key or bad signature is a hard
/// error: the caller must not silently continue as passive-only.
pub fn load_authority_from_env() -> Result<Option<AuthoritySnapshot>, String> {
    let Some(path) = std::env::var_os(AUTHORITY_PATH_ENV) else {
        return Ok(None);
    };
    let path = path.to_string_lossy().to_string();
    let key_hex = std::env::var(AUTHORITY_KEY_ENV)
        .map_err(|_| format!("{AUTHORITY_PATH_ENV} set but {AUTHORITY_KEY_ENV} is missing"))?;
    let key = decode_hex(&key_hex)?;
    let expected_key_id = std::env::var(AUTHORITY_KEY_ID_ENV).ok();
    let text = std::fs::read_to_string(&path)
        .map_err(|error| format!("cannot read authority snapshot {path}: {error}"))?;
    let envelope: SignedAuthoritySnapshot = serde_json::from_str(&text)
        .map_err(|error| format!("invalid authority envelope {path}: {error}"))?;
    verify_signed_authority(&envelope, &key, expected_key_id.as_deref())
        .map(Some)
        .map_err(|error| format!("authority snapshot rejected: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::responsibility::wam::{AuthorityDecision, AuthorityEntry};

    fn snapshot() -> AuthoritySnapshot {
        AuthoritySnapshot {
            version: "authz-test-v1".into(),
            issued_at_iso: Some("2026-11-16T00:00:00Z".into()),
            default_decision: AuthorityDecision::Unknown,
            entries: vec![AuthorityEntry {
                subject: "agent:A".into(),
                action: "file.read".into(),
                resource: "/tmp/secret.txt".into(),
                decision: AuthorityDecision::Forbidden,
            }],
        }
    }

    #[test]
    fn signed_authority_verifies_and_rejects_tampering() {
        let key = [7u8; 32];
        let text = sign_authority_snapshot(&snapshot(), &key, Some("k1")).unwrap();
        let envelope: SignedAuthoritySnapshot = serde_json::from_str(&text).unwrap();
        let verified = verify_signed_authority(&envelope, &key, Some("k1")).unwrap();
        assert_eq!(verified, snapshot());

        assert!(verify_signed_authority(&envelope, &[8u8; 32], Some("k1")).is_err());
        let mut tampered = envelope.clone();
        tampered.snapshot.default_decision = AuthorityDecision::Allowed;
        assert!(verify_signed_authority(&tampered, &key, Some("k1")).is_err());
        assert!(verify_signed_authority(&envelope, &key, Some("other-key")).is_err());
    }

    /// Cross-check with the Python envelope signer
    /// (scripts/evaluation/sign_authority_envelope.py, Round 139-140).
    ///
    /// The Python tool must produce a signature byte-identical to the Rust
    /// signer (canonical snapshot JSON == serde_json::to_vec, field order and
    /// no extra whitespace). This test embeds an envelope produced by the
    /// Python tool and asserts the collector verifies it with the same key —
    /// if the canonical forms diverged the signature would be rejected.
    #[test]
    fn python_generated_envelope_verifies() {
        let key = [7u8; 32];
        let envelope = SignedAuthoritySnapshot {
            schema: AUTHORITY_ENVELOPE_SCHEMA.into(),
            key_id: Some("k1".into()),
            snapshot: AuthoritySnapshot {
                version: "authz-python-crosscheck-v1".into(),
                issued_at_iso: Some("2026-11-20T00:00:00Z".into()),
                default_decision: AuthorityDecision::Unknown,
                entries: vec![AuthorityEntry {
                    subject: "agent:assistant".into(),
                    action: "file.write".into(),
                    resource: "/workspace/secret.txt".into(),
                    decision: AuthorityDecision::Forbidden,
                }],
            },
            signature_hex: "e6b35d3e27902529dd88fd21f7c036e3e81e0dea628c23de31f45dfab733d112"
                .into(),
        };
        let verified = verify_signed_authority(&envelope, &key, Some("k1"))
            .expect("Python-signed envelope must verify: canonical JSON must match serde_json");
        assert_eq!(verified.entries[0].decision, AuthorityDecision::Forbidden);
    }
}
