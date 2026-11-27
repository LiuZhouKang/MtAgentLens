// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! Versioned catalog of known agent tools and their observable capture paths.
//!
//! A profile is static documentation of an *installation family*, not an
//! authenticated identity and not a promise that a product build was verified.
//! It is embedded so a new agent is added in one reviewed JSON file; match
//! rules are conservative and every profile states its own limits.

use crate::framework::analyzers::call_observation::CallProtocol;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::sync::OnceLock;

pub const AGENT_PROFILE_SCHEMA: &str = "mtagentlens.agent-profiles/v1";
pub const AGENT_CATALOG_SCHEMA: &str = "mtagentlens.agent-catalog/v1";

/// Interpreters and shells whose `comm` cannot identify one agent product.
/// A `comm` rule for these names would turn every Node/Python process into a
/// specific product claim, so the embedded catalog rejects them.
const GENERIC_COMM: &[&str] = &[
    "node",
    "nodejs",
    "python",
    "python3",
    "bun",
    "deno",
    "java",
    "electron",
    "code",
    "sh",
    "bash",
    "zsh",
    "dash",
    "mainthread",
];

/// How (or whether) this runtime's TLS bytes can reach the OpenSSL uprobes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TlsCapture {
    /// Shared or exported OpenSSL `SSL_read`/`SSL_write` symbols.
    #[serde(rename = "openssl_uprobe")]
    OpensslUprobe,
    /// Plain HTTP only; TLS is not visible for this runtime.
    #[serde(rename = "plain_http_only")]
    PlainHttpOnly,
    /// Chromium/BoringSSL is linked into the binary; not visible.
    #[serde(rename = "blind_boring_ssl")]
    BlindBoringSsl,
    /// Static BoringSSL without symbols, reachable through a reviewed
    /// byte-pattern scan plus file-offset uprobes (see ADR-0020).
    #[serde(rename = "boring_ssl_pattern")]
    BoringSslPattern,
    /// Pure-Rust TLS; no OpenSSL symbols.
    #[serde(rename = "blind_rustls")]
    BlindRustls,
    /// Go `crypto/tls`; no OpenSSL symbols.
    #[serde(rename = "blind_go_tls")]
    BlindGoTls,
    /// Runtime or linkage not established by available evidence.
    #[serde(rename = "unknown")]
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceStatus {
    /// Source or official documentation exists; no product run in this repo.
    Documented,
    /// The repository has synthetic protocol regressions for the listed wire families.
    ProtocolRegression,
    /// A real product run was recorded in a named environment. Reserved.
    ProductRunVerified,
    /// No first-hand evidence.
    Unknown,
}

/// Whether a capture path is established for the profile. `Verified` is
/// reserved for a recorded product run; the embedded catalog does not claim
/// one in this work package.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilityStatus {
    /// A documented mechanism exists; a product run was not recorded.
    Candidate,
    /// Official documentation or source states the capability.
    Documented,
    /// Evidence shows the mechanism cannot work for this runtime.
    Unsupported,
    /// No first-hand evidence.
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum MatchKind {
    #[serde(rename = "exe_basename")]
    ExeBasename,
    #[serde(rename = "exe_path_contains")]
    ExePathContains,
    #[serde(rename = "comm")]
    Comm,
    #[serde(rename = "argv_contains")]
    ArgvContains,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MatchRule {
    pub kind: MatchKind,
    pub value: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaptureCapability {
    pub tls: TlsCapture,
    pub stdio_mcp: CapabilityStatus,
    pub plain_http: CapabilityStatus,
    pub out_of_band: CapabilityStatus,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentProfile {
    pub id: String,
    pub display_name: String,
    pub vendor: String,
    pub runtime: String,
    pub capture: CaptureCapability,
    pub protocols: Vec<CallProtocol>,
    pub tool_dialect: String,
    /// Observed or documented tool names. A name is a semantic label, never
    /// proof of dispatch, execution or authorization.
    #[serde(default)]
    pub tools: Vec<String>,
    #[serde(rename = "match")]
    pub match_rules: Vec<MatchRule>,
    pub evidence: EvidenceStatus,
    pub limits: Vec<String>,
    pub sources: Vec<String>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct RawProfileSet {
    schema: String,
    profiles: Vec<AgentProfile>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfileError {
    InvalidJson(String),
    UnsupportedSchema { found: String },
    EmptyProfiles,
    DuplicateId(String),
    EmptyId,
    InvalidId(String),
    EmptyDisplayName(String),
    GenericCommRule { profile: String, value: String },
    EmptyMatchValue(String),
    NoProtocols(String),
    NoLimits(String),
}

impl std::fmt::Display for ProfileError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidJson(reason) => {
                write!(formatter, "agent profiles are not valid JSON: {reason}")
            }
            Self::UnsupportedSchema { found } => {
                write!(formatter, "unsupported agent profile schema: {found}")
            }
            Self::EmptyProfiles => write!(formatter, "agent profile catalog is empty"),
            Self::DuplicateId(id) => write!(formatter, "duplicate agent profile id: {id}"),
            Self::EmptyId => write!(formatter, "an agent profile has an empty id"),
            Self::InvalidId(id) => write!(
                formatter,
                "agent profile id must match [a-z0-9_]+, found: {id}"
            ),
            Self::EmptyDisplayName(id) => {
                write!(formatter, "agent profile {id} has no display name")
            }
            Self::GenericCommRule { profile, value } => write!(
                formatter,
                "agent profile {profile} uses the generic comm {value}; comm rules must identify one product"
            ),
            Self::EmptyMatchValue(id) => {
                write!(formatter, "agent profile {id} has an empty match value")
            }
            Self::NoProtocols(id) => write!(formatter, "agent profile {id} lists no protocol"),
            Self::NoLimits(id) => write!(formatter, "agent profile {id} states no limits"),
        }
    }
}

impl std::error::Error for ProfileError {}

#[derive(Debug)]
pub struct ProfileSet {
    profiles: Vec<AgentProfile>,
    /// Lazily compiled executable-match sets (see `executable_index`).
    executable_index: OnceLock<ExecutableIndex>,
}

#[derive(Debug, Default)]
struct ExecutableIndex {
    /// Exact executable basenames from `exe_basename` rules.
    basenames: HashSet<String>,
    /// The same basenames, matched as `name-*` / `name_*` variants.
    basename_prefixes: HashSet<String>,
    /// Substrings from `exe_path_contains` rules.
    path_fragments: HashSet<String>,
}

impl ProfileSet {
    /// Validate and construct a catalog from JSON text.
    pub fn from_json(text: &str) -> Result<Self, ProfileError> {
        let raw: RawProfileSet =
            serde_json::from_str(text).map_err(|err| ProfileError::InvalidJson(err.to_string()))?;
        if raw.schema != AGENT_PROFILE_SCHEMA {
            return Err(ProfileError::UnsupportedSchema { found: raw.schema });
        }
        if raw.profiles.is_empty() {
            return Err(ProfileError::EmptyProfiles);
        }

        let mut seen = HashSet::new();
        for profile in &raw.profiles {
            if profile.id.is_empty() {
                return Err(ProfileError::EmptyId);
            }
            if !profile.id.chars().all(|character| {
                character.is_ascii_lowercase() || character.is_ascii_digit() || character == '_'
            }) {
                return Err(ProfileError::InvalidId(profile.id.clone()));
            }
            if !seen.insert(profile.id.clone()) {
                return Err(ProfileError::DuplicateId(profile.id.clone()));
            }
            if profile.display_name.trim().is_empty() {
                return Err(ProfileError::EmptyDisplayName(profile.id.clone()));
            }
            for rule in &profile.match_rules {
                if rule.kind == MatchKind::Comm && GENERIC_COMM.contains(&rule.value.as_str()) {
                    return Err(ProfileError::GenericCommRule {
                        profile: profile.id.clone(),
                        value: rule.value.clone(),
                    });
                }
                if rule.value.trim().is_empty() {
                    return Err(ProfileError::EmptyMatchValue(profile.id.clone()));
                }
            }
            // A documented product must name at least one wire family. An
            // unknown product may name none rather than guess.
            if profile.protocols.is_empty() && profile.evidence != EvidenceStatus::Unknown {
                return Err(ProfileError::NoProtocols(profile.id.clone()));
            }
            if profile.limits.is_empty() {
                return Err(ProfileError::NoLimits(profile.id.clone()));
            }
        }

        Ok(Self {
            profiles: raw.profiles,
            executable_index: OnceLock::new(),
        })
    }

    /// The reviewed catalog compiled into the binary. The unit test below
    /// fails the build gate if this resource is invalid.
    pub fn embedded() -> &'static Self {
        static SET: OnceLock<ProfileSet> = OnceLock::new();
        SET.get_or_init(|| {
            Self::from_json(include_str!("profiles.json"))
                .expect("embedded agent profile catalog must stay valid")
        })
    }

    /// True when an executable path matches a reviewed profile's executable
    /// rules (path contains / basename). `comm` is intentionally not used:
    /// custom-named agent binaries (benchmark symlinks, renamed CLIs) are still
    /// the same product, and the executable fact is stronger than comm.
    pub fn matches_executable(&self, path: &str) -> bool {
        if path.is_empty() {
            return false;
        }
        let index = self.executable_index();
        let basename = path.rsplit('/').next().filter(|name| !name.is_empty());
        if let Some(name) = basename {
            // Exact basenames first: the common case is a direct hit.
            if index.basenames.contains(name) {
                return true;
            }
            // Variant basenames (`claude-a2`, `claude_helper`) match their
            // reviewed prefix. Checked without allocating a format string per
            // rule: this runs on every spawn and profiled at 2.5% of CPU.
            for prefix in &index.basename_prefixes {
                if let Some(rest) = name.strip_prefix(prefix.as_str()) {
                    if rest.starts_with('-') || rest.starts_with('_') {
                        return true;
                    }
                }
            }
        }
        index
            .path_fragments
            .iter()
            .any(|frag| path.contains(frag.as_str()))
    }

    /// Precompiled executable-match sets.
    ///
    /// Built once from the static catalog: the previous implementation walked
    /// every profile and every rule per call and allocated a `format!` string
    /// for each basename rule.
    fn executable_index(&self) -> &ExecutableIndex {
        self.executable_index.get_or_init(|| {
            let mut index = ExecutableIndex::default();
            for profile in &self.profiles {
                for rule in &profile.match_rules {
                    match rule.kind {
                        MatchKind::ExePathContains => {
                            index.path_fragments.insert(rule.value.clone());
                        }
                        MatchKind::ExeBasename => {
                            index.basenames.insert(rule.value.clone());
                            index.basename_prefixes.insert(rule.value.clone());
                        }
                        _ => {}
                    }
                }
            }
            index
        })
    }

    pub fn profiles(&self) -> &[AgentProfile] {
        &self.profiles
    }

    pub fn profile(&self, id: &str) -> Option<&AgentProfile> {
        self.profiles.iter().find(|profile| profile.id == id)
    }

    /// Public catalog: static documentation only, never captured data.
    pub fn catalog(&self) -> AgentCatalog<'_> {
        AgentCatalog {
            schema: AGENT_CATALOG_SCHEMA,
            profiles: self
                .profiles
                .iter()
                .map(|profile| AgentCatalogEntry {
                    id: &profile.id,
                    display_name: &profile.display_name,
                    vendor: &profile.vendor,
                    runtime: &profile.runtime,
                    capture: &profile.capture,
                    protocols: &profile.protocols,
                    tool_dialect: &profile.tool_dialect,
                    tools: &profile.tools,
                    match_rules: &profile.match_rules,
                    evidence: profile.evidence,
                    limits: &profile.limits,
                    sources: &profile.sources,
                })
                .collect(),
        }
    }
}

#[derive(Debug, Serialize)]
pub struct AgentCatalog<'a> {
    pub schema: &'static str,
    pub profiles: Vec<AgentCatalogEntry<'a>>,
}

#[derive(Debug, Serialize)]
pub struct AgentCatalogEntry<'a> {
    pub id: &'a str,
    pub display_name: &'a str,
    pub vendor: &'a str,
    pub runtime: &'a str,
    pub capture: &'a CaptureCapability,
    pub protocols: &'a [CallProtocol],
    pub tool_dialect: &'a str,
    pub tools: &'a [String],
    #[serde(rename = "match")]
    pub match_rules: &'a [MatchRule],
    pub evidence: EvidenceStatus,
    pub limits: &'a [String],
    pub sources: &'a [String],
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_catalog_is_valid_and_names_every_profile() {
        let set = ProfileSet::embedded();
        assert!(
            set.profiles().len() >= 10,
            "catalog should cover the common tools"
        );
        for profile in set.profiles() {
            assert_eq!(profile.id, profile.id.to_ascii_lowercase());
            assert!(!profile.limits.is_empty());
            assert!(
                !profile.protocols.is_empty() || profile.evidence == EvidenceStatus::Unknown,
                "documented profiles must name a protocol family"
            );
        }
        assert!(set.profile("claude_code").is_some());
        assert!(set.profile("openclaw").is_some());
        assert!(set.profile("codex_cli").is_some());
    }

    #[test]
    fn catalog_keeps_its_schema_and_does_not_export_capture_data() {
        let catalog = ProfileSet::embedded().catalog();
        let value = serde_json::to_value(&catalog).unwrap();
        assert_eq!(value["schema"], AGENT_CATALOG_SCHEMA);
        assert!(
            value["profiles"]
                .as_array()
                .is_some_and(|rows| !rows.is_empty())
        );
        let first = &value["profiles"][0];
        assert!(first["tools"].is_array(), "catalog entry is missing tools");
        for field in [
            "id",
            "display_name",
            "vendor",
            "runtime",
            "capture",
            "protocols",
            "tool_dialect",
            "match",
            "evidence",
            "limits",
        ] {
            assert!(!first[field].is_null(), "catalog entry is missing {field}");
        }
    }

    #[test]
    fn duplicate_ids_are_rejected() {
        let text = r#"{"schema":"mtagentlens.agent-profiles/v1","profiles":[
            {"id":"a","display_name":"A","vendor":"V","runtime":"rust",
             "capture":{"tls":"unknown","stdio_mcp":"unknown","plain_http":"unknown","out_of_band":"unknown"},
             "protocols":["mcp"],"tool_dialect":"a","match":[{"kind":"exe_basename","value":"a"}],
             "evidence":"documented","limits":["l"],"sources":[]},
            {"id":"a","display_name":"B","vendor":"V","runtime":"rust",
             "capture":{"tls":"unknown","stdio_mcp":"unknown","plain_http":"unknown","out_of_band":"unknown"},
             "protocols":["mcp"],"tool_dialect":"a","match":[{"kind":"exe_basename","value":"b"}],
             "evidence":"documented","limits":["l"],"sources":[]}]}"#;
        assert_eq!(
            ProfileSet::from_json(text).unwrap_err(),
            ProfileError::DuplicateId("a".into())
        );
    }

    #[test]
    fn generic_comm_rules_are_rejected() {
        let text = r#"{"schema":"mtagentlens.agent-profiles/v1","profiles":[
            {"id":"a","display_name":"A","vendor":"V","runtime":"node",
             "capture":{"tls":"unknown","stdio_mcp":"unknown","plain_http":"unknown","out_of_band":"unknown"},
             "protocols":["mcp"],"tool_dialect":"a","match":[{"kind":"comm","value":"node"}],
             "evidence":"documented","limits":["l"],"sources":[]}]}"#;
        assert!(matches!(
            ProfileSet::from_json(text).unwrap_err(),
            ProfileError::GenericCommRule { .. }
        ));
    }
}
