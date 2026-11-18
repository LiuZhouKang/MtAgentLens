// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 MtAgentLens Project

//! End-to-end routing pins for provider-native streaming tool calls.
//!
//! Each test feeds raw captured SSL reads through `SSEProcessor::process`,
//! then hands the merged event to the real `dispatch_event` routing entry
//! point. That is the runtime path: `ResponsibilityRuntime::route_event`
//! delegates to `dispatch_event`, and `dispatch_event` rebuilds the SSE body
//! from the preserved `sse_events` before calling `IntentExtractor`. Asserting
//! on the buffer therefore proves the source bytes survived all three stages.

use futures::stream;
use futures::stream::StreamExt;
use mtagentlens::framework::analyzers::Analyzer;
use mtagentlens::framework::analyzers::sse_processor::SSEProcessor;
use mtagentlens::framework::core::Event;
use mtagentlens::responsibility::runtime::{GraphDeltaBuffer, dispatch_event};
use mtagentlens::responsibility::types::{IntentAuthoritySource, NativeToolCallFormat, ProcessId};
use mtagentlens::responsibility::{EvidenceCorrelator, IdentityResolver, SignalGraph};
use serde_json::json;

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

async fn finalize(chunks: Vec<Event>) -> Vec<Event> {
    let mut processor = SSEProcessor::new_with_timeout(30_000);
    let output: Vec<Event> = processor
        .process(Box::pin(stream::iter(chunks)))
        .await
        .expect("SSEProcessor must accept the stream")
        .collect()
        .await;
    output
        .into_iter()
        .filter(|event| event.source == "sse_processor")
        .collect()
}

fn route(event: &Event) -> GraphDeltaBuffer {
    let mut graph = SignalGraph::new();
    let mut identity = IdentityResolver::new();
    let mut correlator = EvidenceCorrelator::new();
    let mut buffer = GraphDeltaBuffer::new();
    dispatch_event(
        event,
        &mut graph,
        &mut identity,
        &mut correlator,
        &mut buffer,
    );
    buffer
}

#[tokio::test]
async fn responses_tool_only_stream_routes_one_complete_intent() {
    let chunks = vec![
        ssl_event(
            21,
            1_000,
            r#"event: response.created
data: {"type":"response.created","response":{"id":"resp_1","status":"in_progress","output":[]}}

"#,
        ),
        ssl_event(
            21,
            1_001,
            r#"event: response.output_item.done
data: {"type":"response.output_item.done","output_index":0,"item":{"type":"function_call","id":"fc_1","call_id":"call_1","name":"get_weather","arguments":"{\"location\":\"Tokyo\"}"}}

"#,
        ),
        ssl_event(
            21,
            1_002,
            r#"event: response.completed
data: {"type":"response.completed","response":{"id":"resp_1","status":"completed","output":[{"type":"function_call","id":"fc_1","call_id":"call_1","name":"get_weather","arguments":"{\"location\":\"Tokyo\"}"}]}}

"#,
        ),
    ];

    let merged = finalize(chunks).await;
    assert_eq!(merged.len(), 1, "one Responses stream must route once");
    assert_eq!(
        merged[0].data.get("message_id").and_then(|v| v.as_str()),
        Some("resp_1")
    );

    let buffer = route(&merged[0]);
    assert_eq!(buffer.intents.len(), 1, "one observed call, one intent");
    let intent = &buffer.intents[0];
    assert_eq!(intent.tool_name, "get_weather");
    assert_eq!(
        intent.authority_source,
        IntentAuthoritySource::SseResponseToolUse
    );
    assert_eq!(
        intent.process_id,
        ProcessId::new(4242, 0),
        "routing must keep the captured process"
    );
    let native = intent.native_tool_call.as_ref().expect("call_id observed");
    assert_eq!(native.id, "call_1");
    assert_eq!(native.format, NativeToolCallFormat::OpenAiResponses);
}

#[tokio::test]
async fn gemini_function_call_stream_routes_one_intent_without_inventing_an_id() {
    let chunks = vec![
        ssl_event(
            22,
            2_000,
            r#"data: {"candidates":[{"content":{"parts":[{"functionCall":{"name":"get_weather","args":{"location":"Tokyo"}}}],"role":"model"}}],"modelVersion":"gemini-2.5-flash","responseId":"resp_g1"}

"#,
        ),
        ssl_event(
            22,
            2_001,
            r#"data: {"candidates":[{"content":{"parts":[],"role":"model"},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":12,"candidatesTokenCount":8,"totalTokenCount":20},"modelVersion":"gemini-2.5-flash","responseId":"resp_g1"}

"#,
        ),
    ];

    let merged = finalize(chunks).await;
    assert_eq!(merged.len(), 1, "one Gemini stream must route once");
    assert_eq!(
        merged[0].data.get("message_id").and_then(|v| v.as_str()),
        Some("resp_g1")
    );

    let buffer = route(&merged[0]);
    assert_eq!(buffer.intents.len(), 1);
    let intent = &buffer.intents[0];
    assert_eq!(intent.tool_name, "get_weather");
    assert_eq!(
        intent.authority_source,
        IntentAuthoritySource::SseResponseToolUse
    );
    assert!(
        intent.native_tool_call.is_none(),
        "Gemini supplied no id; the collector must not synthesise one"
    );
}

#[tokio::test]
async fn anthropic_tool_stream_still_routes() {
    let chunks = vec![
        ssl_event(
            23,
            3_000,
            r#"event: message_start
data: {"type":"message_start","message":{"id":"msg_1"}}

"#,
        ),
        ssl_event(
            23,
            3_001,
            r#"event: content_block_start
data: {"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"toolu_1","name":"Bash","input":{}}}

"#,
        ),
        ssl_event(
            23,
            3_002,
            r#"event: content_block_delta
data: {"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"command\":\"ls\"}"}}

"#,
        ),
        ssl_event(
            23,
            3_003,
            r#"event: content_block_stop
data: {"type":"content_block_stop","index":0}

"#,
        ),
        ssl_event(
            23,
            3_004,
            r#"event: message_stop
data: {"type":"message_stop"}

"#,
        ),
    ];

    let merged = finalize(chunks).await;
    assert_eq!(merged.len(), 1, "Anthropic compatibility must not regress");

    let buffer = route(&merged[0]);
    assert_eq!(buffer.intents.len(), 1);
    assert_eq!(buffer.intents[0].tool_name, "Bash");
    let native = buffer.intents[0]
        .native_tool_call
        .as_ref()
        .expect("tool_use id observed");
    assert_eq!(native.id, "toolu_1");
    assert_eq!(native.format, NativeToolCallFormat::Anthropic);
}

#[tokio::test]
async fn openai_chat_tool_stream_still_routes() {
    let chunks = vec![
        ssl_event(
            24,
            4_000,
            r#"data: {"id":"chatcmpl-1","choices":[{"index":0,"delta":{"tool_calls":[{"index":0,"id":"call_chat","function":{"name":"Bash","arguments":"{\"command\":\"ls\"}"}}]}}]}

"#,
        ),
        ssl_event(24, 4_001, "data: [DONE]\n\n"),
    ];

    let merged = finalize(chunks).await;
    assert_eq!(
        merged.len(),
        1,
        "OpenAI Chat compatibility must not regress"
    );

    let buffer = route(&merged[0]);
    assert_eq!(buffer.intents.len(), 1);
    assert_eq!(buffer.intents[0].tool_name, "Bash");
    let native = buffer.intents[0]
        .native_tool_call
        .as_ref()
        .expect("tool_calls id observed");
    assert_eq!(native.id, "call_chat");
    assert_eq!(native.format, NativeToolCallFormat::OpenAi);
}
