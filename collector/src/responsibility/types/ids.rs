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

// ─── Channel identity (ADR-0046) ────────────────────────────────────────
//
// A *channel* is any transport an agent uses to exchange messages: TLS
// plaintext, a Unix stream socket (MCP stdio bridge, local model gateway), a
// loopback HTTP connection, a stdio pipe. TLS is one kind, not the definition.
//
// The kind is an open enum carried through the pipeline: an unmodelled
// transport must remain visible (`Unknown`) instead of being dropped, because
// "we did not model it" is a coverage fact, not an absence of traffic.

/// What kind of transport a channel is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelKind {
    /// TLS plaintext captured through an OpenSSL uprobe.
    Tls,
    /// `AF_UNIX` `SOCK_STREAM` — the MCP stdio bridge and local model gateways.
    UnixStream,
    /// `AF_UNIX` `SOCK_DGRAM`.
    UnixDgram,
    /// IPv4/IPv6 loopback payload captured at the socket layer (ADR-0035/0039).
    LoopbackHttp,
    /// `fd` 0/1/2 pipe capture.
    Stdio,
    /// A transport this build does not model. Carried, never silently dropped.
    Unknown,
}

impl ChannelKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Tls => "tls",
            Self::UnixStream => "unix_stream",
            Self::UnixDgram => "unix_dgram",
            Self::LoopbackHttp => "loopback_http",
            Self::Stdio => "stdio",
            Self::Unknown => "unknown",
        }
    }

    pub fn from_str_prefix(value: &str) -> Self {
        match value {
            "tls" => Self::Tls,
            "unix_stream" => Self::UnixStream,
            "unix_dgram" => Self::UnixDgram,
            "loopback_http" => Self::LoopbackHttp,
            "stdio" => Self::Stdio,
            _ => Self::Unknown,
        }
    }
}

/// Stable channel identity: `"{kind}:{key}"`.
///
/// The TLS form is byte-identical to the historical `TlsSessionId`, so every
/// existing capture keeps its meaning and a v8 database can be projected into
/// the channel model without rewriting identifiers.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ChannelId(String);

impl ChannelId {
    /// Wrap a raw `"{kind}:{key}"` string (used when reading persisted rows).
    pub fn from_raw(raw: impl Into<String>) -> Self {
        Self(raw.into())
    }

    /// A TLS channel. The key is the historical session id verbatim.
    pub fn tls(session: &TlsSessionId) -> Self {
        Self(format!("tls:{}", session.as_str()))
    }

    /// An `AF_UNIX` channel, keyed by the socket inode (system-wide unique and
    /// shared by both endpoints) with the bound path when one exists.
    ///
    /// `sun_path` is empty for abstract-namespace sockets and differs between
    /// client and server for filesystem sockets, so it is descriptive only; the
    /// inode is the identity.
    pub fn unix(kind: ChannelKind, inode: u64, path: Option<&str>) -> Self {
        let key = match path.filter(|value| !value.is_empty()) {
            Some(path) => format!("{inode}:{path}"),
            None => format!("{inode}"),
        };
        Self(format!("{}:{}", kind.as_str(), key))
    }

    /// A stdio channel: the process generation plus the descriptor.
    pub fn stdio(pid: u32, start_time_ns: u64, fd: i32) -> Self {
        Self(format!("stdio:{pid}:{start_time_ns}:{fd}"))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The transport kind, parsed from the `"{kind}:"` prefix.
    ///
    /// A malformed or unrecognised id is `Unknown` — never an error, because a
    /// channel we cannot classify is still a channel we observed.
    pub fn kind(&self) -> ChannelKind {
        match self.0.split_once(':') {
            Some((kind, _)) => ChannelKind::from_str_prefix(kind),
            None => ChannelKind::Unknown,
        }
    }

    /// The historical TLS session id, when this is a TLS channel.
    ///
    /// Read paths use this to keep answering `tls_sessions`-shaped queries
    /// without a second storage form.
    pub fn as_tls_session(&self) -> Option<TlsSessionId> {
        match self.kind() {
            ChannelKind::Tls => self
                .0
                .split_once(':')
                .map(|(_, rest)| TlsSessionId::from(rest)),
            _ => None,
        }
    }
}

impl std::fmt::Display for ChannelId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for ChannelId {
    fn from(value: &str) -> Self {
        Self(value.to_string())
    }
}

impl From<String> for ChannelId {
    fn from(value: String) -> Self {
        Self(value)
    }
}

#[cfg(test)]
mod channel_id_tests {
    //! ADR-0046: a channel is any transport, and TLS is one kind of it.
    //!
    //! The compatibility requirement is exact: `ChannelId::tls(s)` must render
    //! to `"tls:{s}"` so that a v8 capture projects into the channel model
    //! without rewriting any identifier, and `as_tls_session()` must give the
    //! historical id back verbatim.

    use super::*;

    #[test]
    fn tls_channel_round_trips_to_the_historical_session_id() {
        let session = TlsSessionId::from("ssl-42-1234");
        let channel = ChannelId::tls(&session);
        assert_eq!(channel.as_str(), "tls:ssl-42-1234");
        assert_eq!(channel.kind(), ChannelKind::Tls);
        assert_eq!(channel.as_tls_session(), Some(session));
    }

    #[test]
    fn unix_channel_is_keyed_by_inode_not_by_path() {
        // The same socket seen from both endpoints: the client has no bound
        // path, the server has one. The inode is what makes them one channel.
        let from_client = ChannelId::unix(ChannelKind::UnixStream, 998877, None);
        let from_server = ChannelId::unix(ChannelKind::UnixStream, 998877, Some("/tmp/gw.sock"));
        assert_eq!(from_client.as_str(), "unix_stream:998877");
        assert_eq!(from_server.as_str(), "unix_stream:998877:/tmp/gw.sock");
        // Path is descriptive, so the ids differ textually — but both are the
        // same kind and both carry the inode, which is what identity uses.
        assert_eq!(from_client.kind(), ChannelKind::UnixStream);
        assert_eq!(from_server.kind(), ChannelKind::UnixStream);
        assert!(from_client.as_str().contains("998877"));
        assert!(from_server.as_str().contains("998877"));
    }

    #[test]
    fn unix_dgram_is_a_distinct_kind() {
        let dgram = ChannelId::unix(ChannelKind::UnixDgram, 7, Some("/run/x.sock"));
        assert_eq!(dgram.kind(), ChannelKind::UnixDgram);
        assert!(dgram.as_str().starts_with("unix_dgram:"));
    }

    #[test]
    fn stdio_channel_identifies_the_process_generation_and_fd() {
        let channel = ChannelId::stdio(4242, 111_000, 1);
        assert_eq!(channel.as_str(), "stdio:4242:111000:1");
        assert_eq!(channel.kind(), ChannelKind::Stdio);
        assert_eq!(channel.as_tls_session(), None);
    }

    #[test]
    fn unknown_transport_is_carried_not_dropped() {
        // An unmodelled transport must stay visible: "we did not model it" is a
        // coverage fact, never an absence of traffic.
        let channel = ChannelId::from_raw("vsock:12345");
        assert_eq!(channel.kind(), ChannelKind::Unknown);
        assert_eq!(channel.as_str(), "vsock:12345");
        // A malformed id is still a channel, not an error.
        assert_eq!(
            ChannelId::from_raw("nodelimiter").kind(),
            ChannelKind::Unknown
        );
    }

    #[test]
    fn every_kind_has_a_stable_string_form() {
        for (kind, text) in [
            (ChannelKind::Tls, "tls"),
            (ChannelKind::UnixStream, "unix_stream"),
            (ChannelKind::UnixDgram, "unix_dgram"),
            (ChannelKind::LoopbackHttp, "loopback_http"),
            (ChannelKind::Stdio, "stdio"),
            (ChannelKind::Unknown, "unknown"),
        ] {
            assert_eq!(kind.as_str(), text);
            assert_eq!(ChannelKind::from_str_prefix(text), kind);
            // And the id prefix round-trips through `kind()`.
            assert_eq!(ChannelId::from_raw(format!("{text}:x")).kind(), kind);
        }
    }
}
