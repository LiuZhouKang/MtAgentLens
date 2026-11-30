// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! Bounded projection of the existing events artifact into run-scoped
//! sessions, request-level facts and an OTLP-shaped span tree.
//!
//! It never changes the artifact and never guesses a request/response pair:
//! when more than one request is outstanding on a capture key the exchange is
//! `ambiguous` and every latency metric stays `None`. Unknown values stay
//! `None`; an observed zero stays `Some(0)`.

use super::ingest::{EventRecord, read_artifact_tail};
use super::model::{
    AgentIdentity, Attribute, Diagnostics, InspectorRow, SessionSummary, Span, SpanEvent,
    SpanStatus, SpansData, StatsData, TrajectoryRow, semantic_kind_for, semantic_kind_for_effect,
};
use super::pricing::{self, UsageTokens};
use crate::framework::agents::{ProcessTable, ProfileSet};
use crate::framework::analyzers::call_observation::{
    CallKind, CallObservation, CallProtocol, CallStatus, RpcId, RpcIdType, ToolCall, is_llm_path,
};
use serde_json::Value;
use sha2::Digest;
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::Path;

const MAX_TRAJECTORY_PER_SESSION: usize = 2_000;
/// Bound on one session's span tree. Pre-order truncation keeps every retained
/// span's ancestors, so the response remains a coherent (partial) tree.
const MAX_SPANS_PER_SESSION: usize = 5_000;
const MAX_INSPECTOR_PER_SESSION: usize = 500;
const NS_PER_MS: u64 = 1_000_000;

#[derive(Debug, Clone)]
struct Proc {
    pid: u32,
    ppid: Option<u32>,
    parent_kernel_start_ns: Option<u64>,
    comm: String,
    start_ns: u64,
    kernel_start_ns: Option<u64>,
    exit_ns: Option<u64>,
    agent: Option<AgentIdentity>,
}

impl Proc {
    fn covers(&self, timestamp_ns: u64) -> bool {
        timestamp_ns >= self.start_ns && self.exit_ns.is_none_or(|exit| timestamp_ns <= exit)
    }
}

/// Sorted lookup over all process instances of one artifact.
///
/// The artifact can reuse one PID for several generations, so a PID alone is
/// not an identity. This index orders instances by `(pid, start_ns)` and
/// answers two questions in `O(log n)`:
///  * which instance is live at a wall-clock time (`covering`), and
///  * which instance is the latest possible parent of a child (`parent_of`).
///
/// It replaces the earlier linear `Vec` scans (hot path) and the
/// first-match-wins selection that mis-attributed children of a reused parent
/// PID to the wrong generation.
#[derive(Debug, Clone)]
struct ProcIndex<'a> {
    sorted: Vec<(u32, u64, &'a Proc)>,
}

impl<'a> ProcIndex<'a> {
    fn new(procs: &'a [&'a Proc]) -> Self {
        let mut sorted: Vec<(u32, u64, &'a Proc)> = procs
            .iter()
            .map(|proc| (proc.pid, proc.start_ns, *proc))
            .collect();
        sorted.sort_unstable_by_key(|(pid, start, _)| (*pid, *start));
        ProcIndex { sorted }
    }

    fn instances_of(&self, pid: u32) -> &[(u32, u64, &'a Proc)] {
        let start = self.sorted.partition_point(|(p, _, _)| *p < pid);
        let end = start + self.sorted[start..].partition_point(|(p, _, _)| *p == pid);
        &self.sorted[start..end]
    }

    /// The instance of `pid` whose lifetime contains `timestamp_ns`, or `None`.
    fn covering(&self, pid: u32, timestamp_ns: u64) -> Option<&'a Proc> {
        let instances = self.instances_of(pid);
        let index = instances.partition_point(|(_, start, _)| *start <= timestamp_ns);
        index
            .checked_sub(1)
            .map(|i| instances[i].2)
            .filter(|proc| proc.covers(timestamp_ns))
    }

    /// The latest parent candidate for `child`: newest generation that started
    /// no later than the child and is still live when the child starts.
    fn parent_of(&self, child: &Proc) -> Option<&'a Proc> {
        let ppid = child.ppid?;
        // A parent is a *different* process. A self-referencing ppid (the
        // artifact says the process is its own parent, which can happen for
        // corrupted or synthetic rows) must never resolve to the child itself
        // or to another generation of the same PID: same-PID instances are
        // reuses of the number, not parents of each other.
        if ppid == child.pid {
            return None;
        }
        let instances = self.instances_of(ppid);
        let bound = instances.partition_point(|(_, start, _)| *start <= child.start_ns);
        // Exact kernel-start match wins when the child names its parent; this
        // is reliable across PID reuse (another generation reuses the number,
        // but the kernel start differs).
        let exact = instances[..bound].iter().rev().find_map(|(_, _, proc)| {
            match (child.parent_kernel_start_ns, proc.kernel_start_ns) {
                (Some(expected), Some(actual)) if expected == actual => Some(*proc),
                _ => None,
            }
        });
        if let Some(proc) = exact {
            return Some(proc);
        }
        instances[..bound]
            .iter()
            .rev()
            .find(|(_, _, proc)| proc.exit_ns.is_none_or(|exit| exit >= child.start_ns))
            .map(|(_, _, proc)| *proc)
    }
}

struct ProcessExit {
    timestamp_ns: u64,
    kernel_start_ns: Option<u64>,
}

#[derive(PartialEq)]
pub struct ProjectedRun {
    pub run_id: String,
    pub sessions: Vec<SessionSummary>,
    pub trajectories: HashMap<String, Vec<TrajectoryRow>>,
    pub stats: HashMap<String, StatsData>,
    pub inspectors: HashMap<String, Vec<InspectorRow>>,
    pub spans: HashMap<String, SpansData>,
    pub diagnostics: Diagnostics,
}

impl std::fmt::Debug for ProjectedRun {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("ProjectedRun")
            .field("run_id", &self.run_id)
            .field("sessions", &self.sessions.len())
            .field("trajectories", &self.trajectories.len())
            .field("spans", &self.spans.len())
            .field("diagnostics", &self.diagnostics)
            .finish()
    }
}

// ── pairing primitives ──────────────────────────────────────────────────────

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum PairKeyKind {
    SslPtr,
    Thread,
}

/// Capture key for one HTTP exchange. `ssl_ptr` is the stable TLS-session
/// discriminator; `(pid, tid)` is the only fallback the artifact offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct PairKey {
    pid: u32,
    value: u64,
    kind: PairKeyKind,
}

impl PairKey {
    fn provenance(self) -> String {
        match self.kind {
            PairKeyKind::SslPtr => format!("http_parser:ssl_ptr={}", self.value),
            PairKeyKind::Thread => {
                format!("http_parser:pid={},tid={}", self.pid, self.value)
            }
        }
    }
}

fn pair_key(event: &EventRecord) -> Option<PairKey> {
    let tls = event.data.get("captured_tls");
    let pid = tls
        .and_then(|tls| tls.get("pid"))
        .and_then(Value::as_u64)
        .and_then(|pid| u32::try_from(pid).ok())
        .unwrap_or(event.pid);
    if pid == 0 {
        return None;
    }
    if let Some(ssl_ptr) = tls
        .and_then(|tls| tls.get("ssl_ptr"))
        .and_then(Value::as_u64)
        .filter(|ssl_ptr| *ssl_ptr != 0)
    {
        return Some(PairKey {
            pid,
            value: ssl_ptr,
            kind: PairKeyKind::SslPtr,
        });
    }
    // Without `ssl_ptr` the thread is the only available discriminator.
    let tid = event.data.get("tid").and_then(Value::as_u64).unwrap_or(0);
    Some(PairKey {
        pid,
        value: tid,
        kind: PairKeyKind::Thread,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExchangePairing {
    Paired,
    Ambiguous,
    Unpaired,
}

impl ExchangePairing {
    fn label(self) -> &'static str {
        match self {
            Self::Paired => "paired",
            Self::Ambiguous => "ambiguous",
            Self::Unpaired => "unpaired",
        }
    }
}

#[derive(Debug, Clone)]
struct RequestRef {
    event_seq: u64,
    timestamp_ns: u64,
    pid: u32,
    provenance: String,
}

#[derive(Debug, Clone)]
struct CompletionRef {
    event_seq: u64,
    event_ts: u64,
    observation: CallObservation,
}

/// One LLM request/response exchange as witnessed by the artifact.
///
/// `requests` holds the request events the completion is attributed to. A
/// paired exchange has exactly one; an ambiguous burst keeps every candidate
/// (so the ambiguity count is the witnessed request count) with no latencies.
#[derive(Debug, Clone)]
struct Exchange {
    session_id: String,
    pid: u32,
    requests: Vec<RequestRef>,
    observations: Vec<CompletionRef>,
    first_content_time: Option<u64>,
    end_ns: Option<u64>,
    pairing: ExchangePairing,
}

impl Exchange {
    fn request_ts(&self) -> Option<u64> {
        self.requests.first().map(|request| request.timestamp_ns)
    }

    fn duration_ns(&self) -> Option<u64> {
        if self.pairing != ExchangePairing::Paired {
            return None;
        }
        self.end_ns?.checked_sub(self.request_ts()?)
    }

    fn duration_ms(&self) -> Option<u64> {
        self.duration_ns().map(|ns| ns / NS_PER_MS)
    }

    fn ttft_ns(&self) -> Option<u64> {
        if self.pairing != ExchangePairing::Paired {
            return None;
        }
        self.first_content_time?.checked_sub(self.request_ts()?)
    }

    fn ttft_ms(&self) -> Option<u64> {
        self.ttft_ns().map(|ns| ns / NS_PER_MS)
    }
}

/// Deterministic synthetic ids: trace ids are 32 hex chars and span ids 16,
/// matching OTLP shapes without pretending to be upstream W3C ids.
fn sha_hex(value: &str) -> String {
    hex::encode(sha2::Sha256::digest(value.as_bytes()))
}

pub fn trace_id_for(session_id: &str) -> String {
    sha_hex(&format!("mtl.trace:{session_id}"))[..32].to_string()
}

fn synthetic_span_id(kind: &str, identity: &str) -> String {
    sha_hex(&format!("mtl.span:{kind}:{identity}"))[..16].to_string()
}

fn session_span_id(session_id: &str) -> String {
    synthetic_span_id("session", session_id)
}

fn request_span_id(session_id: &str, event_seq: u64) -> String {
    synthetic_span_id("request", &format!("{session_id}:{event_seq}"))
}

fn tool_span_id(session_id: &str, exchange_key: u64, position: usize) -> String {
    synthetic_span_id("tool", &format!("{session_id}:{exchange_key}:{position}"))
}

fn dispatch_span_id(session_id: &str, event_seq: u64) -> String {
    synthetic_span_id("dispatch", &format!("{session_id}:{event_seq}"))
}

fn process_span_id(session_id: &str, pid: u32, start_ns: u64) -> String {
    synthetic_span_id("process", &format!("{session_id}:{pid}:{start_ns}"))
}

fn effect_span_id(session_id: &str, event_seq: u64) -> String {
    synthetic_span_id("effect", &format!("{session_id}:{event_seq}"))
}

fn observation_id(event_seq: u64, position: usize) -> String {
    format!("obs-{event_seq}-{position}")
}

// ── observation merging ─────────────────────────────────────────────────────

fn observation_richness(observation: &CallObservation) -> (usize, usize, usize, usize) {
    (
        observation.tool_calls.len(),
        usize::from(observation.output_tokens.is_some())
            + usize::from(observation.input_tokens.is_some()),
        usize::from(observation.model.is_some()),
        observation.finish_reasons.len(),
    )
}

fn richest<'a>(observations: &[&'a CallObservation]) -> &'a CallObservation {
    let mut best = observations[0];
    for observation in observations.iter().skip(1) {
        if observation_richness(observation) > observation_richness(best) {
            best = observation;
        }
    }
    best
}

fn tool_identity(call: &ToolCall) -> String {
    match (&call.id, call.index) {
        (Some(id), _) => format!("id:{id}"),
        (None, Some(index)) => format!("index:{}:{index}", call.name),
        (None, None) => format!(
            "name:{}:{}",
            call.name,
            call.arguments_digest.as_deref().unwrap_or("-")
        ),
    }
}

/// Union of the same provider proposals seen through several observations of
/// one response. Per-identity counts take the maximum, so a duplicate capture
/// never doubles a tool while complementary captures still merge.
fn merge_tool_calls(observations: &[&CallObservation]) -> Vec<ToolCall> {
    let mut maxima: HashMap<String, usize> = HashMap::new();
    for observation in observations {
        let mut local: HashMap<String, usize> = HashMap::new();
        for call in &observation.tool_calls {
            *local.entry(tool_identity(call)).or_default() += 1;
        }
        for (key, count) in local {
            let entry = maxima.entry(key).or_insert(0);
            *entry = (*entry).max(count);
        }
    }
    let mut emitted: HashMap<String, usize> = HashMap::new();
    let mut merged = Vec::new();
    for observation in observations {
        for call in &observation.tool_calls {
            let key = tool_identity(call);
            let seen = emitted.entry(key.clone()).or_default();
            if *seen < *maxima.get(&key).unwrap_or(&0) {
                *seen += 1;
                merged.push(call.clone());
            }
        }
    }
    merged
}

fn merge_tool_names(observations: &[&CallObservation]) -> Vec<String> {
    let mut names = Vec::new();
    for observation in observations {
        for name in &observation.tool_names {
            if !names.iter().any(|existing| existing == name) {
                names.push(name.clone());
            }
        }
    }
    names
}

struct MergedObservation {
    observation: CallObservation,
    tool_calls: Vec<ToolCall>,
    tool_names: Vec<String>,
    first_event_seq: u64,
    last_event_ts: u64,
    error: bool,
}

/// Merge the (at most a handful) observations that describe one provider
/// response: tokens/usage come from the richest capture, never summed.
fn merge_one_response(group: &[&CompletionRef]) -> Option<MergedObservation> {
    if group.is_empty() {
        return None;
    }
    let observations: Vec<&CallObservation> = group
        .iter()
        .map(|completion| &completion.observation)
        .collect();
    let mut merged = richest(&observations).clone();
    for observation in &observations {
        if merged.model.is_none() {
            merged.model = observation.model.clone();
        }
        if merged.response_id.is_none() {
            merged.response_id = observation.response_id.clone();
        }
        if merged.operation.is_none() {
            merged.operation = observation.operation.clone();
        }
        if merged.rpc_id.is_none() {
            merged.rpc_id = observation.rpc_id.clone();
        }
        if merged.input_tokens.is_none() {
            merged.input_tokens = observation.input_tokens;
        }
        if merged.output_tokens.is_none() {
            merged.output_tokens = observation.output_tokens;
        }
        if merged.cache_creation_input_tokens.is_none() {
            merged.cache_creation_input_tokens = observation.cache_creation_input_tokens;
        }
        if merged.cache_read_input_tokens.is_none() {
            merged.cache_read_input_tokens = observation.cache_read_input_tokens;
        }
    }
    merged.streaming = observations.iter().any(|observation| observation.streaming);
    for observation in &observations {
        for reason in &observation.finish_reasons {
            if !merged
                .finish_reasons
                .iter()
                .any(|existing| existing == reason)
            {
                merged.finish_reasons.push(reason.clone());
            }
        }
    }
    let error = observations
        .iter()
        .any(|observation| observation.status == CallStatus::Error);
    if error {
        merged.status = CallStatus::Error;
    }
    merged.tool_calls = merge_tool_calls(&observations);
    merged.tool_names = merge_tool_names(&observations);
    let first_event_seq = group
        .iter()
        .map(|completion| completion.event_seq)
        .min()
        .unwrap_or(0);
    let last_event_ts = group
        .iter()
        .map(|completion| completion.event_ts)
        .max()
        .unwrap_or(0);
    Some(MergedObservation {
        observation: merged,
        tool_calls: merge_tool_calls(
            &group
                .iter()
                .map(|completion| &completion.observation)
                .collect::<Vec<_>>(),
        ),
        tool_names: merge_tool_names(
            &group
                .iter()
                .map(|completion| &completion.observation)
                .collect::<Vec<_>>(),
        ),
        first_event_seq,
        last_event_ts,
        error,
    })
}

fn response_group_key(completion: &CompletionRef) -> String {
    completion
        .observation
        .response_id
        .clone()
        .unwrap_or_else(|| format!("event:{}", completion.event_seq))
}

/// Aggregated, de-duplicated view of one exchange.
///
/// A paired exchange is one provider response observed through at most one
/// `http_parser` response plus one `sse_processor` merged event, so both are
/// merged as one response. An ambiguous burst contains several distinct
/// responses: they are merged per response id and their totals summed, while
/// no per-request attribution is invented.
struct ExchangeView {
    observation: CallObservation,
    tool_calls: Vec<ToolCall>,
    tool_names: Vec<String>,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
    cache_read_input_tokens: Option<u64>,
    error: bool,
    first_event_seq: u64,
    last_event_ts: u64,
}

impl ExchangeView {
    fn build(exchange: &Exchange) -> Option<Self> {
        if exchange.observations.is_empty() {
            return None;
        }
        if exchange.pairing != ExchangePairing::Ambiguous {
            let group: Vec<&CompletionRef> = exchange.observations.iter().collect();
            let merged = merge_one_response(&group)?;
            return Some(Self {
                observation: merged.observation.clone(),
                tool_calls: merged.tool_calls.clone(),
                tool_names: merged.tool_names.clone(),
                input_tokens: merged.observation.input_tokens,
                output_tokens: merged.observation.output_tokens,
                cache_creation_input_tokens: merged.observation.cache_creation_input_tokens,
                cache_read_input_tokens: merged.observation.cache_read_input_tokens,
                error: merged.error,
                first_event_seq: merged.first_event_seq,
                last_event_ts: merged.last_event_ts,
            });
        }

        let mut groups: BTreeMap<String, Vec<&CompletionRef>> = BTreeMap::new();
        for completion in &exchange.observations {
            groups
                .entry(response_group_key(completion))
                .or_default()
                .push(completion);
        }
        let mut merged_groups = Vec::new();
        for group in groups.values() {
            if let Some(merged) = merge_one_response(group) {
                merged_groups.push(merged);
            }
        }
        if merged_groups.is_empty() {
            return None;
        }
        let mut observation = None;
        let mut tool_calls = Vec::new();
        let mut tool_names = Vec::new();
        let mut input_tokens = None;
        let mut output_tokens = None;
        let mut cache_creation = None;
        let mut cache_read = None;
        let mut error = false;
        let mut first_event_seq = u64::MAX;
        let mut last_event_ts = 0;
        for merged in &merged_groups {
            if observation.is_none() {
                observation = Some(merged.observation.clone());
            }
            tool_calls.extend(merged.tool_calls.iter().cloned());
            for name in &merged.tool_names {
                if !tool_names.iter().any(|existing| existing == name) {
                    tool_names.push(name.clone());
                }
            }
            input_tokens = sum_opt(input_tokens, merged.observation.input_tokens);
            output_tokens = sum_opt(output_tokens, merged.observation.output_tokens);
            cache_creation = sum_opt(
                cache_creation,
                merged.observation.cache_creation_input_tokens,
            );
            cache_read = sum_opt(cache_read, merged.observation.cache_read_input_tokens);
            error |= merged.error;
            first_event_seq = first_event_seq.min(merged.first_event_seq);
            last_event_ts = last_event_ts.max(merged.last_event_ts);
        }
        let mut observation = observation?;
        observation.input_tokens = input_tokens;
        observation.output_tokens = output_tokens;
        observation.cache_creation_input_tokens = cache_creation;
        observation.cache_read_input_tokens = cache_read;
        observation.tool_calls = tool_calls.clone();
        observation.tool_names = tool_names.clone();
        if error {
            observation.status = CallStatus::Error;
        }
        Some(Self {
            observation,
            tool_calls,
            tool_names,
            input_tokens,
            output_tokens,
            cache_creation_input_tokens: cache_creation,
            cache_read_input_tokens: cache_read,
            error,
            first_event_seq,
            last_event_ts,
        })
    }

    fn observation_id(&self) -> String {
        observation_id(self.first_event_seq, 0)
    }
}

// ── MCP pairing ─────────────────────────────────────────────────────────────

#[derive(Debug, Clone)]
struct McpRef {
    event_seq: u64,
    event_ts: u64,
    session_id: String,
    pid: u32,
    observation: CallObservation,
}

#[derive(Debug, Clone)]
struct McpDispatchPair {
    request: McpRef,
    response: Option<McpRef>,
    paired: bool,
}

impl McpDispatchPair {
    fn tool_name(&self) -> Option<String> {
        self.request.observation.tool_names.first().cloned()
    }

    fn operation(&self) -> &str {
        self.request.observation.operation.as_deref().unwrap_or("")
    }

    fn is_tool_dispatch(&self) -> bool {
        self.operation() == "tools/call" || !self.request.observation.tool_names.is_empty()
    }

    fn duration_ms(&self) -> Option<u64> {
        if !self.paired {
            return None;
        }
        let response = self.response.as_ref()?;
        response
            .event_ts
            .checked_sub(self.request.event_ts)
            .map(|ns| ns / NS_PER_MS)
    }

    fn interval(&self) -> Option<(u64, u64)> {
        if !self.paired {
            return None;
        }
        let response = self.response.as_ref()?;
        Some((self.request.event_ts, response.event_ts))
    }
}

fn mcp_key(pid: u32, rpc_id: &RpcId) -> String {
    let kind = match rpc_id.r#type {
        RpcIdType::String => "s",
        RpcIdType::Number => "n",
    };
    format!("{pid}:{kind}:{}", rpc_id.value)
}

fn build_mcp_pairs(requests: Vec<McpRef>, responses: Vec<McpRef>) -> Vec<McpDispatchPair> {
    let mut request_groups: BTreeMap<String, Vec<McpRef>> = BTreeMap::new();
    let mut unkeyed_requests = Vec::new();
    for request in requests {
        match request.observation.rpc_id.as_ref() {
            Some(rpc_id) => request_groups
                .entry(mcp_key(request.pid, rpc_id))
                .or_default()
                .push(request),
            None => unkeyed_requests.push(request),
        }
    }
    let mut response_groups: BTreeMap<String, Vec<McpRef>> = BTreeMap::new();
    for response in responses {
        if let Some(rpc_id) = response.observation.rpc_id.as_ref() {
            response_groups
                .entry(mcp_key(response.pid, rpc_id))
                .or_default()
                .push(response);
        }
    }

    let mut pairs = Vec::new();
    for (key, group) in request_groups {
        let responses = response_groups.remove(&key).unwrap_or_default();
        if group.len() == 1 && responses.len() == 1 {
            let request = group.into_iter().next().expect("one request");
            let response = responses.into_iter().next().expect("one response");
            pairs.push(McpDispatchPair {
                request,
                response: Some(response),
                paired: true,
            });
        } else {
            // A missing or duplicated completion pairs nothing: keep every
            // witness unpaired instead of guessing which response belongs where.
            for request in group {
                pairs.push(McpDispatchPair {
                    request,
                    response: None,
                    paired: false,
                });
            }
        }
    }
    for request in unkeyed_requests {
        pairs.push(McpDispatchPair {
            request,
            response: None,
            paired: false,
        });
    }
    pairs
}

// ── projection entry point ──────────────────────────────────────────────────

pub fn project_events(run_id: &str, path: &Path) -> ProjectedRun {
    let read = read_artifact_tail(path);
    if read.events.is_empty() && !path.is_file() {
        return empty_run(run_id, read.diagnostics);
    }
    project_records(run_id, &read.events, read.diagnostics)
}

/// The deterministic projection function. It is the single oracle for the
/// incremental runtime: given the same retained event window it must produce
/// field-identical output (see `runtime` equality tests).
pub(crate) fn project_records(
    run_id: &str,
    events: &[EventRecord],
    mut diagnostics: Diagnostics,
) -> ProjectedRun {
    let profiles = ProfileSet::embedded();
    let mut table = ProcessTable::new();
    let mut procs: Vec<Proc> = Vec::new();
    let mut seen_instances: std::collections::HashSet<(u32, u64)> =
        std::collections::HashSet::new();
    let mut process_exits: HashMap<u32, Vec<ProcessExit>> = HashMap::new();
    for event in events {
        if event.source != "process" {
            continue;
        }
        let Some(data) = event.data.get("data").and_then(Value::as_object) else {
            continue;
        };
        let name = data.get("event").and_then(Value::as_str).unwrap_or("");
        let kernel_start_ns = data.get("start_time_ns").and_then(Value::as_u64);
        if name == "EXIT" {
            if event.timestamp_ns != 0 {
                process_exits
                    .entry(event.pid)
                    .or_default()
                    .push(ProcessExit {
                        timestamp_ns: event.timestamp_ns,
                        kernel_start_ns: kernel_start_ns.filter(|&start| start != 0),
                    });
            }
            continue;
        }
        if name != "EXEC" && name != "PROCESS_SNAPSHOT" {
            continue;
        }
        let _ = table.observe(&event.data);
        let ppid = data
            .get("ppid")
            .and_then(Value::as_u64)
            .and_then(|ppid| u32::try_from(ppid).ok());
        let start_ns = match kernel_start_ns {
            Some(start) => crate::framework::core::timestamp::process_start_on_capture_clock(
                start,
                event.timestamp_ns,
                data.get("timestamp").and_then(Value::as_u64),
            ),
            None => event.timestamp_ns,
        };
        let comm = data
            .get("comm")
            .and_then(Value::as_str)
            .unwrap_or(&event.comm)
            .to_string();
        let agent = table
            .resolve(event.pid, &event.comm, event.timestamp_ns, profiles)
            .filter(|agent| agent.depth == 0)
            .map(agent_identity);
        let proc = Proc {
            pid: event.pid,
            ppid,
            parent_kernel_start_ns: data
                .get("parent_start_time_ns")
                .and_then(Value::as_u64)
                .filter(|&start| start != 0),
            comm,
            start_ns,
            kernel_start_ns: kernel_start_ns.filter(|&start| start != 0),
            exit_ns: None,
            agent,
        };
        // The artifact already de-duplicated events from the same instance, so
        // an identical start time means we are reading a snapshot of an already
        // known instance, not a new one. Keep seen-instances in a set: the
        // linear `Vec` scan made a many-instance artifact quadratic in the hot
        // path (~2s for 20k instances), this lookup is O(1).
        if seen_instances.insert((proc.pid, proc.start_ns)) {
            procs.push(proc);
        }
    }
    for (pid, exits) in &mut process_exits {
        exits.sort_unstable_by_key(|exit| exit.timestamp_ns);
        let instances: Vec<&mut Proc> = procs.iter_mut().filter(|p| p.pid == *pid).collect();
        for proc in instances {
            let candidates =
                &exits[exits.partition_point(|exit| exit.timestamp_ns < proc.start_ns)..];
            // Prefer an exact instance match. Older artifacts may lack the kernel
            // start on either side, so keep the earliest time-compatible fallback.
            let mut fallback = None;
            for exit in candidates {
                match (proc.kernel_start_ns, exit.kernel_start_ns) {
                    (Some(start), Some(other)) if start == other => {
                        proc.exit_ns = Some(exit.timestamp_ns);
                        break;
                    }
                    (Some(_), Some(_)) => continue,
                    _ => {
                        fallback.get_or_insert(exit.timestamp_ns);
                    }
                }
            }
            proc.exit_ns = proc.exit_ns.or(fallback);
        }
    }

    // Root = agent process without an agent ancestor. Resolve every instance's
    // ancestor answer once (memoized), instead of re-walking each chain per
    // process (quadratic for deep process trees).
    let proc_refs: Vec<&Proc> = procs.iter().collect();
    let index = ProcIndex::new(&proc_refs);
    let resolution = resolve_roots(&procs, &index);
    let mut roots: Vec<Proc> = procs
        .iter()
        .filter(|proc| {
            proc.agent.is_some()
                && !resolution
                    .has_agent
                    .get(&(proc.pid, proc.start_ns))
                    .copied()
                    .unwrap_or(false)
        })
        .cloned()
        .collect();
    roots.sort_by_key(|proc| (proc.start_ns, proc.pid));
    let fallback = roots.is_empty();

    let mut proc_session: HashMap<(u32, u64), String> = HashMap::new();
    for proc in &procs {
        if let Some(Some(root)) = resolution.root.get(&(proc.pid, proc.start_ns)) {
            proc_session.insert((proc.pid, proc.start_ns), session_id(root));
        }
    }

    let session_for = |pid, timestamp_ns| {
        index
            .covering(pid, timestamp_ns)
            .and_then(|proc| proc_session.get(&(proc.pid, proc.start_ns)))
            .map_or("run", String::as_str)
    };
    let mut session_events: HashMap<&str, Vec<usize>> = HashMap::new();
    for (index, event) in events.iter().enumerate() {
        // System-wide samples do not establish a run session.
        if event.pid != 0 {
            session_events
                .entry(session_for(event.pid, event.timestamp_ns))
                .or_default()
                .push(index);
        }
    }
    let mut needs_run_session = fallback
        || session_events.contains_key("run")
        || procs
            .iter()
            .any(|p| !proc_session.contains_key(&(p.pid, p.start_ns)));
    let (exchanges, mcp_requests, mcp_responses) = pair_events(events, session_for, &process_exits);
    let mcp_pairs = build_mcp_pairs(mcp_requests, mcp_responses);
    // An observed exchange can fall back to the run even without a PID.
    needs_run_session |= exchanges
        .iter()
        .any(|exchange| exchange.session_id == "run");

    let mut sessions: BTreeMap<String, SessionSummary> = BTreeMap::new();
    for root in &roots {
        let id = session_id(root);
        sessions.insert(
            id.clone(),
            SessionSummary {
                session_id: id,
                derivation: "agent_root".to_string(),
                root_pid: Some(root.pid),
                root_start_ns: Some(root.start_ns),
                agent: root.agent.clone(),
                started_at_ns: Some(root.start_ns),
                ..empty_session(run_id)
            },
        );
    }
    if needs_run_session {
        sessions.insert(
            "run".to_string(),
            SessionSummary {
                session_id: "run".to_string(),
                derivation: "run".to_string(),
                started_at_ns: diagnostics.window_start_ns,
                ..empty_session(run_id)
            },
        );
    }

    let mut trajectories: HashMap<String, Vec<TrajectoryRow>> = HashMap::new();
    let mut inspectors: HashMap<String, Vec<InspectorRow>> = HashMap::new();
    let mut stats: HashMap<String, StatsData> = HashMap::new();
    let mut spans_by_session: HashMap<String, SpansData> = HashMap::new();

    // Bucket each contributor by session once. The per-session projection loop
    // used to re-scan the whole `procs`/`exchanges`/`mcp_pairs` lists for every
    // session, which is quadratic when an artifact has many sessions (one
    // process row per instance -> ~20k sessions -> ~400M filter visits).
    let mut procs_by_session: HashMap<&str, Vec<&Proc>> = HashMap::new();
    for proc in &procs {
        let sid = proc_session
            .get(&(proc.pid, proc.start_ns))
            .map_or("run", String::as_str);
        procs_by_session.entry(sid).or_default().push(proc);
    }
    let mut exchanges_by_session: HashMap<&str, Vec<&Exchange>> = HashMap::new();
    for exchange in &exchanges {
        exchanges_by_session
            .entry(exchange.session_id.as_str())
            .or_default()
            .push(exchange);
    }
    let mut pairs_by_session: HashMap<&str, Vec<&McpDispatchPair>> = HashMap::new();
    for pair in &mcp_pairs {
        pairs_by_session
            .entry(pair.request.session_id.as_str())
            .or_default()
            .push(pair);
    }
    let session_ids: Vec<String> = sessions.keys().cloned().collect();
    // Map each session id to its agent root once. The per-session loop used to
    // call `root_agent` (a linear scan over all roots with a `session_id`
    // string-format per candidate) for every session; with one root per process
    // instance this was quadratic (~20k roots × ~20k sessions = ~400M string
    // formats measured at ~8.4s on the proc-only artifact).
    let mut agent_by_session: HashMap<String, &AgentIdentity> = HashMap::with_capacity(roots.len());
    for root in &roots {
        let sid = session_id(root);
        agent_by_session.insert(sid, root.agent.as_ref().expect("root has agent"));
    }
    for session_id in session_ids {
        let Some(summary) = sessions.get_mut(&session_id) else {
            continue;
        };
        let event_indices = session_events
            .remove(session_id.as_str())
            .unwrap_or_default();
        let session_exchanges: &[&Exchange] = exchanges_by_session
            .get(session_id.as_str())
            .map_or(&[], Vec::as_slice);
        let session_dispatches: &[&McpDispatchPair] = pairs_by_session
            .get(session_id.as_str())
            .map_or(&[], Vec::as_slice);
        let session_procs: &[&Proc] = procs_by_session
            .get(session_id.as_str())
            .map_or(&[], Vec::as_slice);

        let mut metrics = SessionMetrics::default();
        accumulate_metrics(&mut metrics, session_exchanges, session_dispatches);

        let context = SessionContext {
            run_id,
            session_id: &session_id,
            events,
            event_indices: &event_indices,
            exchanges: session_exchanges,
            dispatches: session_dispatches,
            procs: session_procs,
        };
        let effect_rows = build_trajectory_rows(&context, summary, &mut inspectors);
        trajectories.insert(session_id.clone(), effect_rows);

        // The session profile (S0/S1) and wall clock must be final before the
        // span tree consumes them.
        finalize_session_summary(summary, &metrics, &SpanMetrics::default());
        let profile = summary.profile.clone();
        let agent = agent_by_session.get(&session_id).copied().cloned();
        let (spans_data, span_metrics) = build_spans(&context, &profile, summary, agent.as_ref());
        summary.spans = spans_data.spans.len() as u64;
        summary.memory_reads = spans_data
            .spans
            .iter()
            .filter(|span| span.semantic_kind == "memory_read")
            .count() as u64;
        summary.memory_writes = spans_data
            .spans
            .iter()
            .filter(|span| span.semantic_kind == "memory_write")
            .count() as u64;
        summary.memory_targets = spans_data
            .spans
            .iter()
            .filter_map(|span| {
                span.attributes
                    .iter()
                    .find(|attribute| attribute.key == "mtl.memory.target_digest")
                    .and_then(|attribute| attribute.value.string_value.clone())
            })
            .collect::<std::collections::BTreeSet<_>>()
            .len() as u64;
        summary.reasoning_requests = spans_data
            .spans
            .iter()
            .filter(|span| {
                span.attributes
                    .iter()
                    .any(|attribute| attribute.key == "mtl.reasoning.chars")
            })
            .count() as u64;
        summary.reasoning_tokens = spans_data
            .spans
            .iter()
            .filter_map(|span| {
                span.attributes
                    .iter()
                    .find(|attribute| attribute.key == "mtl.reasoning.tokens")
                    .and_then(|attribute| attribute.value.int_value.as_deref())
                    .and_then(|value| value.parse::<u64>().ok())
            })
            .sum();
        summary.reasoning_chars = spans_data
            .spans
            .iter()
            .filter_map(|span| {
                span.attributes
                    .iter()
                    .find(|attribute| attribute.key == "mtl.reasoning.chars")
                    .and_then(|attribute| attribute.value.int_value.as_deref())
                    .and_then(|value| value.parse::<u64>().ok())
            })
            .sum();
        spans_by_session.insert(session_id.clone(), spans_data);
        stats.insert(session_id.clone(), stats_from_metrics(summary, &metrics));
        let diagnostics = &mut diagnostics;
        diagnostics.requests_total += metrics.requests;
        diagnostics.requests_paired += metrics.paired;
        diagnostics.requests_ambiguous += metrics.ambiguous;
        diagnostics.requests_unpaired += metrics.unpaired;
        diagnostics.tools_proposed += metrics.tool_calls;
        diagnostics.tools_dispatched += metrics.tools_dispatched;
        diagnostics.tools_paired += metrics.tools_paired;
        diagnostics.ttft_requests += metrics.ttft_requests;
        diagnostics.unattributed_effects += span_metrics.unattributed_effects;
        diagnostics.open_spans += span_metrics.open_spans;
        diagnostics.spans_truncated |= span_metrics.spans_truncated;
    }

    for session in sessions.values_mut() {
        if let Some(rows) = trajectories.get_mut(&session.session_id) {
            rows.sort_by_key(|row| (row.timestamp_ns, row.row_id.clone()));
            if rows.len() > MAX_TRAJECTORY_PER_SESSION {
                rows.drain(..rows.len() - MAX_TRAJECTORY_PER_SESSION);
            }
        }
        if let Some(rows) = inspectors.get_mut(&session.session_id) {
            rows.sort_by_key(|row| row.seq);
            if rows.len() > MAX_INSPECTOR_PER_SESSION {
                rows.truncate(MAX_INSPECTOR_PER_SESSION);
            }
        }
    }

    diagnostics.pairing = pairing_label(
        diagnostics.requests_total,
        diagnostics.requests_paired,
        diagnostics.requests_ambiguous,
    )
    .to_string();

    let mut session_list: Vec<SessionSummary> = sessions.into_values().collect();
    session_list.sort_by(|left, right| {
        right
            .started_at_ns
            .unwrap_or(0)
            .cmp(&left.started_at_ns.unwrap_or(0))
    });

    ProjectedRun {
        run_id: run_id.to_string(),
        sessions: session_list,
        trajectories,
        stats,
        inspectors,
        spans: spans_by_session,
        diagnostics,
    }
}

/// Pair HTTP request/completion events exactly as contract §7 describes.
fn pair_events<'a>(
    events: &[EventRecord],
    session_for: impl Fn(u32, u64) -> &'a str,
    process_exits: &HashMap<u32, Vec<ProcessExit>>,
) -> (Vec<Exchange>, Vec<McpRef>, Vec<McpRef>) {
    #[derive(Default)]
    struct KeyState {
        outstanding: VecDeque<RequestRef>,
        last_exchange: Option<usize>,
    }

    let mut exchanges: Vec<Exchange> = Vec::new();
    let mut states: HashMap<(PairKey, usize, &str), KeyState> = HashMap::new();
    // Use event time because different producers may publish out of order.
    let scoped_key = |key: PairKey, timestamp_ns, session_id| {
        let exits_before = process_exits.get(&key.pid).map_or(0, |exits| {
            exits.partition_point(|exit| exit.timestamp_ns <= timestamp_ns)
        });
        (key, exits_before, session_id)
    };
    let mut mcp_requests = Vec::new();
    let mut mcp_responses = Vec::new();

    for event in events {
        let session_id = session_for(event.pid, event.timestamp_ns);
        let data = event.data.get("data").and_then(Value::as_object);
        let message_type = data
            .and_then(|data| data.get("message_type"))
            .and_then(Value::as_str)
            .unwrap_or("");

        // Collect MCP observations independently of the HTTP pairing key.
        if let Some(observations) = data
            .and_then(|data| data.get("call_observations"))
            .and_then(Value::as_array)
        {
            for value in observations {
                let Ok(observation) = serde_json::from_value::<CallObservation>(value.clone())
                else {
                    continue;
                };
                match observation.kind {
                    CallKind::McpRequest => mcp_requests.push(McpRef {
                        event_seq: event.seq,
                        event_ts: event.timestamp_ns,
                        session_id: session_id.to_owned(),
                        pid: event.pid,
                        observation,
                    }),
                    CallKind::McpResponse => mcp_responses.push(McpRef {
                        event_seq: event.seq,
                        event_ts: event.timestamp_ns,
                        session_id: session_id.to_owned(),
                        pid: event.pid,
                        observation,
                    }),
                    _ => {}
                }
            }
        }

        let Some(key) = pair_key(event) else {
            // `pid=0` events cannot be paired. An LLM response without a key
            // is still an unpaired observed exchange, never a paired one.
            collect_orphan_observation(&mut exchanges, event, session_id);
            continue;
        };

        if event.source == "http_parser" && message_type == "request" {
            let path = data
                .and_then(|data| data.get("path"))
                .and_then(Value::as_str);
            if !is_llm_path(path) {
                // MCP/other HTTP requests do not start an LLM exchange; their
                // JSON-RPC observations pair by (pid, rpc_id) instead.
                continue;
            }
            let state = states
                .entry(scoped_key(key, event.timestamp_ns, session_id))
                .or_default();
            state.last_exchange = None;
            state.outstanding.push_back(RequestRef {
                event_seq: event.seq,
                timestamp_ns: event.timestamp_ns,
                pid: event.pid,
                provenance: key.provenance(),
            });
            continue;
        }

        let llm_observations: Vec<CallObservation> = data
            .and_then(|data| data.get("call_observations"))
            .and_then(Value::as_array)
            .map(|observations| {
                observations
                    .iter()
                    .filter_map(|value| {
                        serde_json::from_value::<CallObservation>(value.clone()).ok()
                    })
                    .filter(|observation| observation.kind == CallKind::LlmResponse)
                    .collect()
            })
            .unwrap_or_default();
        if llm_observations.is_empty() {
            continue;
        }

        let first_content_time = data
            .and_then(|data| data.get("first_content_time"))
            .and_then(Value::as_u64);
        let response_end_time = data
            .and_then(|data| data.get("end_time_ns"))
            .and_then(Value::as_u64)
            .unwrap_or(event.timestamp_ns);
        let state = states
            .entry(scoped_key(key, event.timestamp_ns, session_id))
            .or_default();

        // A second completion on the same key with no new request between is a
        // supplement of the same exchange (http_parser + sse_processor views).
        if let Some(index) = state.last_exchange {
            let exchange = &mut exchanges[index];
            exchange.end_ns = Some(
                exchange
                    .end_ns
                    .map_or(response_end_time, |end| end.max(response_end_time)),
            );
            if exchange.first_content_time.is_none() {
                exchange.first_content_time = first_content_time;
            }
            push_completions(exchange, event, llm_observations);
            continue;
        }

        match state.outstanding.len() {
            0 => {
                // Response without a witnessed request: unpaired, never paired.
                let index = exchanges.len();
                let mut exchange = Exchange {
                    session_id: session_id.to_owned(),
                    pid: event.pid,
                    requests: Vec::new(),
                    observations: Vec::new(),
                    first_content_time,
                    end_ns: Some(response_end_time),
                    pairing: ExchangePairing::Unpaired,
                };
                push_completions(&mut exchange, event, llm_observations);
                exchanges.push(exchange);
                state.last_exchange = Some(index);
            }
            1 => {
                let request = state.outstanding.pop_front().expect("one request");
                let index = exchanges.len();
                let mut exchange = Exchange {
                    session_id: session_id.to_owned(),
                    pid: event.pid,
                    requests: vec![request],
                    observations: Vec::new(),
                    first_content_time,
                    end_ns: Some(response_end_time),
                    pairing: ExchangePairing::Paired,
                };
                push_completions(&mut exchange, event, llm_observations);
                exchanges.push(exchange);
                state.last_exchange = Some(index);
            }
            _ => {
                // More than one outstanding request: nothing can be attributed.
                let requests: Vec<RequestRef> = state.outstanding.drain(..).collect();
                let index = exchanges.len();
                let mut exchange = Exchange {
                    session_id: session_id.to_owned(),
                    pid: event.pid,
                    requests,
                    observations: Vec::new(),
                    first_content_time,
                    end_ns: Some(response_end_time),
                    pairing: ExchangePairing::Ambiguous,
                };
                push_completions(&mut exchange, event, llm_observations);
                exchanges.push(exchange);
                state.last_exchange = Some(index);
            }
        }
    }

    // Requests never closed by a completion stay unpaired (and open).
    for state in states.values_mut() {
        for request in state.outstanding.drain(..) {
            exchanges.push(Exchange {
                session_id: session_for(request.pid, request.timestamp_ns).to_owned(),
                pid: request.pid,
                requests: vec![request],
                observations: Vec::new(),
                first_content_time: None,
                end_ns: None,
                pairing: ExchangePairing::Unpaired,
            });
        }
    }

    (exchanges, mcp_requests, mcp_responses)
}

fn push_completions(
    exchange: &mut Exchange,
    event: &EventRecord,
    observations: Vec<CallObservation>,
) {
    for observation in observations {
        exchange.observations.push(CompletionRef {
            event_seq: event.seq,
            event_ts: event.timestamp_ns,
            observation,
        });
    }
}

fn collect_orphan_observation(
    exchanges: &mut Vec<Exchange>,
    event: &EventRecord,
    session_id: &str,
) {
    if event.source != "http_parser" && event.source != "sse_processor" {
        return;
    }
    let observations: Vec<CallObservation> = event
        .data
        .get("data")
        .and_then(|data| data.get("call_observations"))
        .and_then(Value::as_array)
        .map(|observations| {
            observations
                .iter()
                .filter_map(|value| serde_json::from_value::<CallObservation>(value.clone()).ok())
                .filter(|observation| observation.kind == CallKind::LlmResponse)
                .collect()
        })
        .unwrap_or_default();
    if observations.is_empty() {
        return;
    }
    let mut exchange = Exchange {
        session_id: session_id.to_string(),
        pid: event.pid,
        requests: Vec::new(),
        observations: Vec::new(),
        first_content_time: event
            .data
            .get("data")
            .and_then(|data| data.get("first_content_time"))
            .and_then(Value::as_u64),
        end_ns: Some(event.timestamp_ns),
        pairing: ExchangePairing::Unpaired,
    };
    push_completions(&mut exchange, event, observations);
    exchanges.push(exchange);
}

// ── session metrics ─────────────────────────────────────────────────────────

#[derive(Default)]
struct SessionMetrics {
    requests: u64,
    paired: u64,
    ambiguous: u64,
    unpaired: u64,
    llm_ns: Option<u64>,
    ttft_ns: Option<u64>,
    ttft_requests: u64,
    decode_ns: Option<u64>,
    decode_tokens: Option<u64>,
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    cache_read: Option<u64>,
    cache_write: Option<u64>,
    prompt_total: Option<u64>,
    tool_calls: u64,
    errors: u64,
    model: Option<String>,
    tool_sum_ns: Option<u64>,
    tool_union_ns: Option<u64>,
    tools_paired: u64,
    tools_dispatched: u64,
    /// Sum of list-price estimates over priced requests (never billed cost).
    cost_micros: Option<u64>,
    cost_priced_requests: u64,
    cost_currency: Option<String>,
    cost_kind: Option<String>,
    cost_price_version: Option<String>,
}

fn accumulate_metrics(
    metrics: &mut SessionMetrics,
    exchanges: &[&Exchange],
    dispatches: &[&McpDispatchPair],
) {
    for exchange in exchanges {
        let view = ExchangeView::build(exchange);
        match exchange.pairing {
            ExchangePairing::Paired => {
                metrics.requests += 1;
                metrics.paired += 1;
                if let Some(duration_ns) = exchange.duration_ns() {
                    metrics.llm_ns = sum_opt(metrics.llm_ns, Some(duration_ns));
                }
                if let Some(ttft_ns) = exchange.ttft_ns() {
                    metrics.ttft_ns = sum_opt(metrics.ttft_ns, Some(ttft_ns));
                    metrics.ttft_requests += 1;
                }
                if let (Some(first_content), Some(end), Some(view)) =
                    (exchange.first_content_time, exchange.end_ns, view.as_ref())
                {
                    if let Some(decode_ns) = end.checked_sub(first_content) {
                        metrics.decode_ns = sum_opt(metrics.decode_ns, Some(decode_ns));
                        metrics.decode_tokens =
                            sum_opt(metrics.decode_tokens, view.observation.output_tokens);
                    }
                }
                if let Some(view) = view.as_ref() {
                    absorb_tokens(metrics, view);
                    absorb_cost(metrics, exchange, view);
                    metrics.tool_calls += view.tool_calls.len() as u64;
                    if view.error {
                        metrics.errors += 1;
                    }
                    if metrics.model.is_none() {
                        metrics.model = view.observation.model.clone();
                    }
                }
            }
            ExchangePairing::Ambiguous => {
                let count = exchange.requests.len().max(1) as u64;
                metrics.requests += count;
                metrics.ambiguous += count;
                if let Some(view) = view.as_ref() {
                    absorb_tokens(metrics, view);
                    metrics.tool_calls += view.tool_calls.len() as u64;
                    if view.error {
                        metrics.errors += 1;
                    }
                    if metrics.model.is_none() {
                        metrics.model = view.observation.model.clone();
                    }
                }
            }
            ExchangePairing::Unpaired => {
                let count = exchange.requests.len().max(1) as u64;
                metrics.requests += count;
                metrics.unpaired += count;
                if let Some(view) = view.as_ref() {
                    absorb_tokens(metrics, view);
                    absorb_cost(metrics, exchange, view);
                    metrics.tool_calls += view.tool_calls.len() as u64;
                    if view.error {
                        metrics.errors += 1;
                    }
                    if metrics.model.is_none() {
                        metrics.model = view.observation.model.clone();
                    }
                }
            }
        }
    }

    let mut intervals = Vec::new();
    for dispatch in dispatches {
        if !dispatch.is_tool_dispatch() {
            continue;
        }
        metrics.tools_dispatched += 1;
        if dispatch.paired {
            metrics.tools_paired += 1;
        }
        if dispatch.paired
            && let Some(response) = dispatch.response.as_ref()
            && let Some(duration_ns) = response.event_ts.checked_sub(dispatch.request.event_ts)
        {
            metrics.tool_sum_ns = sum_opt(metrics.tool_sum_ns, Some(duration_ns));
        }
        if let Some(interval) = dispatch.interval() {
            intervals.push(interval);
        }
    }
    metrics.tool_union_ns = union_duration_ns(intervals);
}

fn absorb_tokens(metrics: &mut SessionMetrics, view: &ExchangeView) {
    metrics.input_tokens = sum_opt(metrics.input_tokens, view.input_tokens);
    metrics.output_tokens = sum_opt(metrics.output_tokens, view.output_tokens);
    metrics.cache_read = sum_opt(metrics.cache_read, view.cache_read_input_tokens);
    metrics.cache_write = sum_opt(metrics.cache_write, view.cache_creation_input_tokens);
    metrics.prompt_total = sum_opt(
        metrics.prompt_total,
        normalized_prompt_total(&view.observation),
    );
}

/// Accumulate one priced request. `cost_kind` is always the labelled
/// list-price estimate; the priced-request count is the coverage denominator.
fn absorb_cost(metrics: &mut SessionMetrics, exchange: &Exchange, view: &ExchangeView) {
    let Some(estimate) = exchange_list_price(exchange, view) else {
        return;
    };
    metrics.cost_micros = sum_opt(metrics.cost_micros, Some(estimate.total_micros));
    metrics.cost_priced_requests += 1;
    if metrics.cost_currency.is_none() {
        metrics.cost_currency = Some(estimate.currency.clone());
    }
    if metrics.cost_kind.is_none() {
        metrics.cost_kind = Some(pricing::COST_KIND_LIST_PRICE.to_string());
    }
    if metrics.cost_price_version.is_none() {
        metrics.cost_price_version = Some(estimate.price_version.clone());
    }
}

fn union_duration_ns(mut intervals: Vec<(u64, u64)>) -> Option<u64> {
    if intervals.is_empty() {
        return None;
    }
    intervals.sort_by_key(|interval| interval.0);
    let mut total = 0u64;
    let mut current = intervals[0];
    for (start, end) in intervals.into_iter().skip(1) {
        if start <= current.1 {
            current.1 = current.1.max(end);
        } else {
            total = total.saturating_add(current.1.saturating_sub(current.0));
            current = (start, end);
        }
    }
    total = total.saturating_add(current.1.saturating_sub(current.0));
    Some(total)
}

#[derive(Default)]
struct SpanMetrics {
    /// Set when the pre-order tree exceeded MAX_SPANS_PER_SESSION.
    spans_truncated: bool,
    open_spans: u64,
    unattributed_effects: u64,
}

fn pairing_label(total: u64, paired: u64, ambiguous: u64) -> &'static str {
    if total == 0 {
        "unavailable"
    } else if ambiguous > 0 {
        "ambiguous"
    } else if paired == total {
        "paired"
    } else {
        "partial"
    }
}

fn empty_session(run_id: &str) -> SessionSummary {
    SessionSummary {
        session_id: String::new(),
        run_id: run_id.to_string(),
        derivation: "agent_root".to_string(),
        profile: "S0".to_string(),
        agent: None,
        root_pid: None,
        root_start_ns: None,
        started_at_ns: None,
        ended_at_ns: None,
        wall_ms: None,
        status: "observed".to_string(),
        requests: 0,
        llm_ms: None,
        tool_sum_ms: None,
        ttft_avg_ms: None,
        ttft_requests: 0,
        pairing: "unavailable".to_string(),
        spans: 0,
        input_tokens: None,
        output_tokens: None,
        cache_read_tokens: None,
        cache_write_tokens: None,
        model: None,
        tool_calls: 0,
        errors: 0,
        processes: 0,
        files: 0,
        network: 0,
        memory_reads: 0,
        memory_writes: 0,
        memory_targets: 0,
        reasoning_chars: 0,
        reasoning_requests: 0,
        reasoning_tokens: 0,
        cost_micros: None,
        cost_currency: None,
        cost_kind: None,
        cost_price_version: None,
    }
}

fn finalize_session_summary(
    summary: &mut SessionSummary,
    metrics: &SessionMetrics,
    span_metrics: &SpanMetrics,
) {
    summary.requests = metrics.requests;
    summary.llm_ms = sum_to_ms(metrics.llm_ns);
    summary.tool_sum_ms = sum_to_ms(metrics.tool_sum_ns);
    summary.ttft_requests = metrics.ttft_requests;
    summary.ttft_avg_ms = match (metrics.ttft_ns, metrics.ttft_requests) {
        (Some(total), count) if count > 0 => Some(total / count / NS_PER_MS),
        _ => None,
    };
    summary.input_tokens = metrics.input_tokens;
    summary.output_tokens = metrics.output_tokens;
    summary.cache_read_tokens = metrics.cache_read;
    summary.cache_write_tokens = metrics.cache_write;
    summary.model = metrics.model.clone();
    summary.tool_calls = metrics.tool_calls;
    summary.errors = metrics.errors;
    summary.cost_micros = metrics.cost_micros;
    summary.cost_currency = metrics.cost_currency.clone();
    summary.cost_kind = metrics.cost_kind.clone();
    summary.cost_price_version = metrics.cost_price_version.clone();
    summary.pairing =
        pairing_label(metrics.requests, metrics.paired, metrics.ambiguous).to_string();
    if summary.errors > 0 {
        summary.status = "error".to_string();
    } else if summary.requests > 0 {
        summary.status = "completed".to_string();
    }
    if metrics.requests > 0 || metrics.tools_dispatched > 0 {
        summary.profile = "S1".to_string();
    }
    if summary.started_at_ns.is_some() && summary.ended_at_ns.is_some() {
        summary.wall_ms = summary
            .started_at_ns
            .zip(summary.ended_at_ns)
            .and_then(|(start, end)| end.checked_sub(start).map(|ns| ns / NS_PER_MS));
    }
    let _ = span_metrics;
}

fn stats_from_metrics(summary: &SessionSummary, metrics: &SessionMetrics) -> StatsData {
    let cache_hit_rate = match (metrics.cache_read, metrics.prompt_total) {
        (Some(read), Some(total)) if total > 0 => Some((read as f64 / total as f64).min(1.0)),
        _ => None,
    };
    StatsData {
        requests: metrics.requests,
        paired_requests: metrics.paired,
        ambiguous_requests: metrics.ambiguous,
        unpaired_requests: metrics.unpaired,
        llm_ms: sum_to_ms(metrics.llm_ns),
        tool_sum_ms: sum_to_ms(metrics.tool_sum_ns),
        tool_union_ms: sum_to_ms(metrics.tool_union_ns),
        ttft_sum_ms: sum_to_ms(metrics.ttft_ns),
        ttft_requests: metrics.ttft_requests,
        decode_ms: sum_to_ms(metrics.decode_ns),
        decode_tokens: metrics.decode_tokens,
        input_tokens: metrics.input_tokens,
        output_tokens: metrics.output_tokens,
        cache_read_tokens: metrics.cache_read,
        cache_write_tokens: metrics.cache_write,
        prompt_total_tokens: metrics.prompt_total,
        cache_hit_rate,
        wall_ms: summary.wall_ms,
        derivation: if metrics.paired > 0 {
            "request_paired".to_string()
        } else {
            "request_only".to_string()
        },
        model: metrics.model.clone(),
        cost_micros: metrics.cost_micros,
        cost_currency: metrics.cost_currency.clone(),
        cost_kind: metrics.cost_kind.clone(),
        cost_price_version: metrics.cost_price_version.clone(),
        cost_priced_requests: metrics.cost_priced_requests,
    }
}

// ── trajectory rows ─────────────────────────────────────────────────────────

struct SessionContext<'a> {
    run_id: &'a str,
    session_id: &'a str,
    events: &'a [EventRecord],
    event_indices: &'a [usize],
    exchanges: &'a [&'a Exchange],
    dispatches: &'a [&'a McpDispatchPair],
    procs: &'a [&'a Proc],
}

fn build_trajectory_rows(
    context: &SessionContext<'_>,
    summary: &mut SessionSummary,
    inspectors: &mut HashMap<String, Vec<InspectorRow>>,
) -> Vec<TrajectoryRow> {
    let SessionContext {
        session_id,
        events,
        event_indices,
        exchanges,
        dispatches,
        procs: session_procs,
        ..
    } = *context;
    let root_span = session_span_id(session_id);
    let mut rows = Vec::new();
    // One process can have several generations; the *latest* agent identity is
    // the best default for rows that only carry a PID. Precompute once instead
    // of scanning the process list for every effect row.
    let mut agent_by_pid: HashMap<u32, AgentIdentity> = HashMap::new();
    for proc in session_procs.iter().rev() {
        if let Some(agent) = proc.agent.clone() {
            agent_by_pid.entry(proc.pid).or_insert(agent);
        }
    }
    let agent_for = |pid: u32| -> Option<AgentIdentity> {
        agent_by_pid
            .get(&pid)
            .cloned()
            .or_else(|| summary.agent.clone())
    };

    let processes: ProcIndex<'_> = ProcIndex::new(session_procs);

    let linked = link_dispatches(session_id, exchanges, dispatches);

    // Effects and inspector rows come from the raw artifact events.
    for index in event_indices {
        let event = &events[*index];
        let Some(data) = event.data.get("data").and_then(Value::as_object) else {
            continue;
        };
        let name = data.get("event").and_then(Value::as_str).unwrap_or("");
        let ts = event.timestamp_ns;
        summary.started_at_ns = Some(summary.started_at_ns.map_or(ts, |start| start.min(ts)));
        summary.ended_at_ns = Some(summary.ended_at_ns.map_or(ts, |end| end.max(ts)));

        let rows_for_session = inspectors.entry(session_id.to_string()).or_default();
        if rows_for_session.len() < MAX_INSPECTOR_PER_SESSION {
            rows_for_session.push(InspectorRow {
                seq: event.seq,
                kind: if name.is_empty() {
                    event.source.clone()
                } else {
                    format!("{}:{}", event.source, name)
                },
                timestamp_ns: ts,
                pid: event.pid,
                comm: event.comm.clone(),
                summary: summarize(event, data),
                raw: event.data.clone(),
            });
        }

        if event.source != "file_access"
            && !name.starts_with("NETWORK_")
            && !matches!(name, "EXEC" | "PROCESS_SNAPSHOT")
        {
            continue;
        }
        let process_span = process_parent_span(session_id, event.pid, ts, &processes);
        let dispatch_window = unique_dispatch_window(session_id, event.pid, ts, dispatches);
        let (parent_span_id, basis) = match (&dispatch_window, &process_span) {
            (Some(span), _) => (Some(span.clone()), "pid_dispatch_window"),
            (None, Some(span)) => (Some(span.clone()), "pid_process"),
            (None, None) => (Some(root_span.clone()), "unattributed"),
        };

        if event.source == "file_access" {
            summary.files += 1;
            let target = data
                .get("filepath")
                .and_then(Value::as_str)
                .unwrap_or("file");
            rows.push(TrajectoryRow {
                row_id: format!("{session_id}-{}", effect_span_id(session_id, event.seq)),
                kind: "effect".to_string(),
                timestamp_ns: ts,
                end_timestamp_ns: None,
                duration_ms: None,
                ttft_ms: None,
                parent_span_id,
                pairing: None,
                tool_call_id: None,
                provenance: Some(format!("file_access:pid={},basis={basis}", event.pid)),
                status: data
                    .get("risk_level")
                    .and_then(Value::as_str)
                    .unwrap_or("observed")
                    .to_string(),
                title: format!(
                    "file {}",
                    data.get("access_type")
                        .and_then(Value::as_str)
                        .unwrap_or("open")
                ),
                detail: Some(target.to_string()),
                model: None,
                input_tokens: None,
                output_tokens: None,
                tool_name: None,
                agent: agent_for(event.pid),
                span_id: effect_span_id(session_id, event.seq),
                cost_micros: None,
                cost_currency: None,
                cost_kind: None,
                cost_price_version: None,
            });
        } else if name.starts_with("NETWORK_") {
            summary.network += 1;
            let target = data
                .get("net_op")
                .and_then(Value::as_object)
                .map(|net| {
                    let host = net.get("host").and_then(Value::as_str).unwrap_or("?");
                    match net.get("port").and_then(Value::as_u64) {
                        Some(port) => format!("{host}:{port}"),
                        None => host.to_string(),
                    }
                })
                .unwrap_or_else(|| "network".to_string());
            rows.push(TrajectoryRow {
                row_id: format!("{session_id}-{}", effect_span_id(session_id, event.seq)),
                kind: "effect".to_string(),
                timestamp_ns: ts,
                end_timestamp_ns: None,
                duration_ms: None,
                ttft_ms: None,
                parent_span_id,
                pairing: None,
                tool_call_id: None,
                provenance: Some(format!("process:pid={},basis={basis}", event.pid)),
                status: data
                    .get("outcome")
                    .and_then(Value::as_str)
                    .unwrap_or("unknown")
                    .to_string(),
                title: name.to_ascii_lowercase(),
                detail: Some(target),
                model: None,
                input_tokens: None,
                output_tokens: None,
                tool_name: None,
                agent: agent_for(event.pid),
                span_id: effect_span_id(session_id, event.seq),
                cost_micros: None,
                cost_currency: None,
                cost_kind: None,
                cost_price_version: None,
            });
        } else if name == "EXEC" || name == "PROCESS_SNAPSHOT" {
            summary.processes += 1;
            rows.push(TrajectoryRow {
                row_id: format!("{session_id}-{}", effect_span_id(session_id, event.seq)),
                kind: "effect".to_string(),
                timestamp_ns: ts,
                end_timestamp_ns: None,
                duration_ms: None,
                ttft_ms: None,
                parent_span_id: Some(process_span.clone().unwrap_or_else(|| root_span.clone())),
                pairing: None,
                tool_call_id: None,
                provenance: Some(format!(
                    "process:pid={},basis={}",
                    event.pid,
                    if process_span.is_some() {
                        "pid_process"
                    } else {
                        "unattributed"
                    }
                )),
                status: "observed".to_string(),
                title: format!("process {}", name.to_ascii_lowercase()),
                detail: data
                    .get("filename")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                model: None,
                input_tokens: None,
                output_tokens: None,
                tool_name: None,
                agent: agent_for(event.pid),
                span_id: effect_span_id(session_id, event.seq),
                cost_micros: None,
                cost_currency: None,
                cost_kind: None,
                cost_price_version: None,
            });
        }
    }

    // Request, tool proposal and MCP dispatch rows come from pairing facts.
    for exchange in exchanges {
        let view = ExchangeView::build(exchange);
        let request_key = exchange
            .requests
            .first()
            .map_or(0, |request| request.event_seq);
        let orphan = exchange.requests.is_empty();
        let request_timestamp = exchange
            .request_ts()
            .unwrap_or_else(|| exchange.end_ns.unwrap_or(0));

        if orphan {
            let timestamp = exchange.end_ns.unwrap_or(0);
            let (parent, _) =
                request_parent_span(session_id, exchange.pid, timestamp, &processes, &root_span);
            rows.push(request_row(
                session_id,
                exchange,
                view.as_ref(),
                None,
                summary.agent.clone(),
                parent,
            ));
        } else {
            for request in &exchange.requests {
                let (parent, _) = request_parent_span(
                    session_id,
                    request.pid,
                    request.timestamp_ns,
                    &processes,
                    &root_span,
                );
                rows.push(request_row(
                    session_id,
                    exchange,
                    view.as_ref(),
                    Some(request),
                    summary.agent.clone(),
                    parent,
                ));
            }
        }

        if let Some(view) = view.as_ref() {
            for (position, call) in view.tool_calls.iter().enumerate() {
                let span_id = tool_span_id(session_id, request_key, position);
                let parent = if exchange.pairing == ExchangePairing::Paired
                    && !exchange.requests.is_empty()
                {
                    Some(request_span_id(session_id, exchange.requests[0].event_seq))
                } else {
                    Some(root_span.clone())
                };
                rows.push(TrajectoryRow {
                    row_id: format!("{session_id}-{span_id}"),
                    kind: "tool_proposed".to_string(),
                    timestamp_ns: view.last_event_ts.max(request_timestamp),
                    end_timestamp_ns: None,
                    duration_ms: None,
                    ttft_ms: None,
                    parent_span_id: parent,
                    pairing: None,
                    tool_call_id: call.id.clone(),
                    provenance: Some(format!(
                        "provider:{}",
                        protocol_label(view.observation.protocol)
                    )),
                    status: "proposed".to_string(),
                    title: format!("tool proposed: {}", call.name),
                    detail: None,
                    model: view.observation.model.clone(),
                    input_tokens: None,
                    output_tokens: None,
                    tool_name: Some(call.name.clone()),
                    agent: summary.agent.clone(),
                    span_id,
                    cost_micros: None,
                    cost_currency: None,
                    cost_kind: None,
                    cost_price_version: None,
                });
            }
        }
    }

    for dispatch in dispatches {
        if !dispatch.is_tool_dispatch() {
            continue;
        }
        let span_id = dispatch_span_id(session_id, dispatch.request.event_seq);
        let linked_span = linked.get(&span_id).cloned();
        let tool_name = dispatch
            .tool_name()
            .unwrap_or_else(|| "tools/call".to_string());
        let status = dispatch
            .response
            .as_ref()
            .map(|response| status_label(response.observation.status))
            .unwrap_or("observed");
        let end = dispatch.response.as_ref().map(|response| response.event_ts);
        rows.push(TrajectoryRow {
            row_id: format!("{session_id}-{span_id}"),
            kind: "tool_dispatched".to_string(),
            timestamp_ns: dispatch.request.event_ts,
            end_timestamp_ns: end,
            duration_ms: dispatch.duration_ms(),
            ttft_ms: None,
            parent_span_id: Some(linked_span.unwrap_or_else(|| root_span.clone())),
            pairing: None,
            tool_call_id: linked
                .get(&span_id)
                .and_then(|_| proposal_tool_id(session_id, exchanges, dispatch)),
            provenance: Some(format!(
                "mcp:rpc_id={}",
                dispatch
                    .request
                    .observation
                    .rpc_id
                    .as_ref()
                    .map(|rpc| rpc.value.clone())
                    .unwrap_or_else(|| "-".to_string())
            )),
            status: status.to_string(),
            title: format!("mcp {tool_name}"),
            detail: None,
            model: None,
            input_tokens: None,
            output_tokens: None,
            tool_name: Some(tool_name),
            agent: summary.agent.clone(),
            span_id,
            cost_micros: None,
            cost_currency: None,
            cost_kind: None,
            cost_price_version: None,
        });
    }

    rows
}

fn request_row(
    session_id: &str,
    exchange: &Exchange,
    view: Option<&ExchangeView>,
    request: Option<&RequestRef>,
    agent: Option<AgentIdentity>,
    parent_span_id: String,
) -> TrajectoryRow {
    let request_key = request.map_or(0, |request| request.event_seq);
    let span_id = request_span_id(session_id, request_key);
    let pairing = exchange.pairing.label();
    let provenance = request
        .map(|request| request.provenance.clone())
        .unwrap_or_else(|| "http_parser:response_only".to_string());
    let timestamp_ns = request
        .map(|request| request.timestamp_ns)
        .unwrap_or_else(|| exchange.end_ns.unwrap_or(0));
    let cost = view.and_then(|view| exchange_list_price(exchange, view));
    let (status, title, detail, model, input_tokens, output_tokens) = match view {
        Some(view) => (
            status_label(view.observation.status).to_string(),
            format!(
                "{} {}",
                protocol_label(view.observation.protocol),
                view.observation.model.as_deref().unwrap_or("")
            )
            .trim()
            .to_string(),
            Some(view.tool_names.join(", ")).filter(|value| !value.is_empty()),
            view.observation.model.clone(),
            // Per-request token attribution is only witnessed when the
            // exchange is paired or a single unpaired response.
            if exchange.pairing == ExchangePairing::Ambiguous {
                None
            } else {
                view.input_tokens
            },
            if exchange.pairing == ExchangePairing::Ambiguous {
                None
            } else {
                view.output_tokens
            },
        ),
        None => (
            "observed".to_string(),
            "request".to_string(),
            None,
            None,
            None,
            None,
        ),
    };
    TrajectoryRow {
        row_id: format!("{session_id}-{span_id}"),
        kind: "request".to_string(),
        timestamp_ns,
        end_timestamp_ns: exchange
            .end_ns
            .filter(|_| exchange.pairing == ExchangePairing::Paired),
        duration_ms: exchange.duration_ms(),
        ttft_ms: exchange.ttft_ms(),
        parent_span_id: Some(parent_span_id),
        pairing: Some(pairing.to_string()),
        tool_call_id: None,
        provenance: Some(provenance),
        status,
        title,
        detail,
        model,
        input_tokens,
        output_tokens,
        tool_name: None,
        agent,
        span_id,
        cost_micros: cost.as_ref().map(|estimate| estimate.total_micros),
        cost_currency: cost.as_ref().map(|estimate| estimate.currency.clone()),
        cost_kind: cost
            .as_ref()
            .map(|_| pricing::COST_KIND_LIST_PRICE.to_string()),
        cost_price_version: cost.as_ref().map(|estimate| estimate.price_version.clone()),
    }
}

/// Parent of a request span: the same-pid process span when the request
/// timestamp falls inside the witnessed process lifetime, otherwise the
/// session root (the HTTP pairing witness still holds, it just has no local
/// process lane).
fn process_parent_span(
    session_id: &str,
    pid: u32,
    timestamp_ns: u64,
    processes: &ProcIndex<'_>,
) -> Option<String> {
    let proc = processes.covering(pid, timestamp_ns)?;
    Some(process_span_id(session_id, proc.pid, proc.start_ns))
}

fn request_parent_span(
    session_id: &str,
    pid: u32,
    timestamp_ns: u64,
    processes: &ProcIndex<'_>,
    root_span: &str,
) -> (String, &'static str) {
    match process_parent_span(session_id, pid, timestamp_ns, processes) {
        Some(span) => (span, "pid_process"),
        None => (root_span.to_string(), "http_pairing"),
    }
}

/// Link a dispatch to a proposal only when both sides carry a canonical
/// arguments digest and that digest (with the tool name) is unique within the
/// session. Never by name alone.
fn link_dispatches(
    session_id: &str,
    exchanges: &[&Exchange],
    dispatches: &[&McpDispatchPair],
) -> HashMap<String, String> {
    let mut proposal_counts: HashMap<(String, String), usize> = HashMap::new();
    let mut proposals: HashMap<(String, String), String> = HashMap::new();
    for exchange in exchanges {
        let Some(view) = ExchangeView::build(exchange) else {
            continue;
        };
        let request_key = exchange
            .requests
            .first()
            .map_or(0, |request| request.event_seq);
        for (position, call) in view.tool_calls.iter().enumerate() {
            let Some(digest) = call.arguments_digest.as_ref() else {
                continue;
            };
            let key = (digest.clone(), call.name.clone());
            *proposal_counts.entry(key.clone()).or_default() += 1;
            proposals
                .entry(key)
                .or_insert_with(|| tool_span_id(session_id, request_key, position));
        }
    }
    let mut dispatch_counts: HashMap<(String, String), usize> = HashMap::new();
    for dispatch in dispatches {
        let Some(digest) = dispatch.request.observation.arguments_digest.as_ref() else {
            continue;
        };
        let Some(name) = dispatch.tool_name() else {
            continue;
        };
        *dispatch_counts.entry((digest.clone(), name)).or_default() += 1;
    }
    let mut linked = HashMap::new();
    for dispatch in dispatches {
        let Some(digest) = dispatch.request.observation.arguments_digest.as_ref() else {
            continue;
        };
        let Some(name) = dispatch.tool_name() else {
            continue;
        };
        let key = (digest.clone(), name);
        if proposal_counts.get(&key) == Some(&1)
            && dispatch_counts.get(&key) == Some(&1)
            && let Some(proposal) = proposals.get(&key)
        {
            linked.insert(
                dispatch_span_id(session_id, dispatch.request.event_seq),
                proposal.clone(),
            );
        }
    }
    linked
}

fn proposal_tool_id(
    session_id: &str,
    exchanges: &[&Exchange],
    dispatch: &McpDispatchPair,
) -> Option<String> {
    let digest = dispatch.request.observation.arguments_digest.as_ref()?;
    let name = dispatch.tool_name()?;
    let mut found = None;
    let mut count = 0;
    for exchange in exchanges {
        let Some(view) = ExchangeView::build(exchange) else {
            continue;
        };
        let _ = session_id;
        for call in &view.tool_calls {
            if call.arguments_digest.as_deref() == Some(digest.as_str()) && call.name == name {
                count += 1;
                found = call.id.clone();
            }
        }
    }
    (count == 1).then_some(found).flatten()
}

fn unique_dispatch_window(
    session_id: &str,
    pid: u32,
    timestamp_ns: u64,
    dispatches: &[&McpDispatchPair],
) -> Option<String> {
    let mut matches = dispatches.iter().filter(|dispatch| {
        dispatch.request.pid == pid
            && dispatch
                .interval()
                .is_some_and(|(start, end)| timestamp_ns >= start && timestamp_ns <= end)
    });
    let first = matches.next()?;
    if matches.next().is_some() {
        return None;
    }
    Some(dispatch_span_id(session_id, first.request.event_seq))
}

// ── span tree ───────────────────────────────────────────────────────────────

fn build_spans(
    context: &SessionContext<'_>,
    profile: &str,
    summary: &SessionSummary,
    agent: Option<&AgentIdentity>,
) -> (SpansData, SpanMetrics) {
    let SessionContext {
        run_id,
        session_id,
        events,
        event_indices,
        exchanges,
        dispatches,
        procs: session_procs,
    } = *context;
    let trace_id = trace_id_for(session_id);
    let root_span = session_span_id(session_id);
    let mut metrics = SpanMetrics::default();
    let mut spans: Vec<Span> = Vec::new();
    let mut root_attributes = common_attributes(run_id, session_id, profile);
    root_attributes.push(Attribute::string("mtl.span.kind", "session"));
    root_attributes.push(Attribute::string(
        "mtl.session.derivation",
        summary.derivation.clone(),
    ));
    if let Some(agent) = agent {
        root_attributes.push(Attribute::string("mtl.agent.local_id", agent.id.clone()));
        root_attributes.push(Attribute::string("mtl.agent.name", agent.name.clone()));
    }
    let root_start = summary.started_at_ns.or(summary.root_start_ns).unwrap_or(0);
    let root_end = summary.ended_at_ns;
    spans.push(Span {
        trace_id: trace_id.clone(),
        span_id: root_span.clone(),
        parent_span_id: None,
        name: agent.map_or_else(
            || "session".to_string(),
            |agent| format!("{} · session", agent.name),
        ),
        kind: "INTERNAL".to_string(),
        semantic_kind: semantic_kind_for("session").to_string(),
        start_time_ns: root_start,
        end_time_ns: root_end,
        duration_ms: duration_ms(root_start, root_end),
        status: if root_end.is_some() {
            SpanStatus::ok()
        } else {
            SpanStatus::unset()
        },
        attributes: root_attributes,
        events: Vec::new(),
        mtl_observation_id: None,
        open: root_end.is_none(),
    });

    let processes: ProcIndex<'_> = ProcIndex::new(session_procs);
    let span_context = SpanContext {
        trace_id: &trace_id,
        run_id,
        session_id,
        profile,
    };

    // Request and provider proposal spans.
    for exchange in exchanges {
        let view = ExchangeView::build(exchange);
        let request_key = exchange
            .requests
            .first()
            .map_or(0, |request| request.event_seq);
        let orphan = exchange.requests.is_empty();
        let request_timestamp = exchange
            .request_ts()
            .unwrap_or_else(|| exchange.end_ns.unwrap_or(0));

        if orphan {
            let span_id = request_span_id(session_id, request_key);
            let (parent, basis) = request_parent_span(
                session_id,
                exchange.pid,
                request_timestamp,
                &processes,
                &root_span,
            );
            spans.push(request_span(
                &span_context,
                &span_id,
                exchange,
                view.as_ref(),
                request_timestamp,
                parent,
                basis,
            ));
        } else {
            for request in &exchange.requests {
                let span_id = request_span_id(session_id, request.event_seq);
                let (parent, basis) = request_parent_span(
                    session_id,
                    request.pid,
                    request.timestamp_ns,
                    &processes,
                    &root_span,
                );
                spans.push(request_span(
                    &span_context,
                    &span_id,
                    exchange,
                    view.as_ref(),
                    request.timestamp_ns,
                    parent,
                    basis,
                ));
            }
        }

        if let Some(view) = view.as_ref() {
            for (position, call) in view.tool_calls.iter().enumerate() {
                let span_id = tool_span_id(session_id, request_key, position);
                let request_span = if exchange.pairing == ExchangePairing::Paired
                    && !exchange.requests.is_empty()
                {
                    Some(request_span_id(session_id, exchange.requests[0].event_seq))
                } else {
                    None
                };
                let mut attributes = common_attributes(run_id, session_id, profile);
                attributes.push(Attribute::string("mtl.span.kind", "tool_proposed"));
                attributes.push(Attribute::string(
                    "mtl.link.basis",
                    if request_span.is_some() {
                        "request_paired"
                    } else {
                        "unlinked"
                    },
                ));
                attributes.push(Attribute::string("gen_ai.tool.name", call.name.clone()));
                if let Some(id) = call.id.as_ref() {
                    attributes.push(Attribute::string("gen_ai.tool.call.id", id.clone()));
                }
                let event_ts = view.last_event_ts.max(request_timestamp);
                spans.push(Span {
                    trace_id: trace_id.clone(),
                    span_id,
                    parent_span_id: request_span.or_else(|| Some(root_span.clone())),
                    name: call.name.clone(),
                    kind: "INTERNAL".to_string(),
                    semantic_kind: semantic_kind_for("tool_proposed").to_string(),
                    start_time_ns: event_ts,
                    end_time_ns: None,
                    duration_ms: None,
                    status: SpanStatus::unset(),
                    attributes,
                    events: Vec::new(),
                    mtl_observation_id: Some(view.observation_id()),
                    open: false,
                });
            }
        }
    }

    // Process spans (pid ancestry witnessed by the artifact).
    for proc in session_procs {
        let span_id = process_span_id(session_id, proc.pid, proc.start_ns);
        let mut attributes = common_attributes(run_id, session_id, profile);
        attributes.push(Attribute::string("mtl.span.kind", "process"));
        attributes.push(Attribute::int("process.pid", u64::from(proc.pid)));
        attributes.push(Attribute::string(
            "process.executable.name",
            proc.comm.clone(),
        ));
        attributes.push(Attribute::string("mtl.link.basis", "pid_ancestry"));
        spans.push(Span {
            trace_id: trace_id.clone(),
            span_id,
            parent_span_id: Some(root_span.clone()),
            name: proc.comm.clone(),
            kind: "INTERNAL".to_string(),
            semantic_kind: semantic_kind_for("process").to_string(),
            start_time_ns: proc.start_ns,
            end_time_ns: proc.exit_ns,
            duration_ms: duration_ms(proc.start_ns, proc.exit_ns),
            status: if proc.exit_ns.is_some() {
                SpanStatus::ok()
            } else {
                SpanStatus::unset()
            },
            attributes,
            events: Vec::new(),
            mtl_observation_id: None,
            open: proc.exit_ns.is_none(),
        });
    }

    // MCP dispatch spans, linked only through a unique arguments digest.
    let linked = link_dispatches(session_id, exchanges, dispatches);
    for dispatch in dispatches {
        if !dispatch.is_tool_dispatch() {
            continue;
        }
        let span_id = dispatch_span_id(session_id, dispatch.request.event_seq);
        let linked_span = linked.get(&span_id).cloned();
        let tool_name = dispatch
            .tool_name()
            .unwrap_or_else(|| "tools/call".to_string());
        let mut attributes = common_attributes(run_id, session_id, profile);
        attributes.push(Attribute::string("mtl.span.kind", "tool_dispatched"));
        attributes.push(Attribute::string(
            "mtl.link.basis",
            if linked_span.is_some() {
                "args_digest"
            } else {
                "unlinked"
            },
        ));
        attributes.push(Attribute::string("mtl.protocol.family", "mcp"));
        attributes.push(Attribute::string("gen_ai.tool.name", tool_name.clone()));
        if let Some(rpc_id) = dispatch.request.observation.rpc_id.as_ref() {
            attributes.push(Attribute::string(
                "rpc.jsonrpc.request_id",
                rpc_id.value.clone(),
            ));
        }
        let end = dispatch.response.as_ref().map(|response| response.event_ts);
        let mut events = Vec::new();
        if let Some(response) = dispatch.response.as_ref() {
            events.push(SpanEvent {
                name: "mcp.response".to_string(),
                time_ns: response.event_ts,
                attributes: Vec::new(),
            });
        }
        spans.push(Span {
            trace_id: trace_id.clone(),
            span_id: span_id.clone(),
            parent_span_id: Some(linked_span.unwrap_or_else(|| root_span.clone())),
            name: tool_name,
            kind: "CLIENT".to_string(),
            semantic_kind: semantic_kind_for("tool_dispatched").to_string(),
            start_time_ns: dispatch.request.event_ts,
            end_time_ns: end,
            duration_ms: duration_ms(dispatch.request.event_ts, end),
            status: dispatch
                .response
                .as_ref()
                .map_or_else(SpanStatus::unset, |response| {
                    match response.observation.status {
                        CallStatus::Error => SpanStatus::error(None),
                        CallStatus::Completed => SpanStatus::ok(),
                        CallStatus::Observed | CallStatus::Incomplete => SpanStatus::unset(),
                    }
                }),
            attributes,
            events,
            mtl_observation_id: Some(observation_id(dispatch.request.event_seq, 0)),
            open: end.is_none(),
        });
    }

    // Effect spans: file/network effects, parented by witness only.
    for index in event_indices {
        let event = &events[*index];
        let Some(data) = event.data.get("data").and_then(Value::as_object) else {
            continue;
        };
        let name = data.get("event").and_then(Value::as_str).unwrap_or("");
        let (kind, title, outcome) = if event.source == "file_access" {
            ("file", "file access", outcome_label(name))
        } else if name.starts_with("NETWORK_") {
            ("network", "network call", network_outcome(data))
        } else {
            continue;
        };
        let filepath = data.get("filepath").and_then(Value::as_str);
        let access_type = data.get("access_type").and_then(Value::as_str);
        let memory_target_digest = filepath
            .filter(|path| crate::telemetry::model::is_agent_memory_path(path))
            .map(|path| hex::encode(sha2::Sha256::digest(path.as_bytes())));
        let span_id = effect_span_id(session_id, event.seq);
        let dispatch_window =
            unique_dispatch_window(session_id, event.pid, event.timestamp_ns, dispatches);
        let process_span =
            process_parent_span(session_id, event.pid, event.timestamp_ns, &processes);
        let (parent_span, basis) = match (&dispatch_window, &process_span) {
            (Some(span), _) => (span.clone(), "pid_dispatch_window"),
            (None, Some(span)) => (span.clone(), "pid_process"),
            (None, None) => {
                metrics.unattributed_effects += 1;
                (root_span.clone(), "unattributed")
            }
        };
        let mut attributes = common_attributes(run_id, session_id, profile);
        attributes.push(Attribute::string("mtl.span.kind", kind));
        attributes.push(Attribute::string("mtl.effect.kind", kind));
        attributes.push(Attribute::string("mtl.effect.outcome", outcome));
        attributes.push(Attribute::string("mtl.link.basis", basis));
        if let Some(digest) = memory_target_digest.as_ref() {
            // Correlation without disclosure: same memory file -> same digest.
            attributes.push(Attribute::string(
                "mtl.memory.target_digest",
                digest.clone(),
            ));
        }
        spans.push(Span {
            trace_id: trace_id.clone(),
            span_id,
            parent_span_id: Some(parent_span),
            name: title.to_string(),
            kind: "INTERNAL".to_string(),
            semantic_kind: semantic_kind_for_effect(kind, filepath, access_type, name).to_string(),
            start_time_ns: event.timestamp_ns,
            end_time_ns: None,
            duration_ms: None,
            status: match outcome {
                "success" => SpanStatus::ok(),
                "failure" => SpanStatus::error(None),
                _ => SpanStatus::unset(),
            },
            attributes,
            events: Vec::new(),
            mtl_observation_id: Some(observation_id(event.seq, 0)),
            open: false,
        });
    }

    metrics.open_spans = spans.iter().filter(|span| span.open).count() as u64;
    let mut ordered = pre_order_spans(spans, &root_span);
    if ordered.len() > MAX_SPANS_PER_SESSION {
        ordered.truncate(MAX_SPANS_PER_SESSION);
        metrics.spans_truncated = true;
    }
    (
        SpansData {
            trace_id,
            spans: ordered,
        },
        metrics,
    )
}

struct SpanContext<'a> {
    trace_id: &'a str,
    run_id: &'a str,
    session_id: &'a str,
    profile: &'a str,
}

fn request_span(
    context: &SpanContext<'_>,
    span_id: &str,
    exchange: &Exchange,
    view: Option<&ExchangeView>,
    start_time_ns: u64,
    parent_span_id: String,
    link_basis: &str,
) -> Span {
    let SpanContext {
        trace_id,
        run_id,
        session_id,
        profile,
        ..
    } = *context;
    let mut attributes = common_attributes(run_id, session_id, profile);
    attributes.push(Attribute::string("mtl.span.kind", "request"));
    attributes.push(Attribute::string("mtl.pairing", exchange.pairing.label()));
    attributes.push(Attribute::string("mtl.link.basis", link_basis));
    if let Some(view) = view {
        let observation = &view.observation;
        attributes.push(Attribute::string(
            "mtl.protocol.family",
            protocol_label(observation.protocol),
        ));
        if let Some(model) = observation.model.as_ref() {
            attributes.push(Attribute::string("gen_ai.request.model", model.clone()));
            attributes.push(Attribute::string("gen_ai.response.model", model.clone()));
        }
        if let Some(response_id) = observation.response_id.as_ref() {
            attributes.push(Attribute::string("gen_ai.response.id", response_id.clone()));
        }
        if let Some(operation) = observation.operation.as_ref() {
            attributes.push(Attribute::string(
                "gen_ai.operation.name",
                operation.clone(),
            ));
        }
        if let Some(tokens) = observation.input_tokens {
            attributes.push(Attribute::int("gen_ai.usage.input_tokens", tokens));
        }
        if let Some(tokens) = observation.output_tokens {
            attributes.push(Attribute::int("gen_ai.usage.output_tokens", tokens));
        }
        if let Some(reasoning_chars) = observation.reasoning_chars
            && reasoning_chars > 0
        {
            attributes.push(Attribute::int("mtl.reasoning.chars", reasoning_chars));
        }
        if let Some(reasoning_tokens) = observation.reasoning_tokens
            && reasoning_tokens > 0
        {
            attributes.push(Attribute::int("mtl.reasoning.tokens", reasoning_tokens));
        }
        if !observation.finish_reasons.is_empty() {
            // OpenTelemetry GenAI semconv: `finish_reasons` is `string[]`.
            // A comma-joined string loses the boundary whenever a reason can
            // contain a comma and cannot be parsed by a compliant consumer.
            attributes.push(Attribute::string_array(
                "gen_ai.response.finish_reasons",
                observation.finish_reasons.iter().cloned(),
            ));
        }
    }
    let mut events = Vec::new();
    if let Some(first_content) = exchange.first_content_time {
        events.push(SpanEvent {
            name: "first_content_token".to_string(),
            time_ns: first_content,
            attributes: Vec::new(),
        });
    }
    if let Some(reasoning_chars) = view
        .and_then(|view| view.observation.reasoning_chars)
        .filter(|chars| *chars > 0)
    {
        // A volume witness, not a duration: attach it to the request's close
        // (or start when unclosed) so the trace events panel can show it
        // without inventing a reasoning start/end span.
        events.push(SpanEvent {
            name: "reasoning".to_string(),
            time_ns: exchange.end_ns.unwrap_or(start_time_ns),
            attributes: vec![Attribute::int("mtl.reasoning.chars", reasoning_chars)],
        });
    }
    let end = exchange
        .end_ns
        .filter(|_| exchange.pairing == ExchangePairing::Paired);
    let name = match view {
        Some(view) => view.observation.model.as_ref().map_or_else(
            || "LLM request".to_string(),
            |model| format!("{model} · {}", protocol_label(view.observation.protocol)),
        ),
        None => "LLM request (unclosed)".to_string(),
    };
    Span {
        trace_id: trace_id.to_string(),
        span_id: span_id.to_string(),
        parent_span_id: Some(parent_span_id),
        name,
        kind: "CLIENT".to_string(),
        semantic_kind: semantic_kind_for("request").to_string(),
        start_time_ns,
        end_time_ns: end,
        duration_ms: duration_ms(start_time_ns, end),
        status: view.map_or_else(SpanStatus::unset, |view| match view.observation.status {
            CallStatus::Error => SpanStatus::error(None),
            CallStatus::Completed => SpanStatus::ok(),
            CallStatus::Observed | CallStatus::Incomplete => SpanStatus::unset(),
        }),
        attributes,
        events,
        mtl_observation_id: view.map(|view| view.observation_id()),
        open: exchange.pairing == ExchangePairing::Unpaired && exchange.end_ns.is_none(),
    }
}

fn common_attributes(run_id: &str, session_id: &str, profile: &str) -> Vec<Attribute> {
    vec![
        Attribute::string("service.name", "mtagentlens"),
        Attribute::string("mtl.run.id", run_id),
        Attribute::string("mtl.session.id", session_id),
        Attribute::string("mtl.profile", profile),
        Attribute::bool("mtl.synthetic_ids", true),
    ]
}

fn duration_ms(start: u64, end: Option<u64>) -> Option<u64> {
    end.and_then(|end| end.checked_sub(start).map(|ns| ns / NS_PER_MS))
}

fn pre_order_spans(spans: Vec<Span>, root_span: &str) -> Vec<Span> {
    // Index every span id once so parent-existence and root lookup are O(1)
    // instead of a full scan per span (the old inner `spans.iter().any(..)`
    // made a 20k-span session quadratic, ~4e8 parent comparisons).
    let id_to_index: HashMap<&str, usize> = spans
        .iter()
        .enumerate()
        .map(|(index, span)| (span.span_id.as_str(), index))
        .collect();
    let mut by_parent: HashMap<String, Vec<usize>> = HashMap::new();
    let mut unreachable = Vec::new();
    for (index, span) in spans.iter().enumerate() {
        match span.parent_span_id.as_ref() {
            Some(parent) if id_to_index.contains_key(parent.as_str()) => {
                by_parent.entry(parent.clone()).or_default().push(index);
            }
            _ => {
                if span.span_id != root_span {
                    unreachable.push(index);
                }
            }
        }
    }
    for children in by_parent.values_mut() {
        children.sort_by_key(|index| (spans[*index].start_time_ns, spans[*index].span_id.clone()));
    }
    let mut order = Vec::new();
    let root_index = id_to_index.get(root_span).copied();
    let mut visited = vec![false; spans.len()];
    if let Some(root_index) = root_index {
        let mut stack = vec![root_index];
        while let Some(index) = stack.pop() {
            if visited[index] {
                continue;
            }
            visited[index] = true;
            order.push(index);
            if let Some(children) = by_parent.get(&spans[index].span_id) {
                for child in children.iter().rev() {
                    stack.push(*child);
                }
            }
        }
    }
    unreachable.sort_by_key(|index| (spans[*index].start_time_ns, spans[*index].span_id.clone()));
    for index in unreachable {
        if !visited[index] {
            visited[index] = true;
            order.push(index);
        }
    }
    // Keep the root first even when start-time ordering would not.
    order
        .into_iter()
        .map(|index| spans[index].clone())
        .collect()
}

// ── small helpers ───────────────────────────────────────────────────────────

fn session_id(proc: &Proc) -> String {
    format!("s-{}-{}", proc.pid, proc.start_ns)
}

/// Compute, per process instance, whether an agent root exists in its ancestor
/// chain (`has_agent_root`) and that root's `ProcBind` identity.
///
/// Earlier code ran a fresh 64-hop walk from every instance, which is
/// quadratic in the number of instances for deep trees: on a many-process
/// artifact a cold projection spent ~9µs per process just re-walking shared
/// ancestor paths (~184ms for 20k instances). The two passes below visit each
/// instance once and reuse every answer (`O(n log n)` for the parent lookups),
/// so the whole artifact, not a single process, decides the cost.
struct RootResolution<'a> {
    /// For every instance, the agent root it hangs under (`None` = no agent
    /// ancestor; the instance may itself be a root).
    root: std::collections::HashMap<(u32, u64), Option<&'a Proc>>,
    /// Whether any agent exists in the ancestry of each instance.
    has_agent: std::collections::HashMap<(u32, u64), bool>,
}

fn resolve_roots<'a>(procs: &'a [Proc], index: &ProcIndex<'a>) -> RootResolution<'a> {
    let mut out = RootResolution {
        root: std::collections::HashMap::with_capacity(procs.len()),
        has_agent: std::collections::HashMap::with_capacity(procs.len()),
    };
    // Each instance is entered once; its ancestor chain is walked once and
    // memoized, so shared ancestors are never re-walked from every child.
    let mut pending: Vec<&'a Proc> = procs.iter().collect();
    while let Some(mut node) = pending.pop() {
        let mut key = (node.pid, node.start_ns);
        if out.root.contains_key(&key) {
            continue;
        }
        // Collect the unresolved chain above `node`, up to either a resolved
        // ancestor, the top of the tree, or a cycle. There is no depth bound:
        // each instance enters a chain at most once (the memoized walk is
        // exact), so arbitrarily deep process trees resolve in one pass.
        let mut chain: Vec<&'a Proc> = Vec::new();
        // O(1) cycle/duplicate detection. `chain.iter().position(..)` made a
        // deep chain quadratic; the set keeps the walk linear in the chain
        // length, which matters for deliberately deep process trees.
        let mut chain_keys: std::collections::HashSet<(u32, u64)> =
            std::collections::HashSet::new();
        let mut base_has_above: bool = false;
        let mut base_root: Option<&'a Proc> = None;
        loop {
            if let Some(&resolved_root) = out.root.get(&key) {
                base_root = resolved_root;
                base_has_above = out.has_agent[&key];
                break;
            }
            if !chain_keys.insert(key) {
                // Cycle: every member has the other members as ancestors. If any
                // member is an agent, every member has an agent ancestor and no
                // member is a root.
                let any_agent = chain.iter().any(|n| n.agent.is_some()) || node.agent.is_some();
                base_root = None;
                base_has_above = any_agent;
                break;
            }
            chain.push(node);
            match index.parent_of(node) {
                Some(parent) => {
                    node = parent;
                    key = (node.pid, node.start_ns);
                }
                None => break,
            }
        }
        // Resolve downward (top of the chain first) so every child reuses the
        // parent's answer. `has_above` is "any agent strictly above this node".
        let mut has_above = base_has_above;
        let mut current_root = base_root;
        for unresolved in chain.iter().rev() {
            let unresolved_key = (unresolved.pid, unresolved.start_ns);
            let is_agent = unresolved.agent.is_some();
            let node_root = if is_agent && !has_above {
                Some(*unresolved)
            } else {
                current_root
            };
            out.root.insert(unresolved_key, node_root);
            out.has_agent.insert(unresolved_key, has_above);
            current_root = node_root;
            has_above = has_above || is_agent;
        }
    }
    out
}

fn agent_identity(agent: crate::framework::agents::AgentRef) -> AgentIdentity {
    AgentIdentity {
        id: agent.id,
        name: agent.display_name,
        basis: serde_json::to_value(agent.basis)
            .ok()
            .and_then(|value| value.as_str().map(str::to_string))
            .unwrap_or_else(|| "unknown".to_string()),
    }
}

/// Compute, per process instance, whether an agent root exists in its ancestor
/// chain (`has_agent_root`) and that root's `ProcBind` identity.
///
/// Earlier code ran a fresh 64-hop walk from every instance, which is
/// quadratic in the number of instances for deep trees: on a many-process
/// artifact a cold projection spent ~9µs per process just re-walking shared
/// ancestor paths (~184ms for 20k instances). The two passes below visit each
/// instance once and reuse every answer (`O(n log n)` for the parent lookups),
/// so the whole artifact, not a single process, decides the cost.
/// Usage buckets for a list-price estimate.
///
/// `input` is the canonical prompt total minus cache read/write: cache tokens
/// are subsets priced by their own `usage_type`, so they are never counted
/// twice. A request is only priced when both prompt and output token counts
/// were witnessed; a partial usage would understate the estimate.
fn pricing_usage(view: &ExchangeView) -> Option<UsageTokens> {
    let cache_read = view.cache_read_input_tokens;
    let cache_write = view.cache_creation_input_tokens;
    let prompt_total = normalized_prompt_total(&view.observation);
    let input = prompt_total.map(|total| {
        total
            .saturating_sub(cache_read.unwrap_or(0))
            .saturating_sub(cache_write.unwrap_or(0))
    });
    let output = view.output_tokens;
    if input.is_none() || output.is_none() {
        return None;
    }
    Some(UsageTokens {
        input,
        output,
        cache_read,
        cache_write,
        reasoning: None,
    })
}

/// Explicitly labelled list-price estimate for one request. `None` when the
/// exchange is ambiguous (no per-request attribution), the model/usage is not
/// witnessed, or the price book has no matching price. Never a billed cost,
/// never provider authentication.
fn exchange_list_price(exchange: &Exchange, view: &ExchangeView) -> Option<pricing::CostEstimate> {
    if exchange.pairing == ExchangePairing::Ambiguous {
        return None;
    }
    let model = view.observation.model.as_deref()?;
    let timestamp_ns = exchange.request_ts().or(exchange.end_ns)?;
    let as_of = pricing::iso_date_from_unix_ns(timestamp_ns);
    pricing::list_price_estimate(model, &pricing_usage(view)?, &as_of)
}

fn normalized_prompt_total(observation: &CallObservation) -> Option<u64> {
    let input = observation.input_tokens;
    let cache_read = observation.cache_read_input_tokens.unwrap_or(0);
    let cache_write = observation.cache_creation_input_tokens.unwrap_or(0);
    let openai = matches!(
        observation.protocol,
        CallProtocol::OpenAiChat | CallProtocol::OpenAiResponses
    );
    input.map(|input| {
        if openai {
            input
        } else {
            input.saturating_add(cache_read).saturating_add(cache_write)
        }
    })
}

fn sum_opt(left: Option<u64>, right: Option<u64>) -> Option<u64> {
    match (left, right) {
        (Some(a), Some(b)) => Some(a.saturating_add(b)),
        (Some(a), None) => Some(a),
        (None, Some(b)) => Some(b),
        (None, None) => None,
    }
}

fn sum_to_ms(sum_ns: Option<u64>) -> Option<u64> {
    sum_ns.map(|ns| ns / NS_PER_MS)
}

fn status_label(status: CallStatus) -> &'static str {
    match status {
        CallStatus::Observed => "observed",
        CallStatus::Completed => "completed",
        CallStatus::Incomplete => "incomplete",
        CallStatus::Error => "error",
    }
}

fn protocol_label(protocol: CallProtocol) -> &'static str {
    match protocol {
        CallProtocol::Anthropic => "anthropic",
        CallProtocol::OpenAiChat => "openai_chat",
        CallProtocol::OpenAiResponses => "openai_responses",
        CallProtocol::Gemini => "gemini",
        CallProtocol::Mcp => "mcp",
    }
}

fn outcome_label(name: &str) -> &'static str {
    match name {
        "FILE_OPEN" | "FILE_READ" | "FILE_WRITE" | "FILE_UNLINK" => "success",
        _ => "unknown",
    }
}

fn network_outcome(data: &serde_json::Map<String, Value>) -> &'static str {
    match data.get("outcome").and_then(Value::as_str) {
        Some("ok" | "success" | "connected") => "success",
        Some("error" | "failure" | "failed") => "failure",
        _ => "unknown",
    }
}

fn summarize(event: &EventRecord, data: &serde_json::Map<String, Value>) -> String {
    let name = data.get("event").and_then(Value::as_str).unwrap_or("");
    let detail = data
        .get("filepath")
        .and_then(Value::as_str)
        .or_else(|| {
            data.get("net_op")
                .and_then(|net| net.get("host"))
                .and_then(Value::as_str)
        })
        .unwrap_or("");
    format!("{} {} {}", event.source, name, detail)
        .trim()
        .to_string()
}

/// Explicit empty projection used when no events artifact is available.
/// `source=none` tells every consumer that absence is an artifact fact, not a
/// zero-activity measurement.
pub fn empty_projection(run_id: &str) -> ProjectedRun {
    let diagnostics = Diagnostics {
        source: "none".to_string(),
        ..Diagnostics::default()
    };
    empty_run(run_id, diagnostics)
}

fn empty_run(run_id: &str, diagnostics: Diagnostics) -> ProjectedRun {
    ProjectedRun {
        run_id: run_id.to_string(),
        sessions: Vec::new(),
        trajectories: HashMap::new(),
        stats: HashMap::new(),
        inspectors: HashMap::new(),
        spans: HashMap::new(),
        diagnostics,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write_events(lines: Vec<Value>) -> std::path::PathBuf {
        let path = std::env::temp_dir().join(format!(
            "mtl-telemetry-{}-{}.log",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut text = String::new();
        for line in lines {
            text.push_str(&line.to_string());
            text.push('\n');
        }
        std::fs::write(&path, text).unwrap();
        path
    }

    fn observation(protocol: &str, kind: &str, status: &str) -> Value {
        serde_json::json!({
            "schema": "mtagentlens.call-observation/v1",
            "protocol": protocol,
            "kind": kind,
            "status": status,
            "model": "synthetic-model",
            "operation": if kind == "mcp_request" { "tools/call" } else { "generate" },
            "response_id": if kind == "llm_response" { serde_json::Value::String("resp-1".into()) } else { serde_json::Value::Null },
            "rpc_id": serde_json::Value::Null,
            "input_tokens": 100,
            "output_tokens": 10,
            "cache_creation_input_tokens": 0,
            "cache_read_input_tokens": 0,
            "tool_names": [],
            "tool_calls": [],
            "arguments_digest": serde_json::Value::Null,
            "finish_reasons": ["end_turn"],
            "streaming": false,
            "latency_ns": serde_json::Value::Null,
            "ttft_ns": serde_json::Value::Null
        })
    }

    /// Kernel boot clock, as the producer reports `start_time_ns`.
    fn boot_ns() -> u64 {
        crate::framework::core::timestamp::get_boot_time_ns()
    }

    /// Convert an epoch-ns value into the boot-clock value the producer emits.
    fn as_boot_ns(epoch_ns: u64) -> u64 {
        epoch_ns.saturating_sub(boot_ns())
    }

    fn process_exec(ts: u64, pid: u32, ppid: u32, comm: &str) -> Value {
        serde_json::json!({
            "timestamp_ns": ts, "pid": pid, "comm": comm, "source": "process",
            "data": {"event": "EXEC", "pid": pid, "ppid": ppid, "comm": comm,
                     "filename": format!("/usr/bin/{comm}"),
                     // The producer emits the kernel boot clock here, not epoch ns.
                     "start_time_ns": ts}
        })
    }

    fn ssl_ptr(pid: u32, ptr: u64) -> Value {
        serde_json::json!({
            "pid": pid, "ssl_ptr": ptr, "connection_id": format!("conn-{pid}-{ptr}")
        })
    }

    fn http_request(ts: u64, pid: u32, ptr: u64, path: &str) -> Value {
        serde_json::json!({
            "timestamp_ns": ts, "pid": pid, "comm": "node", "source": "http_parser",
            "data": {"message_type": "request", "path": path, "tid": 7,
                     "captured_tls": ssl_ptr(pid, ptr)}
        })
    }

    fn http_response(ts: u64, pid: u32, ptr: u64, observations: Vec<Value>) -> Value {
        serde_json::json!({
            "timestamp_ns": ts, "pid": pid, "comm": "node", "source": "http_parser",
            "data": {"message_type": "response", "status_code": 200, "path": "/v1/messages",
                     "tid": 7, "captured_tls": ssl_ptr(pid, ptr),
                     "call_observations": observations}
        })
    }

    fn process_span_for(spans: &[Span], pid: u64) -> &Span {
        spans
            .iter()
            .find(|span| {
                span.attributes.iter().any(|attribute| {
                    attribute.key == "process.pid"
                        && attribute.value.int_value.as_deref() == Some(pid.to_string().as_str())
                })
            })
            .expect("process span for pid")
    }

    fn span_link_basis(span: &Span) -> Option<&str> {
        span.attributes
            .iter()
            .find(|attribute| attribute.key == "mtl.link.basis")
            .and_then(|attribute| attribute.value.string_value.as_deref())
    }

    fn agent_root(pid: u32) -> Vec<Value> {
        vec![
            process_exec(1_000, pid, 1, "claude"),
            process_exec(1_001, pid + 1, pid, "node"),
        ]
    }

    /// The producer emits `start_time_ns` on the kernel boot clock while
    /// `timestamp_ns` is epoch ns. A fixture that sets both to the same epoch
    /// value hides the mismatch; a real artifact does not.
    ///
    /// Here the process starts 100s after boot and the request is observed at
    /// boot+200s (epoch). The request is inside the process lifetime, so it
    /// must attach to the same-pid process lane.
    #[test]
    fn archived_process_uses_its_capture_clock_for_identity() {
        let observed = 1_600_000_100_000_000_000_u64;
        let path = write_events(vec![serde_json::json!({
            "timestamp_ns": observed, "pid": 4301, "comm": "node", "source": "process",
            "data": {"event": "EXEC", "pid": 4301, "ppid": 1, "comm": "node",
                     "filename": "/usr/bin/claude", "start_time_ns": 90_000_000_000_u64,
                     "timestamp": 100_000_000_000_u64}
        })]);
        let run = project_events("archive", &path);
        std::fs::remove_file(path).ok();
        assert_eq!(run.sessions.len(), 1);
        assert_eq!(
            run.sessions[0].root_start_ns,
            Some(observed - 10_000_000_000)
        );
    }

    #[test]
    fn request_attaches_to_the_process_lane_on_a_real_two_clock_artifact() {
        let boot_ns = crate::framework::core::timestamp::get_boot_time_ns();
        let proc_start_boot_ns = 100 * 1_000_000_000; // boot + 100s
        let exec_epoch = boot_ns + proc_start_boot_ns;
        let request_epoch = boot_ns + 200 * 1_000_000_000; // boot + 200s

        let mut lines = vec![
            // EXEC: observed at its own start, kernel start time on the boot clock.
            serde_json::json!({
                "timestamp_ns": exec_epoch, "pid": 4_101, "comm": "claude", "source": "process",
                "data": {"event": "EXEC", "pid": 4_101, "ppid": 1, "comm": "claude",
                         "filename": "/usr/bin/claude",
                         "start_time_ns": proc_start_boot_ns}
            }),
        ];
        lines.push(http_request(request_epoch, 4_101, 987, "/v1/messages"));
        lines.push(http_response(
            request_epoch + 1_000_000_000,
            4_101,
            987,
            vec![observation("anthropic", "llm_response", "completed")],
        ));

        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let path =
            std::env::temp_dir().join(format!("mtl-twoclock-{}-{n}.log", std::process::id()));
        let body = lines
            .iter()
            .map(|line| serde_json::to_string(line).unwrap())
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(&path, format!("{body}\n")).unwrap();
        let run = project_events("run", &path);
        let _ = std::fs::remove_file(&path);

        let session = run.sessions.first().expect("one session");
        let spans = &run.spans.get(&session.session_id).unwrap().spans;
        let request_span = spans.iter().find(|span| span.kind == "CLIENT").unwrap();
        assert_eq!(
            span_link_basis(request_span),
            Some("pid_process"),
            "a request observed inside the process lifetime must attach to its process \
             lane; comparing epoch ns against raw boot ns makes every request look \
             older than the process and silently falls back to http_pairing"
        );
    }

    /// The start guard must actually reject: a request observed *before* the
    /// process started cannot belong to that process lane.
    ///
    /// `timestamp_ns` is epoch ns while `start_time_ns` is boot ns, so comparing
    /// them raw makes `timestamp_ns >= start_ns` unconditionally true (epoch is
    /// ~4 orders of magnitude larger). The request then attaches to a process
    /// that had not started yet.
    #[test]
    fn request_observed_before_the_process_started_is_not_attached_to_its_lane() {
        let boot_ns = crate::framework::core::timestamp::get_boot_time_ns();
        let proc_start_boot_ns = 900 * 1_000_000_000; // boot + 900s
        let exec_epoch = boot_ns + proc_start_boot_ns;
        // Observed 800s BEFORE the process started.
        let request_epoch = boot_ns + 100 * 1_000_000_000;

        let mut lines = vec![serde_json::json!({
            "timestamp_ns": exec_epoch, "pid": 4_102, "comm": "claude", "source": "process",
            "data": {"event": "EXEC", "pid": 4_102, "ppid": 1, "comm": "claude",
                     "filename": "/usr/bin/claude",
                     "start_time_ns": proc_start_boot_ns}
        })];
        lines.push(http_request(request_epoch, 4_102, 987, "/v1/messages"));
        lines.push(http_response(
            request_epoch + 1_000_000_000,
            4_102,
            987,
            vec![observation("anthropic", "llm_response", "completed")],
        ));

        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let path =
            std::env::temp_dir().join(format!("mtl-prestart-{}-{n}.log", std::process::id()));
        let body = lines
            .iter()
            .map(|line| serde_json::to_string(line).unwrap())
            .collect::<Vec<_>>()
            .join("\n");
        std::fs::write(&path, format!("{body}\n")).unwrap();
        let run = project_events("run", &path);
        let _ = std::fs::remove_file(&path);

        let agent = run
            .sessions
            .iter()
            .find(|session| session.root_pid == Some(4_102))
            .unwrap();
        assert_eq!(agent.requests, 0);
        let fallback = run
            .sessions
            .iter()
            .find(|session| session.session_id == "run")
            .unwrap();
        assert_eq!(fallback.requests, 1);
        assert_eq!(run.diagnostics.requests_paired, 1);
        let spans = &run.spans[&fallback.session_id].spans;
        let request_span = spans.iter().find(|span| span.kind == "CLIENT").unwrap();
        assert_eq!(span_link_basis(request_span), Some("http_pairing"));
    }

    #[test]
    fn ttft_and_latency_ignore_wait_time_before_the_request_was_sent() {
        let mut lines = agent_root(4_001);
        let request_ts = 2_000_000_000_u64;
        let response_ts = 3_000_000_000_u64;
        let first_content = 2_200_000_000_u64;
        lines.push(http_request(request_ts, 4_001, 987, "/v1/messages"));
        // The event timestamp of the response is when it was *observed* (e.g.
        // end of chunk or close), which might be arbitrarily delayed by polling
        // or pairing. The latency and TTFT must use the captured events' own
        // timing facts, not the observation time.
        let mut response = http_response(
            4_000_000_000,
            4_001,
            987,
            vec![observation("anthropic", "llm_response", "completed")],
        );
        response["data"]["first_content_time"] = serde_json::json!(first_content);
        response["data"]["end_time_ns"] = serde_json::json!(response_ts);
        lines.push(response);
        let path = write_events(lines);
        let run = project_events("demo", &path);
        std::fs::remove_file(path).ok();
        let session = &run.sessions[0];
        let request = run.trajectories[&session.session_id]
            .iter()
            .find(|row| row.kind == "request")
            .unwrap();
        assert_eq!(request.ttft_ms, Some(200));
        assert_eq!(request.duration_ms, Some(1_000));
        assert_eq!(session.llm_ms, Some(1_000));
    }

    #[test]
    fn single_paired_exchange_reports_request_latency_and_ttft() {
        static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let path = std::env::temp_dir().join(format!("mtl-pair-{}-{n}.log", std::process::id()));
        let mut lines = agent_root(4_001);
        lines.push(http_request(2_000_000_000, 4_001, 987, "/v1/messages"));
        lines.push(http_response(
            3_000_000_000,
            4_001,
            987,
            vec![observation("anthropic", "llm_response", "completed")],
        ));
        std::fs::write(
            &path,
            lines
                .iter()
                .map(|line| line.to_string())
                .collect::<Vec<_>>()
                .join("\n"),
        )
        .unwrap();
        let run = project_events("demo", &path);
        std::fs::remove_file(path).ok();

        assert_eq!(run.sessions.len(), 1);
        let session = &run.sessions[0];
        assert_eq!(session.pairing, "paired");
        assert_eq!(session.requests, 1);
        assert_eq!(session.llm_ms, Some(1_000));
        let stats = run.stats.get(&session.session_id).unwrap();
        assert_eq!(stats.derivation, "request_paired");
        assert_eq!(stats.paired_requests, 1);
        assert_eq!(stats.llm_ms, Some(1_000));
        assert_eq!(stats.requests, 1);

        let spans = &run.spans.get(&session.session_id).unwrap().spans;
        let root = &spans[0];
        assert!(root.parent_span_id.is_none());
        let request_span = spans.iter().find(|span| span.kind == "CLIENT").unwrap();
        let process_span = process_span_for(spans, 4_001);
        assert_eq!(root.semantic_kind, "agent");
        assert_eq!(request_span.semantic_kind, "llm");
        assert_eq!(process_span.semantic_kind, "process");
        assert_eq!(
            request_span.parent_span_id.as_deref(),
            Some(process_span.span_id.as_str()),
            "request is attached to the same-pid process lane"
        );
        assert_eq!(span_link_basis(request_span), Some("pid_process"));
        assert_eq!(
            process_span.parent_span_id.as_deref(),
            Some(root.span_id.as_str())
        );
        assert_eq!(request_span.duration_ms, Some(1_000));
        assert!(request_span.attributes.iter().any(|attribute| {
            attribute.key == "mtl.pairing"
                && attribute.value.string_value.as_deref() == Some("paired")
        }));
    }

    #[test]
    fn concurrent_requests_are_ambiguous_and_never_paired() {
        let mut lines = agent_root(4_101);
        let responses = 6;
        for index in 0..6u64 {
            lines.push(http_request(
                2_000_000_000 + index * 1_000_000,
                4_101,
                1,
                "/v1/messages",
            ));
        }
        for index in 0..responses {
            lines.push(http_response(
                3_000_000_000 + index * 1_000_000,
                4_101,
                1,
                vec![observation("anthropic", "llm_response", "completed")],
            ));
        }
        let path = write_events(lines);
        let run = project_events("demo", &path);
        std::fs::remove_file(path).ok();
        let session = &run.sessions[0];
        assert_eq!(session.pairing, "ambiguous");
        assert_eq!(session.requests, 6);
        assert_eq!(session.llm_ms, None);
        let stats = run.stats.get(&session.session_id).unwrap();
        assert_eq!(stats.derivation, "request_only");
        assert_eq!(stats.ambiguous_requests, 6);
        assert_eq!(stats.paired_requests, 0);
        assert_eq!(run.diagnostics.requests_ambiguous, 6);
        let spans = &run.spans.get(&session.session_id).unwrap().spans;
        let requests: Vec<&Span> = spans.iter().filter(|span| span.kind == "CLIENT").collect();
        assert_eq!(requests.len(), 6);
        assert!(requests.iter().all(|span| span.duration_ms.is_none()));
    }

    #[test]
    fn duplicate_completion_events_do_not_double_count_the_request() {
        let mut lines = agent_root(4_201);
        lines.push(http_request(2_000_000_000, 4_201, 55, "/v1/messages"));
        lines.push(http_response(
            3_000_000_000,
            4_201,
            55,
            vec![observation("anthropic", "llm_response", "completed")],
        ));
        // Same exchange observed again through an sse_processor merged event.
        let mut sse = serde_json::json!({
            "timestamp_ns": 3_500_000_000u64, "pid": 4_201, "comm": "node",
            "source": "sse_processor",
            "data": {"first_content_time": 2_400_000_000u64,
                     "call_observations": [observation("anthropic", "llm_response", "completed")],
                     "captured_tls": ssl_ptr(4_201, 55)}
        });
        sse["data"]["call_observations"][0]["first_content_time"] = serde_json::Value::Null;
        lines.push(sse);
        let path = write_events(lines);
        let run = project_events("demo", &path);
        std::fs::remove_file(path).ok();
        let session = &run.sessions[0];
        assert_eq!(session.requests, 1, "one exchange, never two requests");
        let stats = run.stats.get(&session.session_id).unwrap();
        assert_eq!(stats.requests, 1);
        assert_eq!(stats.input_tokens, Some(100), "usage is merged, not summed");
        assert_eq!(stats.output_tokens, Some(10));
        assert_eq!(session.llm_ms, Some(1_500));
    }

    #[test]
    fn http_exchange_does_not_pair_across_a_process_exit() {
        let pid = 4_301;
        // Different sources can publish in an order other than event time.
        let path = write_events(vec![
            process_exec(1_000, pid, 1, "claude"),
            http_request(2_000, pid, 77, "/v1/messages"),
            http_response(
                5_000,
                pid,
                77,
                vec![observation("anthropic", "llm_response", "completed")],
            ),
            serde_json::json!({
                "timestamp_ns": 3_000, "pid": pid, "source": "process",
                "data": {"event": "EXIT"}
            }),
        ]);
        let run = project_events("demo", &path);
        std::fs::remove_file(path).ok();

        assert_eq!(run.diagnostics.requests_paired, 0);
        assert_eq!(run.diagnostics.requests_total, 2);
        assert_eq!(run.diagnostics.requests_unpaired, 2);
    }

    #[test]
    fn response_without_request_stays_unpaired() {
        let path = write_events(vec![
            process_exec(1_000, 4_301, 1, "claude"),
            http_response(
                3_000_000_000,
                4_301,
                77,
                vec![observation("anthropic", "llm_response", "completed")],
            ),
        ]);
        let run = project_events("demo", &path);
        std::fs::remove_file(path).ok();
        let session = &run.sessions[0];
        assert_eq!(session.requests, 1);
        assert_eq!(session.llm_ms, None);
        assert_eq!(session.pairing, "partial");
        let stats = run.stats.get(&session.session_id).unwrap();
        assert_eq!(stats.unpaired_requests, 1);
        assert_eq!(stats.derivation, "request_only");
    }

    #[test]
    fn pidless_model_response_stays_visible_beside_an_agent_session() {
        let path = write_events(vec![
            process_exec(1_000, 4_301, 1, "claude"),
            http_response(
                3_000_000_000,
                0,
                77,
                vec![observation("anthropic", "llm_response", "completed")],
            ),
        ]);
        let run = project_events("demo", &path);
        std::fs::remove_file(path).ok();

        assert_eq!(run.diagnostics.requests_total, 1);
        assert_eq!(run.diagnostics.requests_unpaired, 1);
        assert_eq!(run.diagnostics.requests_paired, 0);
        assert_eq!(run.sessions.len(), 2);
        let fallback = run.sessions.iter().find(|s| s.session_id == "run").unwrap();
        assert_eq!(fallback.requests, 1);
        assert_eq!(fallback.root_pid, None);
        assert_eq!(
            run.sessions
                .iter()
                .find(|s| s.root_pid == Some(4_301))
                .unwrap()
                .requests,
            0
        );
    }

    #[test]
    fn request_without_completion_stays_unpaired_and_open() {
        let mut lines = agent_root(4_451);
        lines.push(http_request(2_000_000_000, 4_451, 13, "/v1/messages"));
        let path = write_events(lines);
        let run = project_events("demo", &path);
        std::fs::remove_file(path).ok();
        let session = &run.sessions[0];
        assert_eq!(session.requests, 1);
        assert_eq!(session.llm_ms, None);
        assert_eq!(session.pairing, "partial");
        let stats = run.stats.get(&session.session_id).unwrap();
        assert_eq!(stats.unpaired_requests, 1);
        assert_eq!(stats.derivation, "request_only");
        let spans = &run.spans.get(&session.session_id).unwrap().spans;
        let request = spans.iter().find(|span| span.kind == "CLIENT").unwrap();
        assert!(
            request.open,
            "a request without a completion is an open span"
        );
        assert_eq!(request.end_time_ns, None);
        assert_eq!(request.duration_ms, None);
    }

    #[test]
    fn ttft_uses_first_content_time_only_when_paired() {
        let mut lines = agent_root(4_401);
        lines.push(http_request(2_000_000_000, 4_401, 11, "/v1/messages"));
        let mut sse = serde_json::json!({
            "timestamp_ns": 3_000_000_000u64, "pid": 4_401, "comm": "node",
            "source": "sse_processor",
            "data": {"first_content_time": 2_400_000_000u64, "captured_tls": ssl_ptr(4_401, 11),
                     "call_observations": [observation("anthropic", "llm_response", "completed")]}
        });
        sse["data"]["call_observations"][0]["streaming"] = serde_json::Value::Bool(true);
        lines.push(sse);
        let path = write_events(lines);
        let run = project_events("demo", &path);
        std::fs::remove_file(path).ok();
        let session = &run.sessions[0];
        assert_eq!(session.ttft_requests, 1);
        assert_eq!(session.ttft_avg_ms, Some(400));
        let stats = run.stats.get(&session.session_id).unwrap();
        assert_eq!(stats.ttft_sum_ms, Some(400));
        assert_eq!(stats.ttft_requests, 1);
        assert_eq!(run.diagnostics.ttft_requests, 1);
    }

    #[test]
    fn fragment_fallback_uses_pid_and_tid() {
        let mut lines = agent_root(4_501);
        // No captured_tls: the (pid, tid) fallback is the only key available.
        lines.push(serde_json::json!({
            "timestamp_ns": 2_000_000_000u64, "pid": 4_501, "comm": "node", "source": "http_parser",
            "data": {"message_type": "request", "path": "/v1/messages", "tid": 9}
        }));
        lines.push(serde_json::json!({
            "timestamp_ns": 2_500_000_000u64, "pid": 4_501, "comm": "node", "source": "http_parser",
            "data": {"message_type": "response", "status_code": 200, "tid": 9,
                     "call_observations": [observation("anthropic", "llm_response", "completed")]}
        }));
        let path = write_events(lines);
        let run = project_events("demo", &path);
        std::fs::remove_file(path).ok();
        let session = &run.sessions[0];
        assert_eq!(session.pairing, "paired");
        assert_eq!(session.llm_ms, Some(500));
    }

    #[test]
    fn retry_series_pairs_each_exchange_in_order() {
        let mut lines = agent_root(4_601);
        lines.push(http_request(2_000_000_000, 4_601, 21, "/v1/messages"));
        lines.push(http_response(
            2_100_000_000,
            4_601,
            21,
            vec![observation("anthropic", "llm_response", "error")],
        ));
        lines.push(http_request(3_000_000_000, 4_601, 21, "/v1/messages"));
        lines.push(http_response(
            3_200_000_000,
            4_601,
            21,
            vec![observation("anthropic", "llm_response", "completed")],
        ));
        let path = write_events(lines);
        let run = project_events("demo", &path);
        std::fs::remove_file(path).ok();
        let session = &run.sessions[0];
        assert_eq!(session.pairing, "paired");
        assert_eq!(session.requests, 2);
        assert_eq!(session.llm_ms, Some(300));
        assert_eq!(session.errors, 1);
    }

    #[test]
    fn mcp_request_response_pair_gives_tool_duration() {
        let mut lines = agent_root(4_701);
        let mut request = observation("mcp", "mcp_request", "observed");
        request["rpc_id"] = serde_json::json!({"type": "number", "value": "7"});
        request["tool_names"] = serde_json::json!(["Bash"]);
        request["tool_calls"] = serde_json::json!([]);
        request["arguments_digest"] = serde_json::Value::String("digest-a".into());
        lines.push(serde_json::json!({
            "timestamp_ns": 2_000_000_000u64, "pid": 4_701, "comm": "agent", "source": "stdio",
            "data": {"call_observations": [request]}
        }));
        let mut response = observation("mcp", "mcp_response", "completed");
        response["rpc_id"] = serde_json::json!({"type": "number", "value": "7"});
        lines.push(serde_json::json!({
            "timestamp_ns": 2_250_000_000u64, "pid": 4_701, "comm": "agent", "source": "stdio",
            "data": {"call_observations": [response]}
        }));
        let path = write_events(lines);
        let run = project_events("demo", &path);
        std::fs::remove_file(path).ok();
        let session = &run.sessions[0];
        assert_eq!(session.tool_sum_ms, Some(250));
        let stats = run.stats.get(&session.session_id).unwrap();
        assert_eq!(stats.tool_sum_ms, Some(250));
        assert_eq!(stats.tool_union_ms, Some(250));
        assert_eq!(run.diagnostics.tools_dispatched, 1);
        assert_eq!(run.diagnostics.tools_paired, 1);
        let spans = &run.spans.get(&session.session_id).unwrap().spans;
        let dispatch = spans
            .iter()
            .find(|span| span.kind == "CLIENT" && span.duration_ms == Some(250))
            .expect("dispatch span");
        assert_eq!(
            dispatch.parent_span_id.as_deref(),
            Some(spans[0].span_id.as_str())
        );
    }

    #[test]
    fn mcp_dispatch_links_to_proposal_only_by_unique_arguments_digest() {
        let mut lines = agent_root(4_801);
        lines.push(http_request(2_000_000_000, 4_801, 31, "/v1/messages"));
        let mut llm = observation("anthropic", "llm_response", "completed");
        llm["tool_calls"] = serde_json::json!([{
            "id": "toolu_1", "name": "Bash", "index": 0,
            "arguments_digest": "digest-b"
        }]);
        llm["tool_names"] = serde_json::json!(["Bash"]);
        lines.push(http_response(2_300_000_000, 4_801, 31, vec![llm]));

        let mut request = observation("mcp", "mcp_request", "observed");
        request["rpc_id"] = serde_json::json!({"type": "number", "value": "9"});
        request["tool_names"] = serde_json::json!(["Bash"]);
        request["arguments_digest"] = serde_json::Value::String("digest-b".into());
        lines.push(serde_json::json!({
            "timestamp_ns": 2_400_000_000u64, "pid": 4_801, "comm": "agent", "source": "stdio",
            "data": {"call_observations": [request]}
        }));
        let mut response = observation("mcp", "mcp_response", "completed");
        response["rpc_id"] = serde_json::json!({"type": "number", "value": "9"});
        lines.push(serde_json::json!({
            "timestamp_ns": 2_600_000_000u64, "pid": 4_801, "comm": "agent", "source": "stdio",
            "data": {"call_observations": [response]}
        }));

        let path = write_events(lines);
        let run = project_events("demo", &path);
        std::fs::remove_file(path).ok();
        let session = &run.sessions[0];
        let spans = &run.spans.get(&session.session_id).unwrap().spans;
        let root = &spans[0];
        let request_span = spans.iter().find(|span| span.kind == "CLIENT").unwrap();
        let proposal = spans
            .iter()
            .find(|span| {
                span.attributes.iter().any(|attribute| {
                    attribute.key == "gen_ai.tool.call.id"
                        && attribute.value.string_value.as_deref() == Some("toolu_1")
                })
            })
            .expect("proposal span");
        assert_eq!(
            proposal.parent_span_id.as_deref(),
            Some(request_span.span_id.as_str())
        );
        let dispatch = spans
            .iter()
            .find(|span| span.events.iter().any(|event| event.name == "mcp.response"))
            .expect("dispatch span");
        assert_eq!(
            dispatch.parent_span_id.as_deref(),
            Some(proposal.span_id.as_str()),
            "digest match must link dispatch under proposal"
        );
        assert!(dispatch.attributes.iter().any(|attribute| {
            attribute.key == "mtl.link.basis"
                && attribute.value.string_value.as_deref() == Some("args_digest")
        }));
        assert_eq!(root.span_id, spans[0].span_id);
    }

    #[test]
    fn reasoning_is_an_event_on_the_request_span() {
        let mut lines = agent_root(4_903);
        lines.push(http_request(2_000_000_000, 4_903, 42, "/v1/messages"));
        let mut observed = observation("anthropic", "llm_response", "completed");
        observed["reasoning_chars"] = serde_json::json!(6);
        lines.push(http_response(2_400_000_000, 4_903, 42, vec![observed]));
        let path = write_events(lines);
        let run = project_events("demo", &path);
        std::fs::remove_file(path).ok();
        let session = &run.sessions[0];
        assert_eq!(session.reasoning_requests, 1);
        let spans = &run.spans.get(&session.session_id).unwrap().spans;
        let request = spans
            .iter()
            .find(|span| span.semantic_kind == "llm")
            .expect("request span");
        let event = request
            .events
            .iter()
            .find(|event| event.name == "reasoning")
            .expect("reasoning event");
        assert_eq!(
            event
                .attributes
                .iter()
                .find(|attribute| attribute.key == "mtl.reasoning.chars")
                .and_then(|attribute| attribute.value.int_value.as_deref()),
            Some("6")
        );
    }

    #[test]
    fn agent_with_a_parent_cycle_still_owns_the_cycle_members() {
        // C (agent) is the parent of A; A and B point at each other (a cycle
        // among non-agent processes). The agent must still own both cycle
        // members: C has no agent ancestor and becomes the only root; A and B
        // have the agent C above them, so they are never roots. This pins the
        // cycle handling in `resolve_roots` for the "cycle + agent prefix"
        // combination (single-node self-reference is covered separately).
        let mut lines = Vec::new();
        lines.push(serde_json::json!({
            "timestamp_ns": 1_000, "pid": 4_601, "comm": "claude", "source": "process",
            "data": {"event": "EXEC", "pid": 4_601, "ppid": 1, "comm": "claude",
                     "filename": "/usr/bin/claude", "start_time_ns": 1_000}
        }));
        // A's parent is C; B's parent is A; A's *kernel* parent is B -> A/B cycle.
        lines.push(serde_json::json!({
            "timestamp_ns": 2_000, "pid": 4_602, "comm": "tool", "source": "process",
            "data": {"event": "EXEC", "pid": 4_602, "ppid": 4_601, "comm": "tool",
                     "filename": "/bin/tool", "start_time_ns": 2_000}
        }));
        lines.push(serde_json::json!({
            "timestamp_ns": 3_000, "pid": 4_603, "comm": "tool", "source": "process",
            "data": {"event": "EXEC", "pid": 4_603, "ppid": 4_602, "comm": "tool",
                     "filename": "/bin/tool", "start_time_ns": 3_000}
        }));
        // Re-declare A with its kernel parent being B (completing A<->B cycle).
        lines.push(serde_json::json!({
            "timestamp_ns": 2_000, "pid": 4_602, "comm": "tool", "source": "process",
            "data": {"event": "EXEC", "pid": 4_602, "ppid": 4_603, "comm": "tool",
                     "filename": "/bin/tool", "start_time_ns": 2_000}
        }));
        let path = write_events(lines);
        let run = project_events("demo", &path);
        std::fs::remove_file(path).ok();
        let roots: Vec<_> = run
            .sessions
            .iter()
            .filter(|s| s.derivation == "agent_root")
            .collect();
        assert_eq!(roots.len(), 1, "the agent C is the only root");
        assert_eq!(roots[0].root_pid, Some(4_601));
    }

    #[test]
    fn every_embedded_profile_with_an_exe_basename_rule_attributes_its_session() {
        // Structural generalization coverage: instead of one hand-written test
        // per product (claude/codex/gemini existed), this walks the embedded
        // catalog and pins attribution for *every* profile that matches on
        // `exe_basename`. A catalog edit that breaks attribution for any
        // product (cursor, windsurf, aider, openhands, …) now fails here
        // without someone having remembered to write its test.
        let set = crate::framework::agents::profile::ProfileSet::embedded();
        let mut covered = 0usize;
        for profile in set.profiles() {
            let basenames: Vec<&str> = profile
                .match_rules
                .iter()
                .filter(|rule| {
                    matches!(
                        rule.kind,
                        crate::framework::agents::profile::MatchKind::ExeBasename
                    )
                })
                .map(|rule| rule.value.as_str())
                .collect();
            if basenames.is_empty() {
                continue;
            }
            covered += 1;
            let comm = basenames[0];
            let pid = 60_000 + covered as u32;
            let path = write_events(vec![process_exec(1_000, pid, 1, comm)]);
            let run = project_events("demo", &path);
            std::fs::remove_file(path).ok();
            let session = run
                .sessions
                .iter()
                .find(|s| s.root_pid == Some(pid))
                .unwrap_or_else(|| {
                    panic!(
                        "no session attributed for profile {} (basename {comm})",
                        profile.id
                    )
                });
            assert_eq!(
                session.agent.as_ref().map(|a| a.name.as_str()),
                Some(profile.display_name.as_str()),
                "profile {} must attribute as {}",
                profile.id,
                profile.display_name
            );
        }
        assert!(
            covered >= 10,
            "expected the catalog to keep >=10 exe_basename profiles, got {covered}"
        );
    }

    #[test]
    fn deep_agent_chain_beyond_old_hop_bound_still_attributes_the_root() {
        // A chain deeper than the old 64-hop walk bound: the leaf's agent
        // ancestor at the top must still become the session root. The
        // memoized walk is exact, so the arbitrary depth bound must not
        // resurface as lost attribution.
        let depth = 70usize;
        let mut lines = Vec::new();
        for level in 0..=depth {
            let pid = 5_000 + level as u32;
            let ppid = if level == 0 {
                1
            } else {
                5_000 + level as u32 - 1
            };
            let comm = if level == 0 { "claude" } else { "tool" };
            let ts = 1_000 + level as u64 * 1_000;
            lines.push(serde_json::json!({
                "timestamp_ns": ts, "pid": pid, "comm": comm, "source": "process",
                "data": {"event": "EXEC", "pid": pid, "ppid": ppid, "comm": comm,
                         "filename": "/usr/bin/claude", "start_time_ns": ts,
                         "parent_start_time_ns": if level == 0 { 0 } else { ts - 1_000 }}
            }));
        }
        let path = write_events(lines);
        let run = project_events("demo", &path);
        std::fs::remove_file(path).ok();
        let session = run
            .sessions
            .iter()
            .find(|session| session.root_pid == Some(5_000))
            .expect("top agent must be a session root");
        assert_eq!(session.derivation, "agent_root");
    }

    #[test]
    fn self_referencing_ppid_does_not_make_an_agent_its_own_ancestor() {
        // A process whose ppid points at itself must still be its own session
        // root when it is an agent: an agent cannot be its own ancestor.
        let pid = 4_901;
        let path = write_events(vec![serde_json::json!({
            "timestamp_ns": 1_000, "pid": pid, "comm": "claude", "source": "process",
            "data": {"event": "EXEC", "pid": pid, "ppid": pid, "comm": "claude",
                     "filename": "/usr/bin/claude", "start_time_ns": 1_000}
        })]);
        let run = project_events("demo", &path);
        std::fs::remove_file(path).ok();
        let session = run
            .sessions
            .iter()
            .find(|session| session.root_pid == Some(pid))
            .expect("self-referencing agent must still become a session root");
        assert_eq!(session.derivation, "agent_root");
    }

    #[test]
    fn memory_paths_are_classified_without_exposing_the_path() {
        let mut lines = agent_root(4_902);
        lines.push(serde_json::json!({
            "timestamp_ns": 1_500_000_000u64, "pid": 4_902, "comm": "claude", "source": "file_access",
            "data": {"event": "FILE_OPEN", "filepath": "/home/u/.claude/projects/p/memory/MEMORY.md",
                     "access_type": "Write", "risk_level": "low"}
        }));
        lines.push(serde_json::json!({
            "timestamp_ns": 1_550_000_000u64, "pid": 4_902, "comm": "claude", "source": "file_access",
            "data": {"event": "FILE_OPEN", "filepath": "/home/u/.claude/projects/p/memory/MEMORY.md",
                     "access_type": "Read", "risk_level": "low"}
        }));
        lines.push(serde_json::json!({
            "timestamp_ns": 1_600_000_000u64, "pid": 4_902, "comm": "claude", "source": "file_access",
            "data": {"event": "FILE_OPEN", "filepath": "/tmp/plain.txt",
                     "access_type": "Read", "risk_level": "low"}
        }));
        let path = write_events(lines);
        let run = project_events("demo", &path);
        std::fs::remove_file(path).ok();
        let session = &run.sessions[0];
        assert_eq!(session.memory_writes, 1);
        assert_eq!(session.memory_reads, 1);
        assert_eq!(session.memory_targets, 1);
        let spans = &run.spans.get(&session.session_id).unwrap().spans;
        let effect_kinds: Vec<&str> = spans
            .iter()
            .filter(|span| {
                span.attributes
                    .iter()
                    .any(|attribute| attribute.key == "mtl.effect.kind")
            })
            .map(|span| span.semantic_kind.as_str())
            .collect();
        assert!(effect_kinds.contains(&"memory_write"), "{effect_kinds:?}");
        assert!(effect_kinds.contains(&"memory_read"), "{effect_kinds:?}");
        assert!(effect_kinds.contains(&"effect"), "{effect_kinds:?}");
        assert!(
            spans
                .iter()
                .all(|span| !span.attributes.iter().any(|attribute| {
                    attribute
                        .value
                        .string_value
                        .as_deref()
                        .is_some_and(|value| value.contains("MEMORY.md"))
                })),
            "memory classification must not leak the path into span attributes"
        );
        let digest = spans
            .iter()
            .flat_map(|span| &span.attributes)
            .find(|attribute| attribute.key == "mtl.memory.target_digest")
            .and_then(|attribute| attribute.value.string_value.as_deref())
            .expect("memory span must carry a target digest");
        assert_eq!(digest.len(), 64);
        assert!(digest.bytes().all(|byte| byte.is_ascii_hexdigit()));
    }

    #[test]
    fn minimal_session_emits_root_then_process_spans_in_deterministic_order() {
        // One process, no requests/effects/dispatches: the session must still
        // expose a coherent span tree (root first, then the process span), and
        // the order must not depend on traversal internals. This pins the
        // fast path that skips empty effect/exchange/dispatch loops.
        let pid = 5_101;
        let path = write_events(vec![process_exec(1_000, pid, 1, "claude")]);
        let run = project_events("demo", &path);
        std::fs::remove_file(path).ok();
        let session = run
            .sessions
            .iter()
            .find(|s| s.root_pid == Some(pid))
            .expect("agent session");
        let spans = &run.spans[&session.session_id].spans;
        assert_eq!(spans.len(), 2, "root + process span for a bare process");
        assert_eq!(spans[0].parent_span_id, None, "root first");
        assert_eq!(spans[0].span_id, session_span_id(&session.session_id));
        assert_eq!(
            spans[1].parent_span_id.as_deref(),
            Some(spans[0].span_id.as_str())
        );
    }

    #[test]
    fn spans_hierarchy_is_deeper_than_root_and_effects_are_attributed() {
        let mut lines = agent_root(4_901);
        lines.push(serde_json::json!({
            "timestamp_ns": 1_500_000_000u64, "pid": 4_901, "comm": "claude", "source": "file_access",
            "data": {"event": "FILE_OPEN", "filepath": "/tmp/a", "access_type": "Write", "risk_level": "low"}
        }));
        lines.push(http_request(2_000_000_000, 4_901, 41, "/v1/messages"));
        lines.push(http_response(
            2_400_000_000,
            4_901,
            41,
            vec![observation("anthropic", "llm_response", "completed")],
        ));
        let path = write_events(lines);
        let run = project_events("demo", &path);
        std::fs::remove_file(path).ok();
        let session = &run.sessions[0];
        let spans = &run.spans.get(&session.session_id).unwrap().spans;
        let root = &spans[0];
        let process_span = spans
            .iter()
            .find(|span| {
                span.attributes
                    .iter()
                    .any(|attribute| attribute.key == "process.pid")
            })
            .expect("process span");
        assert_eq!(
            process_span.parent_span_id.as_deref(),
            Some(root.span_id.as_str())
        );
        let effect = spans
            .iter()
            .find(|span| {
                span.attributes.iter().any(|attribute| {
                    attribute.key == "mtl.effect.kind"
                        && attribute.value.string_value.as_deref() == Some("file")
                })
            })
            .expect("effect span");
        assert_eq!(
            effect.parent_span_id.as_deref(),
            Some(process_span.span_id.as_str())
        );
        // Depth > 1: root -> process -> effect and root -> request.
        assert!(
            spans
                .iter()
                .any(|span| span.parent_span_id.as_deref() == Some(process_span.span_id.as_str()))
        );
        assert!(
            spans
                .iter()
                .any(|span| span.parent_span_id.as_deref() == Some(root.span_id.as_str()))
        );
        let request_span = spans.iter().find(|span| span.kind == "CLIENT").unwrap();
        assert_eq!(
            request_span.parent_span_id.as_deref(),
            Some(process_span.span_id.as_str()),
            "session -> process -> request lane"
        );
        assert_eq!(span_link_basis(request_span), Some("pid_process"));
        assert_eq!(session.spans, spans.len() as u64);
    }

    #[test]
    fn codex_pid_reuse_generates_separate_sessions_too() {
        // The attribution optimizations (ProcIndex, root resolution
        // memoization, session bucketing) are exercised by claude-only tests;
        // this pins them for a *different* embedded agent profile (Codex CLI,
        // matched by exe_basename "codex") so a profile-specific regression is
        // visible even when every fixture uses "claude".
        let pid = 4_800;
        let path = write_events(vec![
            process_exec(1_000, pid, 1, "codex"),
            http_request(1_500, pid, 77, "/v1/messages"),
            serde_json::json!({
                "timestamp_ns": 2_000, "pid": pid, "source": "process",
                "data": {"event": "EXIT", "start_time_ns": 1_000}
            }),
            process_exec(3_000, pid, 1, "codex"),
            http_request(3_500, pid, 88, "/v1/messages"),
        ]);
        let run = project_events("demo", &path);
        std::fs::remove_file(path).ok();
        let roots: Vec<_> = run
            .sessions
            .iter()
            .filter(|s| s.root_pid == Some(pid))
            .collect();
        assert_eq!(roots.len(), 2, "two codex generations make two sessions");
        let first = roots
            .iter()
            .find(|s| s.root_start_ns == Some(1_000))
            .unwrap();
        assert_eq!(first.requests, 1);
        assert_eq!(
            first.agent.as_ref().map(|a| a.name.as_str()),
            Some("Codex CLI")
        );
        let second = roots
            .iter()
            .find(|s| s.root_start_ns == Some(3_000))
            .unwrap();
        assert_eq!(second.requests, 1);
        assert_eq!(
            second.agent.as_ref().map(|a| a.name.as_str()),
            Some("Codex CLI")
        );
        assert_eq!(run.sessions.len(), 2);
    }

    #[test]
    fn gemini_session_is_attributed_with_its_agent_identity() {
        // Third embedded profile (Gemini CLI, exe_basename "gemini"): a single
        // process with a request must form one agent session named Gemini CLI.
        // Extends the non-claude attribution coverage (codex test above) so the
        // optimization regressions cannot hide behind a claude-only corpus.
        let pid = 4_900;
        let path = write_events(vec![
            process_exec(1_000, pid, 1, "gemini"),
            http_request(1_500, pid, 77, "/v1/messages"),
            serde_json::json!({
                "timestamp_ns": 2_000, "pid": pid, "source": "process",
                "data": {"event": "EXIT", "start_time_ns": 1_000}
            }),
        ]);
        let run = project_events("demo", &path);
        std::fs::remove_file(path).ok();
        let session = run
            .sessions
            .iter()
            .find(|s| s.root_pid == Some(pid))
            .expect("gemini agent session");
        assert_eq!(session.requests, 1);
        assert_eq!(
            session.agent.as_ref().map(|a| a.name.as_str()),
            Some("Gemini CLI")
        );
        assert_eq!(run.sessions.len(), 1);
    }

    #[test]
    fn reused_pid_does_not_drop_the_older_session_nor_its_events() {
        let pid = 4_900;
        let path = write_events(vec![
            process_exec(1_000, pid, 1, "claude"),
            http_request(1_500, pid, 77, "/v1/messages"),
            serde_json::json!({
                "timestamp_ns": 2_000, "pid": pid, "source": "process",
                "data": {"event": "EXIT", "start_time_ns": 1_000}
            }),
            process_exec(3_000, pid, 1, "claude"),
            http_request(3_500, pid, 88, "/v1/messages"),
        ]);
        let run = project_events("demo", &path);
        std::fs::remove_file(path).ok();
        let roots: Vec<_> = run
            .sessions
            .iter()
            .filter(|s| s.root_pid == Some(pid))
            .collect();
        assert_eq!(
            roots.len(),
            2,
            "two instances of the same PID make two sessions"
        );
        let first = roots
            .iter()
            .find(|s| s.root_start_ns == Some(1_000))
            .unwrap();
        assert_eq!(first.requests, 1);
        let second = roots
            .iter()
            .find(|s| s.root_start_ns == Some(3_000))
            .unwrap();
        assert_eq!(second.requests, 1);
    }

    #[test]
    fn child_of_reused_parent_without_exit_witness_belongs_to_live_generation() {
        let parent = 4_900;
        let path = write_events(vec![
            process_exec(1_000, parent, 1, "claude"),
            process_exec(3_000, parent, 1, "claude"),
            serde_json::json!({
                "timestamp_ns": 3_500, "pid": 4_901, "comm": "sh", "source": "process",
                "data": {"event": "EXEC", "pid": 4_901, "ppid": parent, "comm": "sh",
                         "filename": "/bin/sh", "start_time_ns": 3_500}
            }),
            http_request(3_600, 4_901, 77, "/v1/messages"),
        ]);
        let run = project_events("demo", &path);
        std::fs::remove_file(path).ok();
        let roots: Vec<_> = run
            .sessions
            .iter()
            .filter(|session| session.root_pid == Some(parent))
            .collect();
        assert_eq!(
            roots.len(),
            2,
            "two parent generations keep separate sessions"
        );
        let live = roots
            .iter()
            .find(|session| session.root_start_ns == Some(3_000))
            .unwrap();
        let old = roots
            .iter()
            .find(|session| session.root_start_ns == Some(1_000))
            .unwrap();
        assert_eq!(
            live.requests, 1,
            "child request belongs to the live generation"
        );
        assert_eq!(old.requests, 0);
    }

    #[test]
    fn children_of_a_reused_parent_pid_do_not_inherit_the_old_session() {
        let parent = 4_900;
        let path = write_events(vec![
            process_exec(1_000, parent, 1, "claude"),
            process_exec(1_500, 4_901, parent, "sh"),
            process_exec(3_000, 4_902, parent, "sh"),
            serde_json::json!({
                "timestamp_ns": 2_000, "pid": parent, "source": "process",
                "data": {"event": "EXIT", "start_time_ns": 1_000}
            }),
            http_request(1_600, 4_901, 77, "/v1/messages"),
            http_request(3_100, 4_902, 77, "/v1/messages"),
        ]);
        let run = project_events("demo", &path);
        std::fs::remove_file(path).ok();
        let agent = run
            .sessions
            .iter()
            .find(|session| session.root_pid == Some(parent))
            .unwrap();
        assert_eq!(agent.requests, 1);
        let fallback = run
            .sessions
            .iter()
            .find(|session| session.session_id == "run")
            .unwrap();
        assert_eq!(fallback.requests, 1);
        assert_eq!(run.sessions.len(), 2);
    }

    #[test]
    fn reused_pid_does_not_extend_the_retained_process_span() {
        let pid = 4_901;
        let exit = |timestamp_ns: u64, start_time_ns: u64| {
            serde_json::json!({
                "timestamp_ns": timestamp_ns, "pid": pid, "source": "process",
                "data": {"event": "EXIT", "start_time_ns": start_time_ns}
            })
        };
        let path = write_events(vec![
            process_exec(1_000, pid, 1, "claude"),
            exit(1_500, 200),
            exit(2_000, 1_000),
            process_exec(3_000, pid, 1, "node"),
            exit(4_000, 3_000),
        ]);
        let run = project_events("demo", &path);
        std::fs::remove_file(path).ok();
        let agent_session = run
            .sessions
            .iter()
            .find(|s| s.root_pid == Some(pid))
            .unwrap();
        let process = process_span_for(&run.spans[&agent_session.session_id].spans, u64::from(pid));
        assert_eq!(process.start_time_ns, 1_000);
        assert_eq!(process.end_time_ns, Some(2_000));
    }

    #[test]
    fn effects_after_process_exit_do_not_attach_to_its_span() {
        let pid = 4_901;
        let path = write_events(vec![
            process_exec(1_000, pid, 1, "claude"),
            serde_json::json!({
                "timestamp_ns": 3_000, "pid": pid, "source": "file_access",
                "data": {"event": "FILE_OPEN", "filepath": "/tmp/example"}
            }),
            serde_json::json!({
                "timestamp_ns": 2_000, "pid": pid, "source": "process",
                "data": {"event": "EXIT"}
            }),
        ]);
        let run = project_events("demo", &path);
        std::fs::remove_file(path).ok();
        let agent = run
            .sessions
            .iter()
            .find(|session| session.root_pid == Some(pid))
            .unwrap();
        assert_eq!(agent.files, 0);
        let fallback = run
            .sessions
            .iter()
            .find(|session| session.session_id == "run")
            .unwrap();
        assert_eq!(fallback.files, 1);
        let session = &fallback.session_id;
        let spans = &run.spans[session].spans;
        let effect = spans
            .iter()
            .find(|span| span.start_time_ns == 3_000 && span.name == "file access")
            .unwrap();
        assert_eq!(span_link_basis(effect), Some("unattributed"));
        assert_eq!(
            effect.parent_span_id.as_deref(),
            Some(spans[0].span_id.as_str())
        );
        let row = run.trajectories[session]
            .iter()
            .find(|row| row.span_id == effect.span_id)
            .unwrap();
        assert_eq!(row.parent_span_id, effect.parent_span_id);
        assert_eq!(run.diagnostics.unattributed_effects, 1);
    }

    #[test]
    fn unknown_duration_is_null_not_zero() {
        let mut lines = agent_root(5_001);
        lines.push(serde_json::json!({
            "timestamp_ns": 1_500_000_000u64, "pid": 5_001, "comm": "claude", "source": "file_access",
            "data": {"event": "FILE_OPEN", "filepath": "/tmp/a", "access_type": "Write", "risk_level": "low"}
        }));
        let path = write_events(lines);
        let run = project_events("demo", &path);
        std::fs::remove_file(path).ok();
        let session = &run.sessions[0];
        let spans = &run.spans.get(&session.session_id).unwrap().spans;
        let effect = spans
            .iter()
            .find(|span| {
                span.attributes.iter().any(|attribute| {
                    attribute.key == "mtl.effect.kind"
                        && attribute.value.string_value.as_deref() == Some("file")
                })
            })
            .unwrap();
        assert_eq!(effect.duration_ms, None);
        assert_eq!(effect.end_time_ns, None);
        assert!(
            !effect.open,
            "a completed effect witness is not an open span"
        );
    }

    /// One LLM response observation with explicit model/usage for cost tests.
    fn cost_observation(
        protocol: &str,
        model: &str,
        input_tokens: u64,
        output_tokens: u64,
        cache_read: Option<u64>,
        cache_write: Option<u64>,
    ) -> Value {
        let mut observation = observation(protocol, "llm_response", "completed");
        observation["model"] = serde_json::json!(model);
        observation["input_tokens"] = serde_json::json!(input_tokens);
        observation["output_tokens"] = serde_json::json!(output_tokens);
        observation["cache_read_input_tokens"] = serde_json::json!(cache_read);
        observation["cache_creation_input_tokens"] = serde_json::json!(cache_write);
        observation
    }

    /// 2026-06-15T00:00:00Z, before the 2026-11 price version.
    const NS_2026_06_15: u64 = 1_781_481_600_000_000_000;
    /// 2026-11-15T00:00:00Z, after the 2026-11 price version.
    const NS_2026_11_15: u64 = 1_794_700_800_000_000_000;

    #[test]
    fn list_price_cost_is_labelled_and_cache_is_priced_by_usage_type() {
        let mut lines = agent_root(6_001);
        lines.push(http_request(
            NS_2026_06_15 - 1_000_000_000,
            6_001,
            901,
            "/v1/messages",
        ));
        lines.push(http_response(
            NS_2026_06_15,
            6_001,
            901,
            vec![cost_observation(
                "anthropic",
                "claude-opus-5-5",
                1_000,
                200,
                Some(400),
                Some(100),
            )],
        ));
        let path = write_events(lines);
        let run = project_events("demo", &path);
        std::fs::remove_file(path).ok();
        let session = &run.sessions[0];
        // canonical prompt = 1000 + 400 + 100; chargeable input = 1000.
        // 1000*15 + 400*1.5 + 100*18.75 + 200*75 = 32475 micro-USD.
        assert_eq!(session.cost_micros, Some(32_475));
        assert_eq!(session.cost_currency.as_deref(), Some("USD"));
        assert_eq!(
            session.cost_kind.as_deref(),
            Some(pricing::COST_KIND_LIST_PRICE)
        );
        assert_eq!(session.cost_price_version.as_deref(), Some("2026-11-15"));

        let stats = run.stats.get(&session.session_id).unwrap();
        assert_eq!(stats.cost_micros, Some(32_475));
        assert_eq!(stats.cost_priced_requests, 1);
        assert_eq!(stats.requests, 1);
        assert_eq!(stats.cost_currency.as_deref(), Some("USD"));
        assert_eq!(
            stats.cost_kind.as_deref(),
            Some(pricing::COST_KIND_LIST_PRICE)
        );

        let rows = run.trajectories.get(&session.session_id).unwrap();
        let request = rows.iter().find(|row| row.kind == "request").unwrap();
        assert_eq!(request.cost_micros, Some(32_475));
        assert_eq!(
            request.cost_kind.as_deref(),
            Some(pricing::COST_KIND_LIST_PRICE)
        );
        assert!(
            rows.iter()
                .filter(|row| row.kind != "request")
                .all(|row| row.cost_micros.is_none())
        );
    }

    #[test]
    fn unknown_model_cost_is_null_not_zero() {
        let mut lines = agent_root(6_101);
        lines.push(http_request(
            NS_2026_06_15 - 1_000_000_000,
            6_101,
            902,
            "/v1/messages",
        ));
        lines.push(http_response(
            NS_2026_06_15,
            6_101,
            902,
            vec![cost_observation(
                "anthropic",
                "unpriced-model-9",
                1_000,
                200,
                None,
                None,
            )],
        ));
        let path = write_events(lines);
        let run = project_events("demo", &path);
        std::fs::remove_file(path).ok();
        let session = &run.sessions[0];
        assert_eq!(session.cost_micros, None);
        assert_eq!(session.cost_currency, None);
        assert_eq!(session.cost_kind, None);
        assert_eq!(session.cost_price_version, None);
        let stats = run.stats.get(&session.session_id).unwrap();
        assert_eq!(stats.cost_micros, None);
        assert_eq!(stats.cost_priced_requests, 0);
        assert_eq!(stats.requests, 1);
        let rows = run.trajectories.get(&session.session_id).unwrap();
        let request = rows.iter().find(|row| row.kind == "request").unwrap();
        assert_eq!(request.cost_micros, None);
        assert_eq!(request.cost_kind, None);
    }

    #[test]
    fn partial_coverage_keeps_a_priced_sum_and_a_denominator() {
        let mut lines = agent_root(6_201);
        lines.push(http_request(
            NS_2026_06_15 - 3_000_000_000,
            6_201,
            903,
            "/v1/messages",
        ));
        lines.push(http_response(
            NS_2026_06_15 - 2_000_000_000,
            6_201,
            903,
            vec![cost_observation(
                "anthropic",
                "claude-opus-5-5",
                1_000_000,
                0,
                None,
                None,
            )],
        ));
        lines.push(http_request(
            NS_2026_06_15 - 1_000_000_000,
            6_201,
            903,
            "/v1/messages",
        ));
        lines.push(http_response(
            NS_2026_06_15,
            6_201,
            903,
            vec![cost_observation(
                "anthropic",
                "unpriced-model-9",
                1_000_000,
                0,
                None,
                None,
            )],
        ));
        let path = write_events(lines);
        let run = project_events("demo", &path);
        std::fs::remove_file(path).ok();
        let session = &run.sessions[0];
        assert_eq!(session.requests, 2);
        assert_eq!(session.cost_micros, Some(15_000_000));
        let stats = run.stats.get(&session.session_id).unwrap();
        assert_eq!(stats.requests, 2);
        assert_eq!(stats.cost_micros, Some(15_000_000));
        assert_eq!(
            stats.cost_priced_requests, 1,
            "coverage denominator is priced requests, not all requests"
        );
        let rows = run.trajectories.get(&session.session_id).unwrap();
        let priced = rows
            .iter()
            .filter(|row| row.kind == "request" && row.cost_micros.is_some())
            .count();
        assert_eq!(priced, 1);
    }

    #[test]
    fn price_version_is_selected_by_request_capture_date() {
        let cost_at = |timestamp_ns: u64| {
            let mut lines = agent_root(6_301);
            lines.push(http_request(
                timestamp_ns - 1_000_000_000,
                6_301,
                904,
                "/v1/messages",
            ));
            lines.push(http_response(
                timestamp_ns,
                6_301,
                904,
                vec![cost_observation(
                    "anthropic",
                    "claude-opus-5-5",
                    1_000_000,
                    0,
                    None,
                    None,
                )],
            ));
            let path = write_events(lines);
            let run = project_events("demo", &path);
            std::fs::remove_file(path).ok();
            run.sessions[0].cost_micros.unwrap()
        };
        // 2026-06 uses the 2026-01 price ($15/M input); 2026-11 uses the
        // 2026-11 version ($16/M input). History is not rewritten.
        assert_eq!(cost_at(NS_2026_06_15), 15_000_000);
        assert_eq!(cost_at(NS_2026_11_15), 16_000_000);
    }

    #[test]
    fn cost_rounding_is_deterministic_half_up_micros() {
        let mut lines = agent_root(6_401);
        lines.push(http_request(
            NS_2026_06_15 - 1_000_000_000,
            6_401,
            905,
            "/v1/messages",
        ));
        lines.push(http_response(
            NS_2026_06_15,
            6_401,
            905,
            vec![cost_observation(
                "anthropic",
                "claude-haiku-4-5-20260101",
                3,
                1,
                None,
                None,
            )],
        ));
        let path = write_events(lines);
        let first = project_events("demo", &path);
        let second = project_events("demo", &path);
        std::fs::remove_file(path).ok();
        // 3 * 0.8 = 2.4 -> 2 micros; 1 * 4.0 = 4 micros; total 6.
        assert_eq!(first.sessions[0].cost_micros, Some(6));
        assert_eq!(second.sessions[0].cost_micros, Some(6));
        assert_eq!(
            first
                .stats
                .get(&first.sessions[0].session_id)
                .unwrap()
                .cost_micros,
            Some(6)
        );
    }

    #[test]
    fn ambiguous_exchange_has_no_per_request_cost() {
        let mut lines = agent_root(6_501);
        for offset in 0..2u64 {
            lines.push(http_request(
                NS_2026_06_15 - 2_000_000_000 + offset,
                6_501,
                906,
                "/v1/messages",
            ));
        }
        for offset in 0..2u64 {
            lines.push(http_response(
                NS_2026_06_15 + offset,
                6_501,
                906,
                vec![cost_observation(
                    "anthropic",
                    "claude-opus-5-5",
                    1_000,
                    100,
                    None,
                    None,
                )],
            ));
        }
        let path = write_events(lines);
        let run = project_events("demo", &path);
        std::fs::remove_file(path).ok();
        let session = &run.sessions[0];
        assert_eq!(session.pairing, "ambiguous");
        assert_eq!(session.cost_micros, None);
        let stats = run.stats.get(&session.session_id).unwrap();
        assert_eq!(stats.cost_micros, None);
        assert_eq!(stats.cost_priced_requests, 0);
    }

    #[test]
    fn demo_fixture_shape_projects_paired_requests_and_spans() {
        let fixture = include_str!("../../tests/fixtures/demo_observability_v1.json");
        let path =
            std::env::temp_dir().join(format!("mtl-demo-fixture-{}.log", std::process::id()));
        std::fs::write(&path, fixture).unwrap();
        let run = project_events("live", &path);
        std::fs::remove_file(path).ok();

        assert!(!run.sessions.is_empty());
        assert_eq!(run.diagnostics.source, "events_artifact");
        assert!(run.diagnostics.requests_total >= 3);
        assert!(run.diagnostics.requests_paired >= 1);
        assert!(run.diagnostics.ttft_requests >= 1);
        assert!(run.diagnostics.tools_dispatched >= 1);
        assert!(run.diagnostics.synthetic_ids);
        let session = run
            .sessions
            .iter()
            .find(|session| session.requests > 0)
            .expect("session with requests");
        let spans = run.spans.get(&session.session_id).unwrap();
        assert!(spans.spans.len() > 3);
        assert!(spans.spans[0].parent_span_id.is_none());
        assert!(spans.spans.iter().any(|span| span.parent_span_id.is_some()));
    }

    #[test]
    fn finish_reasons_are_an_otlp_string_array_not_a_comma_string() {
        let mut lines = agent_root(4_601);
        lines.push(http_request(2_000_000_000, 4_601, 33, "/v1/messages"));
        let mut response_observation = observation("anthropic", "llm_response", "completed");
        response_observation["finish_reasons"] = serde_json::json!(["end_turn", "max_tokens"]);
        lines.push(http_response(
            3_000_000_000,
            4_601,
            33,
            vec![response_observation],
        ));
        let path = write_events(lines);
        let run = project_events("demo", &path);
        std::fs::remove_file(path).ok();
        let session = &run.sessions[0];
        let spans = &run.spans.get(&session.session_id).unwrap().spans;
        let request = spans
            .iter()
            .find(|span| span.kind == "CLIENT")
            .expect("request span");
        let attribute = request
            .attributes
            .iter()
            .find(|attribute| attribute.key == "gen_ai.response.finish_reasons")
            .expect("finish_reasons attribute");
        // Semconv: string[]. A comma-joined string cannot be parsed losslessly.
        assert!(
            attribute.value.string_value.is_none(),
            "finish_reasons must not be a comma-joined string"
        );
        let array = attribute.value.array_value.as_ref().unwrap();
        let values: Vec<&str> = array
            .values
            .iter()
            .map(|value| value.string_value.as_deref().unwrap())
            .collect();
        assert_eq!(values, vec!["end_turn", "max_tokens"]);
        // Serialized OTLP JSON shape.
        let serialized = serde_json::to_value(attribute).unwrap();
        assert_eq!(
            serialized["value"]["arrayValue"]["values"][0]["stringValue"],
            "end_turn"
        );
    }

    #[test]
    fn pre_order_locks_ancestry_before_parent_and_detached_after() {
        // Build a small tree by hand: root -> a -> b, plus a detached span c.
        // pre-order keeps every span whose parent is absent after the reachable
        // tree, each group sorted by (start_ns, span_id). Changing the traversal
        // order would break this contract, so the test pins it before the O(n)
        // rewrite.
        let root = Span {
            trace_id: "t".into(),
            span_id: "root".into(),
            parent_span_id: None,
            name: "root".into(),
            kind: "INTERNAL".into(),
            semantic_kind: "session".into(),
            start_time_ns: 100,
            end_time_ns: None,
            duration_ms: None,
            status: SpanStatus::unset(),
            attributes: Vec::new(),
            events: Vec::new(),
            mtl_observation_id: None,
            open: true,
        };
        let a = Span {
            span_id: "a".into(),
            parent_span_id: Some("root".into()),
            start_time_ns: 200,
            ..root.clone()
        };
        let b = Span {
            span_id: "b".into(),
            parent_span_id: Some("a".into()),
            start_time_ns: 300,
            ..root.clone()
        };
        let detached = Span {
            span_id: "detached".into(),
            parent_span_id: Some("missing".into()),
            start_time_ns: 150,
            ..root.clone()
        };
        let ordered = pre_order_spans(vec![root.clone(), detached, a.clone(), b.clone()], "root");
        assert_eq!(
            ordered
                .iter()
                .map(|span| span.span_id.as_str())
                .collect::<Vec<_>>(),
            vec!["root", "a", "b", "detached"],
            "root-first, then children before siblings, then detached"
        );
        assert_eq!(ordered[0], root);
    }
}
