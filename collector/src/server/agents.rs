// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! Read-only agent catalog endpoint.
//!
//! The response is static documentation compiled into the binary. It contains
//! no captured process, path, credential or payload data, so it is available
//! without an active run and is safe to cache. It is not an authentication or
//! coverage certificate.

use super::web::json_response;
use crate::framework::agents::{AGENT_CATALOG_SCHEMA, ProfileSet};
use http_body_util::Full;
use hyper::body::Bytes;
use hyper::{Response, StatusCode};
use serde_json::json;

pub(super) async fn serve_agent_catalog() -> Response<Full<Bytes>> {
    let catalog = ProfileSet::embedded().catalog();
    match serde_json::to_value(catalog) {
        Ok(value) => json_response(value),
        Err(_) => Response::builder()
            .status(StatusCode::INTERNAL_SERVER_ERROR)
            .header("Content-Type", "application/json")
            .body(Full::new(Bytes::from(
                json!({
                    "schema": AGENT_CATALOG_SCHEMA,
                    "error": "catalog_serialization_failed",
                })
                .to_string(),
            )))
            .unwrap(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use http_body_util::BodyExt;

    #[tokio::test]
    async fn catalog_endpoint_returns_static_profiles() {
        let response = serve_agent_catalog().await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response
                .headers()
                .get(hyper::header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok()),
            Some("application/json")
        );
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value["schema"], AGENT_CATALOG_SCHEMA);
        let profiles = value["profiles"].as_array().unwrap();
        assert!(profiles.len() >= 10);
        for profile in profiles {
            assert!(profile["id"].as_str().is_some_and(|id| !id.is_empty()));
            assert!(
                profile["limits"]
                    .as_array()
                    .is_some_and(|limits| !limits.is_empty())
            );
        }
        let text = String::from_utf8(body.to_vec()).unwrap();
        assert!(
            !text.contains("/home/"),
            "catalog must not leak local paths"
        );
    }
}
