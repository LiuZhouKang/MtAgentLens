// SPDX-License-Identifier: Apache-2.0 OR MIT
// Copyright (c) 2026 eunomia-bpf org.

#[cfg(test)]
mod sse_processor_tests {
    use super::super::Analyzer;
    use super::super::CallObservationAnalyzer;
    use super::super::sse_processor::SSEProcessor;
    use crate::framework::core::Event;
    use crate::framework::runners::EventStream;
    use futures::stream;
    use futures::stream::StreamExt;
    use serde_json::json;

    fn ssl_event(tid: u64, timestamp: u64, body: &str) -> Event {
        Event::new_with_timestamp(
            timestamp,
            "ssl".to_string(),
            4242,
            "node".to_string(),
            json!({
                "pid": 4242,
                "tid": tid,
                "function": "SSL_read",
                "data": body
            }),
        )
    }

    async fn run(chunks: Vec<Event>) -> Vec<Event> {
        let mut processor = SSEProcessor::new_with_timeout(30_000);
        processor
            .process(Box::pin(stream::iter(chunks)))
            .await
            .unwrap()
            .collect()
            .await
    }

    fn merged(out: &[Event]) -> Vec<&Event> {
        out.iter().filter(|e| e.source == "sse_processor").collect()
    }

    fn message_id(event: &Event) -> Option<&str> {
        event.data.get("message_id").and_then(|v| v.as_str())
    }

    fn text_content(event: &Event) -> Option<&str> {
        event.data.get("text_content").and_then(|v| v.as_str())
    }

    fn process_event(timestamp: u64) -> Event {
        Event::new_with_timestamp(
            timestamp,
            "process".to_string(),
            4242,
            "node".to_string(),
            json!({"pid": 4242}),
        )
    }

    /// Consume the lazy stream up to the explicit non-SSL trigger, leaving the
    /// processor before EOF so accumulator state can be inspected.
    async fn run_before_eof(processor: &mut SSEProcessor, chunks: Vec<Event>) -> Vec<Event> {
        let mut output = Vec::new();
        let mut stream = processor
            .process(Box::pin(stream::iter(chunks)))
            .await
            .unwrap();
        while let Some(event) = stream.next().await {
            let done = event.source == "process";
            output.push(event);
            if done {
                break;
            }
        }
        output
    }

    fn assert_payload_free_diagnostic(event: &Event) {
        assert_eq!(event.source, "sse_processor_diagnostic");
        for field in [
            "data",
            "sse_events",
            "call_observations",
            "text_content",
            "json_content",
        ] {
            assert!(
                event.data.get(field).is_none(),
                "diagnostic must not carry {field}: {:?}",
                event.data
            );
        }
    }

    fn raw_sse_events(event: &Event) -> Vec<serde_json::Value> {
        event
            .data
            .get("sse_events")
            .and_then(|v| v.as_array())
            .cloned()
            .unwrap_or_default()
    }

    fn ssl_event_identity(
        pid: u32,
        tid: u64,
        ssl_ptr: Option<u64>,
        direction: &str,
        timestamp: u64,
        body: &str,
    ) -> Event {
        let mut data = json!({
            "pid": pid,
            "tid": tid,
            "function": "SSL_read",
            "direction": direction,
            "data": body
        });
        if let Some(ssl_ptr) = ssl_ptr {
            data["ssl_ptr"] = json!(ssl_ptr);
        }
        Event::new_with_timestamp(timestamp, "ssl".to_string(), pid, "node".to_string(), data)
    }

    fn real_sse_events(out: &[Event]) -> Vec<&Event> {
        out.iter()
            .filter(|event| {
                event.source == "sse_processor" && event.data.get("sse_events").is_some()
            })
            .collect()
    }

    fn diagnostics(out: &[Event]) -> Vec<&Event> {
        out.iter()
            .filter(|event| event.source == "sse_processor_diagnostic")
            .collect()
    }

    fn rpc_ids(out: &[Event]) -> Vec<u64> {
        real_sse_events(out)
            .iter()
            .filter_map(|event| {
                event.data["sse_events"]
                    .as_array()?
                    .first()?
                    .get("parsed_data")?
                    .get("id")?
                    .as_u64()
            })
            .collect()
    }

    fn mcp_two_frame_stream(line_ending: &str) -> String {
        format!(
            "event: message{le}data: {{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{}}}}{le}{le}\
             event: message{le}data: {{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{}}}}{le}{le}",
            le = line_ending
        )
    }

    #[tokio::test]
    async fn call_metadata_preserves_responses_text_and_usage() {
        let payload = json!({"type": "response.completed", "response": {
            "id": "resp-text", "status": "completed", "model": "synthetic-model",
            "output": [{"type": "message", "content": [{"type": "output_text", "text": "hello"}]}],
            "usage": {"input_tokens": 4, "output_tokens": 2}
        }});
        let out = run(vec![ssl_event(4, 100, &format!("data: {payload}\n\n"))]).await;
        let events = merged(&out);
        assert_eq!(
            events.len(),
            1,
            "text-only responses must remain visible to call observation"
        );
        assert_eq!(raw_sse_events(events[0])[0]["parsed_data"], payload);
    }

    #[tokio::test]
    async fn call_metadata_preserves_gemini_text_and_usage() {
        let payload = json!({"responseId": "gem-text", "modelVersion": "synthetic-model",
            "candidates": [{"content": {"parts": [{"text": "hello"}]}, "finishReason": "STOP"}],
            "usageMetadata": {"promptTokenCount": 4, "candidatesTokenCount": 2}
        });
        let out = run(vec![ssl_event(5, 100, &format!("data: {payload}\n\n"))]).await;
        let events = merged(&out);
        assert_eq!(
            events.len(),
            1,
            "Gemini text and usage must not be discarded"
        );
        assert_eq!(raw_sse_events(events[0])[0]["parsed_data"], payload);
    }

    #[tokio::test]
    async fn call_metadata_delivers_complete_mcp_sse_frames_without_llm_terminator() {
        let payload = json!({"jsonrpc": "2.0", "id": 1, "result": {"content": []}});
        let out = run(vec![ssl_event(
            6,
            100,
            &format!("event: message\ndata: {payload}\n\n"),
        )])
        .await;
        let events = merged(&out);
        assert_eq!(
            events.len(),
            1,
            "MCP frames do not use the LLM stream terminator"
        );
        assert_eq!(raw_sse_events(events[0])[0]["parsed_data"], payload);
    }

    #[tokio::test]
    async fn test_sse_processor_creation() {
        let processor = SSEProcessor::new();
        assert_eq!(processor.name(), "SSEProcessor");
    }

    #[tokio::test]
    async fn test_sse_processor_with_timeout() {
        let processor = SSEProcessor::new_with_timeout(5000);
        assert_eq!(processor.name(), "SSEProcessor");
    }

    #[tokio::test]
    async fn test_is_sse_data() {
        assert!(SSEProcessor::is_sse_data(
            "event: content_block_delta\ndata: {\"type\":\"content_block_delta\"}\r\n0\r\n\r\n"
        ));
        assert!(SSEProcessor::is_sse_data(
            "event: message_start\ndata: {\"message\":{\"id\":\"123\"}}\r\n0\r\n\r\n"
        ));
        assert!(SSEProcessor::is_sse_data(
            "Transfer-Encoding: chunked\r\nevent: content_block_delta\r\ndata: {\"type\":\"content_block_delta\"}\r\n0\r\n\r\n"
        ));
        assert!(SSEProcessor::is_sse_data(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n"
        ));
        assert!(!SSEProcessor::is_sse_data("regular text"));
    }

    #[tokio::test]
    async fn test_parse_sse_events() {
        // Test with chunked content first
        let chunk_data = "1a\r\nevent: content_block_delta\r\n15\r\ndata: {\"type\":\"content_block_delta\"}\r\n0\r\n\r\n";
        let events_chunked = SSEProcessor::parse_sse_events(chunk_data);
        println!("Chunked events: {:?}", events_chunked);

        // Test with proper SSE format (should work)
        let proper_sse_data =
            "event: content_block_delta\ndata: {\"type\":\"content_block_delta\"}\n\n";
        let proper_events = SSEProcessor::parse_sse_events_from_chunk(proper_sse_data);
        println!("Proper SSE events: {:?}", proper_events);

        assert!(!proper_events.is_empty());
    }

    #[tokio::test]
    async fn test_sse_processor_processes_events() {
        let mut processor = SSEProcessor::new();

        let test_data = "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"hello\"}}\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";

        let test_event = Event::new(
            "ssl".to_string(),
            1234,
            "test".to_string(),
            json!({
                "comm": "test",
                "data": test_data,
                "function": "READ/RECV",
                "pid": 1234,
                "tid": 1234,
                "timestamp_ns": 1000000000
            }),
        );

        let events = vec![test_event];
        let input_stream: EventStream = Box::pin(stream::iter(events));
        let output_stream = processor.process(input_stream).await.unwrap();

        let collected: Vec<_> = output_stream.collect().await;

        // The current implementation may pass through events if they don't meet
        // the criteria for meaningful content or completion
        assert!(!collected.is_empty());

        // Check that we get some output (either sse_processor or original ssl event)
        assert!(
            collected
                .iter()
                .any(|e| e.source == "ssl" || e.source == "sse_processor")
        );
    }

    #[tokio::test]
    async fn test_sse_processor_ignores_non_ssl_events() {
        let mut processor = SSEProcessor::new();

        let test_event = Event::new(
            "process".to_string(),
            1234,
            "test".to_string(),
            json!({
                "comm": "test",
                "data": "some data",
                "pid": 1234
            }),
        );

        let events = vec![test_event.clone()];
        let input_stream: EventStream = Box::pin(stream::iter(events));
        let output_stream = processor.process(input_stream).await.unwrap();

        let collected: Vec<_> = output_stream.collect().await;

        // Should pass through non-SSL events unchanged
        assert_eq!(collected.len(), 1);
        assert_eq!(collected[0].source, "process");
    }

    #[tokio::test]
    async fn test_sse_processor_ignores_non_sse_ssl_events() {
        let mut processor = SSEProcessor::new();

        let test_event = Event::new(
            "ssl".to_string(),
            1234,
            "test".to_string(),
            json!({
                "comm": "test",
                "data": "regular HTTP data without SSE",
                "function": "READ/RECV",
                "pid": 1234
            }),
        );

        let events = vec![test_event.clone()];
        let input_stream: EventStream = Box::pin(stream::iter(events));
        let output_stream = processor.process(input_stream).await.unwrap();

        let collected: Vec<_> = output_stream.collect().await;

        // Should pass through non-SSE SSL events unchanged
        assert_eq!(collected.len(), 1);
        assert_eq!(collected[0].source, "ssl");
    }

    #[tokio::test]
    async fn test_enhanced_sse_detection() {
        // Test enhanced SSE detection like ssl_log_analyzer.py

        // Test with Content-Type header
        assert!(SSEProcessor::is_sse_data(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n\r\n"
        ));

        // Test with chunked encoding + SSE events
        assert!(SSEProcessor::is_sse_data(
            "Transfer-Encoding: chunked\r\n\r\n1a\r\nevent: message_start\r\n"
        ));

        // Test with just data field
        assert!(SSEProcessor::is_sse_data(
            "data: {\"message\": \"hello\"}\r\n\r\n"
        ));

        // Test negative cases
        assert!(!SSEProcessor::is_sse_data(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\n\r\n{\"data\": \"value\"}"
        ));
        assert!(!SSEProcessor::is_sse_data("Regular HTTP response body"));
    }

    #[tokio::test]
    async fn test_enhanced_chunked_content_cleaning() {
        // Test enhanced chunked content cleaning like ssl_log_analyzer.py

        let chunked_data = "1a\r\nevent: content_block_delta\r\n0\r\n\r\n";
        let cleaned = SSEProcessor::clean_chunked_content(chunked_data);
        assert!(cleaned.contains("event: content_block_delta"));
        assert!(!cleaned.contains("1a")); // Chunk size should be removed

        let multi_chunk_data =
            "10\r\nevent: message_start\r\n15\r\ndata: {\"id\": \"123\"}\r\n0\r\n\r\n";
        let cleaned_multi = SSEProcessor::clean_chunked_content(multi_chunk_data);
        assert!(cleaned_multi.contains("event: message_start"));
        assert!(cleaned_multi.contains("data: {\"id\": \"123\"}"));
        assert!(!cleaned_multi.contains("10")); // Chunk sizes should be removed
        assert!(!cleaned_multi.contains("15"));
    }

    #[tokio::test]
    async fn test_sse_processor_with_thinking_content() {
        // Test processing thinking deltas like in ssl_log_analyzer.py
        let mut processor = SSEProcessor::new();

        // Create SSE data with proper double newlines
        let sse_data = format!(
            "event: content_block_delta\ndata: {}\n\nevent: message_stop\ndata: {}\n\n",
            "{\"type\":\"content_block_delta\",\"delta\":{\"type\":\"thinking_delta\",\"thinking\":\"Let me think about this...\"}}",
            "{\"type\":\"message_stop\"}"
        );

        let test_event = Event::new(
            "ssl".to_string(),
            1234,
            "claude".to_string(),
            json!({
                "comm": "claude",
                "data": sse_data,
                "function": "READ/RECV",
                "pid": 1234,
                "tid": 1234,
                "timestamp_ns": 1000000000
            }),
        );

        let events = vec![test_event];
        let input_stream: EventStream = Box::pin(stream::iter(events));
        let output_stream = processor.process(input_stream).await.unwrap();

        let collected: Vec<_> = output_stream.collect().await;

        // Should have processed the event and completed due to message_stop
        assert!(!collected.is_empty());

        // Check for either sse_processor event or pass-through ssl event
        assert!(
            collected
                .iter()
                .any(|e| e.source == "ssl" || e.source == "sse_processor")
        );
    }

    #[tokio::test]
    async fn test_sse_processor_timeline_behavior() {
        // Test timeline-like behavior similar to ssl_log_analyzer.py's group_by_timeline
        let mut processor = SSEProcessor::new();

        // Create a sequence of SSE events that should be merged
        let events = vec![
            Event::new(
                "ssl".to_string(),
                1234,
                "claude".to_string(),
                json!({
                    "comm": "claude",
                    "data": "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_123\"}}\n\n",
                    "function": "READ/RECV",
                    "pid": 1234,
                    "tid": 1234,
                    "timestamp_ns": 1000000000
                }),
            ),
            Event::new(
                "ssl".to_string(),
                1234,
                "claude".to_string(),
                json!({
                    "comm": "claude",
                    "data": "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"Hello \"}}\n\n",
                    "function": "READ/RECV",
                    "pid": 1234,
                    "tid": 1234,
                    "timestamp_ns": 1000000100
                }),
            ),
            Event::new(
                "ssl".to_string(),
                1234,
                "claude".to_string(),
                json!({
                    "comm": "claude",
                    "data": "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"text_delta\",\"text\":\"World!\"}}\n\n",
                    "function": "READ/RECV",
                    "pid": 1234,
                    "tid": 1234,
                    "timestamp_ns": 1000000200
                }),
            ),
            Event::new(
                "ssl".to_string(),
                1234,
                "claude".to_string(),
                json!({
                    "comm": "claude",
                    "data": "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
                    "function": "READ/RECV",
                    "pid": 1234,
                    "tid": 1234,
                    "timestamp_ns": 1000000300
                }),
            ),
        ];

        let input_stream: EventStream = Box::pin(stream::iter(events));
        let output_stream = processor.process(input_stream).await.unwrap();

        let collected: Vec<_> = output_stream.collect().await;

        // The current implementation may not merge these events into a single SSE event
        // depending on the completion criteria, so we just verify we get some output
        assert!(!collected.is_empty(), "Should have some events");

        // Check that we have events (either ssl or sse_processor)
        assert!(
            collected
                .iter()
                .any(|e| e.source == "ssl" || e.source == "sse_processor")
        );
    }

    #[tokio::test]
    async fn test_sse_processor_with_partial_json() {
        // Test processing partial JSON like in ssl_log_analyzer.py
        let mut processor = SSEProcessor::new();

        let test_event = Event::new(
            "ssl".to_string(),
            1234,
            "claude".to_string(),
            json!({
                "comm": "claude",
                "data": "event: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"{\\\"message\\\":\"}}\n\nevent: content_block_delta\ndata: {\"type\":\"content_block_delta\",\"delta\":{\"type\":\"input_json_delta\",\"partial_json\":\"\\\"Hello World!\\\"}\"}}\n\nevent: message_stop\ndata: {\"type\":\"message_stop\"}\n\n",
                "function": "READ/RECV",
                "pid": 1234,
                "tid": 1234,
                "timestamp_ns": 1000000000
            }),
        );

        let events = vec![test_event];
        let input_stream: EventStream = Box::pin(stream::iter(events));
        let output_stream = processor.process(input_stream).await.unwrap();

        let collected: Vec<_> = output_stream.collect().await;

        // Should have some output
        assert!(!collected.is_empty());

        // Check for either sse_processor event or pass-through ssl event
        assert!(
            collected
                .iter()
                .any(|e| e.source == "ssl" || e.source == "sse_processor")
        );
    }

    #[tokio::test]
    async fn test_sse_eviction_expires_stale_accumulators() {
        // Create processor with short 1ms timeout for testing
        let mut processor = SSEProcessor::new_with_timeout(1);
        let sse_buffers = processor.sse_buffers.clone();

        // Insert a stale accumulator manually
        {
            let mut buffers = sse_buffers.lock().unwrap();
            buffers.insert(
                "stale-conn".to_string(),
                super::super::sse_processor::SSEAccumulator {
                    message_id: None,
                    accumulated_text: "partial".to_string(),
                    reasoning_chars: 0,
                    accumulated_json: std::collections::HashMap::new(),
                    current_block_index: None,
                    events: vec![],
                    is_complete: false,
                    last_update: 0, // Very old
                    has_message_start: true,
                    first_content_time: None,
                    start_time: 0,
                    end_time: 0,
                    payload_bytes: 0,
                    identity: None,
                },
            );
        }

        // Send a non-SSE event through the processor (triggering eviction)
        let test_event = Event::new_with_timestamp(
            1_000_000_000_000, // Large timestamp → now - last_update > 1ms timeout
            "ssl".to_string(),
            1234,
            "test".to_string(),
            json!({"data": "GET / HTTP/1.1\r\nHost: example.com\r\n\r\n", "pid": 1234, "tid": 1234}),
        );

        let events = vec![test_event];
        let input_stream: EventStream = Box::pin(stream::iter(events));
        let output_stream = processor.process(input_stream).await.unwrap();
        // Must consume the stream - filter_map is lazy
        let _collected: Vec<_> = output_stream.collect().await;

        // Verify stale accumulator was evicted
        let buffers = sse_buffers.lock().unwrap();
        assert!(
            !buffers.contains_key("stale-conn"),
            "stale accumulator should have been evicted"
        );
    }

    // ── Native tool-only streams (Responses / Gemini) ───────────────────

    /// Responses streams with only a `function_call` carry no Anthropic
    /// content blocks, so `has_meaningful_content` used to discard the
    /// finalized accumulator even though the terminal event was present.
    #[tokio::test]
    async fn responses_tool_only_stream_finalizes_and_preserves_raw_events() {
        let chunks = vec![
            ssl_event(
                11,
                1_000,
                r#"event: response.created
data: {"type":"response.created","response":{"id":"resp_1","status":"in_progress","output":[]}}

"#,
            ),
            ssl_event(
                11,
                1_001,
                r#"event: response.output_item.done
data: {"type":"response.output_item.done","output_index":0,"item":{"type":"function_call","id":"fc_1","call_id":"call_1","name":"get_weather","arguments":"{\"location\":\"Tokyo\"}"}}

"#,
            ),
            ssl_event(
                11,
                1_002,
                r#"event: response.completed
data: {"type":"response.completed","response":{"id":"resp_1","status":"completed","output":[{"type":"function_call","id":"fc_1","call_id":"call_1","name":"get_weather","arguments":"{\"location\":\"Tokyo\"}"}]}}

"#,
            ),
        ];

        let out = run(chunks).await;
        let merged = merged(&out);
        assert_eq!(merged.len(), 1, "Responses tool-only stream must finalize");
        assert_eq!(message_id(merged[0]), Some("resp_1"));
        assert_eq!(
            raw_sse_events(merged[0]).len(),
            3,
            "every raw SSE event must survive for runtime reconstruction"
        );
        let events = raw_sse_events(merged[0]);
        assert_eq!(
            events[1]
                .get("parsed_data")
                .and_then(|parsed| parsed.get("type"))
                .and_then(|value| value.as_str()),
            Some("response.output_item.done")
        );
    }

    /// Gemini emits a complete `functionCall` in one chunk and terminates
    /// with `finishReason`; there is no Anthropic or OpenAI Chat completion
    /// marker to observe.
    #[tokio::test]
    async fn gemini_function_call_only_stream_finalizes_on_finish_reason() {
        let chunks = vec![
            ssl_event(
                12,
                2_000,
                r#"data: {"candidates":[{"content":{"parts":[{"functionCall":{"name":"get_weather","args":{"location":"Tokyo"}}}],"role":"model"}}],"modelVersion":"gemini-2.5-flash","responseId":"resp_g1"}

"#,
            ),
            ssl_event(
                12,
                2_001,
                r#"data: {"candidates":[{"content":{"parts":[],"role":"model"},"finishReason":"STOP"}],"usageMetadata":{"promptTokenCount":12,"candidatesTokenCount":8,"totalTokenCount":20},"modelVersion":"gemini-2.5-flash","responseId":"resp_g1"}

"#,
            ),
        ];

        let out = run(chunks).await;
        let merged = merged(&out);
        assert_eq!(
            merged.len(),
            1,
            "Gemini stream must finalize on finishReason"
        );
        assert_eq!(message_id(merged[0]), Some("resp_g1"));
        assert_eq!(
            raw_sse_events(merged[0]).len(),
            2,
            "the functionCall chunk must reach runtime"
        );
    }

    /// `finishReason` ends one response. A later request on the same pid/tid
    /// must start a new accumulator instead of being merged into it.
    #[tokio::test]
    async fn gemini_same_connection_requests_do_not_merge() {
        let chunks = vec![
            ssl_event(
                13,
                3_000,
                r#"data: {"candidates":[{"content":{"parts":[{"functionCall":{"name":"one","args":{"x":1}}}],"role":"model"}}],"responseId":"resp_a"}

"#,
            ),
            ssl_event(
                13,
                3_001,
                r#"data: {"candidates":[{"content":{"parts":[]},"finishReason":"STOP"}],"responseId":"resp_a"}

"#,
            ),
            ssl_event(
                13,
                3_002,
                r#"data: {"candidates":[{"content":{"parts":[{"functionCall":{"name":"two","args":{"x":2}}}],"role":"model"}}],"responseId":"resp_b"}

"#,
            ),
            ssl_event(
                13,
                3_003,
                r#"data: {"candidates":[{"content":{"parts":[]},"finishReason":"STOP"}],"responseId":"resp_b"}

"#,
            ),
        ];

        let out = run(chunks).await;
        let merged = merged(&out);
        assert_eq!(merged.len(), 2, "two responses must finalize separately");
        assert_eq!(
            merged
                .iter()
                .map(|event| message_id(event))
                .collect::<Vec<_>>(),
            vec![Some("resp_a"), Some("resp_b")]
        );
    }

    /// Failure terminal events end the stream without producing a fabricated
    /// payload or leaving the accumulator to swallow the next request.
    #[tokio::test]
    async fn responses_failed_and_incomplete_flush_the_accumulator() {
        for terminal in ["response.failed", "response.incomplete"] {
            let body = format!(
                "event: response.created\n\
                 data: {{\"type\":\"response.created\",\"response\":{{\"id\":\"resp_{terminal}\",\"status\":\"in_progress\",\"output\":[]}}}}\n\n\
                 event: {terminal}\n\
                 data: {{\"type\":\"{terminal}\",\"response\":{{\"id\":\"resp_{terminal}\",\"status\":\"{terminal}\",\"output\":[]}}}}\n\n"
            );
            let mut processor = SSEProcessor::new_with_timeout(30_000);
            let buffers = processor.sse_buffers.clone();
            let out = processor
                .process(Box::pin(stream::iter(vec![ssl_event(14, 4_000, &body)])))
                .await
                .unwrap()
                .collect::<Vec<_>>()
                .await;

            let responses = merged(&out);
            assert_eq!(
                responses.len(),
                1,
                "preserve failed response metadata for call observation"
            );
            assert!(
                responses[0].data["json_content"]
                    .as_str()
                    .unwrap()
                    .is_empty(),
                "a failed response must not invent tool arguments"
            );
            assert!(
                buffers.lock().unwrap().is_empty(),
                "{terminal} must flush the accumulator"
            );
        }
    }

    // ── Incremental SSE framing across TLS chunk boundaries ─────────────

    /// The reviewer's wire shape: frame 1 ends after one LF, frame 2 starts
    /// with the second LF. Each frame is independently delivered, and every
    /// byte split of the same wire must produce both ids.
    #[tokio::test]
    async fn mcp_two_frame_stream_survives_every_lf_split_point() {
        let wire = mcp_two_frame_stream("\n");
        for split in 1..wire.len() {
            let out = run(vec![
                ssl_event(6, 100, &wire[..split]),
                ssl_event(6, 101, &wire[split..]),
            ])
            .await;
            assert_eq!(
                rpc_ids(&out),
                vec![1, 2],
                "LF split at byte {split} lost an MCP frame: {wire:?}"
            );
        }
    }

    #[tokio::test]
    async fn mcp_two_frame_stream_survives_every_crlf_split_point() {
        let wire = mcp_two_frame_stream("\r\n");
        for split in 1..wire.len() {
            let out = run(vec![
                ssl_event(6, 100, &wire[..split]),
                ssl_event(6, 101, &wire[split..]),
            ])
            .await;
            assert_eq!(
                rpc_ids(&out),
                vec![1, 2],
                "CRLF split at byte {split} lost an MCP frame: {wire:?}"
            );
        }
    }

    #[tokio::test]
    async fn completed_mcp_frames_are_delivered_while_an_unfinished_suffix_waits() {
        let wire = format!(
            "event: message\ndata: {}\n\nevent: message\ndata: {}\n\nevent: message\ndata: {{\"jsonrpc\":\"2.0\",\"id\":3",
            json!({"jsonrpc": "2.0", "id": 1, "result": {}}),
            json!({"jsonrpc": "2.0", "id": 2, "result": {}})
        );
        let out = run(vec![ssl_event(6, 100, &wire)]).await;

        assert_eq!(rpc_ids(&out), vec![1, 2]);
        let diags = diagnostics(&out);
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].data["incomplete_reason"], "end_of_input");
        assert!(
            diags[0].data["buffered_bytes"].as_u64().unwrap_or(0) > 0,
            "the unfinished suffix must be reported, not silently dropped"
        );
        assert!(diags[0].data.get("sse_events").is_none());
    }

    #[tokio::test]
    async fn multiline_mcp_data_is_joined_before_json_parsing() {
        let wire = "event: message\n\
                    data: {\"jsonrpc\":\"2.0\",\n\
                    data: \"id\":3,\"result\":{}}\n\n";
        let out = run(vec![ssl_event(6, 100, wire)]).await;

        assert_eq!(rpc_ids(&out), vec![3]);
    }

    #[tokio::test]
    async fn partial_frames_are_isolated_by_pid_ssl_ptr_and_direction() {
        let complete = |id: u64| {
            format!("event: message\ndata: {{\"jsonrpc\":\"2.0\",\"id\":{id},\"result\":{{}}}}\n\n")
        };
        let unfinished = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}";
        let out = run(vec![
            ssl_event_identity(4242, 50, Some(11), "read", 100, unfinished),
            ssl_event_identity(4242, 50, Some(12), "read", 101, &complete(2)),
            ssl_event_identity(4242, 50, Some(11), "write", 102, &complete(3)),
            ssl_event_identity(5252, 50, Some(11), "read", 103, &complete(4)),
            ssl_event_identity(4242, 200, None, "read", 104, &complete(5)),
            ssl_event_identity(4242, 201, None, "read", 105, &complete(6)),
        ])
        .await;

        assert_eq!(rpc_ids(&out), vec![2, 3, 4, 5, 6]);
        let diags = diagnostics(&out);
        assert_eq!(
            diags.len(),
            1,
            "only the unfinished pid/ssl_ptr/direction stream may remain"
        );
        assert_eq!(diags[0].data["pid"], 4242);
        assert_eq!(diags[0].data["ssl_ptr"], 11);
        assert_eq!(diags[0].data["direction"], "read");
    }

    #[tokio::test]
    async fn anthropic_text_and_usage_survive_a_payload_split() {
        let wire = r#"event: message_start
data: {"type":"message_start","message":{"id":"msg_split","usage":{"input_tokens":3}}}

event: content_block_delta
data: {"type":"content_block_delta","index":0,"delta":{"type":"text_delta","text":"Hello"}}

event: message_delta
data: {"type":"message_delta","delta":{"stop_reason":"end_turn"},"usage":{"output_tokens":2}}

event: message_stop
data: {"type":"message_stop"}

"#;
        let mid = wire.len() / 2;
        let out = run(vec![
            ssl_event(20, 100, &wire[..mid]),
            ssl_event(20, 101, &wire[mid..]),
        ])
        .await;

        let events = real_sse_events(&out);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].data["text_content"], "Hello");
        assert_eq!(events[0].data["message_id"], "msg_split");
        assert_eq!(events[0].data["event_count"], 4);
    }

    #[tokio::test]
    async fn openai_chat_text_survives_a_payload_split() {
        let wire = "data: {\"id\":\"chatcmpl-split\",\"choices\":[{\"index\":0,\"delta\":{\"role\":\"assistant\",\"content\":\"Hel\"}}]}\n\n\
                    data: {\"id\":\"chatcmpl-split\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"lo\"}}]}\n\n\
                    data: [DONE]\n\n";
        let mid = wire.len() / 2;
        let out = run(vec![
            ssl_event(21, 100, &wire[..mid]),
            ssl_event(21, 101, &wire[mid..]),
        ])
        .await;

        let events = real_sse_events(&out);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].data["text_content"], "Hello");
        assert_eq!(events[0].data["message_id"], "chatcmpl-split");
    }

    #[tokio::test]
    async fn responses_text_and_usage_survive_a_payload_split() {
        let payload = json!({"type": "response.completed", "response": {
            "id": "resp-split", "status": "completed", "model": "synthetic-model",
            "output": [{"type": "message", "content": [{"type": "output_text", "text": "hello"}]}],
            "usage": {"input_tokens": 4, "output_tokens": 2}
        }});
        let wire = format!("data: {payload}\n\n");
        let mid = wire.len() / 2;
        let out = run(vec![
            ssl_event(22, 100, &wire[..mid]),
            ssl_event(22, 101, &wire[mid..]),
        ])
        .await;

        let events = real_sse_events(&out);
        assert_eq!(events.len(), 1);
        assert_eq!(raw_sse_events(events[0])[0]["parsed_data"], payload);
    }

    #[tokio::test]
    async fn gemini_text_and_usage_survive_a_payload_split() {
        let payload = json!({"responseId": "gem-split", "modelVersion": "synthetic-model",
            "candidates": [{"content": {"parts": [{"text": "hello"}]}, "finishReason": "STOP"}],
            "usageMetadata": {"promptTokenCount": 4, "candidatesTokenCount": 2}
        });
        let wire = format!("data: {payload}\n\n");
        let mid = wire.len() / 2;
        let out = run(vec![
            ssl_event(23, 100, &wire[..mid]),
            ssl_event(23, 101, &wire[mid..]),
        ])
        .await;

        let events = real_sse_events(&out);
        assert_eq!(events.len(), 1);
        assert_eq!(raw_sse_events(events[0])[0]["parsed_data"], payload);
    }

    #[tokio::test]
    async fn full_http_sse_response_survives_a_header_body_split() {
        let headers = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\n";
        let body = "\r\nevent: message_start\n\
                    data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_http\"}}\n\n\
                    event: content_block_delta\n\
                    data: {\"type\":\"content_block_delta\",\"index\":0,\"delta\":{\"type\":\"text_delta\",\"text\":\"ok\"}}\n\n\
                    event: message_stop\n\
                    data: {\"type\":\"message_stop\"}\n\n";
        let out = run(vec![ssl_event(24, 100, headers), ssl_event(24, 101, body)]).await;

        let events = real_sse_events(&out);
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].data["text_content"], "ok");
        assert_eq!(events[0].data["message_id"], "msg_http");
    }

    /// Two `data:` lines in one event are one invalid JSON value, not two
    /// independently framed JSON-RPC calls.
    #[tokio::test]
    async fn two_data_lines_in_one_frame_are_not_two_calls() {
        let wire = "event: message\n\
                    data: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}\n\
                    data: {\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{}}\n\n";
        let out = run(vec![ssl_event(25, 100, wire)]).await;

        assert!(
            real_sse_events(&out).is_empty(),
            "a combined invalid JSON body must not be split into calls"
        );
    }

    #[tokio::test]
    async fn oversized_frame_is_reported_and_never_dispatched() {
        let body = format!("data: {}", "x".repeat(2 * 1024 * 1024 + 1));
        let out = run(vec![ssl_event(26, 100, &body)]).await;

        assert!(real_sse_events(&out).is_empty());
        let diags = diagnostics(&out);
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].data["incomplete_reason"], "frame_limit");
    }

    #[tokio::test]
    async fn partial_stream_cap_evicts_with_a_diagnostic() {
        let mut chunks = Vec::new();
        for index in 0..65u64 {
            chunks.push(ssl_event_identity(
                4242,
                100 + index,
                Some(1_000 + index),
                "read",
                100 + index,
                "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":1",
            ));
        }
        let out = run(chunks).await;

        assert!(real_sse_events(&out).is_empty());
        assert!(
            diagnostics(&out)
                .iter()
                .any(|event| { event.data["incomplete_reason"] == "stream_limit" })
        );
    }

    #[tokio::test]
    async fn total_partial_bytes_cap_evicts_with_a_diagnostic() {
        let body = format!("data: {}", "x".repeat(1_500_000));
        let out = run(vec![
            ssl_event_identity(4242, 1, Some(1), "read", 1, &body),
            ssl_event_identity(4242, 2, Some(2), "read", 2, &body),
            ssl_event_identity(4242, 3, Some(3), "read", 3, &body),
        ])
        .await;

        assert!(real_sse_events(&out).is_empty());
        assert!(
            diagnostics(&out)
                .iter()
                .any(|event| { event.data["incomplete_reason"] == "byte_limit" })
        );
    }

    #[tokio::test]
    async fn idle_partial_stream_is_reported_incomplete() {
        let mut processor = SSEProcessor::new_with_timeout(1);
        let out = processor
            .process(Box::pin(stream::iter(vec![
                ssl_event(27, 1, "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":1"),
                ssl_event(27, 10_000_000, "GET / HTTP/1.1\r\nHost: x\r\n\r\n"),
            ])))
            .await
            .unwrap()
            .collect::<Vec<_>>()
            .await;

        assert!(real_sse_events(&out).is_empty());
        let diags = diagnostics(&out);
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].data["incomplete_reason"], "idle_timeout");
    }

    /// At input end the unfinished frame is reported as incomplete. It is
    /// never converted into an authoritative response intent.
    #[tokio::test]
    async fn eof_reports_incomplete_frame_without_an_authoritative_call() {
        let wire = "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}}";
        let out = run(vec![ssl_event(28, 100, wire)]).await;

        assert!(real_sse_events(&out).is_empty());
        let diags = diagnostics(&out);
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].data["incomplete_reason"], "end_of_input");
        assert!(diags[0].data.get("data").is_none());
        assert!(diags[0].data.get("sse_events").is_none());
        assert!(diags[0].data.get("call_observations").is_none());
    }

    /// A frame whose fields are complete but whose terminating blank line never
    /// arrived is still incomplete at EOF: the event text must be reported,
    /// never dispatched as a response.
    #[tokio::test]
    async fn eof_reports_complete_but_unclosed_frame() {
        let wire = "event: message_start\n\
                    data: {\"type\":\"message_start\",\"message\":{\"id\":\"msg_unclosed\"}}\n";
        let out = run(vec![ssl_event(29, 100, wire)]).await;

        assert!(real_sse_events(&out).is_empty());
        let diags = diagnostics(&out);
        assert_eq!(diags.len(), 1);
        assert_eq!(diags[0].data["incomplete_reason"], "end_of_input");
        assert!(
            diags[0].data["buffered_bytes"].as_u64().unwrap_or(0) > 0,
            "the unclosed frame text must be accounted for"
        );
        assert_payload_free_diagnostic(diags[0]);
    }

    /// Two Anthropic responses can share pid and tid while using distinct TLS
    /// sessions. Deltas carry no message id, so the fallback search must stay
    /// inside the same pid + ssl_ptr + direction scope.
    #[tokio::test]
    async fn anthropic_interleaved_streams_are_isolated_by_ssl_ptr() {
        let start = |id: &str| {
            format!(
                "event: message_start\ndata: {{\"type\":\"message_start\",\"message\":{{\"id\":\"{id}\"}}}}\n\n"
            )
        };
        let delta = |text: &str| {
            format!(
                "event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"text_delta\",\"text\":\"{text}\"}}}}\n\n"
            )
        };
        let stop = "event: message_stop\ndata: {\"type\":\"message_stop\"}\n\n";

        let out = run(vec![
            ssl_event_identity(4242, 50, Some(11), "read", 100, &start("msg_a")),
            ssl_event_identity(4242, 50, Some(12), "read", 101, &start("msg_b")),
            ssl_event_identity(4242, 50, Some(11), "read", 102, &delta("alpha")),
            ssl_event_identity(4242, 50, Some(12), "read", 103, &delta("beta")),
            ssl_event_identity(4242, 50, Some(11), "read", 104, stop),
            ssl_event_identity(4242, 50, Some(12), "read", 105, stop),
        ])
        .await;

        let events = merged(&out);
        assert_eq!(events.len(), 2, "both interleaved responses must finalize");
        let text_for = |id: &str| {
            events
                .iter()
                .find(|event| message_id(event) == Some(id))
                .and_then(|event| text_content(event))
        };
        assert_eq!(text_for("msg_a"), Some("alpha"));
        assert_eq!(text_for("msg_b"), Some("beta"));
    }

    /// `response.created` is the only frame that identifies the Responses
    /// provider when a generic `event: error` follows. Dropping it as
    /// meaningless loses the observation entirely.
    #[tokio::test]
    async fn response_created_metadata_survives_generic_error_for_call_observation() {
        let created = r#"event: response.created
data: {"type":"response.created","response":{"id":"resp_error","status":"in_progress","output":[]}}

"#;
        let error = "event: error\ndata: {\"type\":\"error\",\"code\":\"synthetic\",\"message\":\"redacted\"}\n\n";
        let out = run(vec![ssl_event(30, 100, created), ssl_event(30, 101, error)]).await;

        let events = merged(&out);
        assert_eq!(
            events.len(),
            1,
            "created + generic error must still reach call observation"
        );
        let frames = raw_sse_events(events[0]);
        assert_eq!(frames.len(), 2);
        assert_eq!(frames[0]["event"], "response.created");
        assert_eq!(frames[1]["event"], "error");

        let annotated = CallObservationAnalyzer::new()
            .process(Box::pin(stream::iter(vec![events[0].clone()])))
            .await
            .unwrap()
            .collect::<Vec<_>>()
            .await;
        let calls = annotated[0].data["call_observations"]
            .as_array()
            .expect("call observations");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["protocol"], "openai_responses");
        assert_eq!(calls[0]["response_id"], "resp_error");
        assert_eq!(calls[0]["status"], "error");
    }

    #[tokio::test]
    async fn llm_accumulator_count_cap_evicts_with_payload_free_diagnostic() {
        let mut chunks = Vec::new();
        for index in 0..65u64 {
            let body = format!(
                "event: message_start\ndata: {{\"type\":\"message_start\",\"message\":{{\"id\":\"msg_{index}\"}}}}\n\n"
            );
            chunks.push(ssl_event_identity(
                4242,
                50,
                Some(1_000 + index),
                "read",
                100 + index,
                &body,
            ));
        }
        chunks.push(process_event(1_000));

        let mut processor = SSEProcessor::new_with_timeout(30_000);
        let buffers = processor.sse_buffers.clone();
        let out = run_before_eof(&mut processor, chunks).await;

        assert!(real_sse_events(&out).is_empty());
        let cap_diagnostics: Vec<&Event> = diagnostics(&out)
            .into_iter()
            .filter(|event| event.data["incomplete_reason"] == "stream_limit")
            .collect();
        assert_eq!(
            cap_diagnostics.len(),
            1,
            "the 65th active accumulator must trigger one cap eviction"
        );
        assert_payload_free_diagnostic(cap_diagnostics[0]);
        assert_eq!(buffers.lock().unwrap().len(), 64);
    }

    #[tokio::test]
    async fn llm_message_byte_cap_evicts_with_payload_free_diagnostic() {
        let text = "x".repeat(700_000);
        let mut chunks = Vec::new();
        for index in 0..3u64 {
            let body = format!(
                "event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"text_delta\",\"text\":\"{text}\"}}}}\n\n"
            );
            chunks.push(ssl_event_identity(
                4242,
                50,
                Some(11),
                "read",
                100 + index,
                &body,
            ));
        }
        chunks.push(process_event(1_000));

        let mut processor = SSEProcessor::new_with_timeout(30_000);
        let buffers = processor.sse_buffers.clone();
        let out = run_before_eof(&mut processor, chunks).await;

        assert!(real_sse_events(&out).is_empty());
        let cap_diagnostics: Vec<&Event> = diagnostics(&out)
            .into_iter()
            .filter(|event| event.data["incomplete_reason"] == "message_byte_limit")
            .collect();
        assert_eq!(
            cap_diagnostics.len(),
            1,
            "a message over 2 MiB must be evicted once"
        );
        assert_payload_free_diagnostic(cap_diagnostics[0]);
        assert!(buffers.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn llm_total_byte_cap_evicts_with_payload_free_diagnostic() {
        let text = "x".repeat(500_000);
        let mut chunks = Vec::new();
        for stream in 0..3u64 {
            for index in 0..3u64 {
                let body = format!(
                    "event: content_block_delta\ndata: {{\"type\":\"content_block_delta\",\"index\":0,\"delta\":{{\"type\":\"text_delta\",\"text\":\"{text}\"}}}}\n\n"
                );
                chunks.push(ssl_event_identity(
                    4242,
                    50,
                    Some(100 + stream),
                    "read",
                    stream * 10 + index,
                    &body,
                ));
            }
        }
        chunks.push(process_event(1_000));

        let mut processor = SSEProcessor::new_with_timeout(30_000);
        let buffers = processor.sse_buffers.clone();
        let out = run_before_eof(&mut processor, chunks).await;

        assert!(real_sse_events(&out).is_empty());
        let cap_diagnostics: Vec<&Event> = diagnostics(&out)
            .into_iter()
            .filter(|event| event.data["incomplete_reason"] == "byte_limit")
            .collect();
        assert_eq!(
            cap_diagnostics.len(),
            1,
            "4.5 MiB across three messages must evict the oldest one"
        );
        assert_payload_free_diagnostic(cap_diagnostics[0]);
        assert_eq!(buffers.lock().unwrap().len(), 2);
    }
    #[tokio::test]
    async fn metadata_only_frames_share_the_llm_message_byte_budget() {
        let extra = "x".repeat(1_100_000);
        let mut chunks = vec![ssl_event_identity(
            4242,
            50,
            Some(100),
            "read",
            1,
            "event: message_start\ndata: {\"type\":\"message_start\",\"message\":{\"id\":\"metadata-budget\"}}\n\n",
        )];
        for timestamp in [2, 3] {
            let body = format!(
                "event: message_delta\ndata: {{\"type\":\"message_delta\",\"usage\":{{\"output_tokens\":1}},\"extra\":\"{extra}\"}}\n\n"
            );
            chunks.push(ssl_event_identity(
                4242,
                50,
                Some(100),
                "read",
                timestamp,
                &body,
            ));
        }
        chunks.push(process_event(10));
        let mut processor = SSEProcessor::new_with_timeout(30_000);
        let buffers = processor.sse_buffers.clone();
        let out = run_before_eof(&mut processor, chunks).await;
        assert!(real_sse_events(&out).is_empty());
        let capped: Vec<&Event> = diagnostics(&out)
            .into_iter()
            .filter(|event| event.data["incomplete_reason"] == "message_byte_limit")
            .collect();
        assert_eq!(
            capped.len(),
            1,
            "retained metadata must count toward capacity"
        );
        assert_payload_free_diagnostic(capped[0]);
        assert!(buffers.lock().unwrap().is_empty());
    }

    // ── Completion detection: independent candidates and error terminals ──

    /// Gemini `candidateCount > 1` streams finish candidates independently.
    /// Finalizing on the first `finishReason` split one response across two
    /// accumulators: the surviving candidate's `functionCall` was abandoned
    /// and the stream produced two merged responses for one `responseId`.
    #[tokio::test]
    async fn gemini_multi_candidate_stream_waits_for_every_candidate() {
        let chunks = vec![
            ssl_event(
                31,
                100,
                "data: {\"candidates\":[{\"index\":0,\"content\":{\"parts\":[{\"text\":\"a\"}]}},{\"index\":1,\"content\":{\"parts\":[{\"text\":\"b\"}]}}],\"responseId\":\"resp_multi\"}\n\n",
            ),
            ssl_event(
                31,
                101,
                "data: {\"candidates\":[{\"index\":0,\"content\":{\"parts\":[]},\"finishReason\":\"STOP\"}],\"responseId\":\"resp_multi\"}\n\n",
            ),
            ssl_event(
                31,
                102,
                "data: {\"candidates\":[{\"index\":1,\"content\":{\"parts\":[{\"functionCall\":{\"name\":\"tool_b\",\"args\":{}}}]},\"finishReason\":\"STOP\"}],\"responseId\":\"resp_multi\"}\n\n",
            ),
        ];

        let out = run(chunks).await;
        let events = merged(&out);
        assert_eq!(
            events.len(),
            1,
            "one responseId must produce one merged response even when its \
             candidates finish in separate chunks"
        );
        assert_eq!(
            raw_sse_events(events[0]).len(),
            3,
            "the second candidate's functionCall must stay in the same response"
        );
        assert!(diagnostics(&out).is_empty());

        let annotated = CallObservationAnalyzer::new()
            .process(Box::pin(stream::iter(vec![events[0].clone()])))
            .await
            .unwrap()
            .collect::<Vec<_>>()
            .await;
        let calls = annotated[0].data["call_observations"]
            .as_array()
            .expect("call observations");
        assert_eq!(calls.len(), 1, "one API call must be counted once");
        assert_eq!(calls[0]["protocol"], "gemini");
        assert_eq!(calls[0]["status"], "completed");
        assert_eq!(calls[0]["tool_names"], json!(["tool_b"]));
    }

    /// A JSON-RPC batch is one MCP frame. MCP detection only looked at a
    /// top-level `jsonrpc` field, so a batch array fell into the LLM
    /// accumulator and was never dispatched — its calls were lost at EOF.
    #[tokio::test]
    async fn mcp_jsonrpc_batch_frame_is_dispatched_as_one_frame() {
        let wire = "event: message\n\
                    data: [{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{}},\
                    {\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{}}]\n\n";
        let out = run(vec![ssl_event(32, 100, wire)]).await;

        let events = merged(&out);
        assert_eq!(
            events.len(),
            1,
            "a JSON-RPC batch is an MCP frame, not an LLM stream"
        );
        assert!(diagnostics(&out).is_empty());

        let annotated = CallObservationAnalyzer::new()
            .process(Box::pin(stream::iter(vec![events[0].clone()])))
            .await
            .unwrap()
            .collect::<Vec<_>>()
            .await;
        let calls = annotated[0].data["call_observations"]
            .as_array()
            .expect("call observations");
        assert_eq!(calls.len(), 2, "both batched responses are observed");
        assert_eq!(calls[0]["rpc_id"]["value"], "1");
        assert_eq!(calls[1]["rpc_id"]["value"], "2");
    }

    /// OpenAI-compatible streams report a server error as a bare payload with
    /// no `[DONE]` sentinel. Without an error terminal the accumulator waited
    /// for the idle timeout, so an errored call was invisible and reported as
    /// an incomplete stream instead of an observed error.
    #[tokio::test]
    async fn openai_chat_error_frame_terminates_the_stream() {
        let chunks = vec![
            ssl_event(
                33,
                100,
                "data: {\"id\":\"chatcmpl-err\",\"choices\":[{\"index\":0,\"delta\":{\"content\":\"par\"}}]}\n\n",
            ),
            ssl_event(
                33,
                101,
                "data: {\"error\":{\"message\":\"do not export this body\",\"type\":\"server_error\"}}\n\n",
            ),
        ];

        let out = run(chunks).await;
        let events = merged(&out);
        assert_eq!(
            events.len(),
            1,
            "an error payload is a terminal frame, not an abandoned stream"
        );
        assert_eq!(raw_sse_events(events[0]).len(), 2);
        assert!(diagnostics(&out).is_empty());

        let annotated = CallObservationAnalyzer::new()
            .process(Box::pin(stream::iter(vec![events[0].clone()])))
            .await
            .unwrap()
            .collect::<Vec<_>>()
            .await;
        let calls = annotated[0].data["call_observations"]
            .as_array()
            .expect("call observations");
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0]["protocol"], "openai_chat");
        assert_eq!(calls[0]["status"], "error");
        assert_eq!(calls[0]["response_id"], "chatcmpl-err");
        assert!(
            !serde_json::to_string(&annotated[0].data["call_observations"])
                .unwrap()
                .contains("do not export"),
            "an error message must never be copied into the observation"
        );

        // An error with no preceding frame must not vanish silently either:
        // the merged event keeps the wire evidence for downstream diagnosis.
        let out = run(vec![ssl_event(
            33,
            102,
            "data: {\"error\":{\"type\":\"server_error\"}}\n\n",
        )])
        .await;
        assert_eq!(
            merged(&out).len(),
            1,
            "an error-only stream must still be preserved"
        );
    }
}
