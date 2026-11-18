// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! Versioned telemetry attribute registry: the Rust view of the single
//! machine-readable source in `docs/contracts/telemetry-attributes.md`.
//!
//! The markdown file owns the registry (human table + fenced JSON block). This
//! module embeds that file at compile time and parses the JSON block, so the
//! exporter, tests and the Python contract gate all read one source. A missing
//! or malformed registry is a hard error: silently falling back to a hardcoded
//! table would let the wire drift from the documented contract.
//!
//! Pinned semantics: OTel GenAI semconv
//! `open-telemetry/semantic-conventions-genai@e6658f14c9d9ea0760825f029cb82e7673f48fab`
//! (no tag; everything `Development`), OTLP spec `1.11.1`, OpenInference npm
//! `2.17.0` / PyPI `0.1.44` (spec `7f295ae`), OTel semconv main `v1.45.0`.

use std::sync::OnceLock;

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Compiled-in registry source; the JSON block inside this markdown is the
/// single source of truth for every emitted attribute key.
pub const REGISTRY_DOC: &str = include_str!("../../../docs/contracts/telemetry-attributes.md");
pub const REGISTRY_BEGIN: &str = "<!-- BEGIN REGISTRY JSON -->";
pub const REGISTRY_END: &str = "<!-- END REGISTRY JSON -->";

pub const SCHEMA_VERSION: &str = "mtl-telemetry/1";
pub const TELEMETRY_SCOPE: &str = "io.mtagentlens.telemetry";
pub const IMPORTED_SCOPE: &str = "io.mtagentlens.imported";

/// One registered attribute. `requirement`, `emit_when`, `owner` and `since`
/// are descriptive; the gate enforces key/type/stability.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttributeSpec {
    pub key: String,
    #[serde(rename = "type")]
    pub value_type: String,
    pub stability: String,
    pub source: String,
    #[serde(default)]
    pub requirement: Option<String>,
    #[serde(default)]
    pub emit_when: Option<String>,
    #[serde(default)]
    pub owner: Option<String>,
    #[serde(default)]
    pub since: Option<String>,
}

/// A name that must never be emitted. `absent`/removed names, unclaimed
/// foreign semantics and spec-lag fields all land here with a reason.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForbiddenSpec {
    pub key: String,
    pub reason: String,
}

/// Parsed machine-readable registry document.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Registry {
    pub schema_version: String,
    pub semconv_genai: String,
    pub otlp: String,
    pub openinference: String,
    #[serde(default)]
    pub scopes: Vec<String>,
    #[serde(default)]
    pub provider_names: Vec<String>,
    #[serde(default)]
    pub operation_names: Vec<String>,
    pub attributes: Vec<AttributeSpec>,
    #[serde(default)]
    pub forbidden_emit: Vec<ForbiddenSpec>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RegistryError {
    /// Markers missing from the markdown document.
    MissingMarkers,
    /// The fenced block is not valid JSON.
    InvalidJson(String),
    /// Structurally valid JSON that violates the registry contract.
    Invalid(String),
}

impl std::fmt::Display for RegistryError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::MissingMarkers => write!(
                formatter,
                "telemetry attribute registry markers are missing from docs/contracts/telemetry-attributes.md"
            ),
            Self::InvalidJson(message) => {
                write!(
                    formatter,
                    "telemetry attribute registry JSON is invalid: {message}"
                )
            }
            Self::Invalid(message) => {
                write!(
                    formatter,
                    "telemetry attribute registry is invalid: {message}"
                )
            }
        }
    }
}

impl std::error::Error for RegistryError {}

/// Attribute key that must not be used by an exporter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttributeGateError {
    Unregistered(String),
    Forbidden { key: String, reason: String },
}

impl std::fmt::Display for AttributeGateError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Unregistered(key) => {
                write!(
                    formatter,
                    "attribute `{key}` is not registered in telemetry-attributes.md"
                )
            }
            Self::Forbidden { key, reason } => {
                write!(
                    formatter,
                    "attribute `{key}` is forbidden to emit: {reason}"
                )
            }
        }
    }
}

impl std::error::Error for AttributeGateError {}

/// Extract and parse the machine-readable JSON block.
pub fn parse_registry(document: &str) -> Result<Registry, RegistryError> {
    let begin = document
        .find(REGISTRY_BEGIN)
        .ok_or(RegistryError::MissingMarkers)?;
    let after_begin = begin + REGISTRY_BEGIN.len();
    let end = document[after_begin..]
        .find(REGISTRY_END)
        .ok_or(RegistryError::MissingMarkers)?
        + after_begin;
    let json_text = document[after_begin..end].trim();

    let registry: Registry = serde_json::from_str(json_text)
        .map_err(|error| RegistryError::InvalidJson(error.to_string()))?;
    validate(&registry)?;
    Ok(registry)
}

fn validate(registry: &Registry) -> Result<(), RegistryError> {
    if registry.schema_version != SCHEMA_VERSION {
        return Err(RegistryError::Invalid(format!(
            "schema_version must be `{SCHEMA_VERSION}`, got `{}`",
            registry.schema_version
        )));
    }
    if registry.attributes.is_empty() {
        return Err(RegistryError::Invalid(
            "attributes must not be empty".to_string(),
        ));
    }

    let mut seen = std::collections::HashSet::new();
    for spec in &registry.attributes {
        if spec.key.is_empty() || spec.key.chars().any(char::is_whitespace) {
            return Err(RegistryError::Invalid(format!(
                "attribute key `{}` is empty or contains whitespace",
                spec.key
            )));
        }
        if !seen.insert(spec.key.as_str()) {
            return Err(RegistryError::Invalid(format!(
                "duplicate attribute key `{}`",
                spec.key
            )));
        }
        if !matches!(
            spec.value_type.as_str(),
            "string" | "int" | "double" | "bool" | "string[]" | "enum"
        ) {
            return Err(RegistryError::Invalid(format!(
                "attribute `{}` has unsupported type `{}`",
                spec.key, spec.value_type
            )));
        }
        if !matches!(
            spec.stability.as_str(),
            "stable" | "development" | "local-v1" | "deprecated" | "absent"
        ) {
            return Err(RegistryError::Invalid(format!(
                "attribute `{}` has unsupported stability `{}`",
                spec.key, spec.stability
            )));
        }
        if spec.stability == "absent" || spec.stability == "deprecated" {
            return Err(RegistryError::Invalid(format!(
                "attribute `{}` is {}/absent and must be listed in forbidden_emit instead",
                spec.key, spec.stability
            )));
        }
    }

    for forbidden in &registry.forbidden_emit {
        if forbidden.key.is_empty() || forbidden.reason.is_empty() {
            return Err(RegistryError::Invalid(
                "forbidden_emit entries need a non-empty key and reason".to_string(),
            ));
        }
        if seen.contains(forbidden.key.as_str()) {
            return Err(RegistryError::Invalid(format!(
                "`{}` is both registered and forbidden to emit",
                forbidden.key
            )));
        }
    }

    if !registry
        .provider_names
        .iter()
        .any(|provider| provider == "anthropic")
    {
        return Err(RegistryError::Invalid(
            "provider_names must contain anthropic".to_string(),
        ));
    }
    Ok(())
}

/// Process-wide parsed registry.
pub fn registry() -> &'static Registry {
    static REGISTRY: OnceLock<Registry> = OnceLock::new();
    REGISTRY.get_or_init(|| {
        parse_registry(REGISTRY_DOC).unwrap_or_else(|error| {
            panic!("embedded telemetry attribute registry is invalid: {error}")
        })
    })
}

pub fn spec(key: &str) -> Option<&'static AttributeSpec> {
    registry()
        .attributes
        .iter()
        .find(|candidate| candidate.key == key)
}

pub fn is_registered(key: &str) -> bool {
    spec(key).is_some()
}

/// Reason this key must never be emitted, if it is on the forbidden list.
pub fn forbidden_reason(key: &str) -> Option<&'static str> {
    registry()
        .forbidden_emit
        .iter()
        .find(|candidate| candidate.key == key)
        .map(|candidate| candidate.reason.as_str())
}

/// Gate for any attribute key an exporter is about to write.
pub fn validate_emit_key(key: &str) -> Result<&'static AttributeSpec, AttributeGateError> {
    if let Some(reason) = forbidden_reason(key) {
        return Err(AttributeGateError::Forbidden {
            key: key.to_string(),
            reason: reason.to_string(),
        });
    }
    spec(key).ok_or_else(|| AttributeGateError::Unregistered(key.to_string()))
}

pub fn schema_version() -> &'static str {
    registry().schema_version.as_str()
}

pub fn provider_names() -> &'static [String] {
    &registry().provider_names
}

pub fn operation_names() -> &'static [String] {
    &registry().operation_names
}

pub fn is_known_provider(name: &str) -> bool {
    provider_names().iter().any(|candidate| candidate == name)
}

/// The machine-readable block as a `serde_json::Value`; used by tests and by
/// the Python gate's self-check.
pub fn registry_json_value() -> Result<Value, RegistryError> {
    parse_registry(REGISTRY_DOC)
        .map(|registry| serde_json::to_value(registry).expect("registry is serializable"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_registry_parses_and_is_versioned() {
        let registry = registry();
        assert_eq!(registry.schema_version, SCHEMA_VERSION);
        assert_eq!(
            registry.semconv_genai,
            "e6658f14c9d9ea0760825f029cb82e7673f48fab"
        );
        assert_eq!(registry.otlp, "1.11.1");
        assert_eq!(registry.openinference, "2.17.0");
        assert!(registry.attributes.len() > 40);
        assert_eq!(
            registry.scopes,
            vec![TELEMETRY_SCOPE.to_string(), IMPORTED_SCOPE.to_string()]
        );
    }

    #[test]
    fn documented_keys_resolve_with_types_and_stability() {
        assert_eq!(spec("mtl.span.kind").unwrap().value_type, "enum");
        assert_eq!(spec("mtl.run.id").unwrap().stability, "local-v1");
        assert_eq!(
            spec("gen_ai.response.finish_reasons").unwrap().value_type,
            "string[]"
        );
        assert_eq!(
            spec("gen_ai.provider.name").unwrap().stability,
            "development"
        );
        assert_eq!(spec("service.name").unwrap().stability, "stable");
    }

    #[test]
    fn forbidden_names_are_never_emittable() {
        for key in [
            "gen_ai.system",
            "gen_ai.usage.prompt_tokens",
            "gen_ai.prompt",
            "gen_ai.client.token.usage",
            "openinference.span.kind",
            "mcp.session.id",
        ] {
            assert!(forbidden_reason(key).is_some(), "{key} must be forbidden");
            assert!(matches!(
                validate_emit_key(key),
                Err(AttributeGateError::Forbidden { .. })
            ));
            assert!(!is_registered(key));
        }
        assert!(matches!(
            validate_emit_key("gen_ai.definitely.not.registered"),
            Err(AttributeGateError::Unregistered(_))
        ));
    }

    #[test]
    fn provider_and_operation_enums_are_pinned() {
        assert!(is_known_provider("anthropic"));
        assert!(is_known_provider("gcp.gemini"));
        assert!(!is_known_provider("claude_code"));
        for operation in ["chat", "generate_content", "execute_tool"] {
            assert!(
                operation_names()
                    .iter()
                    .any(|candidate| candidate == operation),
                "{operation} must be a pinned operation"
            );
        }
    }

    #[test]
    fn malformed_registries_are_rejected_explicitly() {
        assert_eq!(
            parse_registry("no markers here"),
            Err(RegistryError::MissingMarkers)
        );
        let bad_json = format!("{REGISTRY_BEGIN}\n{{ not json }}\n{REGISTRY_END}");
        assert!(matches!(
            parse_registry(&bad_json),
            Err(RegistryError::InvalidJson(_))
        ));
        let duplicate = format!(
            "{REGISTRY_BEGIN}\n{}\n{REGISTRY_END}",
            serde_json::json!({
                "schema_version": SCHEMA_VERSION,
                "semconv_genai": "x",
                "otlp": "1.11.1",
                "openinference": "2.17.0",
                "provider_names": ["anthropic"],
                "attributes": [
                    {"key": "mtl.run.id", "type": "string", "stability": "local-v1", "source": "local"},
                    {"key": "mtl.run.id", "type": "string", "stability": "local-v1", "source": "local"}
                ],
                "forbidden_emit": []
            })
        );
        assert!(matches!(
            parse_registry(&duplicate),
            Err(RegistryError::Invalid(message)) if message.contains("duplicate")
        ));
    }

    #[test]
    fn registry_json_value_is_stable_and_serializable() {
        let value = registry_json_value().unwrap();
        assert_eq!(value["schema_version"], SCHEMA_VERSION);
        assert!(
            value["attributes"]
                .as_array()
                .unwrap()
                .iter()
                .all(|entry| entry["key"].is_string() && entry["stability"].is_string())
        );
    }
}
