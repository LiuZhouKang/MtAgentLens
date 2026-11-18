// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! External contract tests for the OTLP interop work package (P4).
//!
//! These exercise the public library surface the Lead/runtime will wire:
//! `mtagentlens::telemetry::{attributes, otlp, pricing}` plus the
//! `scripts/check-telemetry-contract.py` gate and the committed OTLP fixtures.

use std::path::{Path, PathBuf};
use std::process::Command;

use mtagentlens::telemetry::attributes;
use mtagentlens::telemetry::otlp::{
    ExportOptions, ImportOptions, export_run, import_traces_json, import_traces_value,
};
use mtagentlens::telemetry::pricing::{
    PricingBasis, PricingContext, UsageTokens, embedded_price_book, estimate_cost,
};
use serde_json::Value;

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("collector crate has a parent")
        .to_path_buf()
}

fn fixtures_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/otlp")
}

fn fixture(name: &str) -> Value {
    let path = fixtures_dir().join(name);
    let text = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("missing fixture {}: {error}", path.display()));
    serde_json::from_str(&text).expect("fixture is valid JSON")
}

fn fixture_names() -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(fixtures_dir())
        .expect("otlp fixture dir")
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let path = entry.path();
            if path.extension().and_then(|ext| ext.to_str()) != Some("json") {
                return None;
            }
            Some(path.file_name()?.to_str()?.to_string())
        })
        .collect();
    names.sort();
    names
}

fn collect_attribute_keys(node: &Value, keys: &mut Vec<String>) {
    match node {
        Value::Object(map) => {
            if let Some(key) = map.get("key").and_then(Value::as_str)
                && map.get("value").is_some()
            {
                keys.push(key.to_string());
            }
            for value in map.values() {
                collect_attribute_keys(value, keys);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_attribute_keys(item, keys);
            }
        }
        _ => {}
    }
}

#[test]
fn registry_is_versioned_and_pins_upstream_versions() {
    let registry = attributes::registry();
    assert_eq!(registry.schema_version, attributes::SCHEMA_VERSION);
    assert_eq!(
        registry.semconv_genai,
        "e6658f14c9d9ea0760825f029cb82e7673f48fab"
    );
    assert_eq!(registry.otlp, "1.11.1");
    assert_eq!(registry.openinference, "2.17.0");
    assert_eq!(
        registry.scopes,
        vec![
            attributes::TELEMETRY_SCOPE.to_string(),
            attributes::IMPORTED_SCOPE.to_string()
        ]
    );
    assert!(attributes::is_known_provider("anthropic"));
    assert!(attributes::forbidden_reason("gen_ai.system").is_some());
}

#[test]
fn committed_fixtures_emit_only_registered_attributes() {
    let names = fixture_names();
    assert!(
        names.iter().any(|name| name == "traces_export_genai.json"),
        "genai export fixture must be committed"
    );
    assert!(
        names
            .iter()
            .any(|name| name == "traces_export_passive.json"),
        "passive export fixture must be committed"
    );
    for name in names {
        let data = fixture(&name);
        let mut keys = Vec::new();
        collect_attribute_keys(&data, &mut keys);
        for key in keys {
            assert!(
                attributes::forbidden_reason(&key).is_none(),
                "{name}: forbidden attribute {key} is present"
            );
            if key.starts_with("gen_ai.")
                || key.starts_with("mtl.")
                || key.starts_with("service.")
                || key.starts_with("telemetry.")
                || key.starts_with("process.")
                || key.starts_with("rpc.")
                || key.starts_with("mcp.")
                || key.starts_with("jsonrpc.")
            {
                assert!(
                    attributes::is_registered(&key),
                    "{name}: unregistered attribute {key}"
                );
            }
        }
    }
}

#[test]
fn contract_gate_script_passes_on_the_repository() {
    let script = repo_root().join("scripts/check-telemetry-contract.py");
    let output = Command::new("python3")
        .arg(&script)
        .arg("--root")
        .arg(repo_root())
        .output()
        .expect("python3 is available to run the contract gate");
    assert!(
        output.status.success(),
        "contract gate failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("telemetry contract gate: OK"));
}

#[test]
fn contract_gate_self_test_detects_planted_violations() {
    let script = repo_root().join("scripts/check-telemetry-contract.py");
    let output = Command::new("python3")
        .arg(&script)
        .arg("--root")
        .arg(repo_root())
        .arg("--self-test")
        .output()
        .expect("python3 is available to run the contract gate self-test");
    assert!(
        output.status.success(),
        "contract gate self-test failed:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(String::from_utf8_lossy(&output.stdout).contains("self-test OK"));
}

#[test]
fn exported_fixture_round_trips_ids_and_source() {
    let exported = fixture("traces_export_genai.json");
    let imported = import_traces_value(&exported, &ImportOptions::default()).expect("import");
    assert_eq!(imported.diagnostics.source, "import");
    assert_eq!(imported.sessions[0].derivation, "import");
    assert!(imported.span_count >= 4);

    let spans = &imported.spans["s-100-1000"];
    let original_ids: Vec<(String, String)> = exported["resourceSpans"][0]["scopeSpans"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|scope| scope["spans"].as_array().unwrap())
        .map(|span| {
            (
                span["traceId"].as_str().unwrap().to_string(),
                span["spanId"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    let imported_ids: Vec<(String, String)> = spans
        .spans
        .iter()
        .map(|span| (span.trace_id.clone(), span.span_id.clone()))
        .collect();
    assert_eq!(
        imported_ids, original_ids,
        "native trace/span ids preserved"
    );

    // Re-export the imported run passively: ids must survive a full cycle.
    let projected = imported.as_projected_run();
    let outcome = export_run(&projected, &ExportOptions::default()).expect("re-export");
    let reimported =
        import_traces_value(&outcome.payload, &ImportOptions::default()).expect("re-import");
    let reimported_ids: Vec<(String, String)> = reimported.spans["s-100-1000"]
        .spans
        .iter()
        .map(|span| (span.trace_id.clone(), span.span_id.clone()))
        .collect();
    assert_eq!(reimported_ids, original_ids, "round-trip preserves ids");
}

#[test]
fn import_rejects_non_otlp_payload() {
    let error = import_traces_value(
        &serde_json::json!({"foo": "bar"}),
        &ImportOptions::default(),
    )
    .expect_err("non-OTLP must be rejected");
    assert!(matches!(
        error,
        mtagentlens::telemetry::otlp::ImportError::NotOtlp(_)
    ));
    let text = std::fs::read_to_string(fixtures_dir().join("traces_export_genai.json")).unwrap();
    let oversized = ImportOptions {
        max_bytes: 8,
        ..ImportOptions::default()
    };
    assert!(matches!(
        import_traces_json(text.as_bytes(), &oversized),
        Err(mtagentlens::telemetry::otlp::ImportError::PayloadTooLarge { .. })
    ));
}

#[test]
fn price_book_prices_known_models_and_returns_none_otherwise() {
    let book = embedded_price_book();
    assert_eq!(book.schema_version, "mtl-price-book/1");
    assert_eq!(book.currency, "USD");

    let usage = UsageTokens {
        input: Some(1_000_000),
        output: Some(1_000_000),
        ..UsageTokens::default()
    };
    let cost = estimate_cost(
        "gpt-6.1-sol",
        PricingBasis::Config,
        &usage,
        &PricingContext::default(),
        "2026-06-01",
    )
    .expect("priced");
    assert_eq!(cost.total_micros, 12_500_000);
    assert_eq!(cost.currency, "USD");

    assert!(
        estimate_cost(
            "unknown-model",
            PricingBasis::Config,
            &usage,
            &PricingContext::default(),
            "2026-06-01",
        )
        .is_none()
    );
    assert!(
        estimate_cost(
            "gpt-6.1-sol",
            PricingBasis::Passive,
            &usage,
            &PricingContext::default(),
            "2026-06-01",
        )
        .is_none()
    );
}
