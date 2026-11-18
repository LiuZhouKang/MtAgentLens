// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 eunomia-bpf org.

//! Web server module for serving embedded frontend assets
//!
//! This module provides functionality to embed the Next.js frontend build artifacts
//! directly into the Rust binary and serve them via HTTP.

pub mod agents;
pub mod api_types;
pub mod assets;
pub mod calls;
pub mod live_sse;
pub mod retention;
pub mod telemetry;
pub mod web;

pub use web::WebServer;

// #[cfg(test)]
// mod test_assets;
// #[cfg(test)]
// mod test_web;
// #[cfg(test)]
// mod test_integration;
