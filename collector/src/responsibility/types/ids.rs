// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

use serde::{Deserialize, Serialize};

// ═══ ProcessId: Composite key preventing PID reuse ═══

#[derive(Debug, Clone, Copy, Hash, Eq, PartialEq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ProcessId {
    pub pid: u32,
    pub start_time_ns: u64,
}

impl ProcessId {
    pub fn new(pid: u32, start_time_ns: u64) -> Self {
        Self { pid, start_time_ns }
    }
}

// ═══ Newtype ID macro ═══

macro_rules! newtype_id {
    ($name:ident) => {
        #[derive(Debug, Clone, Hash, Eq, PartialEq, Serialize, Deserialize)]
        pub struct $name(pub String);

        impl $name {
            /// Time-ordered UUIDv7: the millisecond prefix keeps inserts into
            /// append-only telemetry tables near the B-tree tail. A random v4
            /// key costs about 6µs per row at 1GB (ADR-0029).
            pub fn new() -> Self {
                Self(uuid::Uuid::now_v7().to_string())
            }
            pub fn from(s: impl Into<String>) -> Self {
                Self(s.into())
            }
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                write!(f, "{}", self.0)
            }
        }

        impl std::ops::Deref for $name {
            type Target = str;
            fn deref(&self) -> &str {
                &self.0
            }
        }
    };
}

newtype_id!(AgentId);
newtype_id!(EventId);
newtype_id!(MessageId);
newtype_id!(TlsSessionId);
newtype_id!(SessionId);
newtype_id!(NodeId);
newtype_id!(EdgeId);
newtype_id!(EvidenceId);
newtype_id!(AlertId);
newtype_id!(TracebackId);
// ClaimId is NOT generated via newtype_id! — it has a custom deterministic
// constructor so that the same logical claim (same subject + policy +
// boundary + type) always maps to the same id across trigger cycles.
#[derive(Debug, Clone, Hash, Eq, PartialEq, Serialize, Deserialize)]
pub struct ClaimId(pub String);

impl ClaimId {
    /// Time-ordered ClaimId for cases where determinism isn't needed.
    pub fn new() -> Self {
        Self(uuid::Uuid::now_v7().to_string())
    }
    /// Deterministic ClaimId from the logical composite key.
    /// Same (subject, policy, boundary, claim_type) → same id every time.
    pub fn from_key(parts: &[&str]) -> Self {
        use std::collections::hash_map::DefaultHasher;
        use std::hash::{Hash, Hasher};
        let mut h = DefaultHasher::new();
        for p in parts {
            p.hash(&mut h);
        }
        Self(format!("claim:{:016x}", h.finish()))
    }
    pub fn from(s: impl Into<String>) -> Self {
        Self(s.into())
    }
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for ClaimId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::ops::Deref for ClaimId {
    type Target = str;
    fn deref(&self) -> &str {
        &self.0
    }
}
newtype_id!(PolicyId);
newtype_id!(IntentId);
newtype_id!(ActionId);
newtype_id!(BoundaryId);

#[cfg(test)]
mod tests {
    use super::*;

    /// IDs are persisted as the primary key of append-only telemetry tables,
    /// so their ordering decides B-tree write locality. A random UUIDv4 key
    /// costs about 6µs per row at 1GB; UUIDv7 keeps the same 128-bit identity
    /// format but sorts by creation time (ADR-0029).
    #[test]
    fn new_ids_are_time_ordered_uuid_v7() {
        let first = ActionId::new();
        std::thread::sleep(std::time::Duration::from_millis(2));
        let second = ActionId::new();

        let parsed = uuid::Uuid::parse_str(first.as_str()).expect("id must remain a UUID string");
        assert_eq!(parsed.get_version_num(), 7, "new ids must be UUIDv7");
        assert!(
            first.as_str() < second.as_str(),
            "ids created later must sort later: {first} !< {second}"
        );
    }

    #[test]
    fn claim_ids_without_a_key_are_also_ordered() {
        let parsed = uuid::Uuid::parse_str(ClaimId::new().as_str()).unwrap();
        assert_eq!(parsed.get_version_num(), 7);
    }

    /// Explicit ids keep working: replay and fixtures supply DB values, and
    /// `from_key` must stay deterministic.
    #[test]
    fn explicit_and_derived_ids_are_unchanged() {
        assert_eq!(ActionId::from("abc").as_str(), "abc");
        assert_eq!(
            ClaimId::from_key(&["a", "b"]).as_str(),
            ClaimId::from_key(&["a", "b"]).as_str()
        );
        assert!(
            ClaimId::from_key(&["a", "b"])
                .as_str()
                .starts_with("claim:")
        );
    }
}
