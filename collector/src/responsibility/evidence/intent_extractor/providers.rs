// SPDX-License-Identifier: MIT
// Copyright (c) 2026 Alex Zhebrak
// Copyright (c) 2026 MtAgentLens Project

//! Responses and Gemini wire adapters. The parent owns shared intent policy,
//! argument normalization, source gating and bounded extraction.
//! Protocol shapes reference agtap; see THIRD-PARTY-NOTICES.md.

use super::{
    Intent, IntentAuthoritySource, IntentExtractor, IntentParseState, MessageId,
    NativeToolCallFormat, ProcessId, captured_native_ref,
};

impl IntentExtractor {
    // ── OpenAI Responses extraction ─────────────────────────────────

    /// Extract from a non-streaming OpenAI Responses API body.
    ///
    /// Wire shape adapted from agtap `providers/openai_responses.rs`
    /// (MIT License, Copyright (c) 2026 Alex Zhebrak).
    ///
    /// Only root-level `output[]` function_call items are calls. The
    /// `call_id` is the correlation reference; the output-item `id` is not.
    pub(super) fn extract_from_openai_responses_json(
        value: &serde_json::Value,
        source: IntentAuthoritySource,
        process_id: ProcessId,
        message_id: MessageId,
        timestamp_ns: u64,
    ) -> Vec<Intent> {
        let output = match value.get("output").and_then(|o| o.as_array()) {
            Some(output) => output,
            None => return Vec::new(),
        };

        let mut intents = Vec::new();
        for item in output {
            if let Some(intent) = Self::responses_item_to_intent(
                item,
                source,
                process_id,
                message_id.clone(),
                timestamp_ns,
            ) {
                intents.push(intent);
            }
        }
        intents
    }

    /// Extract from a streaming OpenAI Responses API body.
    ///
    /// Only terminal events carry a complete call: `response.output_item.done`
    /// and `response.completed`. A call observed in both is one intent, keyed
    /// by `call_id` (falling back to the item id or output index for dedup
    /// only). Non-terminal item events are ignored.
    pub(super) fn extract_from_openai_responses_sse(
        body: &str,
        source: IntentAuthoritySource,
        process_id: ProcessId,
        message_id: MessageId,
        timestamp_ns: u64,
    ) -> Vec<Intent> {
        let mut calls: std::collections::BTreeMap<String, Intent> =
            std::collections::BTreeMap::new();
        // Bounded per-body lookup from item id / output index to the call key
        // chosen for the first sighting. Aliases never overwrite an existing
        // mapping, so a later distinct call id cannot capture an old item.
        let mut aliases: std::collections::BTreeMap<String, String> =
            std::collections::BTreeMap::new();
        {
            let mut ordinal = 0usize;
            let mut record = |item: &serde_json::Value, output_index: Option<u64>| {
                let Some(intent) = Self::responses_item_to_intent(
                    item,
                    source,
                    process_id,
                    message_id.clone(),
                    timestamp_ns,
                ) else {
                    return;
                };
                let call_id = Self::responses_observed_id(item, "call_id");
                let alias_keys = Self::responses_output_aliases(item, output_index);
                ordinal += 1;

                let key = if let Some(call_id) = call_id.as_deref() {
                    let call_key = format!("call:{call_id}");
                    if calls.contains_key(&call_key) {
                        call_key
                    } else {
                        Self::responses_merge_target(&calls, &aliases, &alias_keys, Some(call_id))
                            .unwrap_or(call_key)
                    }
                } else {
                    Self::responses_merge_target(&calls, &aliases, &alias_keys, None)
                        .unwrap_or_else(|| {
                            alias_keys
                                .first()
                                .cloned()
                                .unwrap_or_else(|| format!("anonymous:{ordinal}"))
                        })
                };

                if let Some(call_id) = call_id.as_deref() {
                    aliases
                        .entry(format!("call:{call_id}"))
                        .or_insert_with(|| key.clone());
                }
                for alias in alias_keys {
                    aliases.entry(alias).or_insert_with(|| key.clone());
                }

                if let Some(existing) = calls.get_mut(&key) {
                    if existing.native_tool_call.is_none() {
                        existing.native_tool_call = intent.native_tool_call.clone();
                    }
                    if existing.parse_state == IntentParseState::Partial
                        && intent.parse_state != IntentParseState::Partial
                    {
                        existing.parse_state = intent.parse_state;
                        existing.tool_args = intent.tool_args;
                        existing.primary_matching_eligible = intent.primary_matching_eligible;
                    }
                    return;
                }
                calls.insert(key, intent);
            };

            for line in body.lines() {
                let data = if let Some(d) = line.strip_prefix("data: ") {
                    d.trim()
                } else if line.starts_with("data:") {
                    line[5..].trim()
                } else {
                    continue;
                };
                if data.is_empty() || data == "[DONE]" {
                    continue;
                }
                let event: serde_json::Value = match serde_json::from_str(data) {
                    Ok(v) => v,
                    Err(_) => continue,
                };

                match event.get("type").and_then(|t| t.as_str()).unwrap_or("") {
                    "response.output_item.done" => {
                        let Some(item) = event.get("item") else {
                            continue;
                        };
                        let output_index = event.get("output_index").and_then(|i| i.as_u64());
                        record(item, output_index);
                    }
                    "response.completed" => {
                        let Some(output) = event
                            .get("response")
                            .and_then(|r| r.get("output"))
                            .and_then(|o| o.as_array())
                        else {
                            continue;
                        };
                        for (index, item) in output.iter().enumerate() {
                            record(item, Some(index as u64));
                        }
                    }
                    _ => {}
                }
            }
        }

        calls.into_values().collect()
    }

    /// Convert one Responses `function_call` item into an Intent.
    fn responses_item_to_intent(
        item: &serde_json::Value,
        source: IntentAuthoritySource,
        process_id: ProcessId,
        message_id: MessageId,
        timestamp_ns: u64,
    ) -> Option<Intent> {
        if item.get("type").and_then(|t| t.as_str()) != Some("function_call") {
            return None;
        }
        let tool_name = item.get("name")?.as_str()?;
        let args_str = item.get("arguments").and_then(|a| a.as_str());
        // A missing (or non-string) `arguments` field is unobserved input, not
        // an empty object. Keep it None and Partial so no caller mistakes an
        // incomplete call for a complete one.
        let input =
            args_str.map(|args| serde_json::from_str(args).unwrap_or(serde_json::Value::Null));

        let mut intent = Self::structured_call_to_intent(
            tool_name,
            input,
            captured_native_ref(item.get("call_id"), NativeToolCallFormat::OpenAiResponses),
            source,
            process_id,
            message_id,
            timestamp_ns,
        );
        // Only the item's own status decides completion. A response-level
        // failure must not downgrade a call that already completed.
        if let Some(status) = item.get("status").and_then(|s| s.as_str())
            && status != "completed"
        {
            intent.parse_state = IntentParseState::Partial;
            intent.primary_matching_eligible = false;
        }
        Some(intent)
    }

    /// Read an exact, non-empty Responses id field. Whitespace is only used
    /// to reject the value; it is never stripped from a real id.
    fn responses_observed_id(item: &serde_json::Value, field: &str) -> Option<String> {
        let id = item.get(field)?.as_str()?;
        if id.trim().is_empty() {
            return None;
        }
        Some(id.to_string())
    }

    /// Dedup-only aliases for one sighting: the item id when present, then the
    /// output index. These are lookup keys, never emitted as call ids.
    fn responses_output_aliases(
        item: &serde_json::Value,
        output_index: Option<u64>,
    ) -> Vec<String> {
        let mut aliases = Vec::new();
        if let Some(id) = Self::responses_observed_id(item, "id") {
            aliases.push(format!("item:{id}"));
        }
        if let Some(index) = output_index {
            aliases.push(format!("output:{index}"));
        }
        aliases
    }

    /// Resolve an alias to an existing call only when the two sightings can be
    /// the same call: either it has no native id yet, or both observed ids are
    /// byte-identical. Two distinct non-empty ids are never merged.
    fn responses_merge_target(
        calls: &std::collections::BTreeMap<String, Intent>,
        aliases: &std::collections::BTreeMap<String, String>,
        alias_keys: &[String],
        incoming_call_id: Option<&str>,
    ) -> Option<String> {
        for alias in alias_keys {
            let Some(key) = aliases.get(alias) else {
                continue;
            };
            let Some(existing) = calls.get(key) else {
                continue;
            };
            let compatible = match (&existing.native_tool_call, incoming_call_id) {
                (None, _) => true,
                (Some(native), Some(call_id)) => native.id == call_id,
                (Some(_), None) => true,
            };
            if compatible {
                return Some(key.clone());
            }
        }
        None
    }

    // ── Gemini extraction ──────────────────────────────────────────

    /// Extract from a non-streaming Gemini `generateContent` body.
    ///
    /// Wire shape adapted from agtap `providers/gemini.rs`
    /// (MIT License, Copyright (c) 2026 Alex Zhebrak).
    ///
    /// Only root-level `candidates[].content.parts[].functionCall` objects are
    /// calls; `args` is already a JSON object and `id` is optional.
    pub(super) fn extract_from_gemini_json(
        value: &serde_json::Value,
        source: IntentAuthoritySource,
        process_id: ProcessId,
        message_id: MessageId,
        timestamp_ns: u64,
    ) -> Vec<Intent> {
        let candidates = match value.get("candidates").and_then(|c| c.as_array()) {
            Some(candidates) => candidates,
            None => return Vec::new(),
        };

        let mut intents = Vec::new();
        for candidate in candidates {
            Self::collect_gemini_function_calls(
                candidate,
                false,
                source,
                process_id,
                &message_id,
                timestamp_ns,
                &mut intents,
            );
        }
        intents
    }

    /// Extract complete `functionCall` payloads from Gemini SSE chunks.
    ///
    /// Gemini streams the whole call in one chunk; there are no argument
    /// deltas to reassemble. A chunk without `args` is not a complete call and
    /// is ignored rather than inferred.
    pub(super) fn extract_from_gemini_sse(
        body: &str,
        source: IntentAuthoritySource,
        process_id: ProcessId,
        message_id: MessageId,
        timestamp_ns: u64,
    ) -> Vec<Intent> {
        let mut calls_by_candidate =
            std::collections::BTreeMap::<u64, (Vec<Intent>, Option<IntentParseState>)>::new();

        for line in body.lines() {
            let data = if let Some(d) = line.strip_prefix("data: ") {
                d.trim()
            } else if line.starts_with("data:") {
                line[5..].trim()
            } else {
                continue;
            };
            if data.is_empty() || data == "[DONE]" {
                continue;
            }
            let event: serde_json::Value = match serde_json::from_str(data) {
                Ok(v) => v,
                Err(_) => continue,
            };
            let Some(candidates) = event.get("candidates").and_then(|c| c.as_array()) else {
                continue;
            };
            for (position, candidate) in candidates.iter().enumerate() {
                let index = candidate
                    .get("index")
                    .and_then(|v| v.as_u64())
                    .unwrap_or(position as u64);
                let (calls, failure) = calls_by_candidate.entry(index).or_default();
                if let Some(state) = Self::gemini_candidate_parse_state(candidate) {
                    *failure = Some(state);
                }
                Self::collect_gemini_function_calls(
                    candidate,
                    true,
                    source,
                    process_id,
                    &message_id,
                    timestamp_ns,
                    calls,
                );
            }
        }

        calls_by_candidate
            .into_values()
            .flat_map(|(mut calls, failure)| {
                // A terminal chunk can report a call failure without repeating
                // the earlier functionCall payload. Retain the candidate's calls
                // while applying that failure to all of its observations.
                if let Some(state) = failure {
                    for intent in &mut calls {
                        intent.parse_state = state;
                        intent.primary_matching_eligible = false;
                    }
                }
                calls
            })
            .collect()
    }

    fn collect_gemini_function_calls(
        candidate: &serde_json::Value,
        require_args: bool,
        source: IntentAuthoritySource,
        process_id: ProcessId,
        message_id: &MessageId,
        timestamp_ns: u64,
        out: &mut Vec<Intent>,
    ) {
        let blocked_state = Self::gemini_candidate_parse_state(candidate);
        let Some(parts) = candidate
            .get("content")
            .and_then(|c| c.get("parts"))
            .and_then(|p| p.as_array())
        else {
            return;
        };
        for part in parts {
            let Some(call) = part.get("functionCall") else {
                continue;
            };
            // Incomplete streaming calls are normally ignored, but a
            // provider-reported malformed/unexpected call is retained as
            // ineligible evidence rather than dropped.
            if require_args && call.get("args").is_none() && blocked_state.is_none() {
                continue;
            }
            if let Some(mut intent) = Self::gemini_function_call_to_intent(
                call,
                source,
                process_id,
                message_id.clone(),
                timestamp_ns,
            ) {
                if let Some(state) = blocked_state {
                    intent.parse_state = state;
                    intent.primary_matching_eligible = false;
                }
                out.push(intent);
            }
        }
    }

    /// Provider-reported call-level failures. These candidates describe a
    /// call the model attempted, so the observation is retained but never
    /// primary-eligible.
    fn gemini_candidate_parse_state(candidate: &serde_json::Value) -> Option<IntentParseState> {
        match candidate.get("finishReason").and_then(|r| r.as_str()) {
            Some("MALFORMED_FUNCTION_CALL") => Some(IntentParseState::Malformed),
            Some("UNEXPECTED_TOOL_CALL") => Some(IntentParseState::Unsupported),
            _ => None,
        }
    }

    fn gemini_function_call_to_intent(
        call: &serde_json::Value,
        source: IntentAuthoritySource,
        process_id: ProcessId,
        message_id: MessageId,
        timestamp_ns: u64,
    ) -> Option<Intent> {
        let tool_name = call.get("name")?.as_str()?;
        let input = call.get("args").cloned();

        Some(Self::structured_call_to_intent(
            tool_name,
            input,
            captured_native_ref(call.get("id"), NativeToolCallFormat::Gemini),
            source,
            process_id,
            message_id,
            timestamp_ns,
        ))
    }
}
