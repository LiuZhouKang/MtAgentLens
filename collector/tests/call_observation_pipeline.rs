// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! End-to-end persistence/broadcast pins for protocol-neutral call metadata.
//!
//! The analyzer only annotates the existing event: the FileLogger and the live
//! SSE frame must carry the same `data.call_observations` list, and a stdio
//! event must remain a terminal stdio fact rather than being rewritten into an
//! LLM response.

use futures::stream;
use futures::stream::StreamExt;
use mtagentlens::framework::analyzers::call_observation::{
    CALL_OBSERVATION_SCHEMA, CallKind, CallObservation, CallProtocol, CallStatus, RpcIdType,
};
use mtagentlens::framework::analyzers::sse_processor::SSEProcessor;
use mtagentlens::framework::analyzers::{Analyzer, CallObservationAnalyzer, FileLogger};
use mtagentlens::framework::core::Event;
use mtagentlens::server::live_sse::LiveSseEvent;
use serde_json::{Value, json};

fn ssl_event(tid: u64, timestamp: u64, body: &str) -> Event {
    Event::new_with_timestamp(
        timestamp,
        "ssl".to_string(),
        4242,
        "agent".to_string(),
        json!({
            "pid": 4242,
            "tid": tid,
            "function": "SSL_read",
            "data": body
        }),
    )
}

async fn annotate(events: Vec<Event>) -> Vec<Event> {
    let mut analyzer = CallObservationAnalyzer::new();
    analyzer
        .process(Box::pin(stream::iter(events)))
        .await
        .expect("CallObservationAnalyzer must accept the stream")
        .collect()
        .await
}

fn observations(event: &Event) -> Vec<CallObservation> {
    serde_json::from_value(
        event
            .data
            .get("call_observations")
            .cloned()
            .unwrap_or_else(|| json!([])),
    )
    .expect("call_observations must match the shared DTO")
}

async fn logged_event(event: Event) -> Event {
    let directory = tempfile::tempdir().expect("tempdir");
    let path = directory.path().join("events.jsonl");
    let mut logger = FileLogger::new(&path).expect("FileLogger");
    let output = logger
        .process(Box::pin(stream::iter(vec![event])))
        .await
        .expect("FileLogger must accept the stream")
        .collect::<Vec<_>>()
        .await;
    assert_eq!(output.len(), 1);
    let line = std::fs::read_to_string(&path).expect("events artifact");
    serde_json::from_str(line.trim()).expect("logged event must be JSON")
}

#[tokio::test]
async fn streaming_metadata_is_persisted_and_broadcast_without_fabricated_timing() {
    let chunks = vec![
        ssl_event(
            17,
            1_000,
            r#"event: message_start
data: {"type":"message_start","message":{"id":"msg_1","model":"claude-synthetic","usage":{"input_tokens":10,"output_tokens":1,"cache_creation_input_tokens":2,"cache_read_input_tokens":3}}}

"#,
        ),
        ssl_event(
            17,
            1_001,
            r#"event: content_block_start
data: {"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"toolu_1","name":"Read","input":{}}}

"#,
        ),
        ssl_event(
            17,
            1_002,
            r#"event: content_block_delta
data: {"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"path\":\"/tmp\"}"}}

"#,
        ),
        ssl_event(
            17,
            1_003,
            r#"event: message_delta
data: {"type":"message_delta","delta":{"stop_reason":"tool_use"},"usage":{"output_tokens":2}}

event: message_stop
data: {"type":"message_stop"}

"#,
        ),
    ];

    let mut processor = SSEProcessor::new_with_timeout(30_000);
    let merged: Vec<Event> = processor
        .process(Box::pin(stream::iter(chunks)))
        .await
        .expect("SSEProcessor")
        .collect()
        .await;
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].source, "sse_processor");

    let annotated = annotate(merged).await;
    assert_eq!(annotated.len(), 1);
    let observed = observations(&annotated[0]);
    assert_eq!(observed.len(), 1);
    assert_eq!(observed[0].schema, CALL_OBSERVATION_SCHEMA);
    assert_eq!(observed[0].protocol, CallProtocol::Anthropic);
    assert_eq!(observed[0].kind, CallKind::LlmResponse);
    assert_eq!(observed[0].status, CallStatus::Completed);
    assert_eq!(observed[0].response_id.as_deref(), Some("msg_1"));
    assert_eq!(observed[0].model.as_deref(), Some("claude-synthetic"));
    assert_eq!(observed[0].input_tokens, Some(10));
    assert_eq!(observed[0].output_tokens, Some(2));
    assert_eq!(observed[0].cache_creation_input_tokens, Some(2));
    assert_eq!(observed[0].cache_read_input_tokens, Some(3));
    assert_eq!(observed[0].tool_names, vec!["Read"]);
    assert_eq!(observed[0].finish_reasons, vec!["tool_use"]);
    assert!(observed[0].streaming);
    assert_eq!(observed[0].latency_ns, None);
    assert_eq!(observed[0].ttft_ns, None);
    assert_eq!(annotated[0].data["sse_events"].as_array().unwrap().len(), 5);

    let logged = logged_event(annotated[0].clone()).await;
    let from_log = observations(&logged);
    assert_eq!(from_log, observed);

    let frame = LiveSseEvent::raw(&annotated[0], Some("1".into()));
    let payload: Value = serde_json::from_str(&frame.data).expect("live SSE payload");
    assert_eq!(payload["source"], json!("sse_processor"));
    assert_eq!(payload["data"]["call_observations"], json!(observed));
}

#[tokio::test]
async fn stdio_mcp_metadata_stays_terminal_and_is_persisted_and_broadcast() {
    let request = r#"{"jsonrpc":"2.0","id":7,"method":"tools/call","params":{"name":"read_file","arguments":{"path":"/tmp/x","token":"sk-secret"}}}"#;
    let split = 35;
    let first = Event::new_with_timestamp(
        2_000,
        "stdio".to_string(),
        5150,
        "mcp-server".to_string(),
        json!({
            "direction": "WRITE",
            "timestamp_ns": 2_000,
            "pid": 5150,
            "fd": 0,
            "fd_role": "stdin",
            "fd_target": "pipe:[99]",
            "copy_failed": false,
            "truncated": false,
            "data": &request[..split],
        }),
    );
    let second = Event::new_with_timestamp(
        2_001,
        "stdio".to_string(),
        5150,
        "mcp-server".to_string(),
        json!({
            "direction": "WRITE",
            "timestamp_ns": 2_001,
            "pid": 5150,
            "fd": 0,
            "fd_role": "stdin",
            "fd_target": "pipe:[99]",
            "copy_failed": false,
            "truncated": false,
            "data": format!("{}\n", &request[split..]),
        }),
    );

    let annotated = annotate(vec![first, second]).await;
    assert_eq!(annotated.len(), 2);
    assert!(observations(&annotated[0]).is_empty());
    assert_eq!(annotated[0].source, "stdio");

    let event = &annotated[1];
    assert_eq!(
        event.source, "stdio",
        "stdio stays terminal for responsibility"
    );
    assert_eq!(event.timestamp, 2_001);
    assert_eq!(event.pid, 5150);
    assert_eq!(event.comm, "mcp-server");
    assert!(
        event.data.get("data").is_some(),
        "source payload is preserved"
    );

    let observed = observations(event);
    assert_eq!(observed.len(), 1);
    assert_eq!(observed[0].protocol, CallProtocol::Mcp);
    assert_eq!(observed[0].kind, CallKind::McpRequest);
    assert_eq!(observed[0].status, CallStatus::Observed);
    assert_eq!(observed[0].operation.as_deref(), Some("tools/call"));
    let rpc_id = observed[0].rpc_id.as_ref().expect("numeric rpc id");
    assert_eq!(rpc_id.r#type, RpcIdType::Number);
    assert_eq!(rpc_id.value, "7");
    assert_eq!(observed[0].tool_names, vec!["read_file"]);
    assert_eq!(observed[0].latency_ns, None);
    assert_eq!(observed[0].ttft_ns, None);
    let annotation = serde_json::to_string(&event.data["call_observations"]).unwrap();
    assert!(!annotation.contains("/tmp/x"));
    assert!(!annotation.contains("sk-secret"));

    let logged = logged_event(event.clone()).await;
    assert_eq!(observations(&logged), observed);

    let frame = LiveSseEvent::raw(event, Some("2".into()));
    let payload: Value = serde_json::from_str(&frame.data).expect("live SSE payload");
    assert_eq!(payload["source"], json!("stdio"));
    assert_eq!(payload["data"]["call_observations"], json!(observed));
}

#[tokio::test]
async fn gemini_multi_candidate_stream_is_counted_once_end_to_end() {
    let chunks = vec![
        ssl_event(
            18,
            3_000,
            "data: {\"candidates\":[{\"index\":0,\"content\":{\"parts\":[{\"text\":\"a\"}]}},{\"index\":1,\"content\":{\"parts\":[{\"text\":\"b\"}]}}],\"responseId\":\"gemini-multi\"}\n\n",
        ),
        ssl_event(
            18,
            3_001,
            "data: {\"candidates\":[{\"index\":0,\"content\":{\"parts\":[]},\"finishReason\":\"STOP\"}],\"responseId\":\"gemini-multi\"}\n\n",
        ),
        ssl_event(
            18,
            3_002,
            "data: {\"candidates\":[{\"index\":1,\"content\":{\"parts\":[{\"functionCall\":{\"name\":\"tool_b\",\"args\":{}}}]},\"finishReason\":\"STOP\"}],\"responseId\":\"gemini-multi\"}\n\n",
        ),
    ];

    let mut processor = SSEProcessor::new_with_timeout(30_000);
    let merged: Vec<Event> = processor
        .process(Box::pin(stream::iter(chunks)))
        .await
        .expect("SSEProcessor")
        .collect()
        .await;
    assert_eq!(
        merged.len(),
        1,
        "candidates finishing at different times are one response stream"
    );

    let annotated = annotate(merged).await;
    let observed = observations(&annotated[0]);
    assert_eq!(observed.len(), 1, "one API call is one observation");
    assert_eq!(observed[0].protocol, CallProtocol::Gemini);
    assert_eq!(observed[0].status, CallStatus::Completed);
    assert_eq!(observed[0].response_id.as_deref(), Some("gemini-multi"));
    assert_eq!(observed[0].tool_names, vec!["tool_b"]);
}

#[test]
fn golden_fixture_is_the_exact_shared_snapshot() {
    let raw = include_str!("fixtures/call_observation_v1.json").trim();
    let snapshot: Value = serde_json::from_str(raw).expect("golden snapshot");
    assert_eq!(snapshot["schema"], "mtagentlens.calls/v1");
    assert_eq!(
        snapshot["observations"][0]["timestamp_ns"],
        "1700000000000000000"
    );
    let wire = snapshot["observations"][0]["observation"].clone();
    let observation: CallObservation =
        serde_json::from_value(wire.clone()).expect("golden fixture DTO");
    assert_eq!(serde_json::to_value(&observation).unwrap(), wire);
    assert_eq!(observation.schema, CALL_OBSERVATION_SCHEMA);
    assert_eq!(observation.protocol, CallProtocol::Anthropic);
    assert_eq!(observation.kind, CallKind::LlmResponse);
    assert_eq!(observation.status, CallStatus::Completed);
    assert_eq!(observation.model.as_deref(), Some("synthetic-model"));
    assert_eq!(observation.operation.as_deref(), Some("generate"));
    assert_eq!(
        observation.response_id.as_deref(),
        Some("synthetic-response")
    );
    assert_eq!(observation.rpc_id, None);
    assert_eq!(observation.input_tokens, Some(10));
    assert_eq!(observation.output_tokens, Some(2));
    assert_eq!(observation.cache_creation_input_tokens, None);
    assert_eq!(observation.cache_read_input_tokens, None);
    assert_eq!(observation.tool_names, vec!["Read"]);
    assert_eq!(observation.finish_reasons, vec!["tool_use"]);
    assert!(!observation.streaming);
    assert_eq!(observation.latency_ns, None);
    assert_eq!(observation.ttft_ns, None);
}
