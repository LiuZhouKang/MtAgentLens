// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! End-to-end contract tests for the production telemetry server surface:
//! `/metrics`, streaming `/api/events`, Bearer auth, `/ready`, and the
//! fail-closed non-loopback bind.
//!
//! These tests drive a real hyper server over a real loopback socket; they do
//! not mock the router. Each test uses its own ephemeral listener.

use mtagentlens::framework::core::Event;
use mtagentlens::framework::health::TerminalHealth;
use mtagentlens::server::web::{HealthState, WebServer};
use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::io::{AsyncReadExt as _, AsyncWriteExt as _};

fn fixture_path(name: &str) -> PathBuf {
    let source = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let path = std::env::temp_dir().join(format!(
        "mtl-server-contract-{name}-{}-{}.log",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let content = std::fs::read_to_string(source.join("demo_observability_v1.json")).unwrap();
    std::fs::write(&path, content).unwrap();
    path
}

fn healthy_state() -> Arc<Mutex<HealthState>> {
    let terminal = Arc::new(Mutex::new(TerminalHealth::default()));
    terminal
        .lock()
        .unwrap()
        .record_processed(Duration::from_micros(10), 0, 0);
    Arc::new(Mutex::new(
        HealthState::new(HashMap::new()).with_terminal(terminal),
    ))
}

async fn spawn_server(
    log_file: Option<PathBuf>,
    token: Option<&str>,
    health_state: Option<Arc<Mutex<HealthState>>>,
) -> SocketAddr {
    spawn_server_with(log_file, token, health_state, false).await
}

async fn spawn_server_with(
    log_file: Option<PathBuf>,
    token: Option<&str>,
    health_state: Option<Arc<Mutex<HealthState>>>,
    otlp_import: bool,
) -> SocketAddr {
    let (event_tx, _event_rx) = tokio::sync::broadcast::channel::<Event>(16);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let log = log_file
        .as_deref()
        .and_then(|path| path.to_str())
        .map(str::to_string);
    let server = WebServer::with_channels(event_tx, log.as_deref(), None, health_state)
        .unwrap()
        .with_auth_token(token.map(str::to_string))
        .with_otlp_import(otlp_import);
    tokio::spawn(async move {
        let _ = server.start_with_listener(listener).await;
    });
    // The listener is already bound, so the first request only races the
    // accept loop; a short yield is enough and avoids a port-probe connection.
    tokio::time::sleep(Duration::from_millis(20)).await;
    addr
}

#[derive(Debug)]
struct HttpResponse {
    status: u16,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

async fn http_get(addr: SocketAddr, path: &str, request_headers: &[(&str, &str)]) -> HttpResponse {
    http_request(addr, "GET", path, None, request_headers).await
}

async fn http_post(addr: SocketAddr, path: &str, body: &[u8]) -> HttpResponse {
    http_request(addr, "POST", path, Some(body), &[]).await
}

async fn http_request(
    addr: SocketAddr,
    method: &str,
    path: &str,
    body: Option<&[u8]>,
    request_headers: &[(&str, &str)],
) -> HttpResponse {
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let mut request = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nConnection: close\r\n",
        addr.port()
    );
    for (name, value) in request_headers {
        request.push_str(&format!("{name}: {value}\r\n"));
    }
    if let Some(body) = body {
        request.push_str(&format!(
            "Content-Type: application/json\r\nContent-Length: {}\r\n",
            body.len()
        ));
    }
    request.push_str("\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    if let Some(body) = body {
        stream.write_all(body).await.unwrap();
    }
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).await.unwrap();
    parse_response(&raw)
}

fn parse_response(raw: &[u8]) -> HttpResponse {
    let header_end = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .expect("response has a header terminator");
    let head = String::from_utf8_lossy(&raw[..header_end]);
    let mut lines = head.split("\r\n");
    let status_line = lines.next().unwrap_or("");
    let status: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|value| value.parse().ok())
        .unwrap_or(0);
    let mut headers = HashMap::new();
    for line in lines {
        if let Some((name, value)) = line.split_once(':') {
            headers.insert(name.trim().to_ascii_lowercase(), value.trim().to_string());
        }
    }
    let raw_body = &raw[header_end + 4..];
    let body = if headers
        .get("transfer-encoding")
        .is_some_and(|value| value.contains("chunked"))
    {
        decode_chunked(raw_body)
    } else {
        raw_body.to_vec()
    };
    HttpResponse {
        status,
        headers,
        body,
    }
}

fn decode_chunked(mut raw: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    while let Some(line_end) = raw.windows(2).position(|window| window == b"\r\n") {
        let size_text = String::from_utf8_lossy(&raw[..line_end]);
        let size = usize::from_str_radix(size_text.trim(), 16).unwrap_or(0);
        raw = &raw[line_end + 2..];
        if size == 0 {
            break;
        }
        if raw.len() < size {
            body.extend_from_slice(raw);
            break;
        }
        body.extend_from_slice(&raw[..size]);
        raw = &raw[size..];
        if raw.starts_with(b"\r\n") {
            raw = &raw[2..];
        }
    }
    body
}

#[tokio::test]
async fn metrics_endpoint_has_projection_and_http_series_without_run_labels() {
    let log = fixture_path("metrics");
    let addr = spawn_server(Some(log.clone()), None, None).await;
    // One request first so the latency histogram has a sample to expose.
    let health = http_get(addr, "/health", &[]).await;
    assert_eq!(health.status, 200);
    let response = http_get(addr, "/metrics", &[]).await;
    assert_eq!(response.status, 200);
    assert!(
        response.headers["content-type"].starts_with("text/plain"),
        "{}",
        response.headers["content-type"]
    );
    let text = String::from_utf8_lossy(&response.body);
    for required in [
        "mtl_projection_runtimes",
        "mtl_projection_lag_bytes",
        "mtl_projection_replay_total",
        "mtl_cache_hits_total",
        "mtl_http_requests_total",
        "mtl_http_request_duration_seconds_bucket",
        "mtl_connection_rejections_total",
        "mtl_compression_bytes_total",
        "mtl_bpf_dropped_total",
    ] {
        assert!(text.contains(required), "/metrics missing {required}");
    }
    assert!(!text.contains("run_id="), "run_id must never be a label");
    assert!(
        !text.contains("session_id="),
        "session_id must never be a label"
    );
    let _ = std::fs::remove_file(log);
}

#[tokio::test]
async fn events_stream_is_ndjson_and_supports_etag_304() {
    let log = fixture_path("events");
    let addr = spawn_server(Some(log.clone()), None, None).await;
    let response = http_get(addr, "/api/events", &[]).await;
    assert_eq!(response.status, 200);
    assert_eq!(
        response.headers.get("content-type").map(String::as_str),
        Some("application/x-ndjson")
    );
    let body = String::from_utf8(response.body).unwrap();
    assert!(body.ends_with('\n'), "NDJSON must end with a newline");
    let lines: Vec<&str> = body
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    assert!(lines.len() >= 3, "expected several NDJSON events");
    for (index, line) in lines.iter().enumerate() {
        let value: serde_json::Value = serde_json::from_str(line).unwrap();
        let expected = format!("live:{}", index + 1);
        assert_eq!(value["id"].as_str(), Some(expected.as_str()));
    }
    let etag = response
        .headers
        .get("etag")
        .expect("stream response must carry an ETag")
        .clone();
    let cached = http_get(addr, "/api/events", &[("If-None-Match", &etag)]).await;
    assert_eq!(cached.status, 304, "matching ETag must answer 304");
    assert!(cached.body.is_empty());
    let _ = std::fs::remove_file(log);
}

#[tokio::test]
async fn bearer_token_gates_api_and_metrics_but_not_health() {
    let log = fixture_path("auth");
    let addr = spawn_server(Some(log.clone()), Some("sekret-token"), None).await;

    let unauthorized = http_get(addr, "/api/status", &[]).await;
    assert_eq!(unauthorized.status, 401);
    assert_eq!(
        unauthorized
            .headers
            .get("www-authenticate")
            .map(String::as_str),
        Some("Bearer")
    );
    let metrics_unauthorized = http_get(addr, "/metrics", &[]).await;
    assert_eq!(metrics_unauthorized.status, 401);

    let wrong = http_get(addr, "/api/status", &[("Authorization", "Bearer nope")]).await;
    assert_eq!(wrong.status, 401);

    let authorized = http_get(
        addr,
        "/api/status",
        &[("Authorization", "Bearer sekret-token")],
    )
    .await;
    assert_eq!(authorized.status, 200);

    let health = http_get(addr, "/health", &[]).await;
    assert_eq!(health.status, 200, "health probes stay unauthenticated");
    let _ = std::fs::remove_file(log);
}

#[tokio::test]
async fn ready_waits_for_projection_and_reports_ready() {
    let log = fixture_path("ready");
    let addr = spawn_server(Some(log.clone()), None, Some(healthy_state())).await;
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        let response = http_get(addr, "/ready", &[]).await;
        if response.status == 200 {
            let value: serde_json::Value = serde_json::from_slice(&response.body).unwrap();
            assert_eq!(value["status"], "ready");
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "/ready never became ready"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let health = http_get(addr, "/health", &[]).await;
    assert_eq!(health.status, 200);
    let _ = std::fs::remove_file(log);
}

#[tokio::test]
async fn otlp_import_is_loopback_gated_and_installs_a_servable_projection() {
    use mtagentlens::telemetry::otlp::{ImportOptions, import_traces_json};

    let fixture =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/otlp/traces_export_genai.json");
    let payload = std::fs::read(&fixture).unwrap();
    let imported = import_traces_json(&payload, &ImportOptions::default()).unwrap();

    // Disabled by default: no accidental import surface.
    let disabled = spawn_server_with(None, None, None, false).await;
    let response = http_post(disabled, "/v1/traces", &payload).await;
    assert_eq!(response.status, 404);
    let value: serde_json::Value = serde_json::from_slice(&response.body).unwrap();
    assert_eq!(value["error"], "otlp_import_disabled");

    // Enabled: valid OTLP installs a projection reachable through the normal
    // sessions endpoints (no second DTO, no second route).
    let enabled = spawn_server_with(None, None, None, true).await;
    let response = http_post(enabled, "/v1/traces", &payload).await;
    assert_eq!(response.status, 200);
    assert_eq!(
        String::from_utf8_lossy(&response.body).trim(),
        "{}",
        "successful import returns 200 empty object"
    );
    let sessions = http_get(
        enabled,
        &format!("/api/runs/{}/sessions", imported.run_id),
        &[],
    )
    .await;
    assert_eq!(sessions.status, 200);
    let value: serde_json::Value = serde_json::from_slice(&sessions.body).unwrap();
    assert_eq!(
        value["data"].as_array().unwrap().len(),
        imported.sessions.len()
    );
    let cross_run = http_get(enabled, "/api/sessions", &[]).await;
    let value: serde_json::Value = serde_json::from_slice(&cross_run.body).unwrap();
    assert!(
        value["data"]
            .as_array()
            .unwrap()
            .iter()
            .any(|row| row["run_id"] == imported.run_id.as_str())
    );

    // A rejected payload is never a 2xx.
    let invalid = http_post(enabled, "/v1/traces", b"{}").await;
    assert_eq!(invalid.status, 400);
    let value: serde_json::Value = serde_json::from_slice(&invalid.body).unwrap();
    assert_eq!(value["error"], "not_otlp");
}

#[tokio::test]
async fn non_loopback_bind_without_token_fails_closed() {
    let (event_tx, _event_rx) = tokio::sync::broadcast::channel::<Event>(4);
    let server = WebServer::new(event_tx, None).unwrap();
    let error = server
        .start("0.0.0.0:0".parse().unwrap())
        .await
        .expect_err("non-loopback bind without a token must fail");
    let message = error.to_string();
    assert!(
        message.contains("MTAGENTLENS_AUTH_TOKEN"),
        "actionable error expected, got: {message}"
    );
}
