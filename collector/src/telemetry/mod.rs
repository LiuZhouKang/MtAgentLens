// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! Telemetry projection: events artifact -> run-scoped sessions/spans/rows.
//! This is a read model; raw facts stay in the artifact.

pub mod attributes;
pub mod cache;
pub(crate) mod ingest;
pub(crate) mod metrics;
pub mod model;
pub mod otlp;
pub mod pricing;
pub mod projection;
pub(crate) mod runtime;

pub use cache::ProjectionCache;
pub use model::*;
pub use projection::{ProjectedRun, empty_projection, project_events, trace_id_for};
pub(crate) use runtime::{ProjectionStatus, projection_status};
