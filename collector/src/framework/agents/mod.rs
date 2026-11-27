// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! Universal agent catalog and process-ancestry resolution.
//!
//! One embedded catalog describes known agent installations, their transport
//! and protocol coverage, tool dialect and honest limits. Adding a product is
//! a JSON entry plus a focused test, never a new pipeline. Resolution consumes
//! OS facts already present in the events artifact and returns an explicitly
//! scoped hint; it never authenticates an agent and never upgrades a protocol
//! observation into an identity or authorization claim.

pub mod profile;
pub mod resolver;

pub use profile::{
    AGENT_CATALOG_SCHEMA, AGENT_PROFILE_SCHEMA, AgentCatalog, AgentCatalogEntry, AgentProfile,
    CaptureCapability, EvidenceStatus, MatchKind, MatchRule, ProfileError, ProfileSet, TlsCapture,
};
pub use resolver::{
    AgentRef, MAX_ANCESTRY_DEPTH, MAX_PROCESS_RECORDS, MatchBasis, ProcessRecord, ProcessTable,
};

/// True when an executable path matches the embedded agent catalog.
pub fn is_agent_executable(path: &str) -> bool {
    ProfileSet::embedded().matches_executable(path)
}
