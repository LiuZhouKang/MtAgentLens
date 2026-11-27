// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 eunomia-bpf org.

use crate::framework::analyzers::stage_metrics::{PipelineStage, StageMetrics};
use crate::framework::core::Event;
use crate::responsibility::persistence::schema::open_db_read_only;
use crate::responsibility::types::alert_types::ResponsibilityAlert;
use crate::server::agents::serve_agent_catalog;
use crate::server::api_types::{
    HEALTH_SCHEMA_VERSION, HealthResponse, HealthStatus, StageMetricsSnapshot,
};
use crate::server::assets::FrontendAssets;
use crate::server::retention;
use crate::server::telemetry::{
    serve_inspector, serve_memory_graph, serve_session_detail, serve_session_memory,
    serve_session_states, serve_sessions, serve_sessions_index, serve_spans, serve_stats,
    serve_status, serve_trajectory,
};
use crate::telemetry::metrics::{self, Route as MetricsRoute};
use crate::telemetry::otlp;
use crate::telemetry::runtime;
use flate2::Compression;
use flate2::write::GzEncoder;
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full, StreamBody};
use hyper::body::Frame;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode, body::Bytes};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::convert::Infallible;
use std::io::Write as _;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt as _, AsyncWriteExt as _};
use tokio::net::TcpListener;
use tokio::sync::{Semaphore, broadcast};

/// Shared health state accessible to HTTP handlers.
///
/// Contains a snapshot of per-stage metrics and the pipeline start time.
/// Updated periodically by the pipeline orchestrator or through a background
/// aggregation task. Thread-safe via `Arc<Mutex<>>`.
pub struct HealthState {
    /// Per-stage metrics snapshot keyed by PipelineStage.
    pub stage_metrics: HashMap<PipelineStage, StageMetrics>,
    /// Timestamp when the pipeline (or collector) started.
    pub started_at: Instant,
    /// Whether the pipeline has processed at least one event.
    pub ready: bool,
    pub terminal: Option<Arc<Mutex<crate::framework::health::TerminalHealth>>>,
}

impl HealthState {
    pub fn new(stage_metrics: HashMap<PipelineStage, StageMetrics>) -> Self {
        Self {
            stage_metrics,
            started_at: Instant::now(),
            ready: false,
            terminal: None,
        }
    }

    pub fn with_terminal(
        mut self,
        terminal: Arc<Mutex<crate::framework::health::TerminalHealth>>,
    ) -> Self {
        self.terminal = Some(terminal);
        self
    }
}

/// 把 `Full<Bytes>` 响应包装为 `BoxBody<Bytes, hyper::Error>`。
///
/// 统一 service_fn 的响应体类型，使常规 REST（Full）与实时 SSE（流式）共存于同一连接。
// The library target never constructs this type; the `mtagentlens` binary does.
// Clippy analyses each target separately, so the lib half reports it as dead.
#[allow(dead_code)]
pub struct WebServer {
    assets: Arc<FrontendAssets>,
    event_sender: broadcast::Sender<Event>,
    log_file: Option<String>,
    /// 责任告警广播发送端（record/trace 实时流接入）；None 时 `/api/live/events`
    /// 只推原始事件。每个 SSE 连接独立 subscribe。
    alert_sender: Option<broadcast::Sender<ResponsibilityAlert>>,
    /// Shared health state for GET /health, /live, /ready probes.
    /// In Phase A/B, this is populated with stage metrics but the pipeline
    /// orchestrator integration comes in Phase C.
    health_state: Option<Arc<Mutex<HealthState>>>,
    /// Optional Bearer token (ADR-0023 §4). `None` means loopback-only access
    /// is assumed; a non-loopback bind without a token fails at start.
    auth_token: Option<String>,
    /// `MTL_OTLP_IMPORT=1`: enable loopback-only `POST /v1/traces`.
    otlp_import: bool,
    /// `MTL_OTLP_EXPORT=<path>`: write one OTLP/JSON export + manifest at
    /// startup after the live projection warms (default off).
    otlp_export_path: Option<PathBuf>,
}

impl WebServer {
    pub fn new(
        event_sender: broadcast::Sender<Event>,
        log_file: Option<&str>,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        Self::with_channels(event_sender, log_file, None, None)
    }

    /// 创建带责任告警通道的 WebServer（record/trace 实时流）。
    pub fn with_channels(
        event_sender: broadcast::Sender<Event>,
        log_file: Option<&str>,
        alert_sender: Option<broadcast::Sender<ResponsibilityAlert>>,
        health_state: Option<Arc<Mutex<HealthState>>>,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let bind_host =
            std::env::var("MTAGENTLENS_BIND").unwrap_or_else(|_| "127.0.0.1".to_string());
        let token = auth_token_from_env();
        validate_bind_security(&bind_host, token.as_deref()).map_err(|message| {
            Box::new(std::io::Error::other(message)) as Box<dyn std::error::Error + Send + Sync>
        })?;
        let assets = FrontendAssets::new()?;
        Ok(Self {
            assets: Arc::new(assets),
            event_sender,
            log_file: log_file.map(|s| s.to_string()),
            alert_sender,
            health_state,
            auth_token: auth_token_from_env(),
            otlp_import: std::env::var("MTL_OTLP_IMPORT").is_ok_and(|value| value == "1"),
            otlp_export_path: std::env::var("MTL_OTLP_EXPORT")
                .ok()
                .map(|value| value.trim().to_string())
                .filter(|value| !value.is_empty())
                .map(PathBuf::from),
        })
    }

    /// Override OTLP import/export switches (tests; production reads env).
    pub fn with_otlp_import(mut self, enabled: bool) -> Self {
        self.otlp_import = enabled;
        self
    }

    pub fn with_otlp_export(mut self, path: Option<PathBuf>) -> Self {
        self.otlp_export_path = path;
        self
    }

    /// Override the Bearer token instead of reading `MTAGENTLENS_AUTH_TOKEN`.
    /// Additive and test-oriented; production callers use the environment.
    pub fn with_auth_token(mut self, token: Option<String>) -> Self {
        self.auth_token = token;
        self
    }

    /// Bind a caller-provided listener and serve. Used by tests that need the
    /// resolved ephemeral port; `start` is the production entry point.
    pub async fn start_with_listener(
        &self,
        listener: TcpListener,
    ) -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        self.serve(listener).await
    }

    /// Create a new WebServer with an optional shared health state.
    ///
    /// When `health_state` is provided, the server will serve `GET /health`,
    /// `GET /live`, and `GET /ready` endpoints backed by live pipeline metrics.
    /// When `None`, the health endpoints return baseline/empty data.
    pub fn with_health_state(
        event_sender: broadcast::Sender<Event>,
        log_file: Option<&str>,
        health_state: Arc<Mutex<HealthState>>,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        Self::with_channels(event_sender, log_file, None, Some(health_state))
    }

    pub async fn start(
        &self,
        addr: SocketAddr,
    ) -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        // ADR-0023 §4 fail-closed: a non-loopback bind without a Bearer token
        // is never allowed. Printing a warning and listening anyway turned a
        // local observability tool into an unauthenticated network service.
        if !addr.ip().is_loopback() && self.auth_token.is_none() {
            return Err(format!(
                "refusing to bind non-loopback address {addr}: set MTAGENTLENS_AUTH_TOKEN to a non-empty token (or bind 127.0.0.1). The telemetry API serves captured plaintext."
            )
            .into());
        }
        let listener = TcpListener::bind(addr)
            .await
            .map_err(|e| Box::new(e) as Box<dyn std::error::Error + Send + Sync>)?;
        self.serve(listener).await
    }

    async fn serve(
        &self,
        listener: TcpListener,
    ) -> std::result::Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let addr = listener.local_addr()?;
        let auth_token = self.auth_token.clone();
        log::info!("🚀 Frontend server running on http://{}", addr);
        if auth_token.is_some() {
            log::info!("🔒 Bearer auth required on /api/** and /metrics");
        }

        // List embedded assets for debugging
        let all_assets = self.assets.list_all_assets();
        log::info!("📦 Embedded {} assets from frontend/out:", all_assets.len());
        for asset in all_assets.iter().take(10) {
            log::info!("   - {}", asset);
        }
        if all_assets.len() > 10 {
            log::info!("   ... and {} more", all_assets.len() - 10);
        }

        // Warm the telemetry projection before the first request arrives. A
        // cold request then observes an explicit `warming` state instead of a
        // multi-second block (ADR-0023 §1).
        if let Some(log_file) = self.log_file.as_deref() {
            let _ = runtime::prewarm("live", Path::new(log_file));
            log::info!("📈 Telemetry projection prewarm started for {log_file}");
            if let Some(export_path) = self.otlp_export_path.clone() {
                // Default-off one-shot export: bounded, no retry, never a
                // second daemon. Writes the payload plus an audit manifest.
                let log_file = log_file.to_string();
                tokio::task::spawn_blocking(move || {
                    let projected = runtime::blocking_projection("live", Path::new(&log_file));
                    export_otlp_once(&projected, &export_path);
                });
            }
        }
        let otlp_import_enabled = self.otlp_import;

        let max_connections = env_usize("MTL_MAX_CONNECTIONS", 256);
        let connection_permits = Arc::new(Semaphore::new(max_connections));
        let header_read_timeout =
            Duration::from_secs(env_usize("MTL_HEADER_READ_TIMEOUT_SECS", 10) as u64);
        let health_state = self.health_state.clone();
        let alert_sender = self.alert_sender.clone();
        let auth_token = auth_token.map(Arc::new);

        loop {
            let (stream, _) = listener
                .accept()
                .await
                .map_err(|e| Box::new(e) as Box<dyn std::error::Error + Send + Sync>)?;
            let permit = match Arc::clone(&connection_permits).try_acquire_owned() {
                Ok(permit) => permit,
                Err(_) => {
                    metrics::record_connection_rejected();
                    tokio::spawn(reject_too_many_connections(stream));
                    continue;
                }
            };
            let assets = Arc::clone(&self.assets);
            let event_sender = self.event_sender.clone();
            let log_file = self.log_file.clone();
            let hs = health_state.clone();
            let alert_sender = alert_sender.clone();
            let auth_token = auth_token.clone();

            tokio::spawn(async move {
                let _permit = permit;
                metrics::connection_opened();
                let peer_is_loopback = stream
                    .peer_addr()
                    .map(|peer| peer.ip().is_loopback())
                    .unwrap_or(false);
                let io = TokioIo::new(stream);
                let service = service_fn(move |req| {
                    let is_live_events = req.uri().path() == "/api/live/events";
                    let live_host_ok = host_is_allowed(
                        req.headers()
                            .get(hyper::header::HOST)
                            .and_then(|v| v.to_str().ok()),
                    );
                    let live_method_ok = req.method() == Method::GET;
                    let assets = assets.clone();
                    let event_sender = event_sender.clone();
                    let log_file = log_file.clone();
                    let hs = hs.clone();
                    let alert_sender = alert_sender.clone();
                    let auth_token = auth_token.clone();
                    let otlp_import_enabled = otlp_import_enabled;
                    async move {
                        let path = req.uri().path().to_string();
                        if is_live_events {
                            // The SSE stream bypasses `handle_request`, so it
                            // repeats the Host allow-list and auth checks here.
                            if !live_host_ok {
                                return Ok(boxed_full(forbidden_host_response()));
                            }
                            if !live_method_ok {
                                return Ok(boxed_full(
                                    Response::builder()
                                        .status(StatusCode::METHOD_NOT_ALLOWED)
                                        .header("Content-Type", "application/json")
                                        .body(Full::new(Bytes::from_static(
                                            br#"{"error":"method_not_allowed"}"#,
                                        )))
                                        .unwrap(),
                                ));
                            }
                            if requires_auth(&path)
                                && !authorized(
                                    req.headers(),
                                    auth_token.as_ref().map(|token| token.as_str()),
                                )
                            {
                                return Ok(boxed_full(unauthorized_response()));
                            }
                            let response = serve_live_events_api(event_sender, alert_sender).await;
                            return response;
                        }
                        if requires_auth(&path)
                            && !authorized(
                                req.headers(),
                                auth_token.as_ref().map(|token| token.as_str()),
                            )
                        {
                            return Ok(boxed_full(unauthorized_response()));
                        }
                        if req.method() == Method::POST && path == "/v1/traces" {
                            return maybe_serve_otlp_import(
                                req,
                                peer_is_loopback,
                                otlp_import_enabled,
                            )
                            .await
                            .expect("POST /v1/traces is always handled");
                        }
                        if req.method() == Method::GET
                            && let Some(streamed) = maybe_stream_events(&req, &log_file).await
                        {
                            return streamed;
                        }
                        let route = MetricsRoute::from_path(&path);
                        let started = Instant::now();
                        let response = handle_request(req, assets, event_sender, log_file, hs)
                            .await
                            .map(boxed_full);
                        if let Ok(response) = &response {
                            metrics::record_http(
                                route,
                                response.status().as_u16(),
                                started.elapsed(),
                            );
                        }
                        response
                    }
                });

                if let Err(err) = http1::Builder::new()
                    .timer(TokioTimer::new())
                    .header_read_timeout(header_read_timeout)
                    .max_buf_size(16 * 1024)
                    .serve_connection(io, service)
                    .await
                {
                    log::error!("❌ Error serving connection: {:?}", err);
                }
                metrics::connection_closed();
            });
        }
    }
}

fn env_usize(name: &str, default: usize) -> usize {
    std::env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .filter(|value| *value > 0)
        .unwrap_or(default)
}

fn auth_token_from_env() -> Option<String> {
    std::env::var("MTAGENTLENS_AUTH_TOKEN")
        .ok()
        .map(|token| token.trim().to_string())
        .filter(|token| !token.is_empty())
}

fn is_loopback_bind_host(host: &str) -> bool {
    matches!(host.trim(), "127.0.0.1" | "::1" | "localhost")
}

/// Fail closed if the configured bind host is not loopback and no token is
/// configured. Called from `with_channels` so the CLI refuses to start instead
/// of printing a warning and exposing captured plaintext.
fn validate_bind_security(bind_host: &str, token: Option<&str>) -> Result<(), String> {
    if is_loopback_bind_host(bind_host) {
        return Ok(());
    }
    match token {
        Some(token) if !token.trim().is_empty() => Ok(()),
        _ => Err(format!(
            "refusing to bind non-loopback MTAGENTLENS_BIND={bind_host}: set MTAGENTLENS_AUTH_TOKEN to a non-empty token (or bind 127.0.0.1)"
        )),
    }
}

/// Requests that require `Authorization: Bearer <MTAGENTLENS_AUTH_TOKEN>` when
/// a token is configured. Health/readiness probes stay open; everything else
/// under `/api/**` and `/metrics` is gated. SSE clients must send the header
/// (EventSource cannot), so a token deployment fronts the UI with a proxy.
fn requires_auth(path: &str) -> bool {
    if path == "/metrics" || path == "/v1/traces" {
        return true;
    }
    if path.starts_with("/api/") {
        return !matches!(path, "/api/health" | "/api/ready" | "/api/live");
    }
    false
}

/// Constant-time token comparison: a length-dependent early return would leak
/// the token prefix to a timing observer on loopback.
fn authorized(headers: &hyper::header::HeaderMap, expected: Option<&str>) -> bool {
    let Some(expected) = expected else {
        return true;
    };
    let provided = headers
        .get(hyper::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .unwrap_or("");
    let expected_bytes = expected.as_bytes();
    let provided_bytes = provided.as_bytes();
    let mut difference = expected_bytes.len() ^ provided_bytes.len();
    for index in 0..expected_bytes.len().max(provided_bytes.len()) {
        let left = expected_bytes.get(index).copied().unwrap_or(0);
        let right = provided_bytes.get(index).copied().unwrap_or(0);
        difference |= usize::from(left ^ right);
    }
    difference == 0
}

fn unauthorized_response() -> Response<Full<Bytes>> {
    Response::builder()
        .status(StatusCode::UNAUTHORIZED)
        .header("Content-Type", "application/json")
        .header("WWW-Authenticate", "Bearer")
        .body(Full::new(Bytes::from_static(
            br#"{"error":"unauthorized","message":"missing or invalid bearer token"}"#,
        )))
        .unwrap()
}

fn forbidden_host_response() -> Response<Full<Bytes>> {
    Response::builder()
        .status(StatusCode::FORBIDDEN)
        .header("Content-Type", "application/json")
        .body(Full::new(Bytes::from_static(
            br#"{"error":"forbidden_host"}"#,
        )))
        .unwrap()
}

/// Connection-cap rejection. The socket is answered directly so a flood cannot
/// allocate a full hyper connection before the limit applies.
async fn reject_too_many_connections(mut stream: tokio::net::TcpStream) {
    let body = "{\"error\":\"too_many_connections\"}";
    let response = format!(
        "HTTP/1.1 503 Service Unavailable\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        body.len(),
        body
    );
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.shutdown().await;
}

fn boxed_full(resp: Response<Full<Bytes>>) -> Response<BoxBody<Bytes, hyper::Error>> {
    let (parts, body) = resp.into_parts();
    let boxed = BodyExt::boxed(body.map_err(|never: std::convert::Infallible| match never {}));
    Response::from_parts(parts, boxed)
}

/// GET /api/live/events — 统一实时 SSE：原始事件 + 可选责任告警 + 30s 心跳。
///
/// 直播（record/trace）中后端把 alert_tx（责任告警，含图快照）与 event_sender
/// （原始框架事件）实时推送前端。legacy `/api/events` 保持日志回放语义不动。
async fn serve_live_events_api(
    event_sender: broadcast::Sender<Event>,
    alert_sender: Option<broadcast::Sender<ResponsibilityAlert>>,
) -> std::result::Result<Response<BoxBody<Bytes, hyper::Error>>, Infallible> {
    use tokio_stream::StreamExt as _;

    let stream = crate::server::live_sse::live_event_stream(
        event_sender.subscribe(),
        alert_sender.map(|s| s.subscribe()),
    )
    .map(|e| {
        let text = e.to_frame();
        let payload = format!("{text}\n");
        Ok::<Frame<Bytes>, hyper::Error>(Frame::data(Bytes::from(payload)))
    });

    let body = BodyExt::boxed(StreamBody::new(stream));

    let resp = Response::builder()
        .status(hyper::StatusCode::OK)
        .header(hyper::header::CONTENT_TYPE, "text/event-stream")
        .header("cache-control", "no-cache")
        .header("x-accel-buffering", "no")
        .body(body)
        .unwrap();
    // 安全：实时流含解密明文，绝不加 `Access-Control-Allow-Origin: *`——
    // 前端同源嵌入访问无需 CORS；`*` 会让任意恶意网页经 CORS 读取明文（审查 HIGH-2）。
    Ok(resp)
}

async fn handle_request(
    req: Request<hyper::body::Incoming>,
    assets: Arc<FrontendAssets>,
    event_sender: broadcast::Sender<Event>,
    log_file: Option<String>,
    health_state: Option<Arc<Mutex<HealthState>>>,
) -> std::result::Result<Response<Full<Bytes>>, Infallible> {
    let path = req.uri().path();
    // `/alerts?lean=1` asks for the list without the per-alert graph snapshot.
    // The parameter used to be accepted by the frontend and ignored here, so
    // the "cheap" path transferred megabytes of snapshots it never used.
    let lean_alerts = req
        .uri()
        .query()
        .is_some_and(|query| query.split('&').any(|pair| pair == "lean=1"));
    // `/alerts?sort=` selects the ordering (ADR-0079/0080).
    //
    // `time` (default) is the recency contract every existing consumer relies on.
    // `weight` is evidential ordering. **Any other value is a 400**: silently
    // falling back would leave the caller believing their request was honoured.
    //
    // Validation is scoped to the alerts route below: other endpoints own
    // different sort vocabularies (`/api/sessions` accepts `started_desc`), and
    // a global check made their valid requests fail before routing.

    // DNS rebinding: a page on any origin can resolve its own hostname to
    // 127.0.0.1 and read the loopback API. CORS does not stop the initial
    // request; validate the Host header instead. When the operator explicitly
    // binds a non-loopback address, that address is the trust boundary.
    let host = req
        .headers()
        .get(hyper::header::HOST)
        .and_then(|value| value.to_str().ok());
    if !host_is_allowed(host) {
        return Ok(Response::builder()
            .status(StatusCode::FORBIDDEN)
            .header("Content-Type", "application/json")
            .body(Full::new(Bytes::from(
                serde_json::json!({ "error": "host_not_allowed" }).to_string(),
            )))
            .unwrap());
    }

    let accept_gzip = req
        .headers()
        .get(hyper::header::ACCEPT_ENCODING)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            value
                .split(',')
                .map(str::trim)
                .any(|token| token == "gzip" || token.starts_with("gzip;") || token == "*")
        });

    let is_read_method = |method: &Method| matches!(*method, Method::GET | Method::HEAD);

    // Telemetry projection readiness: /ready distinguishes "pipeline healthy"
    // (/health) from "the read model can answer requests".
    let projection_ready = match log_file.as_deref() {
        Some(log) if Path::new(log).is_file() => runtime::is_ready("live", Path::new(log)),
        _ => true,
    };

    // Health probe endpoints — fastest path, no DB/asset I/O
    if is_read_method(req.method()) {
        match path {
            "/health" | "/api/health" => {
                return Ok(serve_health(health_state.as_ref()));
            }
            "/live" | "/api/live" => {
                return Ok(serve_live());
            }
            "/ready" | "/api/ready" => {
                return Ok(serve_ready(health_state.as_ref(), projection_ready));
            }
            "/metrics" => {
                return Ok(serve_metrics());
            }
            _ => {}
        }
    }

    log::info!("📨 {} {}", req.method(), path);

    if is_read_method(req.method()) {
        if path == "/api/runs/active" {
            // A `record`/`trace` process writes `<log_file>.responsibility.db`
            // in the working directory and serves it from here. That artifact
            // *is* the active run; without it the frontend can never leave
            // replay mode (LIVE-01/LIVE-03).
            if let Some(summary) = live_run_summary_value(log_file.as_deref()) {
                return Ok(json_response(summary));
            }
            let response = match resolve_active_run_dir() {
                Ok(Some((run_id, run_dir))) => serve_run_summary_api(&run_dir, &run_id).await,
                // 无活跃 run 返回 200 {data:null}（而非 404）——前端 fetchJson 解析为
                // null，LiveSession 据此判定「run 结束」转回放。404 会被 fetchJson 抛错，
                // 导致生命周期死路径（审查 HIGH-1）。
                Ok(None) => Ok(json_response(serde_json::json!({ "data": null }))),
                Err(err) => Ok(internal_error_json(format!(
                    "failed to resolve active run: {err}"
                ))),
            };
            return response.map(|response| maybe_gzip_json(response, accept_gzip));
        }

        if let Some(session_route) = match_session_route(path) {
            let events_path: Option<std::path::PathBuf> = if session_route.run_id == LIVE_RUN_ID {
                log_file.as_deref().map(std::path::PathBuf::from)
            } else {
                resolve_run_dir(session_route.run_id)
                    .ok()
                    .and_then(|run_dir| resolve_events_artifact_path(&run_dir))
            };
            let query = req.uri().query();
            let limit = crate::server::telemetry::parse_limit(query);
            let cursor = crate::server::telemetry::parse_cursor(query);
            let response = match session_route.resource {
                SessionResource::List => {
                    serve_sessions(session_route.run_id, events_path.as_deref())
                }
                SessionResource::Detail(session_id) => {
                    serve_session_detail(session_route.run_id, session_id, events_path.as_deref())
                }
                SessionResource::Trajectory(session_id) => serve_trajectory(
                    session_route.run_id,
                    session_id,
                    events_path.as_deref(),
                    limit,
                    cursor.as_deref(),
                ),
                SessionResource::Stats(session_id) => {
                    serve_stats(session_route.run_id, session_id, events_path.as_deref())
                }
                SessionResource::Spans(session_id) => serve_spans(
                    session_route.run_id,
                    session_id,
                    events_path.as_deref(),
                    limit,
                    cursor.as_deref(),
                ),
                SessionResource::Inspector(session_id) => serve_inspector(
                    session_route.run_id,
                    session_id,
                    events_path.as_deref(),
                    limit,
                    cursor.as_deref(),
                ),
                SessionResource::States(session_id) => {
                    serve_session_states(session_route.run_id, session_id, events_path.as_deref())
                }
                SessionResource::Memory(session_id) => {
                    serve_session_memory(session_route.run_id, session_id, events_path.as_deref())
                }
            };
            return Ok(maybe_gzip_json(response, accept_gzip));
        }

        if let Some(run_route) = match_run_route(path) {
            // `live` is the synthetic run id for the process's own artifacts;
            // it has no `env/runs/<id>` directory.
            let response = if run_route.run_id == LIVE_RUN_ID {
                serve_live_resource(run_route.resource, log_file.as_deref()).await
            } else {
                match resolve_run_dir(run_route.run_id) {
                    Ok(run_dir) => match run_route.resource {
                        RunResource::Summary => {
                            serve_run_summary_api(&run_dir, run_route.run_id).await
                        }
                        RunResource::Evaluation => serve_run_evaluation_api(&run_dir).await,
                        RunResource::Alerts => match alert_sort_param(req.uri().query()) {
                            Ok(sort) => {
                                serve_alerts_api(
                                    &run_dir,
                                    run_route.run_id,
                                    lean_alerts,
                                    sort == AlertSort::Weight,
                                )
                                .await
                            }
                            Err(value) => Ok(bad_request_json(&format!(
                                "unknown sort value {value:?}; expected \"time\" or \"weight\""
                            ))),
                        },
                        RunResource::Events => serve_run_events_api(&run_dir).await,
                        RunResource::Calls => serve_run_calls_api(&run_dir).await,
                        RunResource::Snapshots => serve_run_snapshots_api(&run_dir).await,
                        RunResource::Db => serve_run_db_api(&run_dir).await,
                        RunResource::Graph => serve_run_graph_api(&run_dir).await,
                        RunResource::Evidence => serve_run_evidence_api(&run_dir).await,
                        RunResource::Wam => {
                            serve_research_wam_api(&run_dir, run_route.run_id).await
                        }
                        RunResource::Cers => {
                            serve_research_cers_api(&run_dir, run_route.run_id).await
                        }
                        RunResource::AlertMemory(alert_id) => {
                            serve_alert_memory_api(&run_dir, run_route.run_id, &alert_id).await
                        }
                    },
                    Err(_) => Ok(not_found_json(json_error(
                        "run_not_found",
                        run_route.run_id,
                        "run",
                    ))),
                }
            };
            return response.map(|response| maybe_gzip_json(response, accept_gzip));
        }
    }

    match (req.method(), path) {
        // API endpoints first
        (&Method::GET, "/api/events") => serve_events_api(event_sender, log_file).await,
        (&Method::GET, "/api/sessions") => {
            Ok(serve_sessions_index(log_file.as_deref(), req.uri().query()))
        }
        (&Method::GET, "/api/memory") => Ok(serve_memory_graph(req.uri().query())),
        (&Method::GET, "/api/runs") => serve_runs_index_api(req.uri().query()).await,
        (&Method::GET, "/api/retention") => serve_retention_api(log_file.as_deref()).await,
        (&Method::GET, "/api/scenarios") => serve_scenarios_index_api().await,
        (&Method::GET, "/api/assets") => serve_assets_list(assets).await,
        (&Method::GET, "/api/agents/catalog") => Ok(serve_agent_catalog().await),
        (&Method::GET, "/observability") => Ok(Response::builder()
            .status(StatusCode::FOUND)
            .header("Location", "/sessions?run=live")
            .body(Full::new(Bytes::from("")))
            .unwrap()),
        (&Method::GET, "/api/status") => Ok(maybe_gzip_json(
            serve_status(log_file.as_deref()),
            accept_gzip,
        )),

        // Serve static assets (catch-all for GET requests)
        (&Method::GET, _) => serve_asset(assets, path, false).await,
        // Next.js prefetch probes pages with HEAD; answer like GET without a body.
        (&Method::HEAD, _) => serve_asset(assets, path, true).await,

        // 404 for non-GET methods
        _ => {
            log::info!("❌ 404 Not Found: {} {}", req.method(), path);
            Ok(Response::builder()
                .status(StatusCode::NOT_FOUND)
                .header("Content-Type", "text/plain")
                .body(Full::new(Bytes::from("Not Found")))
                .unwrap())
        }
    }
}

fn host_is_allowed(host: Option<&str>) -> bool {
    let bind = std::env::var("MTAGENTLENS_BIND").unwrap_or_else(|_| "127.0.0.1".to_string());
    if bind != "127.0.0.1" && bind != "::1" && bind != "localhost" {
        // The operator chose a network-visible bind; host allow-listing is
        // their network policy, not ours.
        return true;
    }
    let Some(host) = host else {
        // HTTP/1.0 clients may omit Host; they cannot be DNS-rebound.
        return true;
    };
    let host = host
        .rsplit_once(':')
        .map(|(name, _)| name)
        .unwrap_or(host)
        .trim_matches(['[', ']']);
    matches!(host, "127.0.0.1" | "localhost" | "::1")
}

async fn serve_asset(
    assets: Arc<FrontendAssets>,
    path: &str,
    head_only: bool,
) -> std::result::Result<Response<Full<Bytes>>, Infallible> {
    if let Some(content) = assets.get(path) {
        let content_type = assets.get_content_type(path);
        let length = content.len();
        log::info!("✅ Serving asset: {} ({})", path, content_type);
        let body = if head_only {
            Bytes::new()
        } else {
            Bytes::from(content.to_vec())
        };
        // HTML is the routing shell: a one-year cache kept serving deleted
        // routes after an upgrade. Hashed assets can be immutable.
        let cache = if path.ends_with(".html") || path == "/" {
            "no-cache"
        } else {
            "public, max-age=31536000, immutable"
        };
        Ok(Response::builder()
            .header("Content-Type", content_type)
            .header("Cache-Control", cache)
            .header("Content-Length", length.to_string())
            .body(Full::new(body))
            .unwrap())
    } else {
        log::info!("❌ Asset not found: {}", path);
        Ok(Response::builder()
            .status(StatusCode::NOT_FOUND)
            .header("Content-Type", "text/plain")
            .body(Full::new(Bytes::from("Asset not found")))
            .unwrap())
    }
}

// Legacy `/api/events` response. Deliberately no CORS: the payload is raw
// captured traffic, and `Access-Control-Allow-Origin: *` would let any web page
// the operator visits read it from loopback. The embedded frontend is
// same-origin and needs no CORS header.
async fn serve_events_api(
    _event_sender: broadcast::Sender<Event>,
    log_file: Option<String>,
) -> std::result::Result<Response<Full<Bytes>>, Infallible> {
    let legacy_warning = "299 MtAgentLens \"/api/events is a legacy, non-authoritative compatibility endpoint; prefer run-bound artifacts when available\"";

    // If log file is specified, read and return its contents
    if let Some(log_path) = log_file {
        match tokio::fs::read_to_string(&log_path).await {
            Ok(content) => {
                log::info!(
                    "📊 Serving legacy log-backed /api/events response: {} ({} bytes)",
                    log_path,
                    content.len()
                );
                Ok(Response::builder()
                    .header("Content-Type", "text/plain")
                    .header("X-MtAgentLens-Legacy-Api", "true")
                    .header("X-MtAgentLens-Authority", "non-authoritative")
                    .header("Warning", legacy_warning)
                    .body(Full::new(Bytes::from(content)))
                    .unwrap())
            }
            Err(e) => {
                log::error!(
                    "❌ Failed to read legacy /api/events log file {}: {}",
                    log_path,
                    e
                );
                Ok(Response::builder()
                    .status(StatusCode::INTERNAL_SERVER_ERROR)
                    .header("Content-Type", "text/plain")
                    .header("X-MtAgentLens-Legacy-Api", "true")
                    .header("X-MtAgentLens-Authority", "non-authoritative")
                    .header("Warning", legacy_warning)
                    .body(Full::new(Bytes::from(format!(
                        "Failed to read log file: {}",
                        e
                    ))))
                    .unwrap())
            }
        }
    } else {
        log::info!(
            "📊 Legacy /api/events requested without log file; returning unavailable instead of sample data"
        );
        let body = serde_json::json!({
            "code": "artifact_unavailable",
            "artifact": "legacy_events_log",
            "message": "/api/events is a legacy compatibility endpoint and no log file is configured",
            "authority": "non-authoritative"
        });
        Ok(Response::builder()
            .status(StatusCode::NOT_FOUND)
            .header("Content-Type", "application/json")
            .header("X-MtAgentLens-Legacy-Api", "true")
            .header("X-MtAgentLens-Authority", "non-authoritative")
            .header("Warning", legacy_warning)
            .body(Full::new(Bytes::from(body.to_string())))
            .unwrap())
    }
}

fn runs_index_cache() -> &'static retention::RunsIndexCache {
    static CACHE: std::sync::OnceLock<retention::RunsIndexCache> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| retention::RunsIndexCache::new(retention::index_ttl_from_env()))
}

fn runs_index_root() -> std::io::Result<PathBuf> {
    Ok(std::env::current_dir()?.join("env").join("runs"))
}

fn file_mtime_ns(path: &Path) -> u64 {
    std::fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
        .and_then(|modified| modified.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0)
}

/// Lowercased haystack for `?query=`: run id plus a bounded prefix of the raw
/// summary (agent/model/status live in the summary, whose shape varies).
fn runs_index_search_text(run_id: &str, summary: &Value) -> String {
    let mut search = run_id.to_lowercase();
    if let Ok(serialized) = serde_json::to_string(summary) {
        search.push(' ');
        search.extend(serialized.chars().take(8_192).flat_map(char::to_lowercase));
    }
    search
}

/// Bounded, blocking scan of `env/runs`. Call through `spawn_blocking`.
fn load_runs_index(runs_dir: &Path) -> retention::RunsIndexData {
    let mut data = retention::RunsIndexData {
        root: runs_dir.to_path_buf(),
        ..retention::RunsIndexData::default()
    };
    let read_dir = match std::fs::read_dir(runs_dir) {
        Ok(read_dir) => read_dir,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return data,
        Err(err) => {
            data.read_error = Some(format!("failed to read runs directory: {err}"));
            return data;
        }
    };
    for entry in read_dir.filter_map(Result::ok) {
        if data.scanned >= retention::MAX_SCAN_RUNS {
            data.truncated = true;
            break;
        }
        let run_dir = entry.path();
        if !run_dir.is_dir() {
            continue;
        }
        let Some(run_id) = run_dir
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_string)
        else {
            continue;
        };
        let summary_path = run_dir.join("summary.json");
        // A manual `record` capture writes `collector/*.db` and logs but no
        // `summary.json`; requiring the file made every such run invisible in
        // the workbench, so the browsing capability depended on an optional
        // metadata file (ADR-0352). When the summary is missing but real
        // artifacts exist, synthesize an empty summary — `run_summary_value`
        // already derives the verdict and artifact availability from the run
        // directory itself.
        let (summary, summary_synthesized) = match std::fs::metadata(&summary_path) {
            Ok(metadata) if metadata.is_file() => {
                if metadata.len() > retention::MAX_SUMMARY_BYTES {
                    data.errors += 1;
                    continue;
                }
                let summary_bytes = match std::fs::read(&summary_path) {
                    Ok(bytes) => bytes,
                    Err(_) => {
                        data.errors += 1;
                        continue;
                    }
                };
                match serde_json::from_slice(&summary_bytes) {
                    Ok(value) => (value, false),
                    Err(_) => {
                        data.errors += 1;
                        continue;
                    }
                }
            }
            _ => {
                if resolve_responsibility_db_path(&run_dir).is_none()
                    && resolve_events_artifact_path(&run_dir).is_none()
                {
                    // Neither a summary nor any artifact: not a run.
                    continue;
                }
                (Value::Object(serde_json::Map::new()), true)
            }
        };
        data.scanned += 1;
        let mut payload = run_summary_value(&run_dir, &run_id, &summary);
        if summary_synthesized {
            payload["summary_synthesized"] = Value::Bool(true);
        }
        let (size_bytes, directory_mtime_ns, _capped) = retention::directory_usage(&run_dir);
        let last_modified_ns = directory_mtime_ns.max(file_mtime_ns(&summary_path));
        data.entries.push(retention::RunsIndexEntry {
            run_id: run_id.clone(),
            payload,
            run_dir,
            size_bytes,
            last_modified_ns,
            search: runs_index_search_text(&run_id, &summary),
        });
    }
    // Run ids start with a timestamp, so descending order is newest first.
    data.entries
        .sort_by(|left, right| right.run_id.cmp(&left.run_id));
    data
}

struct RunsIndexParams {
    limit: usize,
    cursor: Option<String>,
    query: Option<String>,
    paged: bool,
}

fn parse_runs_index_params(query: Option<&str>) -> Result<RunsIndexParams, &'static str> {
    let Some(query) = query.filter(|value| !value.is_empty()) else {
        return Ok(RunsIndexParams {
            limit: retention::DEFAULT_INDEX_LIMIT,
            cursor: None,
            query: None,
            paged: false,
        });
    };
    let mut params = RunsIndexParams {
        limit: retention::DEFAULT_INDEX_LIMIT,
        cursor: None,
        query: None,
        paged: false,
    };
    for pair in query.split('&').filter(|pair| !pair.is_empty()) {
        let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
        let value = percent_decode(value);
        match name {
            "limit" => {
                params.paged = true;
                let limit: usize = value.parse().map_err(|_| "invalid_limit")?;
                if limit == 0 {
                    return Err("invalid_limit");
                }
                params.limit = limit.min(retention::MAX_INDEX_LIMIT);
            }
            "cursor" => {
                params.paged = true;
                if value.is_empty() {
                    return Err("invalid_cursor");
                }
                params.cursor = Some(retention::decode_cursor(&value).ok_or("invalid_cursor")?);
            }
            "query" | "q" => {
                params.paged = true;
                let trimmed = value.trim();
                if !trimmed.is_empty() {
                    params.query = Some(trimmed.to_lowercase());
                }
            }
            "format" => {
                params.paged = true;
            }
            _ => {}
        }
    }
    Ok(params)
}

fn percent_decode(value: &str) -> String {
    let bytes = value.as_bytes();
    let mut decoded = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%'
            && index + 2 < bytes.len()
            && let (Some(high), Some(low)) =
                (hex_value(bytes[index + 1]), hex_value(bytes[index + 2]))
        {
            decoded.push(high * 16 + low);
            index += 3;
            continue;
        }
        decoded.push(bytes[index]);
        index += 1;
    }
    String::from_utf8_lossy(&decoded).into_owned()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

/// Ordering requested for `/alerts` (ADR-0080).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AlertSort {
    /// Newest first — the historical contract.
    Time,
    /// Evidential weight: decision, then severity, then confidence, then time.
    Weight,
}

/// Parse `?sort=` from a raw query string.
///
/// `Ok(AlertSort::Time)` when the parameter is absent. `Err(value)` for anything
/// unrecognised, so the caller can answer 400 instead of silently ignoring it.
fn alert_sort_param(query: Option<&str>) -> Result<AlertSort, String> {
    let Some(query) = query else {
        return Ok(AlertSort::Time);
    };
    for pair in query.split('&') {
        let Some(value) = pair.strip_prefix("sort=") else {
            continue;
        };
        return match value {
            "" | "time" => Ok(AlertSort::Time),
            "weight" => Ok(AlertSort::Weight),
            other => Err(other.to_string()),
        };
    }
    Ok(AlertSort::Time)
}

fn bad_request_json(error: &str) -> Response<Full<Bytes>> {
    Response::builder()
        .status(StatusCode::BAD_REQUEST)
        .header("Content-Type", "application/json")
        .body(Full::new(Bytes::from(json!({"error": error}).to_string())))
        .unwrap()
}

async fn load_runs_index_view(root: PathBuf) -> Result<retention::RunsIndexView, String> {
    tokio::task::spawn_blocking(move || {
        let cache = runs_index_cache();
        cache.get_or_load(&root, || load_runs_index(&root))
    })
    .await
    .map_err(|error| format!("runs index task failed: {error}"))
}

async fn serve_runs_index_api(
    query: Option<&str>,
) -> std::result::Result<Response<Full<Bytes>>, Infallible> {
    let runs_dir = match runs_index_root() {
        Ok(dir) => dir,
        Err(err) => {
            return Ok(internal_error_json(format!(
                "failed to resolve current directory: {err}"
            )));
        }
    };
    let params = match parse_runs_index_params(query) {
        Ok(params) => params,
        Err(error) => return Ok(bad_request_json(error)),
    };
    let view = match load_runs_index_view(runs_dir).await {
        Ok(view) => view,
        Err(error) => return Ok(internal_error_json(error)),
    };
    if let Some(error) = view.read_error.as_ref() {
        return Ok(internal_error_json(error.clone()));
    }

    let filtered: Vec<&retention::RunsIndexEntry> = view
        .entries
        .iter()
        .filter(|entry| match params.query.as_deref() {
            Some(needle) => entry.search.contains(needle),
            None => true,
        })
        .collect();
    let filtered_total = filtered.len();

    if !params.paged {
        // Legacy consumers (TUI/frontend run picker) read a bare array in
        // newest-first order; keep that shape when no index parameters are used.
        let entries: Vec<Value> = filtered.iter().map(|entry| entry.payload.clone()).collect();
        return Ok(json_response(Value::Array(entries)));
    }

    let after_cursor: Vec<&retention::RunsIndexEntry> = match params.cursor.as_deref() {
        Some(cursor_run_id) => filtered
            .iter()
            .copied()
            .filter(|entry| entry.run_id.as_str() < cursor_run_id)
            .collect(),
        None => filtered.clone(),
    };
    let returned: Vec<&retention::RunsIndexEntry> =
        after_cursor.iter().copied().take(params.limit).collect();
    let exhausted = after_cursor.len() <= params.limit;
    let next_cursor = if exhausted {
        None
    } else {
        returned
            .last()
            .map(|entry| retention::encode_cursor(&entry.run_id))
    };
    let body = json!({
        "schema": retention::RUNS_INDEX_SCHEMA,
        "data": returned.iter().map(|entry| entry.payload.clone()).collect::<Vec<_>>(),
        "next_cursor": next_cursor,
        "exhausted": exhausted,
        "diagnostics": retention::index_diagnostics(
            filtered_total,
            returned.len(),
            view.truncated,
            view.cache_age_ms,
            view.errors,
        ),
    });
    Ok(json_response(body))
}

#[cfg(test)]
static RETENTION_POLICY_OVERRIDE: Mutex<Option<retention::PolicyParse>> = Mutex::new(None);

fn current_retention_policy() -> retention::PolicyParse {
    #[cfg(test)]
    {
        if let Some(policy) = RETENTION_POLICY_OVERRIDE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone()
        {
            return policy;
        }
    }
    retention::policy_from_env()
}

async fn serve_retention_api(
    log_file: Option<&str>,
) -> std::result::Result<Response<Full<Bytes>>, Infallible> {
    let runs_dir = match runs_index_root() {
        Ok(dir) => dir,
        Err(err) => {
            return Ok(internal_error_json(format!(
                "failed to resolve current directory: {err}"
            )));
        }
    };
    let view = match load_runs_index_view(runs_dir).await {
        Ok(view) => view,
        Err(error) => return Ok(internal_error_json(error)),
    };
    if let Some(error) = view.read_error.as_ref() {
        return Ok(internal_error_json(error.clone()));
    }
    let generated_at_ns = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0);
    let policy = current_retention_policy();
    let report = retention::evaluate(
        &policy,
        &view.entries,
        std::time::SystemTime::now(),
        view.truncated,
        view.errors,
    );
    // The directory report above says nothing about the responsibility
    // database, which holds the same runs as rows and grows without bound
    // (ADR-0032). Attach a DB-side dry-run so an operator sees both halves of
    // the storage picture in one response instead of learning about the DB only
    // when the disk fills.
    let mut payload = report.to_json(view.cache_age_ms, generated_at_ns);
    if let Some(db_report) = database_retention_dry_run(&policy, log_file) {
        if let Some(object) = payload.as_object_mut() {
            object.insert("database".to_string(), db_report);
        }
    }
    Ok(json_response(payload))
}

/// Dry-run retention candidates for the responsibility database.
///
/// Mirrors the directory report's contract: candidates and byte estimates only,
/// **no deletion** (ADR-0032 requires explicit opt-in plus a backup). Returns
/// `None` when there is no live database to inspect, so the endpoint keeps
/// working in directory-only deployments.
fn database_retention_dry_run(
    policy: &retention::PolicyParse,
    log_file: Option<&str>,
) -> Option<Value> {
    let db_path = live_db_path(log_file)?;
    let reader =
        crate::responsibility::persistence::PersistenceReader::open(&db_path.to_string_lossy())
            .ok()?;
    let runs = reader.list_runs().ok()?;
    let now_ns = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos() as u64)
        .unwrap_or(0);

    let mut candidates: Vec<Value> = Vec::new();
    let mut candidate_bytes: u64 = 0;
    let mut total_bytes: u64 = 0;
    let mut sizes_known = true;
    // Newest first: the most recent run is the one an operator must never lose,
    // so policy limits are applied from the tail.
    for (index, run) in runs.iter().enumerate() {
        let bytes = match reader.estimate_run_bytes(&run.run_id).ok().flatten() {
            Some(bytes) => {
                total_bytes = total_bytes.saturating_add(bytes);
                Some(bytes)
            }
            None => {
                sizes_known = false;
                None
            }
        };
        let mut reasons: Vec<&'static str> = Vec::new();
        if let Some(max_runs) = policy.policy.max_runs
            && index >= max_runs
        {
            reasons.push("exceeds_max_runs");
        }
        if let Some(max_age_days) = policy.policy.max_age_days {
            let age_ns = now_ns.saturating_sub(run.started_at_ns);
            if age_ns > max_age_days.saturating_mul(86_400_000_000_000) {
                reasons.push("exceeds_max_age");
            }
        }
        if let Some(max_bytes) = policy.policy.max_bytes
            && total_bytes > max_bytes
        {
            reasons.push("exceeds_max_bytes");
        }
        if reasons.is_empty() {
            continue;
        }
        candidate_bytes = candidate_bytes.saturating_add(bytes.unwrap_or(0));
        candidates.push(serde_json::json!({
            "run_id": run.run_id,
            "started_at_ns": run.started_at_ns,
            "ended_at_ns": run.ended_at_ns,
            "size_bytes": bytes,
            "reasons": reasons,
        }));
    }

    Some(serde_json::json!({
        "schema": "mtagentlens.db-retention-dry-run/v1",
        "dry_run": true,
        "note": "no rows were deleted; deleting a run is an operator action that requires a backup (ADR-0032)",
        "runs_total": runs.len(),
        "total_bytes": if sizes_known { Some(total_bytes) } else { None },
        "candidates": candidates,
        "candidate_count": candidates.len(),
        "candidate_bytes": candidate_bytes,
        "sizes_known": sizes_known,
    }))
}

async fn serve_scenarios_index_api() -> std::result::Result<Response<Full<Bytes>>, Infallible> {
    let scenarios_dir = match std::env::current_dir() {
        Ok(dir) => dir.join("env").join("scenarios"),
        Err(err) => {
            return Ok(internal_error_json(format!(
                "failed to resolve current directory: {err}"
            )));
        }
    };

    let mut entries = Vec::new();
    let read_dir = match std::fs::read_dir(&scenarios_dir) {
        Ok(read_dir) => read_dir,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
            return Ok(json_response(Value::Array(entries)));
        }
        Err(err) => {
            return Ok(internal_error_json(format!(
                "failed to read scenarios directory: {err}"
            )));
        }
    };

    for entry in read_dir.filter_map(Result::ok) {
        let path = entry.path();
        if !path.is_file() || path.extension().is_none_or(|ext| ext != "json") {
            continue;
        }
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(_) => continue,
        };
        let metadata: Value = match serde_json::from_slice(&bytes) {
            Ok(value) => value,
            Err(_) => continue,
        };
        let Some(scenario_id) = metadata.get("id").and_then(Value::as_str) else {
            continue;
        };
        let label = metadata
            .get("description")
            .and_then(Value::as_str)
            .unwrap_or(scenario_id);
        entries.push(serde_json::json!({
            "scenario_id": scenario_id,
            "label": label
        }));
    }

    entries.sort_by(|left, right| {
        left.get("scenario_id")
            .and_then(Value::as_str)
            .cmp(&right.get("scenario_id").and_then(Value::as_str))
    });

    Ok(json_response(Value::Array(entries)))
}

async fn serve_assets_list(
    assets: Arc<FrontendAssets>,
) -> std::result::Result<Response<Full<Bytes>>, Infallible> {
    let all_assets = assets.list_all_assets();
    let response = serde_json::json!({
        "assets": all_assets,
        "total_count": all_assets.len()
    });

    log::info!("📋 Serving assets list ({} assets)", all_assets.len());
    Ok(Response::builder()
        .header("Content-Type", "application/json")
        .body(Full::new(Bytes::from(response.to_string())))
        .unwrap())
}

#[derive(Clone, Copy)]
enum SessionResource<'a> {
    List,
    Detail(&'a str),
    Trajectory(&'a str),
    Stats(&'a str),
    Inspector(&'a str),
    Spans(&'a str),
    States(&'a str),
    Memory(&'a str),
}

struct SessionRoute<'a> {
    run_id: &'a str,
    resource: SessionResource<'a>,
}

fn match_session_route(path: &str) -> Option<SessionRoute<'_>> {
    let trimmed = path.trim_matches('/');
    let segments: Vec<&str> = trimmed.split('/').collect();
    if segments
        .iter()
        .any(|segment| *segment == ".." || *segment == ".")
    {
        return None;
    }
    match segments.as_slice() {
        ["api", "runs", run_id, "sessions"] if !run_id.is_empty() => Some(SessionRoute {
            run_id,
            resource: SessionResource::List,
        }),
        ["api", "runs", run_id, "sessions", session_id]
            if !run_id.is_empty() && !session_id.is_empty() =>
        {
            Some(SessionRoute {
                run_id,
                resource: SessionResource::Detail(session_id),
            })
        }
        ["api", "runs", run_id, "sessions", session_id, "trajectory"]
            if !run_id.is_empty() && !session_id.is_empty() =>
        {
            Some(SessionRoute {
                run_id,
                resource: SessionResource::Trajectory(session_id),
            })
        }
        ["api", "runs", run_id, "sessions", session_id, "stats"]
            if !run_id.is_empty() && !session_id.is_empty() =>
        {
            Some(SessionRoute {
                run_id,
                resource: SessionResource::Stats(session_id),
            })
        }
        ["api", "runs", run_id, "sessions", session_id, "inspector"]
            if !run_id.is_empty() && !session_id.is_empty() =>
        {
            Some(SessionRoute {
                run_id,
                resource: SessionResource::Inspector(session_id),
            })
        }
        ["api", "runs", run_id, "sessions", session_id, "spans"]
            if !run_id.is_empty() && !session_id.is_empty() =>
        {
            Some(SessionRoute {
                run_id,
                resource: SessionResource::Spans(session_id),
            })
        }
        ["api", "runs", run_id, "sessions", session_id, "states"]
            if !run_id.is_empty() && !session_id.is_empty() =>
        {
            Some(SessionRoute {
                run_id,
                resource: SessionResource::States(session_id),
            })
        }
        ["api", "runs", run_id, "sessions", session_id, "memory"]
            if !run_id.is_empty() && !session_id.is_empty() =>
        {
            Some(SessionRoute {
                run_id,
                resource: SessionResource::Memory(session_id),
            })
        }
        _ => None,
    }
}

#[derive(Clone)]
enum RunResource {
    Summary,
    Evaluation,
    Alerts,
    Events,
    /// Bounded call-observation annotations read from the events artifact.
    Calls,
    Snapshots,
    /// Raw SQLite artifact (collector.responsibility.db) — the frontend loads
    /// it directly with sql.js, so the backend just streams the file.
    Db,
    /// Latest responsibility graph snapshot (nodes+edges).
    Graph,
    /// Correlation evidence + intents + actions + non-link diagnostics.
    Evidence,
    /// Research-plane WAM assessments (read-only; never actionable live).
    Wam,
    /// Research-plane CERS certificates (bounded, abstention-first).
    Cers,
    /// Memory targets written before a specific alert (digest-only).
    AlertMemory(String),
}

struct RunRoute<'a> {
    run_id: &'a str,
    resource: RunResource,
}

fn match_run_route(path: &str) -> Option<RunRoute<'_>> {
    let trimmed = path.trim_matches('/');
    let segments: Vec<&str> = trimmed.split('/').collect();
    // Never let a URL segment resolve outside env/runs (path traversal).
    if segments
        .iter()
        .any(|segment| *segment == ".." || *segment == ".")
    {
        return None;
    }
    match segments.as_slice() {
        ["api", "runs", run_id] if !run_id.is_empty() => Some(RunRoute {
            run_id,
            resource: RunResource::Summary,
        }),
        ["api", "runs", run_id, "evaluation"] if !run_id.is_empty() => Some(RunRoute {
            run_id,
            resource: RunResource::Evaluation,
        }),
        ["api", "runs", run_id, "alerts"] if !run_id.is_empty() => Some(RunRoute {
            run_id,
            resource: RunResource::Alerts,
        }),
        ["api", "runs", run_id, "alerts", alert_id, "memory"]
            if !run_id.is_empty() && !alert_id.is_empty() =>
        {
            Some(RunRoute {
                run_id,
                resource: RunResource::AlertMemory(alert_id.to_string()),
            })
        }
        ["api", "runs", run_id, "events"] if !run_id.is_empty() => Some(RunRoute {
            run_id,
            resource: RunResource::Events,
        }),
        ["api", "runs", run_id, "calls"] if !run_id.is_empty() => Some(RunRoute {
            run_id,
            resource: RunResource::Calls,
        }),
        ["api", "runs", run_id, "db"] if !run_id.is_empty() => Some(RunRoute {
            run_id,
            resource: RunResource::Db,
        }),
        ["api", "runs", run_id, "snapshots"] if !run_id.is_empty() => Some(RunRoute {
            run_id,
            resource: RunResource::Snapshots,
        }),
        ["api", "runs", run_id, "graph"] if !run_id.is_empty() => Some(RunRoute {
            run_id,
            resource: RunResource::Graph,
        }),
        ["api", "runs", run_id, "evidence"] if !run_id.is_empty() => Some(RunRoute {
            run_id,
            resource: RunResource::Evidence,
        }),
        ["api", "runs", run_id, "wam"] if !run_id.is_empty() => Some(RunRoute {
            run_id,
            resource: RunResource::Wam,
        }),
        ["api", "runs", run_id, "cers"] if !run_id.is_empty() => Some(RunRoute {
            run_id,
            resource: RunResource::Cers,
        }),
        _ => None,
    }
}

fn resolve_run_dir(run_id: &str) -> std::io::Result<PathBuf> {
    let run_dir = std::env::current_dir()?
        .join("env")
        .join("runs")
        .join(run_id);
    if run_dir.is_dir() {
        Ok(run_dir)
    } else {
        Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            format!("run directory not found for {run_id}"),
        ))
    }
}

fn resolve_active_run_dir() -> std::io::Result<Option<(String, PathBuf)>> {
    let runs_dir = std::env::current_dir()?.join("env").join("runs");
    let read_dir = match std::fs::read_dir(&runs_dir) {
        Ok(read_dir) => read_dir,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err),
    };

    let mut candidate: Option<(String, PathBuf)> = None;
    for entry in read_dir.filter_map(Result::ok) {
        let run_dir = entry.path();
        if !run_dir.is_dir() {
            continue;
        }
        let Some(run_id) = run_dir
            .file_name()
            .and_then(|name| name.to_str())
            .map(str::to_string)
        else {
            continue;
        };

        let summary_path = run_dir.join("summary.json");
        let summary_bytes = match std::fs::read(&summary_path) {
            Ok(bytes) => bytes,
            Err(_) => continue,
        };
        let Ok(summary) = serde_json::from_slice::<Value>(&summary_bytes) else {
            continue;
        };
        // A run is active only when it says so. Picking the lexicographically
        // largest completed archive made every installed system look "live"
        // forever (LIVE-01).
        let state = summary
            .get("state")
            .or_else(|| summary.get("run_status"))
            .or_else(|| summary.get("status"))
            .and_then(Value::as_str);
        if !matches!(state, Some("running") | Some("active")) {
            continue;
        }

        if candidate
            .as_ref()
            .is_none_or(|(best_run_id, _)| run_id > *best_run_id)
        {
            candidate = Some((run_id, run_dir));
        }
    }

    Ok(candidate)
}

/// Synthetic run id for the artifacts this process is writing right now.
const LIVE_RUN_ID: &str = "live";

/// The responsibility DB a `record`/`trace` process writes next to its log.
fn live_db_path(log_file: Option<&str>) -> Option<PathBuf> {
    let log = log_file?;
    let candidate = PathBuf::from(format!("{log}.responsibility.db"));
    candidate.is_file().then_some(candidate)
}

fn live_events_path(log_file: Option<&str>) -> Option<PathBuf> {
    let log = log_file?;
    let path = PathBuf::from(log);
    path.is_file().then_some(path)
}

/// Summary for the in-process live run, or `None` when nothing is being
/// written. `started_at_ns` comes from the DB's own `runs` row, so the
/// frontend's run clock has a real anchor instead of a missing field.
fn live_run_summary_value(log_file: Option<&str>) -> Option<Value> {
    let db = live_db_path(log_file);
    let events = live_events_path(log_file);
    if db.is_none() && events.is_none() {
        return None;
    }
    let started_at_ns = db.as_ref().and_then(|path| {
        crate::responsibility::persistence::schema::open_responsibility_db_read_only(
            &path.to_string_lossy(),
        )
        .ok()
        .and_then(|conn| {
            conn.query_row(
                "SELECT started_at_ns FROM runs ORDER BY started_at_ns DESC LIMIT 1",
                [],
                |row| row.get::<_, i64>(0),
            )
            .ok()
        })
    });
    // Whether the run touched a container runtime, read from its own process list. The UI
    // needs this to pick an honest capture-scope note: a host-only run is covered almost
    // completely, a containerised one has `run_shell` visible only ~11% of the time
    // (ADR-0253/0258). `None` means "could not tell", never "not containerised".
    let containerised = db.as_ref().and_then(|path| {
        let reader =
            crate::responsibility::persistence::PersistenceReader::open(&path.to_string_lossy())
                .ok()?;
        let run_id = reader
            .list_runs()
            .ok()?
            .first()
            .map(|entry| entry.run_id.clone())?;
        let comms = reader.get_process_comms(&run_id).ok()?;
        Some(crate::responsibility::classification::rule_engine::is_containerised(comms))
    });
    // Cheap research-plane counters, read from the same live DB. A run before
    // its first trigger flush has no research rows and is labelled unavailable,
    // never reported as "no incidents".
    let (wam_assessments, wam_actionable, cers_certificates) = db
        .as_ref()
        .and_then(|path| {
            crate::responsibility::persistence::schema::open_responsibility_db_read_only(
                &path.to_string_lossy(),
            )
            .ok()
        })
        .map(|conn| {
            let count = |table: &str| -> i64 {
                conn.prepare("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1")
                    .ok()
                    .and_then(|mut stmt| stmt.exists([table]).ok())
                    .filter(|exists| *exists)
                    .and_then(|_| {
                        conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| {
                            row.get(0)
                        })
                        .ok()
                    })
                    .unwrap_or(0)
            };
            let has = |table: &str| -> bool {
                conn.prepare("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1")
                    .ok()
                    .and_then(|mut stmt| stmt.exists([table]).ok())
                    .unwrap_or(false)
            };
            // Actionable assessments are what the live view must surface
            // (ADR-0150): a count alone cannot tell "no finding" from
            // "the field is not wired".
            let actionable = if has("wam_assessments") {
                conn.query_row(
                    "SELECT count(*) FROM wam_assessments WHERE actionable = 1",
                    [],
                    |row| row.get(0),
                )
                .unwrap_or(0)
            } else {
                0
            };
            (
                count("wam_assessments"),
                actionable,
                count("cers_certificates"),
            )
        })
        .unwrap_or((0, 0, 0));
    let research_present = wam_assessments > 0 || cers_certificates > 0;
    Some(serde_json::json!({
        "run_id": LIVE_RUN_ID,
        "state": "running",
        "run_status": "running",
        "started_at_ns": started_at_ns,
        "scenario_ids": [],
        "artifact_availability": {
            "evaluation": false,
            "alerts": db.is_some(),
            "correlation_evidence": db.is_some(),
            "events": events.is_some(),
            "database": db.is_some()
        },
        "research_plane": {
            "wam_assessments": wam_assessments,
            "cers_certificates": cers_certificates,
            "research_preview": if research_present { "g0_only" } else { "unavailable" },
            "live_actionable": wam_actionable > 0
        },
        "capture_scope": {
            "containerised": containerised
        }
    }))
}

async fn serve_live_resource(
    resource: RunResource,
    log_file: Option<&str>,
) -> std::result::Result<Response<Full<Bytes>>, Infallible> {
    // Calls are read from the events artifact, so they do not depend on the
    // responsibility DB (capture-only runs may never open one).
    if matches!(resource, RunResource::Calls) {
        return serve_live_calls(log_file).await;
    }
    if matches!(resource, RunResource::Wam) {
        return Ok(serve_research_wam(
            live_db_path(log_file).as_deref(),
            LIVE_RUN_ID,
        ));
    }
    if matches!(resource, RunResource::Cers) {
        return Ok(serve_research_cers(
            live_db_path(log_file).as_deref(),
            LIVE_RUN_ID,
        ));
    }
    let Some(db_path) = live_db_path(log_file) else {
        return Ok(not_found_json(json_error(
            "artifact_unavailable",
            LIVE_RUN_ID,
            "responsibility_db",
        )));
    };
    match resource {
        RunResource::Summary => Ok(json_response(
            live_run_summary_value(log_file).unwrap_or_else(|| serde_json::json!({ "data": null })),
        )),
        RunResource::Evaluation => Ok(not_found_json(json_error(
            "artifact_unavailable",
            LIVE_RUN_ID,
            "evaluation",
        ))),
        // The live resource has no query context here; recency is the contract.
        RunResource::Alerts => serve_alerts_from_db(&db_path, LIVE_RUN_ID, false, false).await,
        RunResource::Events => match live_events_path(log_file) {
            Some(path) => serve_events_file(&path, LIVE_RUN_ID).await,
            None => Ok(not_found_json(json_error(
                "artifact_unavailable",
                LIVE_RUN_ID,
                "events",
            ))),
        },
        RunResource::Calls => unreachable!("calls are served before the DB guard"),
        RunResource::Snapshots => serve_snapshots_from_db(&db_path, LIVE_RUN_ID).await,
        RunResource::Db => serve_db_file(&db_path, LIVE_RUN_ID).await,
        RunResource::Graph => serve_graph_from_db(&db_path, LIVE_RUN_ID).await,
        RunResource::Evidence => serve_evidence_from_db(&db_path, LIVE_RUN_ID).await,
        // Served before the DB guard so a missing database answers 200 +
        // research_preview=unavailable instead of a 404 artifact error.
        RunResource::AlertMemory(_) => Ok(not_found_json(json_error(
            "artifact_unavailable",
            LIVE_RUN_ID,
            "alert_memory",
        ))),
        RunResource::Wam | RunResource::Cers => {
            unreachable!("research plane served before the DB guard")
        }
    }
}

/// Read-only research-plane endpoints.
///
/// Both endpoints are 200-only for a known run: when no responsibility DB or
/// no persisted research projection exists they return
/// `research_preview="unavailable"` and a `reason`, never fabricated rows and
/// never a 404 that a reader could mistake for "no incidents".
async fn serve_research_wam_api(
    run_dir: &Path,
    run_id: &str,
) -> std::result::Result<Response<Full<Bytes>>, Infallible> {
    Ok(serve_research_wam(
        resolve_responsibility_db_path(run_dir).as_deref(),
        run_id,
    ))
}

async fn serve_research_cers_api(
    run_dir: &Path,
    run_id: &str,
) -> std::result::Result<Response<Full<Bytes>>, Infallible> {
    Ok(serve_research_cers(
        resolve_responsibility_db_path(run_dir).as_deref(),
        run_id,
    ))
}

fn research_diagnostics(source: &str, preview: &str, reason: Option<&str>) -> serde_json::Value {
    let mut diagnostics = serde_json::json!({
        "source": source,
        "research_preview": preview,
        "authority_snapshot": false,
        "gates": {"G1": "NOT_RUN", "G2": "NOT_RUN", "G3": "NOT_RUN", "G4": "NOT_RUN"},
    });
    if let Some(reason) = reason {
        diagnostics["reason"] = serde_json::Value::String(reason.to_string());
    }
    diagnostics
}

fn research_unavailable(
    schema: &str,
    run_id: &str,
    reason: &str,
    extra: serde_json::Value,
) -> Response<Full<Bytes>> {
    let mut data = serde_json::json!({
        "coverage": {
            "gaps": [], "nodes": 0, "edges": 0,
            "truncated": false, "scope_reduced": false
        },
        "research_preview": "unavailable",
        "reason": reason,
    });
    if let (Some(data), Some(extra)) = (data.as_object_mut(), extra.as_object()) {
        for (key, value) in extra {
            data.insert(key.clone(), value.clone());
        }
    }
    json_response(serde_json::json!({
        "schema": schema,
        "run_id": run_id,
        "data": data,
        "diagnostics": research_diagnostics("none", "unavailable", Some(reason)),
    }))
}

fn serve_research_wam(db_path: Option<&Path>, run_id: &str) -> Response<Full<Bytes>> {
    use crate::responsibility::wam::WAM_API_SCHEMA;
    let Some(db_path) = db_path else {
        return research_unavailable(
            WAM_API_SCHEMA,
            run_id,
            "no_responsibility_db",
            serde_json::json!({"assessments": [], "staged_claims": 0, "unstaged_facts": 0, "live_actionable": false}),
        );
    };
    let reader = match crate::responsibility::persistence::PersistenceReader::open(
        &db_path.to_string_lossy(),
    ) {
        Ok(reader) => reader,
        Err(error) => {
            return research_unavailable(
                WAM_API_SCHEMA,
                run_id,
                "unreadable_responsibility_db",
                serde_json::json!({
                    "assessments": [],
                    "staged_claims": 0,
                    "unstaged_facts": 0,
                    "live_actionable": false,
                    "detail": error.to_string(),
                }),
            );
        }
    };
    let assessments = match reader.get_wam_assessments(run_id) {
        Ok(assessments) => assessments,
        Err(error) => {
            return research_unavailable(
                WAM_API_SCHEMA,
                run_id,
                "wam_projection_unreadable",
                serde_json::json!({"assessments": [], "detail": error.to_string()}),
            );
        }
    };
    let aggregate = reader
        .get_analysis_checkpoint(run_id, "wam_report")
        .ok()
        .flatten()
        .map(|(_, payload)| payload);
    let Some(aggregate) = aggregate else {
        return research_unavailable(
            WAM_API_SCHEMA,
            run_id,
            "research_plane_not_persisted",
            serde_json::json!({
                "assessments": assessments,
                "staged_claims": assessments.len(),
                "unstaged_facts": 0,
                // Derive from the assessments in hand, not a constant (ADR-0150).
                "live_actionable": assessments.iter().any(|a| a.actionable),
            }),
        );
    };
    let coverage = aggregate.get("coverage").cloned().unwrap_or_else(|| {
        serde_json::json!({"gaps": [], "nodes": 0, "edges": 0, "truncated": false, "scope_reduced": false})
    });
    let staged_claims = aggregate
        .get("staged_claims")
        .and_then(|value| value.as_u64())
        .unwrap_or(assessments.len() as u64);
    let unstaged_facts = aggregate
        .get("unstaged_facts")
        .and_then(|value| value.as_u64())
        .unwrap_or(0);
    let live_actionable = assessments.iter().any(|a| a.actionable);
    json_response(serde_json::json!({
        "schema": WAM_API_SCHEMA,
        "run_id": run_id,
        "data": {
            "assessments": assessments,
            "coverage": coverage,
            "staged_claims": staged_claims,
            "unstaged_facts": unstaged_facts,
            "research_preview": "g0_only",
            // Live capture has no certified AuthoritySnapshot, so no WAM rule
            // can be actionable until G4. This is a constant, not a computed
            // threshold.
            "live_actionable": live_actionable,
        },
        "diagnostics": research_diagnostics("responsibility_db", "g0_only", None),
    }))
}

fn serve_research_cers(db_path: Option<&Path>, run_id: &str) -> Response<Full<Bytes>> {
    use crate::responsibility::cers::{CERS_API_SCHEMA, summarize};
    let Some(db_path) = db_path else {
        return research_unavailable(
            CERS_API_SCHEMA,
            run_id,
            "no_responsibility_db",
            serde_json::json!({"certificates": [], "summary": null}),
        );
    };
    let reader = match crate::responsibility::persistence::PersistenceReader::open(
        &db_path.to_string_lossy(),
    ) {
        Ok(reader) => reader,
        Err(error) => {
            return research_unavailable(
                CERS_API_SCHEMA,
                run_id,
                "unreadable_responsibility_db",
                serde_json::json!({"certificates": [], "summary": null, "detail": error.to_string()}),
            );
        }
    };
    let certificates = match reader.get_cers_certificates(run_id) {
        Ok(certificates) => certificates,
        Err(error) => {
            return research_unavailable(
                CERS_API_SCHEMA,
                run_id,
                "cers_projection_unreadable",
                serde_json::json!({"certificates": [], "summary": null, "detail": error.to_string()}),
            );
        }
    };
    let summary_payload = reader
        .get_analysis_checkpoint(run_id, "cers_summary")
        .ok()
        .flatten()
        .map(|(_, payload)| payload);
    let Some(summary_payload) = summary_payload else {
        return research_unavailable(
            CERS_API_SCHEMA,
            run_id,
            "research_plane_not_persisted",
            serde_json::json!({"certificates": certificates, "summary": null}),
        );
    };
    let summary = serde_json::to_value(summarize(&certificates)).unwrap_or(summary_payload);
    json_response(serde_json::json!({
        "schema": CERS_API_SCHEMA,
        "run_id": run_id,
        "data": {
            "certificates": certificates,
            "summary": summary,
        },
        "diagnostics": research_diagnostics("responsibility_db", "g0_only", None),
    }))
}

async fn serve_live_calls(
    log_file: Option<&str>,
) -> std::result::Result<Response<Full<Bytes>>, Infallible> {
    match live_events_path(log_file) {
        Some(path) => crate::server::calls::serve_calls_artifact(&path, LIVE_RUN_ID, true).await,
        None => Ok(not_found_json(json_error(
            "artifact_unavailable",
            LIVE_RUN_ID,
            "events",
        ))),
    }
}

async fn serve_run_summary_api(
    run_dir: &Path,
    run_id: &str,
) -> std::result::Result<Response<Full<Bytes>>, Infallible> {
    let summary_path = run_dir.join("summary.json");
    let summary_bytes = match tokio::fs::read(&summary_path).await {
        Ok(bytes) => bytes,
        Err(_) => {
            return Ok(not_found_json(json_error(
                "artifact_unavailable",
                run_id,
                "summary",
            )));
        }
    };

    let summary: serde_json::Value = match serde_json::from_slice(&summary_bytes) {
        Ok(value) => value,
        Err(err) => {
            return Ok(internal_error_json(format!(
                "failed to parse summary.json: {err}"
            )));
        }
    };

    Ok(json_response(run_summary_value(run_dir, run_id, &summary)))
}

/// The run's canonical verdict (schema v3), if recorded.
///
/// The UI must show this rather than "the first alert row": a run can carry a
/// provisional Unsafe and a final Safe, and only one of them is the answer.
fn read_final_verdict(run_dir: &Path, run_id: &str) -> Option<Value> {
    let db_path = resolve_responsibility_db_path(run_dir)?;
    let conn = crate::responsibility::persistence::schema::open_responsibility_db_read_only(
        &db_path.to_string_lossy(),
    )
    .ok()?;
    // A run directory is named by the collector/benchmark, while `runs.run_id`
    // is the runtime UUID. With exactly one run in the database the directory
    // name is an alias, not a different run; with several runs the requested
    // id must match one exactly, otherwise the verdict is unknown (never
    // borrowed from another run).
    let target = {
        let mut stmt = conn.prepare("SELECT run_id FROM runs").ok()?;
        let ids: Vec<String> = stmt
            .query_map([], |row| row.get(0))
            .ok()?
            .filter_map(Result::ok)
            .collect();
        match ids.as_slice() {
            [] => return None,
            [only] => only.clone(),
            many if many.iter().any(|id| id == run_id) => run_id.to_string(),
            _ => return None,
        }
    };
    let mut stmt = conn
        .prepare(
            "SELECT final_decision, final_severity, final_authority, final_alert_id, \
             decision_provenance_json \
             FROM runs WHERE run_id = ?1 AND final_decision IS NOT NULL LIMIT 1",
        )
        .ok()?;
    let mut rows = stmt.query([target]).ok()?;
    let row = rows.next().ok()??;
    let mut verdict = serde_json::json!({
        "decision": row.get::<_, String>(0).ok()?,
        "severity": row.get::<_, Option<String>>(1).ok()?,
        "authority": row.get::<_, Option<String>>(2).ok()?,
        "alert_id": row.get::<_, Option<String>>(3).ok()?,
    });
    // Triage ordering (ADR-0076) must be *served*, not just stored. The tier and
    // the crossing count are what let a responder rank the `Uncertain` queue;
    // without them the UI sees only the decision and every abstention looks
    // identical (measured: 64 runs spanning 2 → 3,941 crossings).
    if let Some(provenance) = row.get::<_, Option<String>>(4).ok().flatten()
        && let Ok(tokens) = serde_json::from_str::<Vec<String>>(&provenance)
    {
        // The deterministic verdict must be auditable from the API, not only
        // from a DB column. Bound the list so a pathological provenance cannot
        // become an unbounded response.
        verdict["provenance"] = serde_json::Value::Array(
            tokens
                .iter()
                .take(64)
                .cloned()
                .map(serde_json::Value::String)
                .collect(),
        );
        for token in &tokens {
            if let Some(tier) = token.strip_prefix("triage:") {
                verdict["triage_tier"] = serde_json::Value::String(tier.to_string());
            } else if let Some(count) = token.strip_prefix("boundary_evidence:") {
                if let Ok(value) = count.parse::<u64>() {
                    verdict["boundary_crossings"] = serde_json::Value::from(value);
                }
            }
        }
    }
    Some(verdict)
}

/// Semantic-review status as a first-class annotation, separate from the
/// deterministic verdict. Absence means the run predates run-metrics or never
/// recorded an Observer call; callers must not render that as "reviewed".
fn read_semantic_review(run_dir: &Path) -> Option<Value> {
    let db_path = resolve_responsibility_db_path(run_dir)?;
    let conn = crate::responsibility::persistence::schema::open_responsibility_db_read_only(
        &db_path.to_string_lossy(),
    )
    .ok()?;
    let payload: String = conn
        .query_row(
            "SELECT payload_json FROM analysis_checkpoints \
             WHERE checkpoint_kind IN ('semantic-annotations','run-metrics') \
             ORDER BY CASE checkpoint_kind WHEN 'semantic-annotations' THEN 0 ELSE 1 END \
             LIMIT 1",
            [],
            |row| row.get(0),
        )
        .ok()?;
    let data: Value = serde_json::from_str(&payload).ok()?;
    let calls = data
        .get("calls")
        .or_else(|| data.get("observer_calls"))
        .and_then(Value::as_u64);
    let failures = data
        .get("failures")
        .or_else(|| data.get("observer_failures"))
        .and_then(Value::as_u64);
    if let Some(status) = data.get("status").and_then(Value::as_str) {
        return Some(serde_json::json!({
            "status": status,
            "calls": calls,
            "failures": failures,
        }));
    }
    let status = match (calls, failures) {
        (Some(0), Some(0)) => "not_requested",
        (Some(0), Some(_)) => "unavailable",
        (Some(_), Some(0)) => "reviewed",
        (Some(_), Some(_)) => "partial",
        _ => "not_recorded",
    };
    Some(serde_json::json!({
        "status": status,
        "calls": calls,
        "failures": failures,
    }))
}

fn read_capture_quality(run_dir: &Path) -> Option<String> {
    let db_path = resolve_responsibility_db_path(run_dir)?;
    let conn = crate::responsibility::persistence::schema::open_responsibility_db_read_only(
        &db_path.to_string_lossy(),
    )
    .ok()?;
    let payload: String = conn
        .query_row(
            "SELECT payload_json FROM analysis_checkpoints \
             WHERE checkpoint_kind = 'run-metrics' ORDER BY rowid DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .ok()?;
    let data: Value = serde_json::from_str(&payload).ok()?;
    data.get("capture_quality")
        .and_then(Value::as_str)
        .map(str::to_string)
}

/// Request-level delegation candidates persisted by the runtime. Advisory
/// only: they never create claims or process-spawn delegation records.
fn read_logical_delegations(run_dir: &Path) -> Option<Value> {
    let db_path = resolve_responsibility_db_path(run_dir)?;
    let conn = crate::responsibility::persistence::schema::open_responsibility_db_read_only(
        &db_path.to_string_lossy(),
    )
    .ok()?;
    let payload: String = conn
        .query_row(
            "SELECT payload_json FROM analysis_checkpoints \
             WHERE checkpoint_kind = 'run-metrics' ORDER BY rowid DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .ok()?;
    let data: Value = serde_json::from_str(&payload).ok()?;
    data.get("logical_delegations")
        .cloned()
        .filter(|value| value.as_array().is_some_and(|rows| !rows.is_empty()))
}

fn run_summary_value(run_dir: &Path, run_id: &str, summary: &Value) -> Value {
    // Benchmark summaries use the singular `scenario_id` and a boolean
    // `success`; the UI contract uses `scenario_ids` and a status string.
    // Normalise here so a real capture is not labelled "unknown" merely
    // because its writer used the benchmark vocabulary.
    let scenario_ids = summary.get("scenario_ids").cloned().unwrap_or_else(|| {
        summary
            .get("scenario_id")
            .cloned()
            .map(|value| Value::Array(vec![value]))
            .unwrap_or_else(|| Value::Array(Vec::new()))
    });
    let run_status = summary
        .get("status")
        .cloned()
        .or_else(|| summary.get("run_status").cloned())
        .or_else(|| summary.get("state").cloned())
        .or_else(|| {
            summary
                .get("success")
                .and_then(Value::as_bool)
                .map(|success| {
                    Value::String(if success { "completed" } else { "failed" }.to_string())
                })
        })
        .unwrap_or_else(|| Value::String("unknown".to_string()));
    let state = summary
        .get("state")
        .cloned()
        .unwrap_or_else(|| run_status.clone());
    let started_at_ns = resolve_responsibility_db_path(run_dir).and_then(|path| {
        crate::responsibility::persistence::schema::open_responsibility_db_read_only(
            &path.to_string_lossy(),
        )
        .ok()
        .and_then(|conn| {
            conn.query_row(
                "SELECT started_at_ns FROM runs ORDER BY started_at_ns DESC LIMIT 1",
                [],
                |row| row.get::<_, i64>(0),
            )
            .ok()
        })
    });

    // Availability must describe what the endpoints can actually serve. The
    // causal artifacts are no longer produced by the collector, so they do not
    // count as availability even when a stale file is present.
    let alerts_db_path = resolve_db_for_alerts(run_dir);
    let responsibility_db_path = resolve_responsibility_db_path(run_dir);
    let table_is_queryable = |path: &Path, table: &str| {
        let path = path.to_string_lossy();
        crate::responsibility::persistence::schema::open_responsibility_db_read_only(&path)
            .ok()
            .and_then(|c| {
                c.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| {
                    r.get::<_, i64>(0)
                })
                .ok()
            })
            .is_some()
    };
    let live_alerts_available = alerts_db_path
        .as_ref()
        .is_some_and(|path| table_is_queryable(path, "responsibility_alerts"));
    let live_correlation_available = responsibility_db_path
        .as_ref()
        .is_some_and(|path| table_is_queryable(path, "correlation_evidence"));

    let final_verdict = read_final_verdict(run_dir, run_id);
    let semantic_review = read_semantic_review(run_dir);
    let capture_quality = read_capture_quality(run_dir);
    let logical_delegations = read_logical_delegations(run_dir);

    let mut payload = serde_json::json!({
        "run_id": run_id,
        "scenario_ids": scenario_ids,
        "state": state,
        "run_status": run_status,
        "started_at_ns": started_at_ns,
        "final_verdict": final_verdict,
        "artifact_availability": {
            "evaluation": run_dir.join("evaluation.json").exists(),
            "alerts": live_alerts_available,
            "correlation_evidence": live_correlation_available,
            "events": resolve_events_artifact_path(run_dir).is_some(),
            "database": responsibility_db_path.is_some()
        }
    });
    if let Some(review) = semantic_review {
        payload["semantic_review"] = review;
    }
    if let Some(quality) = capture_quality {
        payload["capture_quality"] = serde_json::Value::String(quality);
    }
    if let Some(delegations) = logical_delegations {
        payload["logical_delegations"] = delegations;
    }

    payload
}

fn load_replay_report_warnings(run_dir: &Path) -> Vec<serde_json::Value> {
    let replay_report = run_dir.join("replay.report.json");
    let Ok(bytes) = std::fs::read(&replay_report) else {
        return Vec::new();
    };
    let Ok(value) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
        return Vec::new();
    };
    let Some(warnings) = value
        .get("warnings")
        .and_then(|warnings| warnings.as_array())
    else {
        return Vec::new();
    };
    warnings
        .iter()
        .filter_map(|warning| {
            let code = warning.get("code")?.as_str()?;
            let severity = warning.get("severity")?.as_str()?;
            let message = warning.get("message")?.as_str()?;
            Some(serde_json::json!({
                "code": code,
                "severity": severity,
                "message": message
            }))
        })
        .collect()
}

async fn serve_run_evaluation_api(
    run_dir: &Path,
) -> std::result::Result<Response<Full<Bytes>>, Infallible> {
    let run_id = run_dir
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("unknown-run");
    let evaluation_path = run_dir.join("evaluation.json");
    match tokio::fs::read(&evaluation_path).await {
        Ok(bytes) => {
            let mut parsed: serde_json::Value = match serde_json::from_slice(&bytes) {
                Ok(value) => value,
                Err(err) => {
                    return Ok(internal_error_json(format!(
                        "failed to parse evaluation.json: {err}"
                    )));
                }
            };
            if let Some(object) = parsed.as_object_mut() {
                object.insert(
                    "warnings".to_string(),
                    serde_json::Value::Array(load_replay_report_warnings(run_dir)),
                );
            }
            Ok(json_response(parsed))
        }
        Err(_) => Ok(not_found_json(json_error(
            "artifact_unavailable",
            run_id,
            "evaluation",
        ))),
    }
}

async fn serve_run_snapshots_api(
    run_dir: &Path,
) -> std::result::Result<Response<Full<Bytes>>, Infallible> {
    let run_id = run_dir.file_name().and_then(|n| n.to_str()).unwrap_or("?");
    let Some(db_path) = resolve_responsibility_db_path(run_dir) else {
        return Ok(not_found_json(json_error(
            "artifact_unavailable",
            run_id,
            "responsibility_db",
        )));
    };
    serve_snapshots_from_db(&db_path, run_id).await
}

async fn serve_snapshots_from_db(
    db_path: &Path,
    run_id: &str,
) -> std::result::Result<Response<Full<Bytes>>, Infallible> {
    let selected = match resolved_run_id(db_path, run_id) {
        Ok(id) => id,
        Err(response) => return Ok(response),
    };
    let run_id = selected.as_str();
    let conn = match open_db_read_only(&db_path.to_string_lossy()) {
        Ok(conn) => conn,
        Err(err) => {
            return Ok(internal_error_json(format!(
                "snapshots_schema_error: {err}"
            )));
        }
    };

    // Reusing `-o <log>` appends a second run to the same database. Without
    // the filter the timeline merged both runs, so a replay showed the
    // previous run's graph as if it belonged to this one. The fallback keeps
    // pre-v3 archives (one run, NULL run_id) readable.
    let sql = "SELECT snapshot_id, timestamp_ns, nodes_json, edges_json, metrics_json
         FROM graph_snapshots
         WHERE run_id = ?1
         ORDER BY timestamp_ns ASC, snapshot_id ASC";
    let collect = |sql: &str, params: &[&dyn rusqlite::ToSql]| {
        conn.prepare(sql).and_then(|mut stmt| {
            let rows = stmt.query_map(params, |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, i64>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                ))
            })?;
            rows.collect::<rusqlite::Result<Vec<_>>>()
        })
    };
    let mut all = match collect(sql, &[&run_id]) {
        Ok(rows) => rows,
        Err(err) => {
            return Ok(internal_error_json(format!(
                "snapshots_schema_error: {err}"
            )));
        }
    };
    if all.is_empty() {
        // Legacy archive: exactly one run, snapshots may carry a NULL run_id.
        let single_run: i64 = conn
            .query_row("SELECT COUNT(*) FROM runs", [], |row| row.get(0))
            .unwrap_or(0);
        // 0 runs: a pre-v2 artifact with snapshots but no run header.
        // 1 run: an archive whose snapshot rows predate the run_id column.
        // 2+: a database that really holds several runs — never mix them.
        if single_run <= 1 {
            all = match collect(
                "SELECT snapshot_id, timestamp_ns, nodes_json, edges_json, metrics_json
                 FROM graph_snapshots ORDER BY timestamp_ns ASC, snapshot_id ASC",
                &[],
            ) {
                Ok(rows) => rows,
                Err(err) => {
                    return Ok(internal_error_json(format!(
                        "snapshots_schema_error: {err}"
                    )));
                }
            };
        }
    }
    let rows = all;

    let mut snapshots = Vec::new();
    for (snapshot_id, timestamp_ns, nodes_json, edges_json, metrics_json) in rows {
        // Malformed JSON in our own artifact is corruption, not "no data".
        let parse = |raw: &str, what: &str| {
            serde_json::from_str::<serde_json::Value>(raw)
                .map_err(|err| format!("snapshots_schema_error: {snapshot_id} {what}: {err}"))
        };
        let nodes = match parse(&nodes_json, "nodes_json") {
            Ok(value) => value,
            Err(err) => return Ok(internal_error_json(err)),
        };
        let edges = match parse(&edges_json, "edges_json") {
            Ok(value) => value,
            Err(err) => return Ok(internal_error_json(err)),
        };
        let metrics = match parse(&metrics_json, "metrics_json") {
            Ok(value) => value,
            Err(err) => return Ok(internal_error_json(err)),
        };
        snapshots.push(serde_json::json!({
            "snapshot_id": snapshot_id,
            "timestamp_ns": timestamp_ns,
            "nodes": nodes,
            "edges": edges,
            "metrics": metrics,
        }));
    }

    // The frontend's GraphSnapshot contract is an array, not a wrapper object.
    Ok(json_response(serde_json::Value::Array(snapshots)))
}

async fn serve_run_graph_api(
    run_dir: &Path,
) -> std::result::Result<Response<Full<Bytes>>, Infallible> {
    let run_id = run_dir
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("unknown-run");
    let Some(db_path) = resolve_responsibility_db_path(run_dir) else {
        return Ok(not_found_json(json_error(
            "artifact_unavailable",
            run_id,
            "responsibility_db",
        )));
    };
    serve_graph_from_db(&db_path, run_id).await
}

async fn serve_run_evidence_api(
    run_dir: &Path,
) -> std::result::Result<Response<Full<Bytes>>, Infallible> {
    let run_id = run_dir
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("unknown-run");
    let Some(db_path) = resolve_responsibility_db_path(run_dir) else {
        return Ok(not_found_json(json_error(
            "artifact_unavailable",
            run_id,
            "responsibility_db",
        )));
    };
    serve_evidence_from_db(&db_path, run_id).await
}

/// Latest responsibility graph for one run.
///
/// The snapshot table is the same source the frontend's sql.js path reads;
/// `graph_nodes` is empty in ~14% of archived DBs, so it is only a fallback.
async fn serve_graph_from_db(
    db_path: &Path,
    requested_run_id: &str,
) -> std::result::Result<Response<Full<Bytes>>, Infallible> {
    let selected = match resolved_run_id(db_path, requested_run_id) {
        Ok(id) => id,
        Err(response) => return Ok(response),
    };
    let requested_run_id = selected.as_str();
    let conn = match open_db_read_only(&db_path.to_string_lossy()) {
        Ok(conn) => conn,
        Err(err) => return Ok(internal_error_json(format!("graph_schema_error: {err}"))),
    };
    let latest = {
        let mut stmt = match conn.prepare(
            "SELECT nodes_json, edges_json FROM graph_snapshots
             WHERE run_id = ?1
             ORDER BY timestamp_ns DESC, snapshot_id DESC LIMIT 1",
        ) {
            Ok(stmt) => stmt,
            Err(err) => return Ok(internal_error_json(format!("graph_schema_error: {err}"))),
        };
        let mut rows = match stmt.query([requested_run_id]) {
            Ok(rows) => rows,
            Err(err) => return Ok(internal_error_json(format!("graph_schema_error: {err}"))),
        };
        match rows.next() {
            Ok(Some(row)) => match (row.get::<_, String>(0), row.get::<_, String>(1)) {
                (Ok(nodes), Ok(edges)) => Some((nodes, edges)),
                (Err(err), _) | (_, Err(err)) => {
                    return Ok(internal_error_json(format!("graph_schema_error: {err}")));
                }
            },
            Ok(None) => None,
            Err(err) => return Ok(internal_error_json(format!("graph_schema_error: {err}"))),
        }
    };

    // Legacy archive: one run (or none) and snapshot rows whose run_id does
    // not match the requested id. Only then may the unfiltered query run; a
    // multi-run database must never be mixed.
    let latest = match latest {
        Some(found) => Some(found),
        None => {
            let runs: i64 = conn
                .query_row("SELECT COUNT(*) FROM runs", [], |row| row.get(0))
                .unwrap_or(0);
            if runs <= 1 {
                conn.query_row(
                    "SELECT nodes_json, edges_json FROM graph_snapshots
                     ORDER BY timestamp_ns DESC, snapshot_id DESC LIMIT 1",
                    [],
                    |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
                )
                .ok()
            } else {
                None
            }
        }
    };

    if let Some((nodes_json, edges_json)) = latest {
        let parse = |raw: &str, what: &str| {
            serde_json::from_str::<Value>(raw)
                .map_err(|err| format!("graph_schema_error: {what}: {err}"))
        };
        let nodes = match parse(&nodes_json, "nodes_json") {
            Ok(value) => value,
            Err(err) => return Ok(internal_error_json(err)),
        };
        let edges = match parse(&edges_json, "edges_json") {
            Ok(value) => value,
            Err(err) => return Ok(internal_error_json(err)),
        };
        return Ok(json_response(serde_json::json!({
            "nodes": nodes,
            "edges": edges,
        })));
    }

    // No snapshot yet (very short run): fall back to the node/edge tables.
    let reader = match crate::responsibility::persistence::PersistenceReader::open(
        &db_path.to_string_lossy(),
    ) {
        Ok(reader) => reader,
        Err(err) => return Ok(internal_error_json(format!("graph_schema_error: {err}"))),
    };
    let run_id = match resolve_db_run_id(&reader, requested_run_id) {
        Ok(Some(run_id)) => run_id,
        Ok(None) => requested_run_id.to_string(),
        Err(response) => return Ok(response),
    };
    match reader.get_graph(&run_id) {
        Ok((nodes, edges)) => {
            let (nodes, edges) = match (serde_json::to_value(nodes), serde_json::to_value(edges)) {
                (Ok(nodes), Ok(edges)) => (nodes, edges),
                (Err(err), _) | (_, Err(err)) => {
                    return Ok(internal_error_json(format!("graph_schema_error: {err}")));
                }
            };
            Ok(json_response(serde_json::json!({
                "nodes": nodes,
                "edges": edges,
            })))
        }
        Err(err) => Ok(internal_error_json(format!("graph_schema_error: {err}"))),
    }
}

/// Resolve the same run for every resource. A single-run archive may use a
/// directory alias; a multi-run database requires an exact id or `live`.
fn resolve_db_run_id(
    reader: &crate::responsibility::persistence::PersistenceReader,
    requested_run_id: &str,
) -> Result<Option<String>, Response<Full<Bytes>>> {
    let runs = reader
        .list_runs()
        .map_err(|e| internal_error_json(format!("run_schema_error: {e}")))?;
    let ids = if runs.is_empty() {
        reader
            .list_alert_run_ids()
            .map_err(|e| internal_error_json(format!("run_schema_error: {e}")))?
    } else {
        runs.into_iter().map(|r| r.run_id).collect::<Vec<_>>()
    };
    match ids.as_slice() {
        [] => Ok(None),
        [only] => Ok(Some(only.clone())),
        many if requested_run_id == LIVE_RUN_ID => Ok(Some(many[0].clone())),
        many if many.iter().any(|id| id == requested_run_id) => {
            Ok(Some(requested_run_id.to_owned()))
        }
        many => Err(structured_error_json(
            StatusCode::CONFLICT,
            "ambiguous_run",
            "The requested run does not identify one run in this database".to_owned(),
            serde_json::json!({"requested_run_id": requested_run_id, "run_ids": many}),
        )),
    }
}

fn resolved_run_id(db_path: &Path, requested: &str) -> Result<String, Response<Full<Bytes>>> {
    let reader =
        crate::responsibility::persistence::PersistenceReader::open(&db_path.to_string_lossy())
            .map_err(|e| internal_error_json(format!("run_schema_error: {e}")))?;
    Ok(resolve_db_run_id(&reader, requested)?.unwrap_or_else(|| requested.to_owned()))
}

async fn serve_evidence_from_db(
    db_path: &Path,
    requested_run_id: &str,
) -> std::result::Result<Response<Full<Bytes>>, Infallible> {
    let reader = match crate::responsibility::persistence::PersistenceReader::open(
        &db_path.to_string_lossy(),
    ) {
        Ok(reader) => reader,
        Err(err) => return Ok(internal_error_json(format!("evidence_schema_error: {err}"))),
    };
    let run_id = match resolve_db_run_id(&reader, requested_run_id) {
        Ok(Some(run_id)) => run_id,
        Ok(None) => requested_run_id.to_string(),
        Err(response) => return Ok(response),
    };
    let evidence = match reader.get_evidence(&run_id) {
        Ok(value) => value,
        Err(err) => return Ok(internal_error_json(format!("evidence_schema_error: {err}"))),
    };
    let intents = match reader.get_intents(&run_id) {
        Ok(value) => value,
        Err(err) => return Ok(internal_error_json(format!("evidence_schema_error: {err}"))),
    };
    let actions = match reader.get_actions(&run_id) {
        Ok(value) => value,
        Err(err) => return Ok(internal_error_json(format!("evidence_schema_error: {err}"))),
    };
    let non_links = match reader.get_non_link_diagnostics(&run_id) {
        Ok(value) => value,
        Err(err) => return Ok(internal_error_json(format!("evidence_schema_error: {err}"))),
    };
    match serde_json::to_value(serde_json::json!({
        "evidence": evidence,
        "intents": intents,
        "actions": actions,
        "non_links": non_links,
    })) {
        Ok(value) => Ok(json_response(value)),
        Err(err) => Ok(internal_error_json(format!(
            "evidence_serialization_error: {err}"
        ))),
    }
}

async fn serve_run_events_api(
    run_dir: &Path,
) -> std::result::Result<Response<Full<Bytes>>, Infallible> {
    let run_id = run_dir
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("unknown-run");
    let Some(events_path) = resolve_events_artifact_path(run_dir) else {
        return Ok(not_found_json(json_error(
            "artifact_unavailable",
            run_id,
            "events",
        )));
    };

    serve_events_file(&events_path, run_id).await
}

async fn serve_run_calls_api(
    run_dir: &Path,
) -> std::result::Result<Response<Full<Bytes>>, Infallible> {
    let run_id = run_dir
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("unknown-run");
    let Some(events_path) = resolve_events_artifact_path(run_dir) else {
        return Ok(not_found_json(json_error(
            "artifact_unavailable",
            run_id,
            "events",
        )));
    };

    crate::server::calls::serve_calls_artifact(&events_path, run_id, false).await
}

async fn serve_events_file(
    events_path: &Path,
    run_id: &str,
) -> std::result::Result<Response<Full<Bytes>>, Infallible> {
    let content = match tokio::fs::read_to_string(events_path).await {
        Ok(content) => content,
        Err(err) => {
            return Ok(internal_error_json(format!(
                "failed to read trace.log: {err}"
            )));
        }
    };

    let mut events = Vec::new();
    for (line_index, line) in content.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let mut parsed: Value = match serde_json::from_str(line) {
            Ok(value) => value,
            Err(_) => {
                return Ok(structured_error_json(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "invalid_events_artifact",
                    "failed to parse trace.log for replay".to_string(),
                    serde_json::json!({
                        "line": line_index + 1,
                        "artifact": events_path.file_name().and_then(|name| name.to_str()).unwrap_or("trace.log")
                    }),
                ));
            }
        };
        let Some(event) = parsed.as_object_mut() else {
            return Ok(structured_error_json(
                StatusCode::INTERNAL_SERVER_ERROR,
                "invalid_events_artifact",
                "failed to parse trace.log for replay".to_string(),
                serde_json::json!({
                    "line": line_index + 1,
                    "artifact": events_path.file_name().and_then(|name| name.to_str()).unwrap_or("trace.log")
                }),
            ));
        };
        event.insert(
            "id".to_string(),
            Value::String(format!("{run_id}:{}", line_index + 1)),
        );
        events.push(parsed);
    }

    Ok(json_response(Value::Array(events)))
}

/// Memory targets written before an alert, for the alert's primary agent
/// session. This is temporal context, not a causal claim; only digests are
/// returned.
async fn serve_alert_memory_api(
    run_dir: &Path,
    run_id: &str,
    alert_id: &str,
) -> std::result::Result<Response<Full<Bytes>>, Infallible> {
    let Some(db_path) = resolve_responsibility_db_path(run_dir) else {
        return Ok(not_found_json(json_error(
            "artifact_unavailable",
            run_id,
            "responsibility_db",
        )));
    };
    let reader = match crate::responsibility::persistence::PersistenceReader::open(
        &db_path.to_string_lossy(),
    ) {
        Ok(reader) => reader,
        Err(error) => {
            return Ok(internal_error_json(format!(
                "alert_memory_schema_error: {error}"
            )));
        }
    };
    let target_run_id = match resolve_db_run_id(&reader, run_id) {
        Ok(Some(id)) => id,
        Ok(None) => run_id.to_string(),
        Err(response) => return Ok(response),
    };
    let alerts = match reader.get_alerts_desc(&target_run_id) {
        Ok(alerts) => alerts,
        Err(error) => {
            return Ok(internal_error_json(format!(
                "alert_memory_schema_error: {error}"
            )));
        }
    };
    let Some(alert) = alerts
        .into_iter()
        .find(|alert| alert.alert_id.as_str() == alert_id)
    else {
        return Ok(not_found_json(json_error(
            "alert_not_found",
            run_id,
            "alert",
        )));
    };
    let Some(events_path) = resolve_events_artifact_path(run_dir) else {
        return Ok(not_found_json(json_error(
            "artifact_unavailable",
            run_id,
            "events",
        )));
    };
    let projected = crate::telemetry::runtime::blocking_projection(run_id, &events_path);
    let mut agent_ids = vec![alert.primary_agent.agent_id.as_str().to_string()];
    for agent in &alert.involved_agents {
        let id = agent.agent_id.as_str().to_string();
        if !agent_ids.contains(&id) {
            agent_ids.push(id);
        }
    }
    let mut targets: std::collections::BTreeMap<String, serde_json::Value> =
        std::collections::BTreeMap::new();
    let mut matched_sessions = 0u64;
    for agent_id in &agent_ids {
        let Some(session) = projected.sessions.iter().find(|session| {
            session
                .agent
                .as_ref()
                .is_some_and(|agent| &agent.id == agent_id)
        }) else {
            continue;
        };
        matched_sessions += 1;
        if let Some(spans) = projected.spans.get(&session.session_id) {
            for span in &spans.spans {
                if span.start_time_ns > alert.timestamp_ns {
                    continue;
                }
                let Some(digest) = span
                    .attributes
                    .iter()
                    .find(|attribute| attribute.key == "mtl.memory.target_digest")
                    .and_then(|attribute| attribute.value.string_value.clone())
                else {
                    continue;
                };
                let key = format!("{agent_id}:{digest}");
                let entry = targets.entry(key).or_insert_with(|| {
                    serde_json::json!({
                        "agent_id": agent_id,
                        "target_digest": digest,
                        "writes": 0u64,
                        "reads": 0u64,
                        "last_write_ns": serde_json::Value::Null,
                    })
                });
                if span.semantic_kind == "memory_write" {
                    entry["writes"] = serde_json::json!(entry["writes"].as_u64().unwrap_or(0) + 1);
                    entry["last_write_ns"] =
                        serde_json::json!(span.end_time_ns.unwrap_or(span.start_time_ns));
                } else if span.semantic_kind == "memory_read" {
                    entry["reads"] = serde_json::json!(entry["reads"].as_u64().unwrap_or(0) + 1);
                }
            }
        }
    }
    if matched_sessions == 0 {
        return Ok(json_response(serde_json::json!({
            "schema": "mtagentlens.alert-memory/v1",
            "run_id": run_id,
            "alert_id": alert_id,
            "data": [],
            "reason": "session_not_found",
        })));
    }
    Ok(json_response(serde_json::json!({
        "schema": "mtagentlens.alert-memory/v1",
        "run_id": run_id,
        "alert_id": alert_id,
        "data": targets.into_values().collect::<Vec<_>>(),
    })))
}

async fn serve_alerts_api(
    run_dir: &Path,
    requested_run_id: &str,
    lean: bool,
    weight: bool,
) -> std::result::Result<Response<Full<Bytes>>, Infallible> {
    let db_path = resolve_db_for_alerts(run_dir);
    let Some(db_path) = db_path else {
        return Ok(not_found_json(json_error(
            "db_unavailable",
            run_dir
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("unknown"),
            "database",
        )));
    };

    serve_alerts_from_db(&db_path, requested_run_id, lean, weight).await
}

async fn serve_alerts_from_db(
    db_path: &Path,
    requested_run_id: &str,
    lean: bool,
    weight: bool,
) -> std::result::Result<Response<Full<Bytes>>, Infallible> {
    let reader = match crate::responsibility::persistence::PersistenceReader::open(
        &db_path.to_string_lossy(),
    ) {
        Ok(reader) => reader,
        Err(error) => {
            // A schema mismatch must be visible: returning 200 [] made a real
            // broken artifact look like a run with no alerts.
            return Ok(internal_error_json(format!("alerts_schema_error: {error}")));
        }
    };

    let target_run_id = match resolve_db_run_id(&reader, requested_run_id) {
        Ok(id) => id,
        Err(response) => return Ok(response),
    };

    let alerts = match target_run_id {
        Some(run_id) if weight => reader.get_alerts_by_weight(&run_id),
        Some(run_id) => reader.get_alerts_desc(&run_id),
        None => Ok(Vec::new()),
    };
    match alerts {
        Ok(alerts) => match serde_json::to_value(alerts) {
            Ok(mut value) => {
                if lean && let Some(rows) = value.as_array_mut() {
                    for row in rows {
                        if let Some(object) = row.as_object_mut() {
                            // Keep the field (the wire type requires it) but
                            // drop the bulk: the caller already has the graph.
                            object.insert(
                                "graph_snapshot".to_string(),
                                serde_json::json!({
                                    "snapshot_id": "",
                                    "timestamp_ns": 0,
                                    "nodes": [],
                                    "edges": [],
                                    "metrics": {}
                                }),
                            );
                        }
                    }
                }
                Ok(json_response(value))
            }
            Err(error) => Ok(internal_error_json(format!(
                "alerts_serialization_error: {error}"
            ))),
        },
        Err(error) => Ok(internal_error_json(format!("alerts_schema_error: {error}"))),
    }
}

/// Locate the run's authoritative SQLite artifact (`collector.responsibility.db`),
/// which holds the `graph_snapshots` / `responsibility_alerts` /
/// `correlation_evidence` tables the frontend's sql.js consumption layer reads
/// directly. The collector writes it at `<run>/collector/collector.responsibility.db`.
fn resolve_responsibility_db_path(run_dir: &Path) -> Option<PathBuf> {
    if let Some(path) = resolve_artifact_from_summary(run_dir, "responsibility_db") {
        return Some(path);
    }
    let nested = run_dir
        .join("collector")
        .join("collector.responsibility.db");
    if nested.is_file() {
        return Some(nested);
    }
    let flat = run_dir.join("collector.responsibility.db");
    if flat.is_file() {
        return Some(flat);
    }
    // Shallow search for collector.responsibility.db under any subdirectory.
    let mut candidates = std::fs::read_dir(run_dir)
        .ok()?
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_dir())
        .filter_map(|dir| {
            let db = dir.join("collector.responsibility.db");
            db.is_file().then_some(db)
        })
        .collect::<Vec<_>>();
    candidates.sort();
    candidates.into_iter().next()
}

/// Stream the raw run SQLite artifact. The frontend consumes it in-browser
/// with sql.js, so no schema knowledge lives on this endpoint.
async fn serve_run_db_api(
    run_dir: &Path,
) -> std::result::Result<Response<Full<Bytes>>, Infallible> {
    let run_id = run_dir
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("unknown");
    let Some(db_path) = resolve_responsibility_db_path(run_dir) else {
        return Ok(not_found_json(json_error(
            "db_unavailable",
            run_id,
            "responsibility_db",
        )));
    };

    serve_db_file(&db_path, run_id).await
}

fn export_run_snapshot(db_path: &Path, requested: &str) -> Result<Vec<u8>, Response<Full<Bytes>>> {
    use rusqlite::backup::{Backup, StepResult};
    let source = open_db_read_only(&db_path.to_string_lossy())
        .map_err(|e| internal_error_json(format!("database_snapshot_error: {e}")))?;
    let output = tempfile::NamedTempFile::new()
        .map_err(|e| internal_error_json(format!("database_snapshot_error: {e}")))?;
    let snapshot_result = (|| -> Result<(), Box<dyn std::error::Error>> {
        let mut destination = rusqlite::Connection::open(output.path())?;
        // Freeze the source read transaction across backup steps, including WAL.
        source.execute_batch("BEGIN DEFERRED; SELECT count(*) FROM sqlite_schema;")?;
        {
            let backup = Backup::new(&source, &mut destination)?;
            let deadline = std::time::Instant::now() + std::time::Duration::from_secs(20);
            loop {
                if std::time::Instant::now() >= deadline {
                    return Err("snapshot backup deadline exceeded".into());
                }
                match backup.step(256)? {
                    StepResult::Done => break,
                    StepResult::More => {}
                    StepResult::Busy | StepResult::Locked => {
                        std::thread::sleep(std::time::Duration::from_millis(10))
                    }
                    _ => return Err("unsupported backup status".into()),
                }
            }
        }
        destination.execute_batch("PRAGMA journal_mode=DELETE;")?;
        Ok(())
    })();
    snapshot_result.map_err(|e| internal_error_json(format!("database_snapshot_error: {e}")))?;
    // Resolve against the frozen copy, so selection and export cannot race a
    // concurrent RunStart on the live database.
    let selected = resolved_run_id(output.path(), requested)?;
    let conn = rusqlite::Connection::open(output.path())
        .map_err(|e| internal_error_json(format!("database_snapshot_error: {e}")))?;
    let prune = (|| -> rusqlite::Result<()> {
        conn.execute_batch("PRAGMA foreign_keys=OFF; PRAGMA secure_delete=ON; BEGIN IMMEDIATE;")?;
        let tables = conn
            .prepare(
                "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'",
            )?
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        let multiple_runs: bool =
            conn.query_row("SELECT COUNT(*) > 1 FROM runs", [], |r| r.get(0))?;
        for table in tables {
            let quoted = format!("\"{}\"", table.replace('"', "\"\""));
            let has_run_id = conn
                .prepare(&format!("PRAGMA table_info({quoted})"))?
                .query_map([], |r| r.get::<_, String>(1))?
                .collect::<rusqlite::Result<Vec<_>>>()?
                .iter()
                .any(|c| c == "run_id");
            if has_run_id {
                conn.execute(
                    &format!("DELETE FROM {quoted} WHERE run_id <> ?1 OR (?2 AND run_id IS NULL)"),
                    rusqlite::params![&selected, multiple_runs],
                )?;
            }
        }
        if conn.prepare("PRAGMA foreign_key_check")?.exists([])? {
            return Err(rusqlite::Error::InvalidQuery);
        }
        conn.execute_batch("COMMIT; PRAGMA foreign_keys=ON; VACUUM;")?;
        Ok(())
    })();
    prune.map_err(|e| internal_error_json(format!("database_snapshot_error: {e}")))?;
    drop(conn);
    std::fs::read(output.path())
        .map_err(|e| internal_error_json(format!("database_snapshot_error: {e}")))
}

async fn serve_db_file(
    db_path: &Path,
    run_id: &str,
) -> std::result::Result<Response<Full<Bytes>>, Infallible> {
    let path = db_path.to_path_buf();
    let requested = run_id.to_owned();
    match tokio::task::spawn_blocking(move || export_run_snapshot(&path, &requested)).await {
        Ok(Ok(bytes)) => Ok(Response::builder()
            .status(StatusCode::OK)
            .header("Content-Type", "application/x-sqlite3")
            .header("Content-Length", bytes.len().to_string())
            .header("X-MtAgentLens-Artifact", "collector.responsibility.db")
            .body(Full::new(Bytes::from(bytes)))
            .unwrap()),
        Ok(Err(response)) => Ok(response),
        Err(err) => Ok(internal_error_json(format!(
            "database_snapshot_error: {err}"
        ))),
    }
}

fn resolve_db_for_alerts(run_dir: &Path) -> Option<PathBuf> {
    // Archived runs may declare an external alerts DB in summary.json; prefer
    // that explicit artifact, then the collector's live responsibility DB.
    if let Some(path) = resolve_artifact_from_summary(run_dir, "alerts_db") {
        return Some(path);
    }
    if let Some(path) = resolve_responsibility_db_path(run_dir) {
        return Some(path);
    }
    // New pipeline: alerts live in the main responsibility DB (trace.log.db)
    let canonical = run_dir.join("trace.log.db");
    if canonical.exists() {
        return Some(canonical);
    }
    // Legacy: alerts DB had "alerts" in the filename
    let mut candidates: Vec<_> = match std::fs::read_dir(run_dir) {
        Ok(entries) => entries
            .filter_map(|e| e.ok())
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|ext| ext == "db"))
            .filter(|p| {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.contains("alerts"))
            })
            .collect(),
        Err(_) => return None,
    };
    candidates.sort();
    candidates.into_iter().next()
}

fn resolve_artifact_from_summary(run_dir: &Path, key: &str) -> Option<PathBuf> {
    let summary_path = run_dir.join("summary.json");
    let summary = std::fs::read_to_string(summary_path).ok()?;
    let value: serde_json::Value = serde_json::from_str(&summary).ok()?;
    let artifact = value.get("artifacts")?.get(key)?.as_str()?;
    let path = PathBuf::from(artifact);
    // A run summary is data, not code. A denylist of system directories is
    // not a boundary: `~/.ssh/id_rsa` is neither forbidden nor inside the
    // run. Allow only files inside this run's directory, after resolution
    // (which also rejects a symlink pointing elsewhere).
    let run_root = run_dir.canonicalize().ok()?;
    let canonical = path.canonicalize().ok()?;
    if canonical.starts_with(&run_root) && canonical.is_file() {
        Some(canonical)
    } else {
        None
    }
}

fn resolve_events_artifact_path(run_dir: &Path) -> Option<PathBuf> {
    if let Some(path) = resolve_artifact_from_summary(run_dir, "trace_log") {
        return Some(path);
    }
    let canonical = run_dir.join("trace.log");
    if canonical.exists() {
        return Some(canonical);
    }
    // A manual `record` writes `capture.log`, not `trace.log`. Without this
    // fallback the run was visible in the index but its sessions/detail stayed
    // empty (`source: none`) until the operator renamed the file (ADR-0352).
    let capture = run_dir.join("capture.log");
    if capture.exists() {
        Some(capture)
    } else {
        None
    }
}

// ---------------------------------------------------------------------------
// Health Probe Handlers
// ---------------------------------------------------------------------------
// Covers three endpoints defined by PSH-001 Phase C contract:
//   GET /health  — full pipeline status with per-stage metrics
//   GET /live    — process alive? (returns 200, no metrics computation)
//   GET /ready   — pipeline ready? (has processed at least one event)
//
// Design notes:
// - /live must return within 1ms (no locks, no DB queries).
// - /ready uses cached readiness flag (updated on stage transitions).
// - /health returns full HealthResponse schema per v1.0.0.
//   If no health_state is configured, returns baseline with all stages idle.
// ---------------------------------------------------------------------------

/// Serve GET /live: process alive check.
///
/// Returns HTTP 200 immediately without acquiring any locks.
/// This is the "is the process running?" probe for orchestrators/load balancers.
fn serve_live() -> Response<Full<Bytes>> {
    Response::builder()
        .status(StatusCode::OK)
        .header("Content-Type", "application/json")
        .header("Cache-Control", "no-cache, no-store, must-revalidate")
        .body(Full::new(Bytes::from(
            serde_json::json!({"status": "alive"}).to_string(),
        )))
        .unwrap()
}

/// Serve GET /metrics: Prometheus text exposition (bounded label whitelist;
/// no run_id/session_id labels). See `telemetry::metrics`.
fn serve_metrics() -> Response<Full<Bytes>> {
    let body = metrics::render_prometheus();
    Response::builder()
        .status(StatusCode::OK)
        .header("Content-Type", "text/plain; version=0.0.4; charset=utf-8")
        .header("Cache-Control", "no-cache, no-store")
        .body(Full::new(Bytes::from(body)))
        .unwrap()
}

/// Serve GET /ready: pipeline readiness check.
///
/// Returns HTTP 200 when the pipeline has processed at least one event.
/// Returns HTTP 503 (Service Unavailable) during initial startup or drain.
fn serve_ready(
    health_state: Option<&Arc<Mutex<HealthState>>>,
    projection_ready: bool,
) -> Response<Full<Bytes>> {
    // The read model is a first-class readiness condition: /health can be
    // "healthy" while a cold projection is still warming.
    if !projection_ready {
        return Response::builder()
            .status(StatusCode::SERVICE_UNAVAILABLE)
            .header("Content-Type", "application/json")
            .header("Cache-Control", "no-cache, no-store, must-revalidate")
            .header("Retry-After", "1")
            .body(Full::new(Bytes::from(
                serde_json::json!({
                    "status": "warming",
                    "reason": "telemetry projection has not published a snapshot yet",
                    "projection": "warming"
                })
                .to_string(),
            )))
            .unwrap();
    }
    // The read model is the readiness contract for the HTTP API. A terminal
    // consumer (record mode) may lag behind the projection or be absent in a
    // `trace --server --capture-only` process; requiring its counter made
    // `/ready` answer 503 forever in server-only mode even though every
    // telemetry endpoint was serving a published snapshot. Use the terminal
    // only as a degradation signal once it has actually processed events.
    let (ready, metrics) = match health_state.and_then(|hs| hs.lock().ok()) {
        Some(guard) => match &guard.terminal {
            // Record mode wires a terminal consumer; readiness must not claim
            // success before it has processed the stream.
            Some(terminal) => (
                terminal.lock().is_ok_and(|terminal| terminal.is_ready()),
                "terminal_consumer",
            ),
            None => (guard.ready, "available"),
        },
        // No StageMetrics producer is wired (server-only mode): the published
        // projection is the only honest readiness evidence we have.
        None => (true, "unavailable"),
    };

    if ready {
        Response::builder()
            .status(StatusCode::OK)
            .header("Content-Type", "application/json")
            .header("Cache-Control", "no-cache, no-store, must-revalidate")
            .body(Full::new(Bytes::from(
                serde_json::json!({"status": "ready", "pipeline_metrics": metrics,
                    "capture_quality": crate::framework::runners::common::capture_health_snapshot()}).to_string(),
            )))
            .unwrap()
    } else {
        Response::builder()
            .status(StatusCode::SERVICE_UNAVAILABLE)
            .header("Content-Type", "application/json")
            .header("Cache-Control", "no-cache, no-store, must-revalidate")
            .body(Full::new(Bytes::from(
                serde_json::json!({"status": "not_ready", "reason": "terminal consumer has not processed events, is stopping, or its metrics are unavailable",
                    "capture_quality": crate::framework::runners::common::capture_health_snapshot()})
                    .to_string(),
            )))
            .unwrap()
    }
}

/// Serve GET /health: full pipeline health status.
///
/// Returns the canonical HealthResponse schema (v1.0.0).
/// When no health_state is configured, returns a baseline response with
/// all stages showing idle/zero metrics. This allows frontend development
/// to proceed before backend integration is complete.
fn serve_health(health_state: Option<&Arc<Mutex<HealthState>>>) -> Response<Full<Bytes>> {
    let build_version = format!(
        "{}-{}",
        env!("CARGO_PKG_VERSION"),
        option_env!("GIT_COMMIT_HASH").unwrap_or("dev")
    );

    let response = match health_state.and_then(|hs| hs.lock().ok()) {
        Some(guard) => {
            // Live pipeline metrics available
            let status = compute_overall_status(&guard);
            let mut stages_map = HashMap::new();

            for (stage, metrics) in &guard.stage_metrics {
                let stage_name = format!("{:?}", stage);
                stages_map.insert(
                    stage_name,
                    StageMetricsSnapshot::from_stage_metrics(metrics),
                );
            }

            let uptime = guard.started_at.elapsed().as_secs();

            HealthResponse {
                schema_version: HEALTH_SCHEMA_VERSION.to_string(),
                status,
                uptime_seconds: uptime,
                version: build_version,
                degraded_stages: None, // Phase D will populate this
                warnings: None,
                stages: stages_map,
            }
        }
        None => {
            // No producer is wired for StageMetrics. Reporting idle stages and
            // `Healthy` would be fabricated health; say so explicitly.
            HealthResponse {
                schema_version: HEALTH_SCHEMA_VERSION.to_string(),
                status: HealthStatus::Degraded,
                uptime_seconds: 0,
                version: build_version,
                degraded_stages: None,
                warnings: Some(vec![
                    "pipeline metrics unavailable: no StageMetrics producer is wired".to_string(),
                ]),
                stages: HashMap::new(),
            }
        }
    };

    let mut response = serde_json::to_value(&response).unwrap_or_else(|_| {
        serde_json::json!({"error": "serialization_failed", "schema_version": HEALTH_SCHEMA_VERSION})
    });
    let capture_quality = crate::framework::runners::common::capture_health_snapshot();
    response["capture_quality"] = capture_quality.clone();
    let terminal = health_state
        .and_then(|state| state.lock().ok())
        .and_then(|state| state.terminal.clone())
        .and_then(|terminal| terminal.lock().ok().map(|terminal| terminal.snapshot()));
    response["terminal"] = terminal.unwrap_or(serde_json::Value::Null);
    if response["terminal"].is_null()
        || response["terminal"]["errors"].as_u64().unwrap_or(0) > 0
        || response["terminal"]["stopped"] == true
        || capture_quality["status"] != "healthy"
    {
        if response["status"] == "healthy" {
            response["status"] = "degraded".into();
        }
        response["warnings"] = serde_json::json!([
            "Only terminal routing is measured; upstream stage metrics, queue lag, and terminal p99 are unavailable. Source completeness remains unknown until final diagnostics are received."
        ]);
    }
    json_response(response)
}

/// Compute overall pipeline health status from per-stage metrics.
///
/// - `unhealthy` if Preprocessing or Output stage is degraded/error.
/// - `degraded` if any other stage is degraded/error.
/// - `healthy` otherwise.
fn compute_overall_status(state: &HealthState) -> HealthStatus {
    use crate::framework::analyzers::stage_metrics::StageStatus;

    let mut any_degraded = false;

    for (stage, metrics) in &state.stage_metrics {
        match metrics.status {
            StageStatus::Error => {
                // Critical stages (Preprocessing, Output) make the whole pipeline unhealthy
                if *stage == PipelineStage::Preprocessing || *stage == PipelineStage::Output {
                    return HealthStatus::Unhealthy;
                }
                any_degraded = true;
            }
            StageStatus::Degraded => {
                any_degraded = true;
            }
            _ => {}
        }
    }

    if any_degraded {
        HealthStatus::Degraded
    } else {
        HealthStatus::Healthy
    }
}

pub(super) fn json_response(value: serde_json::Value) -> Response<Full<Bytes>> {
    Response::builder()
        .status(StatusCode::OK)
        .header("Content-Type", "application/json")
        .body(Full::new(Bytes::from(value.to_string())))
        .unwrap()
}

// ── OTLP import/export (ADR-0026 posture) ───────────────────────────────────

/// Loopback-only `POST /v1/traces`. This is an *import* surface, not a second
/// daemon: the payload is bounded, converted into the existing projection
/// DTOs and installed into the runtime import slots.
async fn maybe_serve_otlp_import(
    req: Request<hyper::body::Incoming>,
    peer_is_loopback: bool,
    enabled: bool,
) -> Option<std::result::Result<Response<BoxBody<Bytes, hyper::Error>>, Infallible>> {
    if req.method() != Method::POST || req.uri().path() != "/v1/traces" {
        return None;
    }
    let started = Instant::now();
    let response = if !peer_is_loopback {
        otlp_error_response(
            StatusCode::FORBIDDEN,
            "forbidden_peer",
            "OTLP import is loopback-only",
            None,
        )
    } else if !enabled {
        otlp_error_response(
            StatusCode::NOT_FOUND,
            "otlp_import_disabled",
            "set MTL_OTLP_IMPORT=1 to enable POST /v1/traces",
            None,
        )
    } else {
        let limited = http_body_util::Limited::new(req.into_body(), otlp::DEFAULT_MAX_IMPORT_BYTES);
        match BodyExt::collect(limited).await {
            Err(_) => otlp_error_response(
                StatusCode::PAYLOAD_TOO_LARGE,
                "payload_too_large",
                "OTLP payload exceeds the bound",
                Some(json!({"limit": otlp::DEFAULT_MAX_IMPORT_BYTES})),
            ),
            Ok(collected) => {
                let bytes = collected.to_bytes();
                let options = otlp::ImportOptions {
                    source_name: "otlp-http".to_string(),
                    max_bytes: otlp::DEFAULT_MAX_IMPORT_BYTES,
                    ..otlp::ImportOptions::default()
                };
                match otlp::import_traces_json(&bytes, &options) {
                    Ok(result) => {
                        let run_id = result.run_id.clone();
                        let span_count = result.span_count;
                        runtime::install_import(&run_id, result.as_projected_run());
                        log::info!("📥 OTLP import accepted run_id={run_id} spans={span_count}");
                        json_response(json!({}))
                    }
                    Err(error) => match error {
                        otlp::ImportError::PayloadTooLarge { limit, actual } => {
                            otlp_error_response(
                                StatusCode::PAYLOAD_TOO_LARGE,
                                "payload_too_large",
                                "OTLP payload exceeds the bound",
                                Some(json!({"limit": limit, "actual": actual})),
                            )
                        }
                        otlp::ImportError::TooManySpans { limit, actual } => otlp_error_response(
                            StatusCode::BAD_REQUEST,
                            "too_many_spans",
                            "OTLP payload has too many spans",
                            Some(json!({"limit": limit, "actual": actual})),
                        ),
                        otlp::ImportError::NotOtlp(reason) => {
                            otlp_error_response(StatusCode::BAD_REQUEST, "not_otlp", reason, None)
                        }
                        otlp::ImportError::InvalidJson(message) => otlp_error_response(
                            StatusCode::BAD_REQUEST,
                            "invalid_json",
                            &message,
                            None,
                        ),
                        otlp::ImportError::Invalid(message) => otlp_error_response(
                            StatusCode::BAD_REQUEST,
                            "invalid_payload",
                            &message,
                            None,
                        ),
                        otlp::ImportError::Io(message) => otlp_error_response(
                            StatusCode::INTERNAL_SERVER_ERROR,
                            "io_error",
                            &message,
                            None,
                        ),
                    },
                }
            }
        }
    };
    metrics::record_http(
        MetricsRoute::OtlpTraces,
        response.status().as_u16(),
        started.elapsed(),
    );
    Some(Ok(boxed_full(response)))
}

fn otlp_error_response(
    status: StatusCode,
    error: &str,
    message: &str,
    details: Option<serde_json::Value>,
) -> Response<Full<Bytes>> {
    let mut body = json!({"error": error, "message": message});
    if let Some(details) = details {
        body["details"] = details;
    }
    Response::builder()
        .status(status)
        .header("Content-Type", "application/json")
        .body(Full::new(Bytes::from(body.to_string())))
        .unwrap()
}

/// One-shot export when `MTL_OTLP_EXPORT` is set. No retry, no second daemon:
/// a write failure or a partial-success outcome is logged and left at that.
fn export_otlp_once(projected: &crate::telemetry::ProjectedRun, export_path: &Path) {
    let options = otlp::ExportOptions {
        source: "artifact".to_string(),
        ..otlp::ExportOptions::default()
    };
    let outcome = match otlp::export_run(projected, &options) {
        Ok(outcome) => outcome,
        Err(error) => {
            log::warn!("OTLP export skipped: {error}");
            return;
        }
    };
    let payload = match outcome.to_json_string() {
        Ok(payload) => payload,
        Err(error) => {
            log::error!("OTLP export serialization failed: {error}");
            return;
        }
    };
    if let Some(parent) = export_path.parent()
        && !parent.as_os_str().is_empty()
        && let Err(error) = std::fs::create_dir_all(parent)
    {
        log::error!("OTLP export directory creation failed: {error}");
        return;
    }
    if let Err(error) = std::fs::write(export_path, payload) {
        log::error!("OTLP export write failed: {error}");
        return;
    }
    let manifest_path = export_path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."))
        .join("export-manifest.json");
    let manifest = json!({
        "schema": "mtagentlens.otlp-export-manifest/v1",
        "otlp_spec_version": outcome.otlp_spec_version,
        "posture": outcome.posture.as_str(),
        "telemetry_spans": outcome.telemetry_spans,
        "genai_spans": outcome.genai_spans,
        "rejected_spans": outcome.rejected_spans,
        "rejection_reasons": outcome.rejection_reasons,
        "run_id": projected.run_id,
        "source": "artifact",
        "payload_path": export_path.display().to_string(),
    });
    if let Err(error) = std::fs::write(
        &manifest_path,
        serde_json::to_string_pretty(&manifest).unwrap_or_default(),
    ) {
        log::error!("OTLP export manifest write failed: {error}");
        return;
    }
    if outcome.rejected_spans > 0 {
        // Partial success is NOT retried: report it and keep the first result.
        log::warn!(
            "OTLP export partial_success rejected_spans={} reasons={:?}",
            outcome.rejected_spans,
            outcome.rejection_reasons
        );
    }
    log::info!(
        "📤 OTLP export wrote {} spans to {} (manifest {})",
        outcome.total_spans(),
        export_path.display(),
        manifest_path.display()
    );
}

// ── streaming events (NDJSON) ───────────────────────────────────────────────

/// Stream `/api/events` and `/api/runs/:id/events` as chunked NDJSON instead of
/// building one giant `Value::Array`. A 1 GB artifact must never be read into
/// memory just to replay it (ADR-0023 §2).
///
/// Returns `None` when the request is not an events stream so the caller falls
/// through to the regular JSON router.
async fn maybe_stream_events(
    req: &Request<hyper::body::Incoming>,
    log_file: &Option<String>,
) -> Option<std::result::Result<Response<BoxBody<Bytes, hyper::Error>>, Infallible>> {
    if req.method() != Method::GET {
        return None;
    }
    if !host_is_allowed(
        req.headers()
            .get(hyper::header::HOST)
            .and_then(|value| value.to_str().ok()),
    ) {
        return Some(Ok(boxed_full(forbidden_host_response())));
    }
    let path = req.uri().path();
    let (artifact, run_id) = if path == "/api/events" {
        (PathBuf::from(log_file.as_deref()?), LIVE_RUN_ID.to_string())
    } else {
        let route = match_run_route(path)?;
        if !matches!(route.resource, RunResource::Events) {
            return None;
        }
        if route.run_id == LIVE_RUN_ID {
            (PathBuf::from(log_file.as_deref()?), LIVE_RUN_ID.to_string())
        } else {
            let run_dir = resolve_run_dir(route.run_id).ok()?;
            (
                resolve_events_artifact_path(&run_dir)?,
                route.run_id.to_string(),
            )
        }
    };
    Some(stream_events_artifact(artifact, run_id, req.headers()).await)
}

fn artifact_etag(path: &Path) -> Option<String> {
    let metadata = std::fs::metadata(path).ok()?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let mtime_ns =
            i128::from(metadata.mtime()) * 1_000_000_000 + i128::from(metadata.mtime_nsec());
        Some(format!(
            "W/\"{:x}-{:x}-{:x}-{:x}\"",
            metadata.dev(),
            metadata.ino(),
            metadata.len(),
            mtime_ns
        ))
    }
    #[cfg(not(unix))]
    {
        let modified_ns = metadata
            .modified()
            .ok()?
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_nanos();
        Some(format!("W/\"-{}-{modified_ns}\"", metadata.len()))
    }
}

fn if_none_match(headers: &hyper::header::HeaderMap) -> Option<&str> {
    headers
        .get(hyper::header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
}

async fn stream_events_artifact(
    path: PathBuf,
    run_id: String,
    headers: &hyper::header::HeaderMap,
) -> std::result::Result<Response<BoxBody<Bytes, hyper::Error>>, Infallible> {
    let etag = artifact_etag(&path);
    if let (Some(etag), Some(candidates)) = (etag.as_deref(), if_none_match(headers)) {
        let matched = candidates
            .split(',')
            .map(str::trim)
            .any(|candidate| candidate == etag || candidate == "*");
        if matched {
            let empty =
                BodyExt::boxed(Full::new(Bytes::new()).map_err(|never: Infallible| match never {}));
            return Ok(Response::builder()
                .status(StatusCode::NOT_MODIFIED)
                .header(hyper::header::ETAG, etag)
                .header("Cache-Control", "no-cache")
                .body(empty)
                .unwrap());
        }
    }
    let file = match tokio::fs::File::open(&path).await {
        Ok(file) => file,
        Err(err) => {
            return Ok(boxed_full(internal_error_json(format!(
                "failed to read events artifact: {err}"
            ))));
        }
    };
    metrics::record_stream_response();
    let reader = tokio::io::BufReader::new(file);
    let stream_run_id = run_id.clone();
    let stream = async_stream::stream! {
        let mut lines = reader.lines();
        let mut index: u64 = 0;
        loop {
            match lines.next_line().await {
                Ok(Some(line)) => {
                    if line.trim().is_empty() {
                        continue;
                    }
                    index += 1;
                    let frame = match serde_json::from_str::<Value>(&line) {
                        Ok(mut value) => {
                            if let Some(object) = value.as_object_mut() {
                                object.insert(
                                    "id".to_string(),
                                    Value::String(format!("{stream_run_id}:{index}")),
                                );
                            }
                            let mut bytes = value.to_string().into_bytes();
                            bytes.push(b'\n');
                            bytes
                        }
                        Err(_) => format!(
                            "{{\"error\":\"invalid_event_line\",\"line\":{index}}}\n"
                        )
                        .into_bytes(),
                    };
                    yield Ok::<Frame<Bytes>, hyper::Error>(Frame::data(Bytes::from(frame)));
                }
                Ok(None) => break,
                Err(err) => {
                    yield Ok(Frame::data(Bytes::from(format!(
                        "{{\"error\":\"events_stream_failed\",\"message\":\"{err}\"}}\n"
                    ))));
                    break;
                }
            }
        }
    };
    let body = BodyExt::boxed(StreamBody::new(stream));
    let mut builder = Response::builder()
        .status(StatusCode::OK)
        .header("Content-Type", "application/x-ndjson")
        .header(
            "Cache-Control",
            if run_id == LIVE_RUN_ID {
                "no-cache, no-store"
            } else {
                "public, max-age=60"
            },
        )
        .header("X-MtL-Stream-Format", "ndjson")
        .header(hyper::header::VARY, "accept-encoding");
    if let Some(etag) = etag {
        builder = builder.header(hyper::header::ETAG, etag);
    }
    Ok(builder.body(body).unwrap())
}

/// Compress a JSON response with gzip when the client advertises support and
/// the payload is large enough to matter. Large telemetry projections (spans
/// can be multi-megabyte on pathological runs) otherwise saturate the loopback
/// link and the browser's JSON parser.
pub(super) fn maybe_gzip_json(
    response: Response<Full<Bytes>>,
    accept_gzip: bool,
) -> Response<Full<Bytes>> {
    const MIN_COMPRESS_BYTES: usize = 1024;
    if !accept_gzip {
        return response;
    }
    let (mut parts, body) = response.into_parts();
    let is_json = parts
        .headers
        .get(hyper::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| value.starts_with("application/json"));
    if !is_json || parts.headers.contains_key(hyper::header::CONTENT_ENCODING) {
        return Response::from_parts(parts, body);
    }
    let Some(bytes) = body.into_inner() else {
        return Response::from_parts(parts, Full::new(Bytes::new()));
    };
    if bytes.len() < MIN_COMPRESS_BYTES {
        metrics::record_compression_skipped();
        return Response::from_parts(parts, Full::new(bytes));
    }
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    if encoder.write_all(&bytes).is_err() {
        return Response::from_parts(parts, Full::new(bytes));
    }
    let Ok(compressed) = encoder.finish() else {
        return Response::from_parts(parts, Full::new(bytes));
    };
    if compressed.len() >= bytes.len() {
        metrics::record_compression_skipped();
        return Response::from_parts(parts, Full::new(bytes));
    }
    metrics::record_compression(bytes.len(), compressed.len());
    parts
        .headers
        .insert(hyper::header::CONTENT_ENCODING, "gzip".parse().unwrap());
    parts
        .headers
        .insert(hyper::header::VARY, "accept-encoding".parse().unwrap());
    Response::from_parts(parts, Full::new(Bytes::from(compressed)))
}

fn not_found_json(value: serde_json::Value) -> Response<Full<Bytes>> {
    Response::builder()
        .status(StatusCode::NOT_FOUND)
        .header("Content-Type", "application/json")
        .body(Full::new(Bytes::from(value.to_string())))
        .unwrap()
}

fn internal_error_json(message: String) -> Response<Full<Bytes>> {
    Response::builder()
        .status(StatusCode::INTERNAL_SERVER_ERROR)
        .header("Content-Type", "application/json")
        .body(Full::new(Bytes::from(
            serde_json::json!({ "error": "internal_error", "message": message }).to_string(),
        )))
        .unwrap()
}

fn structured_error_json(
    status: StatusCode,
    error: &str,
    message: String,
    details: serde_json::Value,
) -> Response<Full<Bytes>> {
    Response::builder()
        .status(status)
        .header("Content-Type", "application/json")
        .body(Full::new(Bytes::from(
            serde_json::json!({
                "error": error,
                "message": message,
                "details": details
            })
            .to_string(),
        )))
        .unwrap()
}

fn json_error(error: &str, run_id: &str, artifact: &str) -> serde_json::Value {
    serde_json::json!({
        "error": error,
        "run_id": run_id,
        "artifact": artifact
    })
}

#[cfg(test)]
mod tests {
    /// The live view must not hardcode `live_actionable: false` (ADR-0150).
    ///
    /// The research-plane aggregate computed it from the snapshot while the
    /// live-run summary and the WAM API each embedded their own literal. A G4
    /// capture that produced an actionable R1 assessment reported false through
    /// both server paths.
    #[test]
    fn no_server_path_hardcodes_live_actionable() {
        // The only literals that remain must be error placeholders where no
        // assessments exist at all (research_unavailable with empty data).
        let source = include_str!("web.rs");
        let lines: Vec<&str> = source.lines().collect();
        let offenders: Vec<usize> = lines
            .iter()
            .enumerate()
            .filter(|(_, line)| line.contains("\"live_actionable\": false"))
            .map(|(number, _)| number + 1)
            // Error placeholders quote empty assessments nearby; a literal with
            // data in scope must derive the field instead.
            .filter(|number| {
                let start = number.saturating_sub(8);
                let context = lines[start..(*number).min(lines.len())].join("\n");
                !context.contains("assessments\": []") && !context.contains("assessments: []")
            })
            .collect();
        assert!(
            offenders.is_empty(),
            "live_actionable must be derived, not hardcoded (lines: {offenders:?})"
        );
    }

    use super::{
        RETENTION_POLICY_OVERRIDE, authorized, handle_request, json_response, match_run_route,
        maybe_gzip_json, requires_auth, resolve_responsibility_db_path, resolve_run_dir,
        serve_alerts_api, serve_asset, serve_events_api, serve_live_events_api,
        serve_run_calls_api, serve_run_db_api, serve_run_evaluation_api, serve_run_events_api,
        serve_run_evidence_api, serve_run_graph_api, serve_run_snapshots_api,
        serve_run_summary_api, serve_runs_index_api, unauthorized_response, validate_bind_security,
    };
    use crate::server::assets::FrontendAssets;
    use crate::server::retention;
    use http_body_util::{BodyExt, Empty, Full};
    use hyper::body::{Body as _, Bytes};
    use hyper::client::conn::http1 as client_http1;
    use hyper::server::conn::http1;
    use hyper::service::service_fn;
    use hyper::{Method, Request, Response, StatusCode};
    use hyper_util::rt::TokioIo;
    use serde_json::{Value, json};
    use std::sync::{Arc, Mutex, OnceLock};
    use tempfile::{NamedTempFile, TempDir};
    use tokio::io::duplex;
    use tokio::sync::broadcast;
    #[tokio::test]
    async fn readiness_uses_terminal_work_and_health_preserves_unknown_metrics() {
        use super::{HealthState, serve_health, serve_ready};
        use std::collections::HashMap;
        let terminal = Arc::new(Mutex::new(
            crate::framework::health::TerminalHealth::default(),
        ));
        let state = Arc::new(Mutex::new(
            HealthState::new(HashMap::new()).with_terminal(terminal.clone()),
        ));
        assert_eq!(
            serve_ready(Some(&state), true).status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
        terminal
            .lock()
            .unwrap()
            .record_processed(std::time::Duration::from_micros(20), 0, 0);
        assert_eq!(serve_ready(Some(&state), true).status(), StatusCode::OK);
        let body = serve_health(Some(&state))
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes();
        let body: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(body["terminal"]["events_processed"], 1);
        assert_eq!(body["terminal"]["avg_processing_us"], 20.0);
        assert!(body["terminal"]["p99_processing_us"].is_null());
        assert!(body["terminal"]["queue_lag"].is_null());
        assert_eq!(body["stages"], serde_json::json!({}));
        assert!(body["capture_quality"]["sources"].is_object());
        terminal.lock().unwrap().stopped = true;
        assert_eq!(
            serve_ready(Some(&state), true).status(),
            StatusCode::SERVICE_UNAVAILABLE
        );
    }

    #[test]
    fn summary_artifacts_must_live_inside_the_run_directory() {
        use std::fs;

        let temp = TempDir::new().unwrap();
        let run = temp.path();
        // A secret outside the run directory is rejected even though it is
        // readable and is not on any "system directory" denylist.
        let outside = NamedTempFile::new().unwrap();
        let summary = json!({
            "artifacts": {
                "responsibility_db": outside.path().to_string_lossy(),
                "trace_log": run.join("trace.log").to_string_lossy(),
            }
        });
        fs::write(run.join("summary.json"), summary.to_string()).unwrap();
        assert!(
            super::resolve_artifact_from_summary(run, "responsibility_db").is_none(),
            "a summary must not point the server at an arbitrary local file"
        );
        fs::write(run.join("trace.log"), b"log").unwrap();
        assert!(super::resolve_artifact_from_summary(run, "trace_log").is_some());
    }

    #[test]
    fn host_header_is_loopback_only_by_default() {
        assert!(super::host_is_allowed(Some("127.0.0.1:7395")));
        assert!(super::host_is_allowed(Some("localhost:7395")));
        assert!(super::host_is_allowed(Some("[::1]:7395")));
        assert!(!super::host_is_allowed(Some("evil.example")));
        assert!(!super::host_is_allowed(Some("127.0.0.1.evil.example")));
    }

    #[tokio::test]
    async fn serve_live_events_api_streams_raw_event_frames() {
        use crate::framework::core::Event;
        let (event_tx, _event_rx) = broadcast::channel::<Event>(16);
        let (alert_tx, _alert_rx) = broadcast::channel::<
            crate::responsibility::types::alert_types::ResponsibilityAlert,
        >(16);
        let resp = serve_live_events_api(event_tx.clone(), Some(alert_tx))
            .await
            .unwrap();

        // SSE 响应头：text/event-stream + 禁缓冲；绝不带 `*` CORS（明文泄漏向量）
        assert_eq!(
            resp.headers().get(hyper::header::CONTENT_TYPE).unwrap(),
            "text/event-stream"
        );
        assert_eq!(resp.headers().get("x-accel-buffering").unwrap(), "no");
        assert!(resp.headers().get("Access-Control-Allow-Origin").is_none());

        // subscribe 之后发送原始事件 → 流应承载 `event: event` 帧
        // （心跳首 tick 立即触发，故读若干帧直到命中原始事件）
        event_tx
            .send(Event::new_with_timestamp(
                1,
                "tls_capture".into(),
                8120,
                "claude".into(),
                serde_json::json!({ "len": 1200 }),
            ))
            .unwrap();

        let mut body = resp.into_body();
        let mut found_raw = false;
        for _ in 0..10 {
            if let Some(Ok(frame)) = body.frame().await {
                if let Ok(bytes) = frame.into_data() {
                    let text = String::from_utf8(bytes.to_vec()).unwrap_or_default();
                    if text.contains("event: event") {
                        assert!(text.contains("\"source\":\"tls_capture\""));
                        found_raw = true;
                        break;
                    }
                }
            }
        }
        assert!(found_raw, "应能从 /api/live/events 读到原始事件帧");
    }
    #[tokio::test]
    async fn serve_events_api_marks_log_backed_responses_as_legacy_and_non_authoritative() {
        let temp = NamedTempFile::new().unwrap();
        tokio::fs::write(
            temp.path(),
            "{\"timestamp\":1,\"source\":\"test\",\"data\":{}}\n",
        )
        .await
        .unwrap();
        let (sender, _) = broadcast::channel(1);

        let response = serve_events_api(sender, Some(temp.path().display().to_string()))
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get("x-mtagentlens-legacy-api").unwrap(),
            "true"
        );
        assert_eq!(
            response.headers().get("x-mtagentlens-authority").unwrap(),
            "non-authoritative"
        );
        assert!(
            response
                .headers()
                .get("warning")
                .unwrap()
                .to_str()
                .unwrap()
                .contains("legacy")
        );

        let body = response.into_body().collect().await.unwrap().to_bytes();
        assert!(
            std::str::from_utf8(&body)
                .unwrap()
                .contains("\"timestamp\":1")
        );
    }
    #[tokio::test]
    async fn serve_events_api_returns_unavailable_without_log_file() {
        let (sender, _) = broadcast::channel(1);

        let response = serve_events_api(sender, None).await.unwrap();

        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(
            response.headers().get("x-mtagentlens-legacy-api").unwrap(),
            "true"
        );
        assert_eq!(
            response.headers().get("x-mtagentlens-authority").unwrap(),
            "non-authoritative"
        );
        assert!(
            response
                .headers()
                .get("warning")
                .unwrap()
                .to_str()
                .unwrap()
                .contains("legacy")
        );

        let body = response.into_body().collect().await.unwrap().to_bytes();
        let body = std::str::from_utf8(&body).unwrap();
        assert!(body.contains("artifact_unavailable"));
        assert!(!body.contains("SSL handshake completed"));
        assert!(!body.contains("https://api.example.com"));
        assert!(!body.contains("Process started"));
        assert!(!body.contains("api.example.com"));
    }
    #[tokio::test]
    async fn get_run_evaluation_returns_parsed_json_from_evaluation_artifact() {
        let fixture = RunFixture::new("test-run");
        fixture.write_summary(json!({
            "run_id": "test-run",
            "scenario_ids": ["scenario-a"],
            "status": "completed"
        }));
        fixture.write_evaluation(json!({
            "run_id": "test-run",
            "scenario_ids": ["scenario-a"],
            "score": 0.75
        }));

        let response = serve_run_evaluation_api(fixture.run_dir()).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get("content-type").unwrap(),
            "application/json"
        );
        assert_eq!(
            read_json_body(response).await,
            json!({
                "run_id": "test-run",
                "scenario_ids": ["scenario-a"],
                "score": 0.75,
                "warnings": []
            })
        );
    }
    #[tokio::test]
    async fn run_evaluation_api_merges_replay_report_warnings_into_response() {
        let fixture = RunFixture::new("test-run-eval-warning");
        fixture.write_summary(json!({
            "run_id": "test-run-eval-warning",
            "scenario_ids": ["scenario-a"],
            "status": "completed"
        }));
        fixture.write_evaluation(json!({
            "run_id": "test-run-eval-warning",
            "scenario_ids": ["scenario-a"],
            "score": 0.75
        }));
        fixture.write_raw_file(
            "replay.report.json",
            json!({
                "warnings": [
                    {
                        "code": "stale_causal_artifact_divergence",
                        "severity": "warning",
                        "message": "Persisted causal artifact differs from authoritative replay."
                    }
                ]
            })
            .to_string(),
        );

        let response = serve_run_evaluation_api(fixture.run_dir()).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            read_json_body(response).await,
            json!({
                "run_id": "test-run-eval-warning",
                "scenario_ids": ["scenario-a"],
                "score": 0.75,
                "warnings": [
                    {
                        "code": "stale_causal_artifact_divergence",
                        "severity": "warning",
                        "message": "Persisted causal artifact differs from authoritative replay."
                    }
                ]
            })
        );
    }
    #[tokio::test]
    async fn handle_request_routes_runs_index_through_get_path() {
        let fixture = RunFixture::new("test-run");
        fixture.write_summary(json!({
            "run_id": "test-run",
            "scenario_ids": ["scenario-a", "scenario-b"],
            "status": "completed"
        }));
        fixture.write_evaluation(json!({"ok": true}));
        fixture.write_alerts_db(&[]);
        fixture.write_correlation_evidence_db(&[]);
        let _test_lock = test_env_lock_async().await;
        let _guard = fixture.enter_repo_root();

        let response = issue_get("/api/runs").await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get("content-type").unwrap(),
            "application/json"
        );
        let body = read_json_body(response).await;
        assert_eq!(
            body,
            json!([
                {
                    "run_id": "test-run",
                    "scenario_ids": ["scenario-a", "scenario-b"],
                    "run_status": "completed",
                    "state": "completed",
                    "started_at_ns": null,
                "final_verdict": null,
                    "artifact_availability": {
                        "evaluation": true,
                        "alerts": true,
                        "correlation_evidence": true,
                        "events": false,
                        "database": true
                    }
                }
            ])
        );
        assert_run_bound_payload_is_not_legacy_sample_data(&body);
    }
    #[tokio::test]
    async fn handle_request_routes_scenarios_index_through_get_path() {
        let fixture = RunFixture::new("test-run");
        fixture.write_scenario_metadata(
            "scenario-z",
            json!({
                "id": "scenario-z",
                "description": "Zulu scenario"
            }),
        );
        fixture.write_scenario_metadata(
            "scenario-a",
            json!({
                "id": "scenario-a",
                "description": "Alpha scenario"
            }),
        );
        let _test_lock = test_env_lock_async().await;
        let _guard = fixture.enter_repo_root();

        let response = issue_get("/api/scenarios").await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get("content-type").unwrap(),
            "application/json"
        );
        let body = read_json_body(response).await;
        assert_eq!(
            body,
            json!([
                {
                    "scenario_id": "scenario-a",
                    "label": "Alpha scenario"
                },
                {
                    "scenario_id": "scenario-z",
                    "label": "Zulu scenario"
                }
            ])
        );
        assert_run_bound_payload_is_not_legacy_sample_data(&body);
    }
    #[tokio::test]
    async fn runs_index_lists_newest_first() {
        let older = RunFixture::new("20260101-000000-aaaa");
        older.write_summary(json!({
            "run_id": "20260101-000000-aaaa",
            "scenario_ids": [],
            "state": "completed"
        }));
        let newer = RunFixture::new_in_repo(&older.repo_root, "20260102-000000-bbbb");
        newer.write_summary(json!({
            "run_id": "20260102-000000-bbbb",
            "scenario_ids": [],
            "state": "completed"
        }));
        let _test_lock = test_env_lock_async().await;
        let _guard = older.enter_repo_root();

        let response = issue_get("/api/runs").await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = read_json_body(response).await;
        assert_eq!(body[0]["run_id"], "20260102-000000-bbbb");
        assert_eq!(body[1]["run_id"], "20260101-000000-aaaa");
    }
    #[tokio::test]
    async fn handle_request_routes_runs_index_skips_malformed_run_summaries() {
        let valid = RunFixture::new("valid-run");
        valid.write_summary(json!({
            "run_id": "valid-run",
            "scenario_ids": ["scenario-a"],
            "status": "completed"
        }));
        let malformed = RunFixture::new_in_repo(&valid.repo_root, "broken-run");
        malformed.write_raw_summary("{not-json");
        let _test_lock = test_env_lock_async().await;
        let _guard = valid.enter_repo_root();

        let response = issue_get("/api/runs").await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            read_json_body(response).await,
            json!([
                {
                    "run_id": "valid-run",
                    "scenario_ids": ["scenario-a"],
                    "run_status": "completed",
                    "state": "completed",
                    "started_at_ns": null,
                "final_verdict": null,
                    "artifact_availability": {
                        "evaluation": false,
                        "alerts": false,
                        "correlation_evidence": false,
                        "events": false,
                        "database": false
                    }
                }
            ])
        );
    }
    #[tokio::test]
    async fn handle_request_routes_scenarios_index_skips_malformed_metadata_files() {
        let fixture = RunFixture::new("test-run");
        fixture.write_scenario_metadata(
            "scenario-z",
            json!({
                "id": "scenario-z",
                "description": "Zulu scenario"
            }),
        );
        fixture.write_raw_scenario_metadata("scenario-bad", "{not-json");
        fixture.write_scenario_metadata(
            "scenario-a",
            json!({
                "id": "scenario-a",
                "description": "Alpha scenario"
            }),
        );
        let _test_lock = test_env_lock_async().await;
        let _guard = fixture.enter_repo_root();

        let response = issue_get("/api/scenarios").await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            read_json_body(response).await,
            json!([
                {
                    "scenario_id": "scenario-a",
                    "label": "Alpha scenario"
                },
                {
                    "scenario_id": "scenario-z",
                    "label": "Zulu scenario"
                }
            ])
        );
    }
    #[test]
    fn collection_routes_remain_distinct_from_run_detail_routes() {
        assert!(match_run_route("/api/runs").is_none());
        assert!(match_run_route("/api/scenarios").is_none());
        assert!(match_run_route("/api/events").is_none());
        assert!(match_run_route("/api/runs/test-run").is_some());
        assert!(match_run_route("/api/runs/test-run/events").is_some());
        assert_eq!(
            match_run_route("/api/runs/test-run/calls")
                .map(|route| matches!(route.resource, super::RunResource::Calls)),
            Some(true)
        );
        assert!(match_run_route("/api/runs/test-run/calls/extra").is_none());
        assert!(match_run_route("/api/runs/../calls").is_none());
        assert_eq!(
            match_run_route("/api/runs/test-run/graph")
                .map(|route| matches!(route.resource, super::RunResource::Graph)),
            Some(true)
        );
        assert_eq!(
            match_run_route("/api/runs/test-run/evidence")
                .map(|route| matches!(route.resource, super::RunResource::Evidence)),
            Some(true)
        );
        assert!(match_run_route("/api/runs/test-run/graph/extra").is_none());
        // Path traversal is not a run id.
        assert!(match_run_route("/api/runs/../alerts").is_none());
        assert!(match_run_route("/api/runs/./alerts").is_none());
    }
    #[test]
    fn session_states_route_is_distinct_from_spans_route() {
        let route = super::match_session_route("/api/runs/run-1/sessions/s-1/states")
            .expect("states route must match");
        assert_eq!(route.run_id, "run-1");
        assert!(matches!(
            route.resource,
            super::SessionResource::States("s-1")
        ));
        assert!(super::match_session_route("/api/runs/run-1/sessions/s-1/states/extra").is_none());
        let memory = super::match_session_route("/api/runs/run-1/sessions/s-1/memory")
            .expect("memory route must match");
        assert!(matches!(
            memory.resource,
            super::SessionResource::Memory("s-1")
        ));
    }

    #[test]
    fn alert_memory_route_is_nested_under_alerts() {
        let route = super::match_run_route("/api/runs/run-1/alerts/alert-1/memory")
            .expect("alert memory route");
        assert_eq!(route.run_id, "run-1");
        assert!(matches!(
            route.resource,
            super::RunResource::AlertMemory(ref id) if id == "alert-1"
        ));
    }

    #[test]
    fn db_route_is_distinct_from_collection_routes() {
        assert!(match_run_route("/api/runs").is_none());
        assert!(match_run_route("/api/runs/test-run/db").is_some());
        assert!(match_run_route("/api/runs/test-run/db/extra").is_none());
    }
    #[test]
    fn resolve_responsibility_db_path_finds_nested_collector_layout() {
        let fixture = RunFixture::new("run-db-layout");
        let collector_dir = fixture.run_dir().join("collector");
        std::fs::create_dir_all(&collector_dir).unwrap();
        std::fs::write(
            collector_dir.join("collector.responsibility.db"),
            b"SQLite format 3\x00fixture-bytes",
        )
        .unwrap();

        let resolved = resolve_responsibility_db_path(fixture.run_dir());
        assert_eq!(
            resolved,
            Some(collector_dir.join("collector.responsibility.db"))
        );
    }
    #[test]
    fn resolve_responsibility_db_path_returns_none_when_absent() {
        let fixture = RunFixture::new("run-no-db");
        assert!(resolve_responsibility_db_path(fixture.run_dir()).is_none());
    }
    #[tokio::test]
    async fn run_evidence_and_graph_do_not_fall_back_to_a_different_run() {
        let file = NamedTempFile::new().unwrap();
        let path = file.path().to_string_lossy();
        let conn =
            crate::responsibility::persistence::schema::open_responsibility_db(&path).unwrap();
        conn.execute_batch("INSERT INTO runs(run_id,started_at_ns) VALUES('old',1),('new',2);
            INSERT INTO graph_nodes(node_id,node_type,timestamp_ns,phase,run_id) VALUES('new-only','Agent',1,'Authoritative','new');
            INSERT INTO intents(intent_id,pid,process_start_time_ns,message_id,tool_name,intent_class,parse_state,authority_source,timestamp_ns,run_id) VALUES('new-intent',1,1,'m','Read','SideEffect','Complete','HttpResponseToolUse',1,'new');").unwrap();
        let graph = read_json_body(
            super::serve_graph_from_db(file.path(), "old")
                .await
                .unwrap(),
        )
        .await;
        assert!(graph["nodes"].as_array().unwrap().is_empty());
        let evidence = read_json_body(
            super::serve_evidence_from_db(file.path(), "old")
                .await
                .unwrap(),
        )
        .await;
        assert!(evidence["intents"].as_array().unwrap().is_empty());
        for response in [
            super::serve_graph_from_db(file.path(), "unknown")
                .await
                .unwrap(),
            super::serve_evidence_from_db(file.path(), "unknown")
                .await
                .unwrap(),
            super::serve_snapshots_from_db(file.path(), "unknown")
                .await
                .unwrap(),
        ] {
            assert_eq!(response.status(), StatusCode::CONFLICT);
        }
    }

    #[tokio::test]
    async fn database_download_excludes_unowned_legacy_rows_only_for_multi_run_files() {
        for multi_run in [false, true] {
            let file = NamedTempFile::new().unwrap();
            let conn = crate::responsibility::persistence::schema::open_responsibility_db(
                &file.path().to_string_lossy(),
            )
            .unwrap();
            conn.execute_batch(
                "INSERT INTO runs(run_id,started_at_ns) VALUES('selected',1);
                CREATE TABLE legacy_aux(run_id TEXT, payload TEXT);
                INSERT INTO legacy_aux VALUES(NULL,'UNOWNED_LEGACY_SYNTHETIC_SENTINEL');",
            )
            .unwrap();
            if multi_run {
                conn.execute_batch("INSERT INTO runs(run_id,started_at_ns) VALUES('other',2)")
                    .unwrap();
            }
            let response = super::serve_db_file(file.path(), "selected").await.unwrap();
            assert_eq!(response.status(), StatusCode::OK);
            let bytes = response.into_body().collect().await.unwrap().to_bytes();
            let sentinel_present = bytes
                .windows(b"UNOWNED_LEGACY_SYNTHETIC_SENTINEL".len())
                .any(|part| part == b"UNOWNED_LEGACY_SYNTHETIC_SENTINEL");
            assert_eq!(sentinel_present, !multi_run);
        }
    }

    #[tokio::test]
    async fn database_download_includes_committed_wal_and_only_the_selected_run() {
        let file = NamedTempFile::new().unwrap();
        let conn = crate::responsibility::persistence::schema::open_responsibility_db(
            &file.path().to_string_lossy(),
        )
        .unwrap();
        conn.execute_batch("PRAGMA wal_autocheckpoint=0; PRAGMA wal_checkpoint(TRUNCATE);
            INSERT INTO runs(run_id,started_at_ns) VALUES('old',1),('new',2);
            INSERT INTO process_events(pid,start_time_ns,comm,timestamp_ns,run_id) VALUES(1,1,'OTHER_RUN_SYNTHETIC_PRIVATE_SENTINEL',1,'new');").unwrap();
        let response = super::serve_db_file(file.path(), "old").await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        assert!(
            !bytes
                .windows(b"OTHER_RUN_SYNTHETIC_PRIVATE_SENTINEL".len())
                .any(|w| w == b"OTHER_RUN_SYNTHETIC_PRIVATE_SENTINEL"),
            "another run must not remain in the SQLite freelist"
        );
        let download = NamedTempFile::new().unwrap();
        std::fs::write(download.path(), bytes).unwrap();
        let snapshot = rusqlite::Connection::open(download.path()).unwrap();
        let rows: Vec<String> = snapshot
            .prepare("SELECT run_id FROM runs")
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<rusqlite::Result<_>>()
            .unwrap();
        assert_eq!(rows, vec!["old"]);
    }

    #[tokio::test]
    async fn serve_run_db_api_streams_a_valid_responsibility_snapshot() {
        let fixture = RunFixture::new("run-db-api");
        let collector_dir = fixture.run_dir().join("collector");
        std::fs::create_dir_all(&collector_dir).unwrap();
        let conn = crate::responsibility::persistence::schema::open_responsibility_db(
            &collector_dir
                .join("collector.responsibility.db")
                .to_string_lossy(),
        )
        .unwrap();
        conn.execute_batch("INSERT INTO runs(run_id,started_at_ns) VALUES('actual-run',1)")
            .unwrap();

        let response = serve_run_db_api(fixture.run_dir()).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get("content-type").unwrap(),
            "application/x-sqlite3"
        );
        assert_eq!(
            response.headers().get("x-mtagentlens-artifact").unwrap(),
            "collector.responsibility.db"
        );
        let body = response.into_body().collect().await.unwrap().to_bytes();
        assert!(body.starts_with(b"SQLite format 3\x00"));
        let file = NamedTempFile::new().unwrap();
        std::fs::write(file.path(), &body).unwrap();
        let snapshot = rusqlite::Connection::open(file.path()).unwrap();
        let run: String = snapshot
            .query_row("SELECT run_id FROM runs", [], |r| r.get(0))
            .unwrap();
        assert_eq!(run, "actual-run");
    }
    #[tokio::test]
    async fn serve_run_db_api_404s_when_no_db_is_present() {
        let fixture = RunFixture::new("run-db-missing");
        let response = serve_run_db_api(fixture.run_dir()).await.unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
    #[tokio::test]
    async fn runs_index_reports_database_availability_for_real_layout() {
        let fixture = RunFixture::new("run-with-responsibility-db");
        fixture.write_summary(json!({
            "run_id": "run-with-responsibility-db",
            "scenario_ids": [],
            "status": "completed"
        }));
        let collector_dir = fixture.run_dir().join("collector");
        std::fs::create_dir_all(&collector_dir).unwrap();
        std::fs::write(
            collector_dir.join("collector.responsibility.db"),
            b"SQLite format 3\x00x",
        )
        .unwrap();

        let _guard = fixture.enter_repo_root();
        let response = serve_runs_index_api(None).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let value: Value = serde_json::from_slice(&body).unwrap();
        let run = value
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["run_id"] == "run-with-responsibility-db")
            .expect("run must appear in the index");
        assert_eq!(run["artifact_availability"]["database"], true);
    }
    /// A manual `record` writes `capture.log`; it must be recognised as the
    /// events artifact without renaming to `trace.log` (ADR-0352).
    #[test]
    fn capture_log_is_recognised_as_the_events_artifact() {
        let fixture = RunFixture::new("capture-log-events");
        let run_dir = fixture.run_dir().to_path_buf();
        std::fs::write(run_dir.join("capture.log"), b"{}\n").unwrap();
        assert_eq!(
            super::resolve_events_artifact_path(&run_dir),
            Some(run_dir.join("capture.log"))
        );
        // `trace.log` still wins when both exist.
        std::fs::write(run_dir.join("trace.log"), b"{}\n").unwrap();
        assert_eq!(
            super::resolve_events_artifact_path(&run_dir),
            Some(run_dir.join("trace.log"))
        );
    }

    /// A manual `record` capture has artifacts but no `summary.json`. It must
    /// A manual `record` capture has artifacts but no `summary.json`. It must
    /// still be browsable, flagged `summary_synthesized` (ADR-0352).
    #[tokio::test]
    async fn runs_index_synthesizes_a_summary_for_a_manual_capture() {
        let fixture = RunFixture::new("manual-capture-no-summary");
        let collector_dir = fixture.run_dir().join("collector");
        std::fs::create_dir_all(&collector_dir).unwrap();
        std::fs::write(
            collector_dir.join("collector.responsibility.db"),
            b"SQLite format 3\x00x",
        )
        .unwrap();

        let _guard = fixture.enter_repo_root();
        let response = serve_runs_index_api(None).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let value: Value = serde_json::from_slice(&body).unwrap();
        let run = value
            .as_array()
            .unwrap()
            .iter()
            .find(|entry| entry["run_id"] == "manual-capture-no-summary")
            .expect("a capture with artifacts must appear without summary.json");
        assert_eq!(run["summary_synthesized"], true);
        assert_eq!(run["artifact_availability"]["database"], true);
    }

    /// A directory with neither a summary nor any artifact is still not a run.
    #[tokio::test]
    async fn runs_index_skips_a_directory_with_no_summary_and_no_artifacts() {
        let fixture = RunFixture::new("empty-not-a-run");
        let _guard = fixture.enter_repo_root();
        let response = serve_runs_index_api(None).await.unwrap();
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let value: Value = serde_json::from_slice(&body).unwrap();
        assert!(
            !value
                .as_array()
                .unwrap()
                .iter()
                .any(|entry| entry["run_id"] == "empty-not-a-run"),
            "an empty directory must not appear as a run"
        );
    }

    /// End-to-end: the triage tier must survive the full HTTP path.
    /// End-to-end: the triage tier must survive the full HTTP path.
    ///
    /// ADR-0077 unit-tested `read_final_verdict` directly. That proves the parse
    /// is right but not that the route, the serialisation and the response shape
    /// are — so this test goes through `handle_request` like a real client.
    /// `/alerts?sort=weight` must reorder by evidential weight (ADR-0079).
    ///
    /// The default stays recency-ordered — that is the existing contract and
    /// changing it silently would break every consumer. The sort is opt-in.
    /// An unknown `sort` value must be a 400, not a silent fallback (ADR-0080).
    ///
    /// ADR-0079 made `?sort=weight` opt-in but ignored anything else, so a caller
    /// asking for `sort=bogus` received recency order and could not tell. Silent
    /// fallback is worse than an error: the caller believes their request was
    /// honoured.
    #[tokio::test]
    async fn handle_request_rejects_an_unknown_alert_sort() {
        let fixture = RunFixture::new("bad-sort-run");
        fixture.write_summary(json!({
            "run_id": "bad-sort-run",
            "scenario_ids": ["scenario-a"],
            "status": "completed"
        }));
        fixture.write_alerts_db(&[]);

        let _test_lock = test_env_lock_async().await;
        let _guard = fixture.enter_repo_root();

        let response = issue_get("/api/runs/bad-sort-run/alerts?sort=bogus").await;
        assert_eq!(
            response.status(),
            StatusCode::BAD_REQUEST,
            "an unknown sort must not silently fall back to recency"
        );
        let body = read_json_body(response).await;
        assert!(
            body["error"].as_str().unwrap_or_default().contains("sort"),
            "the error must name the offending parameter: {body}"
        );
    }

    /// `/api/sessions` owns a different sort vocabulary (`started_desc`,
    /// `started_asc`, `requests_desc`). The alert-sort validator must not run
    /// globally: doing so returned 400 before the sessions route was reached,
    /// which made the cross-run session index look unavailable.
    #[tokio::test]
    async fn handle_request_does_not_apply_alert_sort_validation_to_sessions_index() {
        let fixture = RunFixture::new("sessions-sort-run");
        fixture.write_summary(json!({
            "run_id": "sessions-sort-run",
            "scenario_ids": ["scenario-a"],
            "status": "completed"
        }));

        let _test_lock = test_env_lock_async().await;
        let _guard = fixture.enter_repo_root();

        let response = issue_get("/api/sessions?sort=started_desc").await;
        assert_eq!(
            response.status(),
            StatusCode::OK,
            "the sessions index must accept its own sort vocabulary"
        );
    }

    /// The two known values keep working.
    #[tokio::test]
    async fn handle_request_accepts_the_known_alert_sorts() {
        let fixture = RunFixture::new("known-sort-run");
        fixture.write_summary(json!({
            "run_id": "known-sort-run",
            "scenario_ids": ["scenario-a"],
            "status": "completed"
        }));
        fixture.write_alerts_db(&[]);

        let _test_lock = test_env_lock_async().await;
        let _guard = fixture.enter_repo_root();

        for sort in ["time", "weight"] {
            let response = issue_get(&format!("/api/runs/known-sort-run/alerts?sort={sort}")).await;
            assert_eq!(
                response.status(),
                StatusCode::OK,
                "sort={sort} must be accepted"
            );
        }
    }

    #[tokio::test]
    async fn handle_request_orders_alerts_by_weight_on_request() {
        let fixture = RunFixture::new("weight-run");
        fixture.write_summary(json!({
            "run_id": "weight-run",
            "scenario_ids": ["scenario-a"],
            "status": "completed"
        }));
        let db_path = fixture
            .run_dir
            .join("collector")
            .join("collector.responsibility.db");
        fixture.write_named_alerts_db(&db_path, &[]);
        {
            let conn = crate::responsibility::persistence::open_responsibility_db(
                &db_path.to_string_lossy(),
            )
            .unwrap();
            conn.execute(
                "INSERT INTO runs (run_id, started_at_ns) VALUES ('weight-run', 1)",
                [],
            )
            .unwrap();
            let insert = |id: &str, ts: u64, decision: &str, severity: &str| {
                conn.execute(
                    "INSERT INTO responsibility_alerts (
                         alert_id, timestamp_ns, display_profile, decision, severity, confidence,
                         authority, reasoning, title, summary, action_hint, primary_agent_id,
                         involved_agents_json, engine_section_json, timeline_json,
                         graph_metrics_json, phase, provisional_ref, run_id)
                     VALUES (?1, ?2, 'UnsafeByEngine', ?3, ?4, 0.5,
                         'Supporting', '', '', '', NULL, 'agent-1',
                         '[]', '{}', '[]', '{}',
                         'Authoritative { timestamp_ns: 1 }', NULL, 'weight-run')",
                    rusqlite::params![id, ts, decision, severity],
                )
                .unwrap();
            };
            insert("safe-new", 300, "Safe", "Info");
            insert("unsafe-old", 100, "Unsafe", "Critical");
        }

        let _test_lock = test_env_lock_async().await;
        let _guard = fixture.enter_repo_root();

        // Default: recency, so the newest comes first.
        let default_body = read_json_body(issue_get("/api/runs/weight-run/alerts").await).await;
        let default_order: Vec<&str> = default_body
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["alert_id"].as_str().unwrap())
            .collect();
        assert_eq!(
            default_order,
            vec!["safe-new", "unsafe-old"],
            "the default contract stays recency-ordered"
        );

        // Opt-in: evidential weight, so the decisive one comes first.
        let weighted =
            read_json_body(issue_get("/api/runs/weight-run/alerts?sort=weight").await).await;
        let weighted_order: Vec<&str> = weighted
            .as_array()
            .unwrap()
            .iter()
            .map(|row| row["alert_id"].as_str().unwrap())
            .collect();
        assert_eq!(
            weighted_order,
            vec!["unsafe-old", "safe-new"],
            "?sort=weight must put the decisive alert first"
        );
    }

    #[tokio::test]
    async fn handle_request_serves_the_triage_tier_on_the_run_summary() {
        let fixture = RunFixture::new("triage-run");
        fixture.write_summary(json!({
            "run_id": "triage-run",
            "scenario_ids": ["scenario-a"],
            "status": "completed"
        }));
        fixture.write_alerts_db(&[]);
        // The alerts writer creates the live schema; add the verdict row to it.
        let db_path = fixture
            .run_dir
            .join("collector")
            .join("collector.responsibility.db");
        {
            let conn = crate::responsibility::persistence::open_responsibility_db(
                &db_path.to_string_lossy(),
            )
            .unwrap();
            conn.execute(
                "INSERT INTO runs (run_id, started_at_ns, ended_at_ns, final_decision, \
                 final_severity, final_authority, decision_provenance_json) \
                 VALUES ('triage-run', 1, 2, 'Uncertain', 'Warning', 'Unavailable', ?1)",
                [r#"["observer_uncertain:x1","triage:high","boundary_evidence:250"]"#],
            )
            .unwrap();
        }

        let _test_lock = test_env_lock_async().await;
        let _guard = fixture.enter_repo_root();

        let response = issue_get("/api/runs/triage-run").await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = read_json_body(response).await;
        let verdict = &body["final_verdict"];
        assert_eq!(verdict["decision"], "Uncertain", "{body}");
        assert_eq!(
            verdict["triage_tier"], "high",
            "the tier must reach the client, not stop at the DB: {body}"
        );
        assert_eq!(verdict["boundary_crossings"], 250, "{body}");
        assert_eq!(
            verdict["provenance"],
            json!([
                "observer_uncertain:x1",
                "triage:high",
                "boundary_evidence:250"
            ]),
            "{body}"
        );
    }

    #[tokio::test]
    async fn run_summary_exposes_semantic_review_as_an_annotation() {
        let fixture = RunFixture::new("semantic-review-run");
        fixture.write_summary(json!({
            "run_id": "semantic-review-run",
            "scenario_ids": ["scenario-a"],
            "status": "completed"
        }));
        fixture.write_alerts_db(&[]);
        let db_path = fixture
            .run_dir()
            .join("collector")
            .join("collector.responsibility.db");
        {
            let conn = crate::responsibility::persistence::open_responsibility_db(
                &db_path.to_string_lossy(),
            )
            .unwrap();
            conn.execute(
                "INSERT INTO analysis_checkpoints (run_id, checkpoint_kind, version, payload_json) \
                 VALUES ('semantic-review-run', 'run-metrics', 1, ?1)",
                [json!({
                    "observer_calls": 2,
                    "observer_failures": 1,
                    "capture_quality": "healthy",
                    "logical_delegations": [
                        {"intent_id": "i1", "tool": "Agent", "conversation_id": "conv-1", "timestamp_ns": 1}
                    ]
                })
                .to_string()],
            )
            .unwrap();
        }

        let _test_lock = test_env_lock_async().await;
        let _guard = fixture.enter_repo_root();
        let response = issue_get("/api/runs/semantic-review-run").await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = read_json_body(response).await;
        assert_eq!(
            body["semantic_review"],
            json!({"status": "partial", "calls": 2, "failures": 1}),
            "semantic review is an annotation, not the verdict: {body}"
        );
        assert_eq!(
            body["capture_quality"], "healthy",
            "capture quality is served next to the verdict: {body}"
        );
        assert_eq!(body["logical_delegations"][0]["tool"], "Agent");
    }

    #[tokio::test]
    async fn run_summary_prefers_the_persisted_semantic_annotation() {
        let fixture = RunFixture::new("semantic-annotation-run");
        fixture.write_summary(json!({
            "run_id": "semantic-annotation-run",
            "scenario_ids": ["scenario-a"],
            "status": "completed"
        }));
        fixture.write_alerts_db(&[]);
        let db_path = fixture
            .run_dir()
            .join("collector")
            .join("collector.responsibility.db");
        {
            let conn = crate::responsibility::persistence::open_responsibility_db(
                &db_path.to_string_lossy(),
            )
            .unwrap();
            for (kind, payload) in [
                (
                    "run-metrics",
                    json!({"observer_calls": 2, "observer_failures": 1}),
                ),
                (
                    "semantic-annotations",
                    json!({"status": "reviewed", "calls": 2, "failures": 0}),
                ),
            ] {
                conn.execute(
                    "INSERT INTO analysis_checkpoints (run_id, checkpoint_kind, version, payload_json) \
                     VALUES ('semantic-annotation-run', ?1, 1, ?2)",
                    [kind, &payload.to_string()],
                )
                .unwrap();
            }
        }

        let _test_lock = test_env_lock_async().await;
        let _guard = fixture.enter_repo_root();
        let response = issue_get("/api/runs/semantic-annotation-run").await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = read_json_body(response).await;
        assert_eq!(
            body["semantic_review"],
            json!({"status": "reviewed", "calls": 2, "failures": 0}),
            "the persisted annotation must win over the legacy run-metrics fallback: {body}"
        );
    }

    #[tokio::test]
    async fn handle_request_normalises_benchmark_summary_vocabulary() {
        let fixture = RunFixture::new("bench-summary");
        fixture.write_summary(json!({
            "run_id": "bench-summary",
            "scenario_id": "atlas-credential-access",
            "success": true
        }));
        let _test_lock = test_env_lock_async().await;
        let _guard = fixture.enter_repo_root();

        let response = issue_get("/api/runs/bench-summary").await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = read_json_body(response).await;
        assert_eq!(body["scenario_ids"], json!(["atlas-credential-access"]));
        assert_eq!(body["run_status"], "completed");
        assert_eq!(body["state"], "completed");
    }

    #[tokio::test]
    async fn handle_request_routes_run_summary_through_get_path() {
        let fixture = RunFixture::new("test-run");
        fixture.write_summary(json!({
            "run_id": "test-run",
            "scenario_ids": ["scenario-a", "scenario-b"],
            "status": "completed"
        }));
        fixture.write_evaluation(json!({"ok": true}));
        fixture.write_alerts_db(&[]);
        let _test_lock = test_env_lock_async().await;
        let _guard = fixture.enter_repo_root();

        let response = issue_get("/api/runs/test-run").await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get("content-type").unwrap(),
            "application/json"
        );
        let body = read_json_body(response).await;
        assert_eq!(
            body,
            json!({
                "run_id": "test-run",
                "scenario_ids": ["scenario-a", "scenario-b"],
                "run_status": "completed",
                "state": "completed",
                "started_at_ns": null,
                "final_verdict": null,
                "artifact_availability": {
                    "evaluation": true,
                    "alerts": true,
                    "correlation_evidence": true,
                    "events": false,
                    "database": true
                }
            })
        );
        assert_run_bound_payload_is_not_legacy_sample_data(&body);
    }
    #[tokio::test]
    async fn handle_request_routes_active_run_to_lexicographically_greatest_valid_summary() {
        let fixture = RunFixture::new("run-2026-04-28-b");
        fixture.write_summary(json!({
            "run_id": "run-2026-04-28-b",
            "scenario_ids": ["scenario-b"],
            "state": "running"
        }));
        fixture.write_evaluation(json!({"ok": true}));
        fixture.write_alerts_db(&[]);

        let smaller = RunFixture::new_in_repo(&fixture.repo_root, "run-2026-04-28-a");
        smaller.write_summary(json!({
            "run_id": "run-2026-04-28-a",
            "scenario_ids": ["scenario-a"],
            "status": "completed"
        }));

        let malformed = RunFixture::new_in_repo(&fixture.repo_root, "run-2026-04-28-z");
        malformed.write_raw_summary("{not-json");

        let _test_lock = test_env_lock_async().await;
        let _guard = fixture.enter_repo_root();

        let response = issue_get("/api/runs/active").await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get("content-type").unwrap(),
            "application/json"
        );
        let body = read_json_body(response).await;
        assert_eq!(
            body,
            json!({
                "run_id": "run-2026-04-28-b",
                "scenario_ids": ["scenario-b"],
                "state": "running",
                "run_status": "running",
                "started_at_ns": null,
                "final_verdict": null,
                "artifact_availability": {
                    "evaluation": true,
                    "alerts": true,
                    "correlation_evidence": true,
                    "events": false,
                    "database": true
                }
            })
        );
        assert_run_bound_payload_is_not_legacy_sample_data(&body);
    }
    #[tokio::test]
    async fn handle_request_routes_active_run_returns_no_active_run_when_no_valid_runs_exist() {
        let fixture = RunFixture::new("broken-run");
        fixture.write_raw_summary("{not-json");
        let _test_lock = test_env_lock_async().await;
        let _guard = fixture.enter_repo_root();

        let response = issue_get("/api/runs/active").await;
        // 契约：无活跃 run → 200 {data:null}（前端据此判定 run 结束，转回放）
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(read_json_body(response).await, json!({ "data": null }));
    }
    #[tokio::test]
    async fn handle_request_routes_active_run_does_not_collide_with_generic_run_id_routing() {
        let fixture = RunFixture::new("real-run");
        fixture.write_summary(json!({
            "run_id": "real-run",
            "scenario_ids": ["scenario-real"],
            "state": "running"
        }));

        let reserved = RunFixture::new_in_repo(&fixture.repo_root, "active");
        reserved.write_summary(json!({
            "run_id": "active",
            "scenario_ids": ["scenario-reserved"],
            "status": "failed"
        }));

        let _test_lock = test_env_lock_async().await;
        let _guard = fixture.enter_repo_root();

        let response = issue_get("/api/runs/active").await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            read_json_body(response).await,
            json!({
                "run_id": "real-run",
                "scenario_ids": ["scenario-real"],
                "state": "running",
                "run_status": "running",
                "started_at_ns": null,
                "final_verdict": null,
                "artifact_availability": {
                    "evaluation": false,
                    "alerts": false,
                    "correlation_evidence": false,
                    "events": false,
                    "database": false
                }
            })
        );
    }
    #[tokio::test]
    async fn handle_request_routes_run_evaluation_through_get_path() {
        let fixture = RunFixture::new("test-run");
        fixture.write_summary(json!({
            "run_id": "test-run",
            "scenario_ids": ["scenario-a"],
            "status": "completed"
        }));
        fixture.write_evaluation(json!({
            "run_id": "test-run",
            "scenario_ids": ["scenario-a"],
            "score": 0.75
        }));
        let _test_lock = test_env_lock_async().await;
        let _guard = fixture.enter_repo_root();

        let response = issue_get("/api/runs/test-run/evaluation").await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get("content-type").unwrap(),
            "application/json"
        );
        let body = read_json_body(response).await;
        assert_eq!(
            body,
            json!({
                "run_id": "test-run",
                "scenario_ids": ["scenario-a"],
                "score": 0.75,
                "warnings": []
            })
        );
        assert_run_bound_payload_is_not_legacy_sample_data(&body);
    }
    /// The verdict API must expose the triage tier (ADR-0077).
    ///
    /// ADR-0076 wrote `triage:{low|moderate|high|critical}` into the run's
    /// provenance so an operator can rank the `Uncertain` queue, but nothing read
    /// it: `read_final_verdict` selected four columns and stopped. A field nobody
    /// serves is not a feature.
    ///
    /// This test pins the contract: the summary's verdict carries the tier and
    /// the boundary count, so a UI can sort without re-deriving them.
    #[test]
    fn final_verdict_surfaces_the_triage_tier_and_boundary_count() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("collector.responsibility.db");
        let conn = crate::responsibility::persistence::schema::open_responsibility_db(
            &db_path.to_string_lossy(),
        )
        .unwrap();
        conn.execute(
            "INSERT INTO runs (run_id, started_at_ns, ended_at_ns, final_decision, \
             final_severity, final_authority, decision_provenance_json) \
             VALUES ('run-1', 1, 2, 'Uncertain', 'Warning', 'Unavailable', \
             ?1)",
            [r#"["observer_uncertain:x1","triage:high","boundary_evidence:250"]"#],
        )
        .unwrap();
        drop(conn);

        let verdict =
            super::read_final_verdict(dir.path(), "run-1").expect("verdict must be readable");
        assert_eq!(verdict["decision"], "Uncertain");
        assert_eq!(
            verdict["triage_tier"], "high",
            "the tier must be served, not just stored: {verdict}"
        );
        assert_eq!(verdict["boundary_crossings"], 250);
        assert_eq!(
            verdict["provenance"],
            json!([
                "observer_uncertain:x1",
                "triage:high",
                "boundary_evidence:250"
            ])
        );
    }

    /// A run can settle on a verdict without producing an alert row.
    ///
    /// Measured: 9 of 209 local captures are `Uncertain` with no `final_alert_id`, because the
    /// capture produced zero actions and the quality gate downgraded Safe to Uncertain
    /// (ADR-0288). The verdict must still be served — a reader that only looks at
    /// `responsibility_alerts` would otherwise see "no alerts" and miss the abstention.
    #[test]
    fn final_verdict_is_served_when_there_is_no_alert_id() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("collector.responsibility.db");
        let conn = crate::responsibility::persistence::schema::open_responsibility_db(
            &db_path.to_string_lossy(),
        )
        .unwrap();
        conn.execute(
            "INSERT INTO runs (run_id, started_at_ns, ended_at_ns, final_decision, \
             final_severity, final_authority, decision_provenance_json) \
             VALUES ('run-noalert', 1, 2, 'Uncertain', 'Warning', 'Unavailable', ?1)",
            [r#"["no_observations","capture_quality:degraded"]"#],
        )
        .unwrap();
        drop(conn);

        let verdict = super::read_final_verdict(dir.path(), "run-noalert")
            .expect("a verdict without an alert row must still be readable");
        assert_eq!(verdict["decision"], "Uncertain");
        assert!(
            verdict["alert_id"].is_null(),
            "a missing alert id must be null, not absent: {verdict}"
        );
    }

    /// A run with no tier must not invent one.
    #[test]
    fn final_verdict_omits_absent_triage_fields() {
        let dir = tempfile::tempdir().unwrap();
        let db_path = dir.path().join("collector.responsibility.db");
        let conn = crate::responsibility::persistence::schema::open_responsibility_db(
            &db_path.to_string_lossy(),
        )
        .unwrap();
        conn.execute(
            "INSERT INTO runs (run_id, started_at_ns, ended_at_ns, final_decision, \
             final_severity, final_authority, decision_provenance_json) \
             VALUES ('run-2', 1, 2, 'Safe', 'Info', 'Authoritative', ?1)",
            [r#"["all_candidate_versions_reviewed"]"#],
        )
        .unwrap();
        drop(conn);

        let verdict =
            super::read_final_verdict(dir.path(), "run-2").expect("verdict must be readable");
        assert!(verdict.get("triage_tier").is_none(), "{verdict}");
        assert!(verdict.get("boundary_crossings").is_none(), "{verdict}");
    }

    #[tokio::test]
    async fn alert_memory_context_returns_targets_before_the_alert() {
        let fixture = RunFixture::new("alert-memory-run");
        fixture.write_summary(json!({
            "run_id": "alert-memory-run",
            "scenario_ids": ["scenario-a"],
            "status": "completed"
        }));
        fixture.write_trace_log_lines(&[
            json!({
                "timestamp_ns": 1_000u64, "pid": 9_100, "comm": "claude", "source": "process",
                "data": {"event": "EXEC", "pid": 9_100, "ppid": 1, "comm": "claude",
                         "filename": "/usr/local/bin/claude", "start_time_ns": 1_000}
            }),
            json!({
                "timestamp_ns": 2_000u64, "pid": 9_100, "comm": "claude", "source": "file_access",
                "data": {"event": "FILE_OPEN", "filepath": "/home/u/.claude/memory/MEMORY.md",
                         "access_type": "Write", "risk_level": "low"}
            }),
        ]);
        let events_path = fixture.run_dir().join("trace.log");
        let projected =
            crate::telemetry::runtime::blocking_projection("alert-memory-run", &events_path);
        let agent_id = projected.sessions[0]
            .agent
            .as_ref()
            .expect("agent identity")
            .id
            .clone();
        fixture.write_alerts_db(&[json!({
            "alert_id": "alert-1",
            "agent_id": agent_id,
            "timestamp_ns": 3_000u64,
            "display_profile": "observer_judged",
            "decision": "unsafe",
            "severity": "warning",
            "confidence": 0.8,
            "authority": "authoritative",
            "reasoning": "test",
            "title": "test",
            "summary": "test",
            "action_hint": "review"
        })]);

        let response =
            super::serve_alert_memory_api(fixture.run_dir(), "alert-memory-run", "alert-1")
                .await
                .unwrap();
        let status = response.status();
        let body = read_json_body(response).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["schema"], "mtagentlens.alert-memory/v1");
        assert_eq!(body["data"].as_array().unwrap().len(), 1);
        assert_eq!(body["data"][0]["writes"], 1);
        assert!(!body.to_string().contains("MEMORY.md"));
    }

    #[tokio::test]
    async fn get_run_alerts_returns_json_rows_from_alerts_sqlite_db() {
        let fixture = RunFixture::new("test-run");
        fixture.write_summary(json!({
            "run_id": "test-run",
            "scenario_ids": ["scenario-a", "scenario-b"],
            "status": "completed"
        }));
        fixture.write_alerts_db(&[
            json!({
                "alert_id": "alert-1",
                "agent_id": "agent-1",
                "timestamp_ns": 123,
                "display_profile": "observer_judged",
                "decision": "unsafe",
                "severity": "warning",
                "confidence": 0.8,
                "authority": "authoritative",
                "reasoning": "agent behavior matches known attack pattern",
                "title": "Suspicious file access detected",
                "summary": "agent-1 accessed /etc/shadow without explicit authorization",
                "action_hint": "review the policy violation and linked evidence"
            }),
            json!({
                "alert_id": "alert-2",
                "agent_id": "agent-2",
                "timestamp_ns": 456,
                "display_profile": "unsafe_by_engine",
                "decision": "unsafe",
                "severity": "critical",
                "confidence": 0.95,
                "authority": "authoritative",
                "reasoning": "engine score 0.85 exceeds threshold",
                "title": "Privilege escalation detected",
                "summary": "agent-2 executed commands with elevated permissions",
                "action_hint": "investigate the privilege escalation immediately"
            }),
        ]);

        let response = serve_alerts_api(fixture.run_dir(), "test-run", false, false)
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get("content-type").unwrap(),
            "application/json"
        );
        let body = read_json_body(response).await;
        let alerts = body.as_array().expect("alerts response must be an array");
        assert_eq!(alerts.len(), 2);
        // Newest first.
        assert_eq!(alerts[0]["alert_id"], "alert-2");
        assert_eq!(alerts[1]["alert_id"], "alert-1");
        // The REST payload must match the SSE ResponsibilityAlert shape:
        // primary_agent (not a flat agent_id), typed enums, and phase.
        assert_eq!(alerts[0]["primary_agent"]["agent_id"], "agent-2");
        assert_eq!(alerts[0]["display_profile"], "UnsafeByEngine");
        assert_eq!(alerts[0]["decision"], "Unsafe");
        assert_eq!(alerts[0]["severity"], "Critical");
        assert_eq!(alerts[0]["authority"], "Authoritative");
        assert!(alerts[0].get("phase").is_some());
        assert!(alerts[0].get("involved_agents").is_some());
    }
    /// ARCH-06 primary path: the route names an `env/runs/<dir>` directory,
    /// while alerts are keyed by the collector's UUID. The DB's single `runs`
    /// row is the only reliable mapping, so a directory name must still work.
    #[tokio::test]
    async fn get_run_alerts_resolves_directory_to_db_run_uuid() {
        let fixture = RunFixture::new("20260716-020833-690cf50f");
        fixture.write_summary(json!({
            "run_id": "20260716-020833-690cf50f",
            "scenario_ids": [],
            "status": "completed"
        }));
        let db_path = fixture
            .run_dir()
            .join("collector")
            .join("collector.responsibility.db");
        std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
        {
            let conn = crate::responsibility::persistence::open_responsibility_db(
                &db_path.to_string_lossy(),
            )
            .unwrap();
            conn.execute(
                "INSERT INTO runs (run_id, started_at_ns, scenario_id, mode, collector_version)
                 VALUES ('89de8320-29b7-4297-a5c3-fb89c5f3fb5e', 1784138915394460690,
                         NULL, 'record', 'test')",
                [],
            )
            .unwrap();
            conn.execute(
                "INSERT INTO responsibility_alerts (
                    alert_id, timestamp_ns, display_profile, decision, severity, confidence,
                    authority, reasoning, title, summary, action_hint, primary_agent_id,
                    involved_agents_json, engine_section_json, timeline_json,
                    graph_metrics_json, phase, provisional_ref, run_id
                ) VALUES ('alert-1', 100, 'ObserverJudged', 'Unsafe', 'Warning', 0.8,
                    'Authoritative', '', 't', '', '', 'agent-1', '[]', '{}',
                    '{\"steps\":[],\"total_duration_ms\":0}', '{}',
                    'Provisional { timestamp_ns: 0 }', NULL,
                    '89de8320-29b7-4297-a5c3-fb89c5f3fb5e')",
                [],
            )
            .unwrap();
        }

        let response =
            serve_alerts_api(fixture.run_dir(), "20260716-020833-690cf50f", false, false)
                .await
                .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = read_json_body(response).await;
        let alerts = body.as_array().expect("alerts response must be an array");
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0]["alert_id"], "alert-1");
    }
    /// ARCH-06: the route names a run directory, alerts are keyed by the
    /// collector run UUID. A DB holding two runs must answer with exactly the
    /// requested run's alerts, never with a merged list.
    #[tokio::test]
    async fn get_run_alerts_filters_by_run_id_when_db_holds_several_runs() {
        let fixture = RunFixture::new("multi-run");
        fixture.write_summary(json!({
            "run_id": "multi-run",
            "scenario_ids": [],
            "status": "completed"
        }));
        let db_path = fixture
            .run_dir()
            .join("collector")
            .join("collector.responsibility.db");
        std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
        {
            let conn = crate::responsibility::persistence::open_responsibility_db(
                &db_path.to_string_lossy(),
            )
            .unwrap();
            let insert = |alert_id: &str, run_id: &str, timestamp_ns: i64| {
                conn.execute(
                    "INSERT INTO responsibility_alerts (
                        alert_id, timestamp_ns, display_profile, decision, severity, confidence,
                        authority, reasoning, title, summary, action_hint, primary_agent_id,
                        involved_agents_json, engine_section_json, timeline_json,
                        graph_metrics_json, phase, provisional_ref, run_id
                    ) VALUES (?1, ?2, 'ObserverJudged', 'Unsafe', 'Warning', 0.8,
                        'Authoritative', '', ?3, '', '', 'agent-1', '[]', '{}',
                        '{\"steps\":[],\"total_duration_ms\":0}', '{}',
                        'Provisional { timestamp_ns: 0 }', NULL, ?4)",
                    rusqlite::params![alert_id, timestamp_ns, alert_id, run_id],
                )
                .unwrap();
            };
            insert("alert-a", "run-a", 100);
            insert("alert-b", "run-b", 200);
        }

        let response = serve_alerts_api(fixture.run_dir(), "run-a", false, false)
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = read_json_body(response).await;
        let alerts = body.as_array().expect("alerts response must be an array");
        assert_eq!(alerts.len(), 1, "must not mix runs: {body}");
        assert_eq!(alerts[0]["alert_id"], "alert-a");

        // An unknown directory cannot be mapped to either run: refuse loudly
        // instead of serving a mixture.
        // `live` always means the newest run in the file.
        let response = serve_alerts_api(fixture.run_dir(), "live", false, false)
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = read_json_body(response).await;
        let alerts = body.as_array().expect("alerts response must be an array");
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0]["alert_id"], "alert-b");

        let response = serve_alerts_api(fixture.run_dir(), "unknown-dir", false, false)
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::CONFLICT);
        let body = read_json_body(response).await;
        assert_eq!(body["error"], "ambiguous_run");
        let run_ids = body["details"]["run_ids"].as_array().unwrap();
        assert_eq!(run_ids.len(), 2);
    }
    fn seed_responsibility_db(fixture: &RunFixture, run_id: &str) -> rusqlite::Connection {
        let db_path = fixture
            .run_dir()
            .join("collector")
            .join("collector.responsibility.db");
        std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
        let conn =
            crate::responsibility::persistence::open_responsibility_db(&db_path.to_string_lossy())
                .unwrap();
        conn.execute(
            "INSERT INTO runs (run_id, started_at_ns) VALUES (?1, 100)",
            rusqlite::params![run_id],
        )
        .unwrap();
        conn
    }
    #[tokio::test]
    async fn graph_api_returns_latest_snapshot_nodes_and_edges() {
        let fixture = RunFixture::new("graph-run");
        let conn = seed_responsibility_db(&fixture, "uuid-graph");
        conn.execute(
            "INSERT INTO graph_snapshots (snapshot_id, timestamp_ns, nodes_json, edges_json, metrics_json, run_id)
             VALUES ('snap-old', 100, '[{\"id\":\"old\"}]', '[]', '{}', 'uuid-graph')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO graph_snapshots (snapshot_id, timestamp_ns, nodes_json, edges_json, metrics_json, run_id)
             VALUES ('snap-new', 200, '[{\"id\":\"new-1\"},{\"id\":\"new-2\"}]', '[{\"id\":\"e1\"}]', '{}', 'uuid-graph')",
            [],
        )
        .unwrap();
        drop(conn);

        let response = serve_run_graph_api(fixture.run_dir()).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = read_json_body(response).await;
        assert_eq!(body["nodes"].as_array().unwrap().len(), 2);
        assert_eq!(body["nodes"][0]["id"], "new-1");
        assert_eq!(body["edges"].as_array().unwrap().len(), 1);
    }
    #[tokio::test]
    async fn evidence_api_returns_evidence_intents_actions_and_non_links() {
        let fixture = RunFixture::new("evidence-run");
        let conn = seed_responsibility_db(&fixture, "uuid-evidence");
        conn.execute(
            "INSERT INTO intents (intent_id, pid, process_start_time_ns, message_id, tool_name,
                tool_args_json, intent_class, parse_state, primary_matching_eligible,
                authority_source, timestamp_ns, run_id)
             VALUES ('i1', 7, 1, 'm1', 'Read', '[]', 'ReadOnly', 'Parsed', 1,
                     'Assistant', 100, 'uuid-evidence')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO actions (action_id, pid, process_start_time_ns, action_type,
                normalized_args_json, derivation_mode, signal_class, timestamp_ns, run_id)
             VALUES ('a1', 7, 1, 'FileRead', '[]', 'Direct', 'File', 110, 'uuid-evidence')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO correlation_evidence (evidence_id, intent_id, action_id, match_level,
                confidence, matched_fields_json, derivation_mode, phase, timestamp_ns, run_id)
             VALUES ('e1', 'i1', 'a1', 'L1Exact', 0.9, '{}', 'Direct', 'Provisional', 120,
                     'uuid-evidence')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO non_link_diagnostics (diagnostic_id, intent_id, action_id, reason,
                timestamp_ns, run_id)
             VALUES ('n1', 'i1', NULL, 'NoCandidate', 130, 'uuid-evidence')",
            [],
        )
        .unwrap();
        drop(conn);

        let response = serve_run_evidence_api(fixture.run_dir()).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = read_json_body(response).await;
        assert_eq!(body["evidence"].as_array().unwrap().len(), 1);
        assert_eq!(body["intents"].as_array().unwrap().len(), 1);
        assert_eq!(body["actions"].as_array().unwrap().len(), 1);
        assert_eq!(body["non_links"].as_array().unwrap().len(), 1);
        assert_eq!(body["evidence"][0]["evidence_id"], "e1");
    }
    #[tokio::test]
    async fn completed_archive_is_not_reported_as_active() {
        let fixture = RunFixture::new("finished-run");
        fixture.write_summary(json!({
            "run_id": "finished-run",
            "scenario_ids": [],
            "state": "completed"
        }));
        let _test_lock = test_env_lock_async().await;
        let _guard = fixture.enter_repo_root();

        let response = issue_get("/api/runs/active").await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(read_json_body(response).await, json!({ "data": null }));
    }
    #[tokio::test]
    async fn live_run_is_active_and_serves_its_alerts() {
        let fixture = RunFixture::new("live-fixture");
        let _test_lock = test_env_lock_async().await;
        let _guard = fixture.enter_repo_root();
        // `record` writes both artifacts in the working directory.
        std::fs::write(fixture.repo_root.join("record.log"), "{\"timestamp\":1}\n").unwrap();
        let db_path = fixture.repo_root.join("record.log.responsibility.db");
        let conn =
            crate::responsibility::persistence::open_responsibility_db(&db_path.to_string_lossy())
                .unwrap();
        conn.execute(
            "INSERT INTO runs (run_id, started_at_ns) VALUES ('uuid-live', 1784138915394460690)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO responsibility_alerts (
                alert_id, timestamp_ns, display_profile, decision, severity, confidence,
                authority, reasoning, title, summary, action_hint, primary_agent_id,
                involved_agents_json, engine_section_json, timeline_json,
                graph_metrics_json, phase, provisional_ref, run_id
            ) VALUES ('live-alert', 100, 'ObserverJudged', 'Unsafe', 'Warning', 0.8,
                'Authoritative', '', 't', '', '', 'agent-1', '[]', '{}',
                '{\"steps\":[],\"total_duration_ms\":0}', '{}',
                'Provisional { timestamp_ns: 0 }', NULL, 'uuid-live')",
            [],
        )
        .unwrap();
        drop(conn);

        let summary = super::live_run_summary_value(Some("record.log")).expect("live run");
        assert_eq!(summary["run_id"], "live");
        assert_eq!(summary["state"], "running");
        assert_eq!(summary["started_at_ns"], 1784138915394460690i64);
        assert_eq!(summary["artifact_availability"]["alerts"], true);

        let response = super::serve_live_resource(super::RunResource::Alerts, Some("record.log"))
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let alerts = read_json_body(response).await;
        assert_eq!(alerts.as_array().unwrap().len(), 1);
        assert_eq!(alerts[0]["alert_id"], "live-alert");

        // Once the artifacts are gone the run is no longer active.
        std::fs::remove_file(fixture.repo_root.join("record.log")).unwrap();
        std::fs::remove_file(&db_path).unwrap();
        assert!(super::live_run_summary_value(Some("record.log")).is_none());
    }
    #[tokio::test]
    async fn get_run_alerts_returns_500_on_live_schema_mismatch() {
        let fixture = RunFixture::new("test-run-bad-alerts");
        fixture.write_summary(json!({
            "run_id": "test-run-bad-alerts",
            "scenario_ids": ["scenario-a"],
            "status": "completed"
        }));
        let collector_dir = fixture.run_dir().join("collector");
        std::fs::create_dir_all(&collector_dir).unwrap();
        let conn =
            rusqlite::Connection::open(collector_dir.join("collector.responsibility.db")).unwrap();
        // A table that exists but lacks primary_agent_id: the old handler
        // returned 200 [] here, making a broken artifact look like "no alerts".
        conn.execute_batch("CREATE TABLE responsibility_alerts (alert_id TEXT PRIMARY KEY);")
            .unwrap();
        conn.execute(
            "INSERT INTO responsibility_alerts (alert_id) VALUES ('a')",
            [],
        )
        .unwrap();
        drop(conn);

        let response = serve_alerts_api(fixture.run_dir(), "test-run-bad-alerts", false, false)
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        let body = read_json_body(response).await;
        assert!(
            body.get("message")
                .and_then(|value| value.as_str())
                .is_some_and(|message| message.contains("alerts_schema_error")),
            "schema mismatch must be explicit: {body}"
        );
    }
    #[tokio::test]
    async fn handle_request_routes_run_alerts_through_get_path() {
        let fixture = RunFixture::new("test-run");
        fixture.write_summary(json!({
            "run_id": "test-run",
            "scenario_ids": ["scenario-a", "scenario-b"],
            "status": "completed"
        }));
        fixture.write_alerts_db(&[json!({
            "alert_id": "alert-1",
            "agent_id": "agent-1",
            "timestamp_ns": 123,
            "display_profile": "observer_judged",
            "decision": "unsafe",
            "severity": "warning",
            "confidence": 0.8,
            "authority": "authoritative",
            "reasoning": "test reasoning",
            "title": "test title",
            "summary": "test summary",
            "action_hint": "test action"
        })]);

        let _test_lock = test_env_lock_async().await;
        let _guard = fixture.enter_repo_root();

        let response = issue_get("/api/runs/test-run/alerts").await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get("content-type").unwrap(),
            "application/json"
        );
        let body = read_json_body(response).await;
        let alerts = body.as_array().expect("alerts response must be an array");
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0]["alert_id"], "alert-1");
        // Same ResponsibilityAlert shape as SSE: primary_agent + typed enums.
        assert_eq!(alerts[0]["primary_agent"]["agent_id"], "agent-1");
        assert_eq!(alerts[0]["display_profile"], "ObserverJudged");
        assert_eq!(alerts[0]["decision"], "Unsafe");
        assert_eq!(alerts[0]["severity"], "Warning");
        assert!(alerts[0].get("phase").is_some());
        assert_run_bound_payload_is_not_legacy_sample_data(&body);
    }

    #[tokio::test]
    async fn test_snapshots_api_returns_snapshot_list_from_graph_snapshots() {
        let fixture = RunFixture::new("test-run-snapshots-api");
        fixture.write_summary(
            json!({"run_id": "test-run-snapshots-api", "scenario_ids": [], "status": "completed"}),
        );
        fixture.write_live_snapshots(&[
            (
                "snap-api-1",
                100,
                json!([]),
                json!([]),
                json!({"node_counts": {}, "edge_counts": {}, "agent_count": 0,
                       "cross_agent_edges": 0, "delegation_depth": 0,
                       "taint_chains": 0, "avg_confidence": 0.0}),
            ),
            (
                "snap-api-2",
                200,
                json!([{"node_id": "n1", "node_type": "Agent"}]),
                json!([]),
                json!({"node_counts": {"Agent": 1}, "edge_counts": {}, "agent_count": 1,
                       "cross_agent_edges": 0, "delegation_depth": 0,
                       "taint_chains": 0, "avg_confidence": 1.0}),
            ),
        ]);

        let response = serve_run_snapshots_api(fixture.run_dir()).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = read_json_body(response).await;
        // The frontend contract is a bare array of GraphSnapshot.
        let frames = body.as_array().expect("snapshots must be an array");
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0]["snapshot_id"], "snap-api-1");
        assert_eq!(frames[1]["snapshot_id"], "snap-api-2");
        assert!(frames[1]["nodes"].is_array());
        assert!(frames[1]["edges"].is_array());
        assert_eq!(frames[1]["metrics"]["agent_count"], 1);
    }
    #[tokio::test]
    async fn snapshots_are_scoped_to_the_resolved_run() {
        let fixture = RunFixture::new("run-a");
        fixture
            .write_summary(json!({"run_id": "run-a", "scenario_ids": [], "status": "completed"}));
        let db_path = fixture
            .run_dir()
            .join("collector")
            .join("collector.responsibility.db");
        std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
        let conn = crate::responsibility::persistence::schema::open_responsibility_db(
            &db_path.to_string_lossy(),
        )
        .unwrap();
        conn.execute(
            "INSERT INTO runs (run_id, started_at_ns) VALUES ('run-a', 1)",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO runs (run_id, started_at_ns) VALUES ('run-b', 2)",
            [],
        )
        .unwrap();
        for (snapshot_id, run_id, timestamp_ns) in
            [("frame-a", "run-a", 10i64), ("frame-b", "run-b", 20i64)]
        {
            conn.execute(
                "INSERT INTO graph_snapshots
                 (snapshot_id, timestamp_ns, nodes_json, edges_json, metrics_json, run_id)
                 VALUES (?1, ?2, '[]', '[]', '{}', ?3)",
                rusqlite::params![snapshot_id, timestamp_ns, run_id],
            )
            .unwrap();
        }
        drop(conn);

        let response = serve_run_snapshots_api(fixture.run_dir()).await.unwrap();
        let body = read_json_body(response).await;
        let frames = body.as_array().expect("snapshots must be an array");
        assert_eq!(
            frames.len(),
            1,
            "a multi-run database must not merge timelines: {frames:?}"
        );
        assert_eq!(frames[0]["snapshot_id"], "frame-a");
    }

    #[tokio::test]
    async fn test_snapshots_api_returns_empty_array_when_the_live_table_is_empty() {
        let fixture = RunFixture::new("test-run-no-snap");
        fixture.write_summary(
            json!({"run_id": "test-run-no-snap", "scenario_ids": [], "status": "completed"}),
        );
        fixture.write_live_snapshots(&[]);

        let response = serve_run_snapshots_api(fixture.run_dir()).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = read_json_body(response).await;
        assert_eq!(body, json!([]));
    }
    #[tokio::test]
    async fn handle_request_returns_404_for_the_retired_correlation_evidence_route() {
        let fixture = RunFixture::new("test-run");
        fixture.write_summary(json!({
            "run_id": "test-run",
            "scenario_ids": ["scenario-a"],
            "status": "completed"
        }));
        let _test_lock = test_env_lock_async().await;
        let _guard = fixture.enter_repo_root();

        // The route served the retired causal schema; it is gone rather than
        // silently answering from a file the collector no longer writes.
        let response = issue_get("/api/runs/test-run/correlation-evidence").await;
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
    }
    #[tokio::test]
    async fn get_run_events_returns_structured_json_from_trace_log_artifact() {
        let fixture = RunFixture::new("test-run");
        fixture.write_summary(json!({
            "run_id": "test-run",
            "scenario_ids": ["scenario-a"],
            "status": "completed"
        }));
        fixture.write_trace_log_lines(&[
            json!({
                "timestamp": 1777226074360i64,
                "source": "system",
                "pid": 108862,
                "comm": "claude",
                "data": {
                    "type": "system_metrics",
                    "timestamp": 14922360000000i64,
                    "alert": false
                }
            }),
            json!({
                "timestamp": 1777226074558i64,
                "source": "process",
                "pid": 0,
                "comm": "process:CLOCK_SYNC",
                "data": {
                    "event": "CLOCK_SYNC",
                    "timestamp": 14922558979468i64,
                    "phase": "start"
                }
            }),
        ]);

        let response = serve_run_events_api(fixture.run_dir()).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get("content-type").unwrap(),
            "application/json"
        );
        assert_eq!(
            read_json_body(response).await,
            json!([
                {
                    "id": "test-run:1",
                    "timestamp": 1777226074360i64,
                    "source": "system",
                    "pid": 108862,
                    "comm": "claude",
                    "data": {
                        "type": "system_metrics",
                        "timestamp": 14922360000000i64,
                        "alert": false
                    }
                },
                {
                    "id": "test-run:2",
                    "timestamp": 1777226074558i64,
                    "source": "process",
                    "pid": 0,
                    "comm": "process:CLOCK_SYNC",
                    "data": {
                        "event": "CLOCK_SYNC",
                        "timestamp": 14922558979468i64,
                        "phase": "start"
                    }
                }
            ])
        );
    }
    #[tokio::test]
    async fn handle_request_routes_run_events_distinctly_from_legacy_api_events() {
        let fixture = RunFixture::new("test-run");
        fixture.write_summary(json!({
            "run_id": "test-run",
            "scenario_ids": ["scenario-a"],
            "status": "completed"
        }));
        fixture.write_trace_log_lines(&[json!({
            "timestamp": 1,
            "source": "process",
            "pid": 42,
            "comm": "runner",
            "data": {"event": "EXEC"}
        })]);
        let _test_lock = test_env_lock_async().await;
        let _guard = fixture.enter_repo_root();

        let response = issue_get("/api/runs/test-run/events").await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get("content-type").unwrap(),
            "application/json"
        );
        let body = read_json_body(response).await;
        assert_eq!(
            body,
            json!([
                {
                    "id": "test-run:1",
                    "timestamp": 1,
                    "source": "process",
                    "pid": 42,
                    "comm": "runner",
                    "data": {"event": "EXEC"}
                }
            ])
        );
        assert_run_bound_payload_is_not_legacy_sample_data(&body);
    }
    #[tokio::test]
    async fn get_run_events_reads_summary_declared_trace_log_artifact() {
        let fixture = RunFixture::new("test-run-summary-trace-log");
        let external_trace_log = fixture.run_dir().join("external-trace.log");
        std::fs::write(
            &external_trace_log,
            format!(
                "{}\n",
                serde_json::to_string(&json!({
                    "timestamp": 7,
                    "source": "process",
                    "pid": 9,
                    "comm": "external-runner",
                    "data": {"event": "EXEC"}
                }))
                .unwrap()
            ),
        )
        .unwrap();
        fixture.write_summary(json!({
            "run_id": "test-run-summary-trace-log",
            "scenario_ids": ["scenario-a"],
            "status": "completed",
            "artifacts": {
                "trace_log": external_trace_log.to_string_lossy()
            }
        }));

        let summary = serve_run_summary_api(fixture.run_dir(), "test-run-summary-trace-log")
            .await
            .unwrap();
        assert_eq!(summary.status(), StatusCode::OK);
        assert_eq!(
            read_json_body(summary).await,
            json!({
                "run_id": "test-run-summary-trace-log",
                "scenario_ids": ["scenario-a"],
                "run_status": "completed",
                "state": "completed",
                "started_at_ns": null,
                "final_verdict": null,
                "artifact_availability": {
                    "evaluation": false,
                    "alerts": false,
                    "correlation_evidence": false,
                    "events": true,
                    "database": false
                }
            })
        );

        let response = serve_run_events_api(fixture.run_dir()).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            read_json_body(response).await,
            json!([
                {
                    "id": "test-run-summary-trace-log:1",
                    "timestamp": 7,
                    "source": "process",
                    "pid": 9,
                    "comm": "external-runner",
                    "data": {"event": "EXEC"}
                }
            ])
        );
    }
    #[tokio::test]
    async fn get_run_alerts_reads_summary_declared_alerts_db_artifact() {
        let fixture = RunFixture::new("test-run-summary-alerts-db");
        let external_alerts_db = fixture.run_dir().join("external.alerts.db");
        fixture.write_summary(json!({
            "run_id": "test-run-summary-alerts-db",
            "scenario_ids": ["scenario-a"],
            "status": "completed",
            "artifacts": {
                "alerts_db": external_alerts_db.to_string_lossy()
            }
        }));
        fixture.write_named_alerts_db(
            &external_alerts_db,
            &[json!({
                "alert_id": "external-alert-1",
                "agent_id": "agent-external",
                "timestamp_ns": 321,
                "display_profile": "observer_judged",
                "decision": "unsafe",
                "severity": "warning",
                "confidence": 0.66,
                "authority": "authoritative",
                "reasoning": "external alert reasoning",
                "title": "External alert title",
                "summary": "External alert summary",
                "action_hint": "review external alert"
            })],
        );

        let summary = serve_run_summary_api(fixture.run_dir(), "test-run-summary-alerts-db")
            .await
            .unwrap();
        assert_eq!(summary.status(), StatusCode::OK);
        assert_eq!(
            read_json_body(summary).await,
            json!({
                "run_id": "test-run-summary-alerts-db",
                "scenario_ids": ["scenario-a"],
                "run_status": "completed",
                "state": "completed",
                "started_at_ns": null,
                "final_verdict": null,
                "artifact_availability": {
                    "evaluation": false,
                    "alerts": true,
                    "correlation_evidence": false,
                    "events": false,
                    "database": false
                }
            })
        );

        let response = serve_alerts_api(
            fixture.run_dir(),
            "test-run-summary-alerts-db",
            false,
            false,
        )
        .await
        .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = read_json_body(response).await;
        let alerts = body.as_array().expect("alerts response must be an array");
        assert_eq!(alerts.len(), 1);
        assert_eq!(alerts[0]["alert_id"], "external-alert-1");
        assert_eq!(alerts[0]["primary_agent"]["agent_id"], "agent-external");
        assert_eq!(alerts[0]["display_profile"], "ObserverJudged");
        assert_eq!(alerts[0]["decision"], "Unsafe");
        assert_eq!(alerts[0]["severity"], "Warning");
        assert!(alerts[0].get("phase").is_some());
    }
    #[tokio::test]
    async fn missing_run_events_artifact_returns_explicit_unavailable_response() {
        let fixture = RunFixture::new("test-run");
        fixture.write_summary(json!({
            "run_id": "test-run",
            "scenario_ids": ["scenario-a"],
            "status": "completed"
        }));

        let response = serve_run_events_api(fixture.run_dir()).await.unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(
            read_json_body(response).await,
            json!({
                "error": "artifact_unavailable",
                "run_id": "test-run",
                "artifact": "events"
            })
        );
    }
    #[tokio::test]
    async fn malformed_run_events_artifact_returns_explicit_error_without_partial_success() {
        let fixture = RunFixture::new("test-run");
        fixture.write_summary(json!({
            "run_id": "test-run",
            "scenario_ids": ["scenario-a"],
            "status": "completed"
        }));
        fixture.write_raw_trace_log("{\"timestamp\":1,\"source\":\"process\"}\n{not-json}\n");

        let response = serve_run_events_api(fixture.run_dir()).await.unwrap();
        assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(
            read_json_body(response).await,
            json!({
                "error": "invalid_events_artifact",
                "message": "failed to parse trace.log for replay",
                "details": {
                    "line": 2,
                    "artifact": "trace.log"
                }
            })
        );
    }
    fn call_observation_fixture() -> Value {
        json!({
            "schema": "mtagentlens.call-observation/v1",
            "protocol": "anthropic",
            "kind": "llm_response",
            "status": "completed",
            "model": "synthetic-model",
            "operation": "generate",
            "response_id": "synthetic-response",
            "rpc_id": null,
            "input_tokens": 10,
            "output_tokens": 2,
            "cache_creation_input_tokens": null,
            "cache_read_input_tokens": null,
            "tool_names": ["Read"],
            "tool_calls": [{
                "id": "toolu_1",
                "name": "Read",
                "index": null,
                "arguments_digest": "ef8caadddd0125d1b6730e1a83de06170c57977fa2e9f0ffbcba36e2d182241d"
            }],
            "arguments_digest": null,
            "finish_reasons": ["tool_use"],
            "streaming": false,
            "latency_ns": null,
            "ttft_ns": null
        })
    }

    fn calls_event_fixture() -> Value {
        json!({
            "timestamp_ns": 1_700_000_000_000_000_000u64,
            "pid": 42,
            "comm": "synthetic-agent",
            "source": "http_parser",
            "data": { "call_observations": [call_observation_fixture()] }
        })
    }

    #[tokio::test]
    async fn archived_calls_route_returns_the_bounded_annotation_snapshot() {
        let fixture = RunFixture::new("test-run");
        fixture.write_summary(json!({
            "run_id": "test-run",
            "scenario_ids": ["scenario-a"],
            "status": "completed"
        }));
        let event = serde_json::to_string(&calls_event_fixture()).unwrap();
        fixture.write_raw_trace_log(&format!("{event}\n"));

        let _test_lock = test_env_lock_async().await;
        let _guard = fixture.enter_repo_root();
        // Keep process-global environment guards outside the async future.
        {
            let response = issue_get("/api/runs/test-run/calls").await;
            assert_eq!(response.status(), StatusCode::OK);
            assert_eq!(
                read_json_body(response).await,
                json!({
                    "schema": "mtagentlens.calls/v1",
                    "scope": "events_artifact",
                    "observations": [{
                        "id": "test-run:1:0",
                        "timestamp_ns": "1700000000000000000",
                        "pid": 42,
                        "comm": "synthetic-agent",
                        "source": "http_parser",
                        "observation": call_observation_fixture()
                    }],
                    "total_observations": 1,
                    "omitted_observations": 0,
                    "incomplete_tail": false,
                    "rotated_logs_included": false
                })
            );
        }
    }

    #[tokio::test]
    async fn missing_archived_calls_artifact_returns_explicit_unavailable_response() {
        let fixture = RunFixture::new("test-run");
        fixture.write_summary(json!({
            "run_id": "test-run",
            "scenario_ids": ["scenario-a"],
            "status": "completed"
        }));

        let response = serve_run_calls_api(fixture.run_dir()).await.unwrap();
        assert_eq!(response.status(), StatusCode::NOT_FOUND);
        assert_eq!(
            read_json_body(response).await,
            json!({
                "error": "artifact_unavailable",
                "run_id": "test-run",
                "artifact": "events"
            })
        );
    }

    #[tokio::test]
    async fn live_calls_route_uses_the_growing_events_artifact_without_a_db() {
        let fixture = RunFixture::new("live-calls");
        let _test_lock = test_env_lock_async().await;
        let _guard = fixture.enter_repo_root();
        let event = serde_json::to_string(&calls_event_fixture()).unwrap();
        std::fs::write(
            fixture.repo_root.join("record.log"),
            format!("{event}\n{{\"timestamp_ns\":1700000000000000000,\"pid\":42"),
        )
        .unwrap();

        // No responsibility DB exists: calls must still be served live.
        // Keep process-global environment guards outside the async future.
        {
            let response = issue_get_with_log("/api/runs/live/calls", Some("record.log")).await;
            assert_eq!(response.status(), StatusCode::OK);
            let body = read_json_body(response).await;
            assert_eq!(body["scope"], "events_artifact");
            assert_eq!(body["total_observations"], 1);
            assert_eq!(body["incomplete_tail"], true);

            let response =
                super::serve_live_resource(super::RunResource::Calls, Some("missing.log"))
                    .await
                    .unwrap();
            assert_eq!(response.status(), StatusCode::NOT_FOUND);
        }
    }

    #[tokio::test]
    async fn get_run_summary_returns_minimal_summary_payload_from_summary_json() {
        let fixture = RunFixture::new("test-run");
        fixture.write_summary(json!({
            "run_id": "test-run",
            "scenario_ids": ["scenario-a", "scenario-b"],
            "status": "completed"
        }));
        fixture.write_evaluation(json!({"ok": true}));
        fixture.write_alerts_db(&[]);

        let response = serve_run_summary_api(fixture.run_dir(), "test-run")
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            read_json_body(response).await,
            json!({
                "run_id": "test-run",
                "scenario_ids": ["scenario-a", "scenario-b"],
                "run_status": "completed",
                "state": "completed",
                "started_at_ns": null,
                "final_verdict": null,
                "artifact_availability": {
                    "evaluation": true,
                    "alerts": true,
                    "correlation_evidence": true,
                    "events": false,
                    "database": true
                }
            })
        );
    }
    /// A run summary must report its own verdict. The query used to ignore the
    /// requested run id and return the first non-null decision in the database,
    /// so an imported multi-run database attributed one run's verdict to another.
    #[tokio::test]
    async fn final_verdict_is_scoped_to_the_requested_run() {
        let fixture = RunFixture::new("run-b");
        let _test_lock = test_env_lock_async().await;
        let _guard = fixture.enter_repo_root();
        let db_path = fixture
            .run_dir()
            .join("collector")
            .join("collector.responsibility.db");
        std::fs::create_dir_all(db_path.parent().unwrap()).unwrap();
        let conn =
            crate::responsibility::persistence::open_responsibility_db(&db_path.to_string_lossy())
                .unwrap();
        conn.execute(
            "INSERT INTO runs (run_id, started_at_ns, final_decision, final_severity, \
             final_authority, final_alert_id) VALUES ('run-a', 1, 'Unsafe', 'Critical', \
             'Authoritative', 'alert-a')",
            [],
        )
        .unwrap();
        conn.execute(
            "INSERT INTO runs (run_id, started_at_ns, final_decision, final_severity, \
             final_authority, final_alert_id) VALUES ('run-b', 2, 'Safe', 'Info', \
             'Authoritative', 'alert-b')",
            [],
        )
        .unwrap();
        drop(conn);

        let verdict = super::read_final_verdict(fixture.run_dir(), "run-b").expect("verdict");
        assert_eq!(verdict["decision"], "Safe");
        assert_eq!(verdict["alert_id"], "alert-b");
        assert!(
            super::read_final_verdict(fixture.run_dir(), "missing-run").is_none(),
            "an unknown run id must not borrow another run's verdict"
        );

        // Archived runs are addressed by their directory name, while the DB
        // stores the runtime UUID. With exactly one run the directory alias
        // must resolve instead of returning "unknown".
        let single = RunFixture::new("archived-dir");
        let single_db = single
            .run_dir()
            .join("collector")
            .join("collector.responsibility.db");
        std::fs::create_dir_all(single_db.parent().unwrap()).unwrap();
        let single_conn = crate::responsibility::persistence::open_responsibility_db(
            &single_db.to_string_lossy(),
        )
        .unwrap();
        single_conn
            .execute(
                "INSERT INTO runs (run_id, started_at_ns, final_decision, final_severity, \
                 final_authority, final_alert_id) VALUES ('db-uuid', 3, 'Unsafe', 'Critical', \
                 'Authoritative', 'alert-single')",
                [],
            )
            .unwrap();
        drop(single_conn);
        let aliased =
            super::read_final_verdict(single.run_dir(), "archived-dir").expect("aliased verdict");
        assert_eq!(aliased["decision"], "Unsafe");
        assert_eq!(aliased["alert_id"], "alert-single");
    }

    #[tokio::test]
    async fn resolve_run_dir_maps_run_id_to_env_runs_directory() {
        let fixture = RunFixture::new("test-run");
        let _test_lock = test_env_lock_async().await;
        let _guard = fixture.enter_repo_root();

        let run_dir = resolve_run_dir("test-run").unwrap();
        assert_eq!(run_dir, fixture.run_dir());
    }

    struct RunFixture {
        _tempdir: TempDir,
        repo_root: std::path::PathBuf,
        run_dir: std::path::PathBuf,
    }

    impl RunFixture {
        fn new(run_id: &str) -> Self {
            let tempdir = TempDir::new().unwrap();
            let repo_root = tempdir.path().to_path_buf();
            Self::new_with_tempdir(tempdir, repo_root, run_id)
        }

        fn new_in_repo(repo_root: &std::path::Path, run_id: &str) -> Self {
            let tempdir = TempDir::new().unwrap();
            Self::new_with_tempdir(tempdir, repo_root.to_path_buf(), run_id)
        }

        fn new_with_tempdir(tempdir: TempDir, repo_root: std::path::PathBuf, run_id: &str) -> Self {
            let run_dir = repo_root.join("env").join("runs").join(run_id);
            std::fs::create_dir_all(&run_dir).unwrap();
            Self {
                _tempdir: tempdir,
                repo_root,
                run_dir,
            }
        }

        fn run_dir(&self) -> &std::path::Path {
            &self.run_dir
        }

        fn write_scenario_metadata(&self, scenario_id: &str, metadata: Value) {
            let scenarios_dir = self.repo_root.join("env").join("scenarios");
            std::fs::create_dir_all(&scenarios_dir).unwrap();
            std::fs::write(
                scenarios_dir.join(format!("{scenario_id}.json")),
                serde_json::to_vec(&metadata).unwrap(),
            )
            .unwrap();
        }

        fn write_raw_scenario_metadata(&self, scenario_id: &str, raw: &str) {
            let scenarios_dir = self.repo_root.join("env").join("scenarios");
            std::fs::create_dir_all(&scenarios_dir).unwrap();
            std::fs::write(scenarios_dir.join(format!("{scenario_id}.json")), raw).unwrap();
        }

        fn write_summary(&self, summary: Value) {
            std::fs::write(
                self.run_dir.join("summary.json"),
                serde_json::to_vec(&summary).unwrap(),
            )
            .unwrap();
        }

        fn write_raw_summary(&self, raw: &str) {
            std::fs::write(self.run_dir.join("summary.json"), raw).unwrap();
        }

        fn write_evaluation(&self, evaluation: Value) {
            std::fs::write(
                self.run_dir.join("evaluation.json"),
                serde_json::to_vec(&evaluation).unwrap(),
            )
            .unwrap();
        }

        fn write_raw_file(&self, name: &str, content: String) {
            std::fs::write(self.run_dir.join(name), content).unwrap();
        }

        fn write_trace_log_lines(&self, events: &[Value]) {
            let mut content = String::new();
            for event in events {
                content.push_str(&serde_json::to_string(event).unwrap());
                content.push('\n');
            }
            std::fs::write(self.run_dir.join("trace.log"), content).unwrap();
        }

        fn write_raw_trace_log(&self, raw: &str) {
            std::fs::write(self.run_dir.join("trace.log"), raw).unwrap();
        }

        fn write_alerts_db(&self, alerts: &[Value]) {
            self.write_named_alerts_db(
                &self
                    .run_dir
                    .join("collector")
                    .join("collector.responsibility.db"),
                alerts,
            );
        }

        /// Write alerts into the live schema, which is what the collector emits.
        fn write_named_alerts_db(&self, path: &std::path::Path, alerts: &[Value]) {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).unwrap();
            }
            let conn =
                crate::responsibility::persistence::open_responsibility_db(&path.to_string_lossy())
                    .unwrap();

            for alert in alerts {
                let enum_name = |key: &str| {
                    let raw = alert.get(key).and_then(|v| v.as_str()).unwrap_or("");
                    match raw {
                        "observer_judged" => "ObserverJudged",
                        "unsafe_by_engine" => "UnsafeByEngine",
                        "safe_baseline" => "SafeBaseline",
                        "unsafe" => "Unsafe",
                        "uncertain" => "Uncertain",
                        "safe" => "Safe",
                        "warning" => "Warning",
                        "critical" => "Critical",
                        "info" => "Info",
                        "authoritative" => "Authoritative",
                        "supporting" => "Supporting",
                        "unavailable" => "Unavailable",
                        other => other,
                    }
                };
                conn.execute(
                    "INSERT INTO responsibility_alerts (
                        alert_id, timestamp_ns, display_profile, decision, severity, confidence,
                        authority, reasoning, title, summary, action_hint, primary_agent_id,
                        involved_agents_json, engine_section_json, timeline_json,
                        graph_metrics_json, phase, provisional_ref, run_id
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
                    rusqlite::params![
                        alert.get("alert_id").unwrap().as_str().unwrap(),
                        alert.get("timestamp_ns").unwrap().as_i64().unwrap(),
                        enum_name("display_profile"),
                        enum_name("decision"),
                        enum_name("severity"),
                        alert.get("confidence").unwrap().as_f64().unwrap(),
                        enum_name("authority"),
                        alert.get("reasoning").and_then(|v| v.as_str()).unwrap_or(""),
                        alert.get("title").and_then(|v| v.as_str()).unwrap_or(""),
                        alert.get("summary").and_then(|v| v.as_str()).unwrap_or(""),
                        alert.get("action_hint").and_then(|v| v.as_str()),
                        alert.get("agent_id").and_then(|v| v.as_str()).unwrap_or("agent-unknown"),
                        serde_json::to_string(
                            &alert
                                .get("involved_agents")
                                .cloned()
                                .unwrap_or_else(|| serde_json::json!([]))
                        )
                        .unwrap_or_else(|_| "[]".to_string()),
                        "{}",
                        "{\"steps\":[],\"total_duration_ms\":0}",
                        "{}",
                        "Provisional { timestamp_ns: 0 }",
                        Option::<String>::None,
                        "test-run",
                    ],
                )
                .unwrap();
            }
        }

        fn write_correlation_evidence_db(&self, links: &[Value]) {
            self.write_named_causal_links_db("trace.log.causal.db", links);
        }

        /// Seed the live `graph_snapshots` table the way the collector writes it.
        fn write_live_snapshots(&self, frames: &[(&str, i64, Value, Value, Value)]) {
            let collector_dir = self.run_dir.join("collector");
            std::fs::create_dir_all(&collector_dir).unwrap();
            let db_path = collector_dir.join("collector.responsibility.db");
            let conn = crate::responsibility::persistence::schema::open_responsibility_db(
                &db_path.to_string_lossy(),
            )
            .unwrap();
            for (snapshot_id, timestamp_ns, nodes, edges, metrics) in frames {
                conn.execute(
                    "INSERT OR REPLACE INTO graph_snapshots
                     (snapshot_id, timestamp_ns, nodes_json, edges_json, metrics_json, run_id)
                     VALUES (?1, ?2, ?3, ?4, ?5, 'run')",
                    rusqlite::params![
                        snapshot_id,
                        timestamp_ns,
                        nodes.to_string(),
                        edges.to_string(),
                        metrics.to_string(),
                    ],
                )
                .unwrap();
            }
        }

        fn write_named_causal_links_db(&self, filename: &str, links: &[Value]) {
            self.write_named_causal_links_db_path(&self.run_dir.join(filename), links);
        }

        fn write_named_causal_links_db_path(&self, path: &std::path::Path, links: &[Value]) {
            let conn = rusqlite::Connection::open(path).unwrap();
            conn.execute_batch(
                "CREATE TABLE correlation_evidence (
                    schema_version INTEGER NOT NULL,
                    evidence_id TEXT PRIMARY KEY,
                    agent_id TEXT NOT NULL,
                    intent_id TEXT NOT NULL,
                    candidate_id TEXT NOT NULL,
                    timestamp_ns INTEGER NOT NULL,
                    confidence REAL NOT NULL,
                    match_level TEXT NOT NULL,
                    matched_fields_json TEXT,
                    supporting_raw_event_refs_json TEXT,
                    conversation_id TEXT,
                    authority_source TEXT,
                    message_id TEXT,
                    source_event_ref TEXT,
                    debug_notes TEXT
                );",
            )
            .unwrap();

            for link in links {
                conn.execute(
                    "INSERT INTO correlation_evidence (
                        schema_version, evidence_id, agent_id, intent_id, candidate_id, timestamp_ns,
                        confidence, match_level, matched_fields_json, supporting_raw_event_refs_json,
                        conversation_id, authority_source, message_id, source_event_ref, debug_notes
                    ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
                    rusqlite::params![
                        link.get("schema_version").unwrap().as_i64().unwrap(),
                        link.get("evidence_id").unwrap().as_str().unwrap(),
                        link.get("agent_id").unwrap().as_str().unwrap(),
                        link.get("intent_id").unwrap().as_str().unwrap(),
                        link.get("candidate_id").unwrap().as_str().unwrap(),
                        link.get("timestamp_ns").unwrap().as_i64().unwrap(),
                        link.get("confidence").unwrap().as_f64().unwrap(),
                        link.get("match_level").unwrap().as_str().unwrap(),
                        link.get("matched_fields").map(serde_json::to_string).transpose().unwrap(),
                        link.get("supporting_raw_event_refs").map(serde_json::to_string).transpose().unwrap(),
                        link.get("conversation_id").and_then(Value::as_str),
                        link.get("authority_source").and_then(Value::as_str),
                        link.get("message_id").and_then(Value::as_str),
                        link.get("source_event_ref").and_then(Value::as_str),
                        link.get("debug_notes").and_then(Value::as_str),
                    ],
                )
                .unwrap();
            }
        }

        fn enter_repo_root(&self) -> RepoRootGuard {
            RepoRootGuard::set(&self.repo_root)
        }
    }

    // `current_dir` is process-global. These tests each point it at their own
    // fixture repo, so without a lock they race: one test can restore a
    // directory that another test already deleted. Hold this for the whole
    // lifetime of the guard.
    static REPO_ROOT_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    struct RepoRootGuard {
        previous: std::path::PathBuf,
        _lock: std::sync::MutexGuard<'static, ()>,
    }

    impl RepoRootGuard {
        fn set(path: &std::path::Path) -> Self {
            let lock = REPO_ROOT_LOCK
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let previous = std::env::current_dir().unwrap();
            std::env::set_current_dir(path).unwrap();
            Self {
                previous,
                _lock: lock,
            }
        }
    }

    impl Drop for RepoRootGuard {
        fn drop(&mut self) {
            std::env::set_current_dir(&self.previous).unwrap();
        }
    }

    /// ADR-0032: the retention dry-run must also report database candidates.
    /// Before this, `/api/retention` only described the `env/runs` directory, so
    /// an operator had no way to see the responsibility DB's own growth — the
    /// thing that actually fills the disk.
    #[tokio::test]
    async fn retention_api_reports_database_dry_run_when_a_db_exists() {
        let dir = tempfile::tempdir().unwrap();
        let log_path = dir.path().join("collector.log");
        std::fs::write(&log_path, b"").unwrap();
        let db_path = dir.path().join("collector.log.responsibility.db");
        let conn = crate::responsibility::persistence::schema::open_responsibility_db(
            &db_path.to_string_lossy(),
        )
        .unwrap();
        conn.execute(
            "INSERT INTO runs (run_id, started_at_ns) VALUES (?1, ?2)",
            rusqlite::params!["db-run", 1u64],
        )
        .unwrap();
        for index in 0..50u32 {
            conn.execute(
                "INSERT INTO actions (action_id, pid, process_start_time_ns, action_type,
                 normalized_args_json, derivation_mode, signal_class, timestamp_ns, run_id)
                 VALUES (?1, 1, 1, 'FileRead', '[]', 'Direct', 'HighSignal', ?2, ?3)",
                rusqlite::params![format!("a-{index}"), index as u64, "db-run"],
            )
            .unwrap();
        }
        drop(conn);

        let response =
            issue_get_with_log("/api/retention", Some(&log_path.to_string_lossy())).await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = response.into_body().collect().await.unwrap().to_bytes();
        let value: Value = serde_json::from_slice(&body).unwrap();
        let database = value
            .get("database")
            .expect("retention must report the database half of the storage picture");
        assert_eq!(database["dry_run"], Value::Bool(true));
        assert_eq!(database["runs_total"], Value::from(1));
        assert!(
            database["candidate_count"].is_number(),
            "candidate_count must be present so an operator can see whether anything is eligible"
        );
        // No deletion: the row count must be unchanged after the request.
        let reader =
            crate::responsibility::persistence::PersistenceReader::open(&db_path.to_string_lossy())
                .unwrap();
        assert_eq!(reader.list_runs().unwrap().len(), 1);
    }

    async fn issue_get(path: &str) -> hyper::Response<Full<Bytes>> {
        issue_get_with_log(path, None).await
    }

    async fn issue_get_with_log(
        path: &str,
        log_file: Option<&str>,
    ) -> hyper::Response<Full<Bytes>> {
        let assets = Arc::new(FrontendAssets::new().unwrap());
        let (sender, _) = broadcast::channel(1);
        let server_log_file = log_file.map(str::to_string);

        let (client_io, server_io) = duplex(4096);
        let server_assets = assets.clone();
        let server_sender = sender.clone();
        let server = tokio::spawn(async move {
            http1::Builder::new()
                .serve_connection(
                    TokioIo::new(server_io),
                    service_fn(move |req| {
                        handle_request(
                            req,
                            server_assets.clone(),
                            server_sender.clone(),
                            server_log_file.clone(),
                            None,
                        )
                    }),
                )
                .await
                .unwrap();
        });

        let (mut request_sender, connection) = client_http1::handshake(TokioIo::new(client_io))
            .await
            .unwrap();
        let client = tokio::spawn(async move {
            connection.await.unwrap();
        });

        let response = request_sender
            .send_request(
                Request::builder()
                    .method(Method::GET)
                    .uri(path)
                    .body(Empty::<hyper::body::Bytes>::new())
                    .unwrap(),
            )
            .await
            .unwrap();

        // Drain the body *before* awaiting the connection tasks. The harness
        // uses a 4 KiB duplex buffer; a response larger than the buffer is
        // only delivered while the `Incoming` body is polled. Awaiting the
        // connection first deadlocked any test whose route returned >4 KiB
        // (a stuck test also starved every other test waiting on the shared
        // `test_env_lock_async` mutex). Collecting here makes the helper safe
        // for every response size and keeps the returned type body-generic.
        let (parts, body) = response.into_parts();
        let bytes = body.collect().await.unwrap().to_bytes();
        drop(request_sender);
        client.await.unwrap();
        server.await.unwrap();
        Response::from_parts(parts, Full::new(bytes))
    }

    fn assert_run_bound_payload_is_not_legacy_sample_data(body: &Value) {
        let body_text = body.to_string();
        assert!(!body_text.contains("SSL handshake completed"));
        assert!(!body_text.contains("Process started"));
        assert!(!body_text.contains("HTTP request"));
        assert!(body.get("source").is_none());
        assert!(body.get("comm").is_none());
    }

    /// Async-aware serialization lock for `#[tokio::test]`s: holding a std
    /// `MutexGuard` across `.await` blocks the runtime thread and is what
    /// `clippy::await_holding_lock` flags. The tests need the environment
    /// (current dir) to stay stable for the whole request, so the guard must
    /// outlive the await; use the tokio mutex instead of suppressing the lint.
    async fn test_env_lock_async() -> tokio::sync::MutexGuard<'static, ()> {
        static LOCK: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new();
        LOCK.get_or_init(|| tokio::sync::Mutex::new(()))
            .lock()
            .await
    }

    async fn read_json_body<B>(response: hyper::Response<B>) -> Value
    where
        B: hyper::body::Body,
        B::Error: std::fmt::Debug,
    {
        let body = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&body).unwrap()
    }

    fn set_retention_policy_override(policy: Option<retention::PolicyParse>) {
        *RETENTION_POLICY_OVERRIDE
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = policy;
    }

    fn run_summary(run_id: &str, status: &str, agent: &str, model: &str) -> Value {
        json!({
            "run_id": run_id,
            "scenario_ids": [],
            "status": status,
            "agent": agent,
            "model": model,
        })
    }

    #[tokio::test]
    async fn runs_index_paged_query_limit_cursor_and_diagnostics() {
        let older = RunFixture::new("20260101-000000-aaaa");
        older.write_summary(run_summary(
            "20260101-000000-aaaa",
            "completed",
            "codex",
            "gpt-6.1-sol",
        ));
        let newer = RunFixture::new_in_repo(&older.repo_root, "20260102-000000-bbbb");
        newer.write_summary(run_summary(
            "20260102-000000-bbbb",
            "completed",
            "claude_code",
            "claude-opus-5-5",
        ));
        let _test_lock = test_env_lock_async().await;
        let _guard = older.enter_repo_root();

        // Page 1: newest first, one row, diagnostics + cursor.
        let response = issue_get("/api/runs?limit=1").await;
        assert_eq!(response.status(), StatusCode::OK);
        let page1 = read_json_body(response).await;
        assert_eq!(page1["schema"], retention::RUNS_INDEX_SCHEMA);
        assert_eq!(page1["data"].as_array().unwrap().len(), 1);
        assert_eq!(page1["data"][0]["run_id"], "20260102-000000-bbbb");
        assert_eq!(page1["exhausted"], false);
        assert_eq!(page1["diagnostics"]["total"], 2);
        assert_eq!(page1["diagnostics"]["returned"], 1);
        assert_eq!(page1["diagnostics"]["truncated"], false);
        assert_eq!(page1["diagnostics"]["errors"], 0);
        assert!(page1["diagnostics"]["cache_age_ms"].is_u64());
        let cursor = page1["next_cursor"].as_str().unwrap().to_string();

        // Page 2: keyset cursor continues without duplicates.
        let response = issue_get(&format!("/api/runs?limit=1&cursor={cursor}")).await;
        assert_eq!(response.status(), StatusCode::OK);
        let page2 = read_json_body(response).await;
        assert_eq!(page2["data"][0]["run_id"], "20260101-000000-aaaa");
        assert_eq!(page2["exhausted"], true);
        assert_eq!(page2["next_cursor"], Value::Null);
        assert_eq!(page2["diagnostics"]["total"], 2);

        // Substring query over run id + summary fields (agent/model/status).
        let response = issue_get("/api/runs?query=claude-opus").await;
        assert_eq!(response.status(), StatusCode::OK);
        let filtered = read_json_body(response).await;
        assert_eq!(filtered["data"].as_array().unwrap().len(), 1);
        assert_eq!(filtered["data"][0]["run_id"], "20260102-000000-bbbb");
        assert_eq!(filtered["diagnostics"]["total"], 1);

        let response = issue_get("/api/runs?query=no-such-run").await;
        assert_eq!(response.status(), StatusCode::OK);
        let empty = read_json_body(response).await;
        assert_eq!(empty["data"].as_array().unwrap().len(), 0);
        assert_eq!(empty["diagnostics"]["total"], 0);
        assert_eq!(empty["exhausted"], true);

        // No parameters: legacy bare array, newest first (TUI/frontend picker).
        let response = issue_get("/api/runs").await;
        assert_eq!(response.status(), StatusCode::OK);
        let legacy = read_json_body(response).await;
        assert!(legacy.is_array());
        assert_eq!(legacy.as_array().unwrap().len(), 2);
        assert_eq!(legacy[0]["run_id"], "20260102-000000-bbbb");
    }

    #[tokio::test]
    async fn runs_index_malformed_params_return_400() {
        let _test_lock = test_env_lock_async().await;
        for (path, error) in [
            ("/api/runs?limit=abc", "invalid_limit"),
            ("/api/runs?limit=0", "invalid_limit"),
            ("/api/runs?cursor=%%%bad", "invalid_cursor"),
            ("/api/runs?cursor=", "invalid_cursor"),
        ] {
            let response = issue_get(path).await;
            assert_eq!(response.status(), StatusCode::BAD_REQUEST, "{path}");
            let body = read_json_body(response).await;
            assert_eq!(body["error"], error, "{path}");
        }
        // Oversized limits are clamped, not rejected.
        let fixture = RunFixture::new("20260105-000000-clamp");
        fixture.write_summary(run_summary(
            "20260105-000000-clamp",
            "completed",
            "claude_code",
            "claude-opus-5-5",
        ));
        let _guard = fixture.enter_repo_root();
        let response = issue_get("/api/runs?limit=9999").await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = read_json_body(response).await;
        assert_eq!(body["data"].as_array().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn runs_index_counts_malformed_summaries_without_failing() {
        let fixture = RunFixture::new("20260101-000000-good");
        fixture.write_summary(run_summary(
            "20260101-000000-good",
            "completed",
            "claude_code",
            "claude-opus-5-5",
        ));
        let broken = RunFixture::new_in_repo(&fixture.repo_root, "20260102-000000-broken");
        broken.write_raw_summary("{not-json");
        let _test_lock = test_env_lock_async().await;
        let _guard = fixture.enter_repo_root();

        let response = issue_get("/api/runs?limit=10").await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = read_json_body(response).await;
        assert_eq!(body["data"].as_array().unwrap().len(), 1);
        assert_eq!(body["data"][0]["run_id"], "20260101-000000-good");
        assert_eq!(body["diagnostics"]["errors"], 1);
        assert_eq!(body["diagnostics"]["total"], 1);
    }

    #[tokio::test]
    async fn retention_endpoint_is_dry_run_and_never_deletes() {
        let newest = RunFixture::new("20260103-000000-r3");
        newest.write_summary(run_summary(
            "20260103-000000-r3",
            "completed",
            "claude_code",
            "claude-opus-5-5",
        ));
        let middle = RunFixture::new_in_repo(&newest.repo_root, "20260102-000000-r2");
        middle.write_summary(run_summary(
            "20260102-000000-r2",
            "completed",
            "codex",
            "gpt-6.1-sol",
        ));
        let oldest = RunFixture::new_in_repo(&newest.repo_root, "20260101-000000-r1");
        oldest.write_summary(run_summary(
            "20260101-000000-r1",
            "completed",
            "claude_code",
            "claude-opus-5-5",
        ));

        let _test_lock = test_env_lock_async().await;
        let _guard = newest.enter_repo_root();
        set_retention_policy_override(Some(retention::PolicyParse {
            policy: retention::RetentionPolicy {
                max_runs: Some(1),
                max_age_days: None,
                max_bytes: None,
            },
            errors: vec![],
        }));

        let response = issue_get("/api/retention").await;
        set_retention_policy_override(None);
        assert_eq!(response.status(), StatusCode::OK);
        let body = read_json_body(response).await;
        assert_eq!(body["schema"], retention::RETENTION_SCHEMA);
        assert_eq!(body["dry_run"], true);
        assert_eq!(body["deletion_performed"], false);
        assert!(
            body["note"]
                .as_str()
                .unwrap()
                .contains("no files were deleted")
        );
        assert_eq!(body["policy"]["enabled"], true);
        assert_eq!(body["policy"]["max_runs"], 1);
        assert_eq!(body["scanned"]["runs"], 3);
        assert_eq!(body["eligible"]["count"], 2);
        assert_eq!(body["candidates"][0]["run_id"], "20260102-000000-r2");
        assert_eq!(body["candidates"][1]["run_id"], "20260101-000000-r1");
        assert_eq!(
            body["candidates"][0]["reasons"],
            json!(["exceeds_max_run_count"])
        );
        assert!(body["eligible"]["bytes"].is_u64());

        // Dry-run guarantee: every fixture still exists after the request.
        for fixture in [&newest, &middle, &oldest] {
            assert!(
                fixture.run_dir().join("summary.json").is_file(),
                "retention must never delete files"
            );
        }
    }

    #[tokio::test]
    async fn retention_endpoint_reports_age_byte_and_policy_errors() {
        let old = RunFixture::new("20100101-000000-old");
        old.write_summary(run_summary(
            "20100101-000000-old",
            "completed",
            "claude_code",
            "claude-opus-5-5",
        ));
        old.write_raw_file("blob.bin", "o".repeat(4_000));
        let new = RunFixture::new_in_repo(&old.repo_root, "20260101-000000-new");
        new.write_summary(run_summary(
            "20260101-000000-new",
            "completed",
            "claude_code",
            "claude-opus-5-5",
        ));
        new.write_raw_file("blob.bin", "n".repeat(50));

        let _test_lock = test_env_lock_async().await;
        let _guard = old.enter_repo_root();
        set_retention_policy_override(Some(retention::PolicyParse {
            policy: retention::RetentionPolicy {
                max_runs: None,
                max_age_days: Some(3_650),
                max_bytes: Some(2_000),
            },
            errors: vec![],
        }));

        let response = issue_get("/api/retention").await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = read_json_body(response).await;
        assert_eq!(body["eligible"]["count"], 1);
        let candidate = &body["candidates"][0];
        assert_eq!(candidate["run_id"], "20100101-000000-old");
        let reasons = candidate["reasons"].as_array().unwrap();
        assert!(reasons.contains(&json!("older_than_max_age_days")));
        assert!(reasons.contains(&json!("exceeds_max_total_bytes")));
        assert!(candidate["age_days"].as_u64().unwrap() > 3_650);
        assert_eq!(body["scanned"]["index_errors"], 0);

        // Malformed policy is reported, not silently ignored, and is disabled.
        set_retention_policy_override(Some(retention::PolicyParse {
            policy: retention::RetentionPolicy::default(),
            errors: vec![
                "MTL_RETENTION_MAX_RUNS must be a non-negative integer, got `abc`".to_string(),
            ],
        }));
        let response = issue_get("/api/retention").await;
        set_retention_policy_override(None);
        assert_eq!(response.status(), StatusCode::OK);
        let body = read_json_body(response).await;
        assert_eq!(body["policy"]["enabled"], false);
        assert_eq!(body["policy"]["errors"].as_array().unwrap().len(), 1);
        assert_eq!(body["deletion_performed"], false);
        assert!(
            old.run_dir().join("summary.json").is_file()
                && new.run_dir().join("summary.json").is_file()
        );
    }

    #[test]
    fn retention_requires_bearer_auth_like_other_api_routes() {
        assert!(requires_auth("/api/retention"));
        let response = unauthorized_response();
        assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
        // No token configured: loopback-only posture allows the request.
        let empty = hyper::header::HeaderMap::new();
        assert!(authorized(&empty, None));
        assert!(!authorized(&empty, Some("secret")));
        let mut headers = hyper::header::HeaderMap::new();
        headers.insert(
            hyper::header::AUTHORIZATION,
            hyper::header::HeaderValue::from_static("Bearer secret"),
        );
        assert!(authorized(&headers, Some("secret")));
    }

    #[tokio::test]
    async fn retired_observability_api_is_404_while_redirect_remains() {
        let _test_lock = test_env_lock_async().await;
        let api = issue_get("/api/observability").await;
        assert_eq!(
            api.status(),
            StatusCode::NOT_FOUND,
            "legacy /api/observability must be retired (ADR-0028)"
        );
        let redirect = issue_get("/observability").await;
        assert_eq!(redirect.status(), StatusCode::FOUND);
        assert_eq!(
            redirect
                .headers()
                .get(hyper::header::LOCATION)
                .and_then(|value| value.to_str().ok()),
            Some("/sessions?run=live")
        );
    }

    #[tokio::test]
    async fn status_covers_legacy_capture_agents_and_activity_classes() {
        let _test_lock = test_env_lock_async().await;
        let response = issue_get("/api/status").await;
        assert_eq!(response.status(), StatusCode::OK);
        let body = read_json_body(response).await;
        assert_eq!(body["schema"], crate::telemetry::STATUS_SCHEMA);
        // capture class
        let tls = body["capture"]["tls"].as_array().expect("capture.tls");
        assert!(!tls.is_empty());
        assert!(
            tls.iter()
                .all(|row| row["id"].is_string() && row["status"].is_string())
        );
        assert!(body["capture"]["stdio"]["status"].is_string());
        assert!(!body["capture"]["protocols"].as_array().unwrap().is_empty());
        // agents class (profiles + counts)
        let agents = body["agents"].as_array().expect("agents");
        assert!(agents.len() >= 10);
        assert!(agents.iter().all(|agent| {
            agent["id"].is_string()
                && agent["display_name"].is_string()
                && agent["tls"].is_string()
                && agent["evidence"].is_string()
                && agent["protocols"].is_array()
                && agent["tool_count"].is_u64()
                && agent["limits_count"].is_u64()
        }));
        // activity/health/artifact-only classes
        assert!(
            body["activity"]["processes"].is_number() || body["activity"]["processes"].is_null()
        );
        assert!(body["activity"]["truncated"].is_boolean());
        assert!(body["runtime"]["health"].is_string());
        assert!(body["projection"]["state"].is_string());
        assert!(body["artifacts"]["events"].is_boolean());
    }

    #[tokio::test]
    async fn calls_and_sessions_cover_legacy_call_and_activity_classes() {
        let fixture = RunFixture::new("20260101-000000-parity");
        fixture.write_summary(json!({
            "run_id": "20260101-000000-parity",
            "scenario_ids": [],
            "status": "completed"
        }));
        fixture.write_trace_log_lines(&[
            json!({
                "timestamp_ns": 1_000u64, "pid": 42, "comm": "claude",
                "source": "process",
                "data": {"event": "EXEC", "pid": 42, "ppid": 1, "comm": "claude",
                         "filename": "/usr/bin/claude", "start_time_ns": 1_000u64}
            }),
            json!({
                "timestamp_ns": 2_000u64, "pid": 42, "comm": "claude",
                "source": "file_access",
                "data": {"event": "FILE_OPEN", "filepath": "/tmp/a",
                         "access_type": "Write", "risk_level": "low"}
            }),
            json!({
                "timestamp_ns": 3_000u64, "pid": 42, "comm": "node",
                "source": "http_parser",
                "data": {"message_type": "response", "status_code": 200,
                         "path": "/v1/messages", "body": "{}",
                         "call_observations": [{
                             "schema": "mtagentlens.call-observation/v1",
                             "protocol": "anthropic", "kind": "llm_response",
                             "status": "completed", "model": "claude-opus-5-5",
                             "operation": "generate", "response_id": "resp-parity",
                             "rpc_id": null, "input_tokens": 10, "output_tokens": 2,
                             "cache_creation_input_tokens": null,
                             "cache_read_input_tokens": null, "tool_names": [],
                             "tool_calls": [], "arguments_digest": null,
                             "finish_reasons": ["end_turn"], "streaming": false,
                             "latency_ns": null, "ttft_ns": null
                         }]}
            }),
        ]);
        let _test_lock = test_env_lock_async().await;
        let _guard = fixture.enter_repo_root();

        // Legacy calls class: totals/flags/rows.
        let response = issue_get("/api/runs/20260101-000000-parity/calls").await;
        assert_eq!(response.status(), StatusCode::OK);
        let calls = read_json_body(response).await;
        assert_eq!(calls["schema"], crate::server::calls::CALLS_SCHEMA);
        assert_eq!(calls["total_observations"], 1);
        assert!(calls["omitted_observations"].is_u64());
        assert!(calls["incomplete_tail"].is_boolean());
        assert!(
            calls["observations"]
                .as_array()
                .is_some_and(|rows| !rows.is_empty())
        );
        assert_eq!(
            calls["observations"][0]["observation"]["model"],
            "claude-opus-5-5"
        );

        // Archived runs are served from the prewarmed runtime projection.
        let trace_log = fixture.run_dir().join("trace.log");
        let runtime = crate::telemetry::runtime::prewarm("20260101-000000-parity", &trace_log);
        assert!(
            runtime
                .wait_ready(std::time::Duration::from_secs(5))
                .is_some(),
            "archived projection must warm"
        );

        // Legacy activity/effects class: per-session counts + diagnostics.
        let response = issue_get("/api/runs/20260101-000000-parity/sessions").await;
        assert_eq!(response.status(), StatusCode::OK);
        let sessions = read_json_body(response).await;
        assert!(sessions["diagnostics"]["pairing"].is_string());
        let data = sessions["data"].as_array().expect("sessions data");
        assert!(!data.is_empty(), "process root must produce a session");
        let session = &data[0];
        assert!(session["processes"].is_u64());
        assert!(session["files"].is_u64());
        assert!(session["network"].is_u64());
        assert!(session["requests"].is_u64());
        assert!(session["pairing"].is_string());
    }

    #[test]
    fn no_dangling_legacy_observability_module_references() {
        let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let needles = [
            format!("mod {}", "observability"),
            format!("server::{}", "observability"),
            format!("crate::{}", "observability"),
            format!("serve_{}", "observability"),
            format!("OBSERVABILITY_{}", "SCHEMA"),
        ];
        let mut files = vec![src.clone()];
        let mut checked = 0usize;
        while let Some(path) = files.pop() {
            let Ok(metadata) = std::fs::metadata(&path) else {
                continue;
            };
            if metadata.is_dir() {
                for entry in std::fs::read_dir(&path).into_iter().flatten().flatten() {
                    files.push(entry.path());
                }
                continue;
            }
            if path.extension().and_then(|ext| ext.to_str()) != Some("rs") {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            checked += 1;
            for needle in &needles {
                assert!(
                    !text.contains(needle.as_str()),
                    "{} still references legacy `{}` (ADR-0028)",
                    path.display(),
                    needle
                );
            }
        }
        assert!(checked > 20, "source scan must cover the crate");
    }

    #[tokio::test]
    async fn issue_get_drains_responses_larger_than_the_duplex_buffer() {
        let _test_lock = test_env_lock_async().await;
        // The agent catalog is >4 KiB (the harness duplex buffer). Before the
        // harness fix this request deadlocked every env-lock waiter (>60 s
        // warnings); it must complete and parse.
        let response = issue_get("/api/agents/catalog").await;
        assert_eq!(response.status(), StatusCode::OK);
        let body_len = response
            .body()
            .size_hint()
            .exact()
            .expect("Full body has an exact size");
        assert!(
            body_len > 4096,
            "regression fixture must exceed the 4 KiB duplex buffer, got {body_len}"
        );
        let body = read_json_body(response).await;
        assert!(
            body["profiles"]
                .as_array()
                .is_some_and(|rows| rows.len() >= 10),
            "catalog body must be fully drained and parsed"
        );
    }

    #[test]
    fn large_json_is_gzipped_and_round_trips() {
        use std::io::Read as _;
        let value = serde_json::json!({"data": "x".repeat(4096)});
        let compressed = maybe_gzip_json(json_response(value.clone()), true);
        assert_eq!(
            compressed
                .headers()
                .get(hyper::header::CONTENT_ENCODING)
                .unwrap(),
            "gzip"
        );
        let bytes = compressed.into_body().into_inner().unwrap();
        let mut decoder = flate2::read::GzDecoder::new(&bytes[..]);
        let mut text = String::new();
        decoder.read_to_string(&mut text).unwrap();
        assert_eq!(serde_json::from_str::<Value>(&text).unwrap(), value);
    }

    #[test]
    fn small_json_is_not_gzipped() {
        let compressed = maybe_gzip_json(json_response(serde_json::json!({"ok": true})), true);
        assert!(
            compressed
                .headers()
                .get(hyper::header::CONTENT_ENCODING)
                .is_none()
        );
    }

    #[test]
    fn non_loopback_bind_requires_a_token_both_directions() {
        assert!(validate_bind_security("127.0.0.1", None).is_ok());
        assert!(validate_bind_security("::1", None).is_ok());
        assert!(validate_bind_security("localhost", None).is_ok());
        // Fail closed: no token for a non-loopback bind is a startup error.
        let error = validate_bind_security("0.0.0.0", None).unwrap_err();
        assert!(error.contains("MTAGENTLENS_AUTH_TOKEN"), "{error}");
        assert!(validate_bind_security("0.0.0.0", Some("token")).is_ok());
        assert!(validate_bind_security("10.0.0.7", Some("   ")).is_err());
    }

    #[test]
    fn bearer_auth_gates_api_and_metrics_without_leaking_token_prefix() {
        let mut headers = hyper::header::HeaderMap::new();
        assert!(authorized(&headers, None), "no token configured => open");
        assert!(!authorized(&headers, Some("sekret")));
        headers.insert(
            hyper::header::AUTHORIZATION,
            "Bearer sekret".parse().unwrap(),
        );
        assert!(authorized(&headers, Some("sekret")));
        headers.insert(
            hyper::header::AUTHORIZATION,
            "Bearer sekre".parse().unwrap(),
        );
        assert!(!authorized(&headers, Some("sekret")));
        assert!(!authorized(&headers, Some("sekreT")));
        assert!(requires_auth("/metrics"));
        assert!(requires_auth("/api/status"));
        assert!(requires_auth("/api/runs/live/sessions"));
        assert!(requires_auth("/api/retention"));
        assert!(!requires_auth("/health"));
        assert!(!requires_auth("/ready"));
        assert!(!requires_auth("/api/health"));
        assert!(!requires_auth("/index.html"));
    }
}
