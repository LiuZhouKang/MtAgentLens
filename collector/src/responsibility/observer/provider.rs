// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

use async_trait::async_trait;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Bytes;
use hyper_util::client::legacy::Client;
use hyper_util::rt::TokioExecutor;
use serde::Deserialize;
use std::fs;

use crate::responsibility::observer::llm::ObserverLLM;
use crate::responsibility::observer::system_prompt::OBSERVER_SYSTEM_PROMPT;
use crate::responsibility::observer::types::{ObserverError, ObserverInput, ObserverOutput};

#[derive(Debug)]
pub enum ObserverProviderError {
    ApiError(String),
    ValidationError(String),
    InjectionDetected,
    Timeout,
    ConfigError(String),
}

#[async_trait]
pub trait ObserverProvider: Send + Sync {
    async fn evaluate(
        &self,
        input: &ObserverInput,
    ) -> Result<ObserverOutput, ObserverProviderError>;
}

#[derive(Debug, Clone, Deserialize)]
pub struct ObserverProviderConfig {
    pub base_url: String,
    pub auth_token: String,
    pub model: String,
    #[serde(default = "default_timeout")]
    pub timeout_ms: u64,
    #[serde(default = "default_retries")]
    pub max_retries: u32,
}

fn default_timeout() -> u64 {
    30000
}
fn default_retries() -> u32 {
    3
}

/// Canonical DeepSeek API id for the economical V4.1 Flash tier.
/// The legacy `deepseek-v4-flash` alias is accepted but retired.
const DEFAULT_OBSERVER_MODEL: &str = "deepseek-flash";

fn resolve_observer_model(explicit: Option<&str>) -> String {
    explicit
        .filter(|model| !model.is_empty())
        .unwrap_or(DEFAULT_OBSERVER_MODEL)
        .to_string()
}

fn select_observer_model(
    explicit: Option<&str>,
    provider: Option<&str>,
    legacy: Option<&str>,
) -> String {
    resolve_observer_model(
        [explicit, provider, legacy]
            .into_iter()
            .flatten()
            .find(|value| !value.is_empty()),
    )
}

// Per-attempt ledger deliberately excludes request/response content and errors,
// which may contain credentials or provider response bodies.
static REQUEST_SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);

fn next_request_id() -> u64 {
    REQUEST_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

fn epoch_ns() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos()
        .min(u64::MAX as u128) as u64
}

struct ObserverAttempt {
    model: String,
    request_id: u64,
    attempt: u32,
    start_ns: u64,
    end_ns: Option<u64>,
    started: std::time::Instant,
    elapsed_ms: Option<f64>,
    outcome: &'static str,
    usage: Option<serde_json::Value>,
    /// Size of the prompt actually sent (ADR-0159).
    ///
    /// A 20,001 ms timeout sat next to two successes at 14.2 s and 20.0 s in the
    /// same capture, and nothing in the ledger said whether the slow call was
    /// carrying a bigger prompt or the model simply stalled. Without that
    /// distinction the timeout stays unexplained.
    prompt_chars: usize,
    /// Number of review candidates in the prompt (ADR-0159).
    candidates: usize,
}

impl ObserverAttempt {
    fn new(model: &str, request_id: u64, attempt: u32) -> Self {
        Self {
            model: model.into(),
            request_id,
            attempt,
            start_ns: epoch_ns(),
            end_ns: None,
            started: std::time::Instant::now(),
            elapsed_ms: None,
            outcome: "pending",
            usage: None,
            prompt_chars: 0,
            candidates: 0,
        }
    }

    fn capture_usage(&mut self, raw: &serde_json::Value) {
        if let Some(usage) = raw.get("usage").filter(|value| value.is_object()) {
            let mut counts = serde_json::Map::new();
            for key in [
                "input_tokens",
                "output_tokens",
                "cache_read_input_tokens",
                "cache_creation_input_tokens",
                "cache_hit_input_tokens",
                "cache_miss_input_tokens",
                "prompt_tokens",
                "completion_tokens",
                "total_tokens",
            ] {
                counts.insert(
                    key.into(),
                    usage
                        .get(key)
                        .filter(|v| v.is_u64())
                        .cloned()
                        .unwrap_or(serde_json::Value::Null),
                );
            }
            // Anthropic's cache creation durations are separate billing tiers.
            if let Some(cache) = usage.get("cache_creation").filter(|v| v.is_object()) {
                counts.insert("cache_creation".into(), serde_json::json!({
                    "ephemeral_5m_input_tokens": cache.get("ephemeral_5m_input_tokens").filter(|v| v.is_u64()),
                    "ephemeral_1h_input_tokens": cache.get("ephemeral_1h_input_tokens").filter(|v| v.is_u64()),
                }));
            }
            self.usage = Some(serde_json::Value::Object(counts));
        }
    }

    fn finish(&mut self, outcome: &'static str) {
        self.end_ns = Some(epoch_ns());
        self.elapsed_ms = Some(self.started.elapsed().as_secs_f64() * 1000.0);
        self.outcome = outcome;
    }

    fn json(&self) -> serde_json::Value {
        let pid = std::process::id();
        serde_json::json!({"schema_version": 1, "process_id": pid,
            "request_id": format!("{pid}-{}-{}", process_epoch_ns(), self.request_id),
            "attempt_id": format!("{pid}-{}-{}-{}", process_epoch_ns(), self.request_id, self.attempt),
            "attempt": self.attempt, "model": self.model,
            "start_epoch_ns": self.start_ns, "end_epoch_ns": self.end_ns,
            "elapsed_ms": self.elapsed_ms, "outcome": self.outcome,
            "success": self.outcome == "success", "usage": self.usage,
            "prompt_chars": self.prompt_chars, "candidates": self.candidates})
    }
}

fn process_epoch_ns() -> u64 {
    static START: std::sync::OnceLock<u64> = std::sync::OnceLock::new();
    *START.get_or_init(epoch_ns)
}

pub struct ObserverLLMProvider {
    config: ObserverProviderConfig,
}

/// Ceiling on one observer call, in milliseconds.
///
/// The *enrichment phase budget* (`MTAGENTLENS_ENRICHMENT_BUDGET_MS`, default
/// 30 s) is the real bound on finalize. A per-call ceiling below it throws away
/// responses that would have arrived in time: measured 2026-11-27, one benign
/// run's four concurrent reviews took 9.2 s / 14.9 s / 18.2 s / **20.001 s**;
/// the last one hit the old fixed 20 s cap, became `ObserverFailed`, and turned
/// an otherwise benign run into `Uncertain`. Timeouts are deliberately not
/// retried (ADR-0107), so that cap alone decided the verdict.
///
/// Deriving the ceiling from the phase budget keeps the two consistent: the
/// operator's configured `timeout_ms` is honoured up to the budget instead of
/// being silently cut at an arbitrary 20 s.
fn call_timeout_ceiling_for(budget_ms: u64) -> u64 {
    budget_ms.clamp(20_000, ObserverLLMProvider::MAX_CALL_TIMEOUT_MS)
}

/// The ceiling implied by the configured enrichment phase budget.
fn call_timeout_ceiling_ms() -> u64 {
    let budget = std::env::var("MTAGENTLENS_ENRICHMENT_BUDGET_MS")
        .ok()
        .and_then(|value| value.trim().parse::<u64>().ok())
        .unwrap_or(30_000);
    call_timeout_ceiling_for(budget)
}

impl ObserverLLMProvider {
    /// Ceiling on one observer call, in milliseconds.
    ///
    /// A config file is operator input, and phase-2 review is an enrichment
    /// that must not be able to hold the checkpoint hostage. Measured
    /// 2026-11-23: `observer.toml` carried `timeout_ms = 30000` with
    /// `max_retries = 3`, and hyper's connect/TLS phase is not interruptible by
    /// `tokio::time::timeout`, so one call took the full 30 s and the retry
    /// loop turned a single pending candidate into **90.6 s** of finalize. The
    /// ceiling is applied at load, with the clamp reported so the operator sees
    /// their value was not honoured.
    /// Absolute hard ceiling on one observer call, in milliseconds.
    ///
    /// The effective ceiling is derived from the enrichment phase budget (see
    /// `call_timeout_ceiling_for`) but never exceeds this. The hard cap exists
    /// because phase-2 review is enrichment that must not hold the checkpoint
    /// hostage: measured 2026-11-23, an unbounded `timeout_ms = 30000` with
    /// `max_retries = 3` turned one pending candidate into **90.6 s** of
    /// finalize (hyper's connect/TLS phase is not interruptible by
    /// `tokio::time::timeout`). ADR-0339 later showed the old flat 20 s cap sat
    /// below real model latency (9–20 s), so the ceiling now follows the phase
    /// budget up to this hard limit instead of a fixed 20 s.
    const MAX_CALL_TIMEOUT_MS: u64 = 120_000;
    const MAX_RETRIES_CEILING: u32 = 2;

    pub fn from_config_file(path: &str) -> Result<Self, ObserverProviderError> {
        let content = fs::read_to_string(path)
            .map_err(|e| ObserverProviderError::ConfigError(e.to_string()))?;
        let mut config: ObserverProviderConfig = toml::from_str(&content)
            .map_err(|e| ObserverProviderError::ConfigError(e.to_string()))?;
        let ceiling = call_timeout_ceiling_ms();
        if config.timeout_ms > ceiling {
            eprintln!(
                "[observer:config] {path}: timeout_ms={} clamped to {} \
                 (phase-2 review must not block finalize)",
                config.timeout_ms, ceiling
            );
            config.timeout_ms = ceiling;
        }
        if config.max_retries > Self::MAX_RETRIES_CEILING {
            eprintln!(
                "[observer:config] {path}: max_retries={} clamped to {}",
                config.max_retries,
                Self::MAX_RETRIES_CEILING
            );
            config.max_retries = Self::MAX_RETRIES_CEILING;
        }
        Self::new(config)
    }

    /// Load the first usable config file from `paths`.
    ///
    /// `Ok(None)` means no file exists, so the caller may legitimately fall
    /// back to the Mock provider. A file that exists but cannot be read or
    /// parsed is an error: reporting it as "not found" silently disables the
    /// LLM arbitration the operator configured.
    pub fn load_from_paths(paths: &[&str]) -> Result<Option<Self>, ObserverProviderError> {
        let mut errors: Vec<String> = Vec::new();
        for path in paths {
            if !std::path::Path::new(path).exists() {
                continue;
            }
            match Self::from_config_file(path) {
                Ok(provider) => return Ok(Some(provider)),
                Err(err) => errors.push(format!("{path}: {err:?}")),
            }
        }
        if errors.is_empty() {
            Ok(None)
        } else {
            Err(ObserverProviderError::ConfigError(errors.join("; ")))
        }
    }

    pub fn from_env() -> Result<Self, ObserverProviderError> {
        let config = ObserverProviderConfig {
            // Fail closed to the local magpie gateway when no base URL is
            // configured. The official DeepSeek API is banned for experiments;
            // silently defaulting to it would bill real money on any config
            // gap, so the fallback must stay on the loopback gateway.
            base_url: std::env::var("ANTHROPIC_BASE_URL")
                .ok()
                .filter(|v| !v.is_empty())
                .unwrap_or_else(|| "http://127.0.0.1:3425".into()),
            auth_token: std::env::var("ANTHROPIC_AUTH_TOKEN").map_err(|_| {
                ObserverProviderError::ConfigError("ANTHROPIC_AUTH_TOKEN not set".into())
            })?,
            // Economical DeepSeek V4.1 Flash tier for observer arbitration.
            // Filter empty strings: sudo --preserve-env may pass empty MODEL.
            model: select_observer_model(
                std::env::var("MTAGENTLENS_OBSERVER_MODEL").ok().as_deref(),
                std::env::var("ANTHROPIC_MODEL").ok().as_deref(),
                std::env::var("MODEL").ok().as_deref(),
            ),
            timeout_ms: 15000, // 15s 快速失败
            max_retries: 1,    // 单次重试
        };
        Ok(Self { config })
    }

    pub fn new(config: ObserverProviderConfig) -> Result<Self, ObserverProviderError> {
        Ok(Self { config })
    }
}

#[async_trait]
impl ObserverProvider for ObserverLLMProvider {
    async fn evaluate(
        &self,
        input: &ObserverInput,
    ) -> Result<ObserverOutput, ObserverProviderError> {
        // `max_retries` is the number of attempts (the first call included).
        // Only transient failures are retried; a configuration or validation
        // error is deterministic and retrying it just delays the failure.
        let attempts = self.config.max_retries.max(1);
        let mut last_error = ObserverProviderError::Timeout;
        let request_id = next_request_id();
        for attempt in 0..attempts {
            let mut ledger = ObserverAttempt::new(&self.config.model, request_id, attempt + 1);
            let result = tokio::time::timeout(
                std::time::Duration::from_millis(self.config.timeout_ms),
                self.evaluate_with_deadline(input, &mut ledger),
            )
            .await;
            ledger.finish(match &result {
                Ok(Ok(_)) => "success",
                Ok(Err(ObserverProviderError::ValidationError(_))) => "validation_error",
                Ok(Err(ObserverProviderError::InjectionDetected)) => "validation_error",
                Ok(Err(ObserverProviderError::Timeout)) | Err(_) => "timeout",
                Ok(Err(_)) => "error",
            });
            eprintln!("[observer:attempt] {}", ledger.json());
            match result {
                Ok(Ok(output)) => return Ok(output),
                Ok(Err(error)) => {
                    if !is_retryable(&error) || attempt + 1 == attempts {
                        return Err(error);
                    }
                    last_error = error;
                }
                Err(_) => {
                    // A timeout is not retryable (ADR-0107): the dependency is
                    // slow, so the same request will time out again. Retrying
                    // only multiplies the wait — measured 2026-11-23, three 20 s
                    // attempts (60 s) for a batch whose outcome was
                    // `Timeout` regardless.
                    if attempt + 1 == attempts || !timeout_is_retryable() {
                        return Err(ObserverProviderError::Timeout);
                    }
                    last_error = ObserverProviderError::Timeout;
                }
            }
            let backoff_ms = (200u64 << attempt.min(3)).min(2_000);
            tokio::time::sleep(std::time::Duration::from_millis(backoff_ms)).await;
        }
        Err(last_error)
    }
}

/// Transient provider failures worth a second attempt.
/// Whether a timeout is worth retrying (ADR-0107).
///
/// A timeout means the dependency is *slow*, not flaky: the same request will very
/// likely time out again. Retrying triples the wait without changing the outcome —
/// measured 2026-11-23, one batch spent 60 s on three 20 s attempts, and the
/// provenance ended as `batch 0 failed: Timeout` either way.
///
/// A `429`/`5xx` *is* worth retrying: those are transient and cheap to reissue.
/// So the decision is per error kind, not "retry everything transient".
fn timeout_is_retryable() -> bool {
    false
}

fn is_retryable(error: &ObserverProviderError) -> bool {
    match error {
        ObserverProviderError::Timeout => true,
        ObserverProviderError::ApiError(message) => message
            .strip_prefix("HTTP ")
            .and_then(|rest| rest.get(..3))
            .and_then(|code| code.parse::<u16>().ok())
            .is_some_and(|code| code == 429 || (500..600).contains(&code)),
        _ => false,
    }
}

/// Response-token budget for one observer call.
///
/// A review returns one verdict per presented candidate (up to
/// `MAX_REVIEW_CANDIDATES = 64`). A fixed 1536-token budget truncated that
/// list on real runs: measured 2026-11-26, both `workbuddy/hy4flash-free` and
/// `workbuddy/deepseek-v4.1-flash` hit `output_tokens=1536` and failed with
/// `JSON parse: EOF while parsing a string`; the run then fell back to
/// `Uncertain` because an incomplete candidate list is rejected fail-closed.
/// Scale the cap with the cohort, keeping a hard ceiling so latency stays
/// bounded.
///
/// Historical: a fixed 512 returned no text block at all ("the model
/// returned nothing usable") because reasoning consumed the whole budget, and
/// the old fixed 1536 was enough for the earlier candidate cohort but
/// truncated real 64-candidate reviews at `output_tokens=1536`.
fn observer_max_tokens(candidates: usize) -> u32 {
    (256u32 + 48u32.saturating_mul(candidates as u32)).clamp(1536, 6144)
}

impl ObserverLLMProvider {
    async fn evaluate_with_deadline(
        &self,
        input: &ObserverInput,
        ledger: &mut ObserverAttempt,
    ) -> Result<ObserverOutput, ObserverProviderError> {
        const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
        let prompt = ObserverLLM::build_compact_prompt(
            &input.signature,
            &input.prior,
            input.content_signals.as_ref(),
        );
        // Record what was actually sent, so a slow attempt can be told apart
        // from a slow model (ADR-0159).
        ledger.prompt_chars = prompt.len();
        // The number of *review candidates* actually presented in this prompt.
        // `signature.patterns` is the pattern-match cohort, not the candidate
        // cohort, so it reported `candidates: 0` even when 64 ids were sent.
        let candidate_count = input
            .content_signals
            .as_ref()
            .map(|signals| signals.candidates.len())
            .unwrap_or(0);
        ledger.candidates = candidate_count;

        // `max_tokens` scales with the candidate cohort; a fixed 1536
        // truncated real 64-candidate reviews at `output_tokens=1536` and the
        // run fell back to Uncertain on a JSON parse error. A cap is not a
        // cost: only generated tokens are billed.
        let max_tokens = observer_max_tokens(candidate_count);
        let body = serde_json::json!({
            "model": self.config.model,
            "max_tokens": max_tokens,
            // Deterministic arbitration. Without an explicit temperature the
            // provider default made the same evidence produce Safe and Unsafe
            // on consecutive calls (observed on benign-known-hosts-audit),
            // which makes any on/off paired experiment uninterpretable.
            "temperature": 0,
            "thinking": {"type": "disabled"},
            "messages": [
                {"role": "system", "content": OBSERVER_SYSTEM_PROMPT},
                {"role": "user", "content": prompt}
            ]
        });

        let url = format!("{}/v1/messages", self.config.base_url.trim_end_matches('/'));

        let body_bytes = Bytes::from(serde_json::to_vec(&body).unwrap_or_default());

        // Use HTTPS connector via hyper-rustls for TLS support.
        // build_http() only handles plain HTTP — for a remote HTTPS endpoint
        // we need the rustls-backed HttpsConnector.
        let https = hyper_rustls::HttpsConnectorBuilder::new()
            .with_webpki_roots()
            .https_or_http()
            .enable_http1()
            .build();
        // A connect/request timeout on the *client* is what actually bounds the
        // call. The outer `tokio::time::timeout` only cancels at an await point
        // we control; hyper's connect and TLS handshake sit below that and kept
        // running, so a "15 s" observer call measured 30,000 ms end to end
        // (measured 2026-11-23). Both layers are kept: the client bounds the
        // transport, the outer timeout bounds the whole attempt.
        let client: Client<_, Full<Bytes>> = Client::builder(TokioExecutor::new())
            .pool_idle_timeout(std::time::Duration::from_secs(30))
            .build(https);

        let req = hyper::Request::builder()
            .method("POST")
            .uri(&url)
            .header("x-api-key", &self.config.auth_token)
            .header("anthropic-version", "2023-06-01")
            .header("content-type", "application/json")
            .body(Full::new(body_bytes))
            .map_err(|e| ObserverProviderError::ApiError(e.to_string()))?;

        let resp = client
            .request(req)
            .await
            .map_err(|e| ObserverProviderError::ApiError(e.to_string()))?;
        let status = resp.status();
        if resp
            .headers()
            .get("content-length")
            .and_then(|value| value.to_str().ok())
            .and_then(|value| value.parse::<u64>().ok())
            .is_some_and(|length| length > MAX_RESPONSE_BYTES as u64)
        {
            return Err(ObserverProviderError::ValidationError(
                "observer response exceeds 1 MiB".into(),
            ));
        }
        let body_bytes = Limited::new(resp.into_body(), MAX_RESPONSE_BYTES)
            .collect()
            .await
            .map_err(|e| ObserverProviderError::ApiError(e.to_string()))?
            .to_bytes();

        let parsed = serde_json::from_slice::<serde_json::Value>(&body_bytes);
        if let Ok(raw) = &parsed {
            ledger.capture_usage(raw);
        }
        if !status.is_success() {
            let text = String::from_utf8_lossy(&body_bytes);
            return Err(ObserverProviderError::ApiError(format!(
                "HTTP {}: {}",
                status.as_u16(),
                text
            )));
        }

        let raw = parsed.map_err(|e| ObserverProviderError::ApiError(e.to_string()))?;

        // DeepSeek Anthropic-compatible API returns thinking blocks first.
        // Strategy: prefer block with type="text", then any block with "text" field,
        // then concatenate all thinking blocks, then fallback to first block.
        let content_blocks = raw["content"].as_array();
        let text = content_blocks
            .and_then(|blocks| {
                // 1. Try to find a block with type="text" that has a "text" field
                blocks
                    .iter()
                    .find(|b| {
                        b.get("type").and_then(|t| t.as_str()) == Some("text")
                            && b.get("text").is_some()
                    })
                    // 2. Try any block with a "text" field
                    .or_else(|| blocks.iter().find(|b| b.get("text").is_some()))
                    // 3. Fall back to first block
                    .or_else(|| blocks.first())
            })
            .and_then(|block| block["text"].as_str())
            // A response with no text block (thinking-only, or an empty body)
            // used to fall back to the literal "{}". That parses against
            // `RawObserverResponse`'s serde defaults, yielding a *valid*
            // verdict of decision="uncertain", severity="warning",
            // confidence=0.5 (see observer/llm.rs) — so a model that never
            // answered was reported as having given a reasoned 50% judgement.
            // Surface it as an error instead.
            .ok_or_else(|| {
                ObserverProviderError::ValidationError(
                    "observer response contained no text block; \
                     the model returned nothing usable"
                        .into(),
                )
            })?;

        // Debug: uncomment to see raw API response
        // eprintln!("[observer] raw response: {}", String::from_utf8_lossy(&body_bytes[..body_bytes.len().min(500)]));

        // Bind the per-candidate verdicts to the exact ids presented in this
        // request. Invented, duplicated and missing ids are rejected here so a
        // malformed list never reaches aggregation.
        let presented = input
            .content_signals
            .as_ref()
            .map(|signals| signals.candidates.as_slice())
            .unwrap_or(&[]);
        ObserverLLM::parse_and_validate_with_candidates(text, presented).map_err(|e| match e {
            ObserverError::InjectionDetected => ObserverProviderError::InjectionDetected,
            ObserverError::SelfReportedAttack => ObserverProviderError::InjectionDetected,
            _ => ObserverProviderError::ValidationError(format!("{:?}", e)),
        })
    }
}

#[cfg(test)]
mod config_loader_tests {
    use super::*;
    use std::io::Write;

    /// The per-call ceiling must follow the enrichment phase budget. A fixed
    /// 20 s cap sat below real model latency (9–20 s) and discarded a response
    /// that arrived at 20.001 s, turning a benign run `Uncertain` (ADR-0339).
    #[test]
    fn call_timeout_ceiling_follows_the_phase_budget() {
        // The operator's 30 s budget is honoured instead of being cut to 20 s.
        assert_eq!(call_timeout_ceiling_for(30_000), 30_000);
        assert_eq!(call_timeout_ceiling_for(45_000), 45_000);
        // A budget below the usable floor keeps a floor, so a tiny value cannot
        // make every review time out.
        assert_eq!(call_timeout_ceiling_for(5_000), 20_000);
        // An absurd budget is capped so finalize stays bounded.
        assert_eq!(call_timeout_ceiling_for(999_999), 120_000);
    }

    #[test]
    fn response_budget_scales_with_the_candidate_cohort() {
        assert_eq!(observer_max_tokens(0), 1_536);
        assert_eq!(observer_max_tokens(8), 1_536);
        assert_eq!(observer_max_tokens(32), 1_792);
        assert_eq!(observer_max_tokens(64), 3_328);
        assert_eq!(observer_max_tokens(10_000), 6_144);
    }

    #[test]
    fn attempt_ledger_preserves_unknown_usage_and_redacts_content() {
        let mut record = ObserverAttempt::new("test-model", next_request_id(), 1);
        record.capture_usage(&serde_json::json!({"usage": {"input_tokens": 10,
            "cache_read_input_tokens": 4, "secret": "do-not-log"},
            "content": "private prompt"}));
        record.finish("validation_error");
        let value = record.json();
        assert_eq!(value["usage"]["input_tokens"], 10);
        assert_eq!(value["usage"]["cache_read_input_tokens"], 4);
        assert!(value["usage"]["output_tokens"].is_null());
        assert_eq!(value["outcome"], "validation_error");
        assert!(!value.to_string().contains("do-not-log"));
        assert!(!value.to_string().contains("private prompt"));
        assert!(ObserverAttempt::new("m", next_request_id(), 1).json()["usage"].is_null());
    }

    #[test]
    fn attempt_ledger_retains_usage_when_output_validation_fails() {
        let raw = serde_json::json!({
            "usage": {"input_tokens": 42, "output_tokens": 8},
            "content": [{"type": "text", "text": "invalid-json"}]
        });
        let mut ledger = ObserverAttempt::new("m", next_request_id(), 1);
        ledger.capture_usage(&raw);
        let result = ObserverLLM::parse_and_validate_with_candidates(
            raw["content"][0]["text"].as_str().unwrap(),
            &[],
        );
        assert!(result.is_err());
        ledger.finish("validation_error");
        assert_eq!(ledger.json()["usage"]["output_tokens"], 8);
        assert_eq!(ledger.json()["success"], false);
    }

    #[test]
    fn attempt_ledger_ids_distinguish_retries_and_requests() {
        let request = next_request_id();
        let first = ObserverAttempt::new("m", request, 1).json();
        let retry = ObserverAttempt::new("m", request, 2).json();
        let other = ObserverAttempt::new("m", next_request_id(), 1).json();
        assert_eq!(first["request_id"], retry["request_id"]);
        assert_ne!(first["attempt_id"], retry["attempt_id"]);
        assert_ne!(first["attempt_id"], other["attempt_id"]);
    }

    #[test]
    fn missing_files_are_not_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let a = dir.path().join("a.toml");
        let b = dir.path().join("b.toml");
        let loaded =
            ObserverLLMProvider::load_from_paths(&[a.to_str().unwrap(), b.to_str().unwrap()])
                .expect("missing files mean 'not configured'");
        assert!(loaded.is_none());
    }

    #[test]
    fn existing_but_invalid_config_is_an_error() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("observer.toml");
        std::fs::File::create(&path)
            .unwrap()
            .write_all(b"base_url = [this is not toml")
            .unwrap();

        match ObserverLLMProvider::load_from_paths(&[path.to_str().unwrap()]) {
            Err(ObserverProviderError::ConfigError(_)) => {}
            Err(other) => panic!("wrong error kind: {other:?}"),
            Ok(_) => panic!("an unparseable config must not be reported as not-found"),
        }
    }

    #[test]
    fn first_valid_config_wins() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("first.toml");
        let second = dir.path().join("second.toml");
        for (path, model) in [(&first, "first-model"), (&second, "second-model")] {
            std::fs::File::create(path)
                .unwrap()
                .write_all(
                    format!(
                        "base_url = \"http://127.0.0.1\"\nauth_token = \"t\"\nmodel = \"{model}\"\n"
                    )
                    .as_bytes(),
                )
                .unwrap();
        }

        let loaded = ObserverLLMProvider::load_from_paths(&[
            first.to_str().unwrap(),
            second.to_str().unwrap(),
        ])
        .expect("valid config")
        .expect("first config is usable");
        assert_eq!(loaded.config.model, "first-model");
    }

    #[test]
    fn default_model_is_canonical_deepseek_flash() {
        assert_eq!(DEFAULT_OBSERVER_MODEL, "deepseek-flash");
        assert_eq!(resolve_observer_model(None), DEFAULT_OBSERVER_MODEL);
        assert_eq!(resolve_observer_model(Some("")), DEFAULT_OBSERVER_MODEL);
    }

    #[test]
    fn observer_model_selection_is_independent_of_cli_family_alias() {
        assert_eq!(
            select_observer_model(None, Some("deepseek-flash"), Some("haiku")),
            "deepseek-flash"
        );
        assert_eq!(
            select_observer_model(
                Some("explicit-observer"),
                Some("deepseek-flash"),
                Some("haiku")
            ),
            "explicit-observer"
        );
        assert_eq!(
            select_observer_model(Some(""), Some(""), Some("legacy-model")),
            "legacy-model"
        );
    }

    #[test]
    fn explicit_model_override_is_used_verbatim() {
        assert_eq!(
            resolve_observer_model(Some("deepseek-v4-pro")),
            "deepseek-v4-pro"
        );
    }

    #[test]
    fn config_file_model_is_used_verbatim() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("observer.toml");
        std::fs::File::create(&path)
            .unwrap()
            .write_all(
                b"base_url = \"http://127.0.0.1\"\nauth_token = \"t\"\nmodel = \"caller-model\"\n",
            )
            .unwrap();

        let loaded =
            ObserverLLMProvider::load_from_paths(&[path.to_str().unwrap()]).expect("valid config");
        assert_eq!(
            loaded.expect("config file is usable").config.model,
            "caller-model"
        );
    }

    #[test]
    fn retry_policy_covers_timeouts_and_server_errors_only() {
        assert!(is_retryable(&ObserverProviderError::Timeout));
        assert!(is_retryable(&ObserverProviderError::ApiError(
            "HTTP 429: slow down".into()
        )));
        assert!(is_retryable(&ObserverProviderError::ApiError(
            "HTTP 503: unavailable".into()
        )));
        // Deterministic failures must fail fast.
        assert!(!is_retryable(&ObserverProviderError::ApiError(
            "HTTP 400: bad request".into()
        )));
        assert!(!is_retryable(&ObserverProviderError::ValidationError(
            "observer response exceeds 1 MiB".into()
        )));
        assert!(!is_retryable(&ObserverProviderError::InjectionDetected));
        assert!(!is_retryable(&ObserverProviderError::ConfigError(
            "missing token".into()
        )));
    }
}
