use crate::{reported_usage, usage_option_rejected, OpenAiProvider, SseDecoder};
use dolores_core::{
    validate_call, AgentMessage, AgentTurn, TokenUsage, ToolCall, ToolSpec,
    MAX_FILE_ARGUMENT_BYTES, MAX_OUTPUT_BYTES,
};
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::{collections::BTreeMap, time::Duration};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

const MAX_IDLE_WIRE_BYTES: usize = 2 * 1024 * 1024;
const MAX_AGENT_FRAME_BYTES: usize = 256 * 1024;
const INVALID: &str = "Model returned an invalid streamed tool response.";

fn thinking_preview(reasoning: &str) -> String {
    const LIMIT: usize = 16 * 1024;
    const OMITTED: &str = "[Earlier thinking omitted]\n\n";
    if reasoning.len() <= LIMIT {
        return reasoning.to_owned();
    }
    let mut start = reasoning.len() - (LIMIT - OMITTED.len());
    while !reasoning.is_char_boundary(start) {
        start += 1;
    }
    format!("{OMITTED}{}", &reasoning[start..])
}

#[derive(Default)]
struct PartialCall {
    id: String,
    name: String,
    arguments: String,
    function: bool,
}
#[derive(Default)]
struct Assembly {
    prefix: crate::content_prefix::ContentPrefix,
    raw_content_bytes: usize,
    reasoning: Option<String>,
    content: String,
    calls: BTreeMap<u64, PartialCall>,
    tool_bytes: usize,
    finish: Option<String>,
    usage: Option<TokenUsage>,
}
fn append(target: &mut String, value: &Value, limit: usize) -> Result<(), String> {
    if value.is_null() {
        return Ok(());
    }
    let text = value.as_str().ok_or(INVALID)?;
    if target.len() + text.len() > limit {
        return Err("Streamed tool field exceeds its byte limit.".into());
    }
    target.push_str(text);
    Ok(())
}
fn bind_identity(target: &mut String, value: &Value) -> Result<(), String> {
    if value.is_null() {
        return Ok(());
    }
    let text = value.as_str().ok_or(INVALID)?;
    if text.is_empty() {
        return Ok(());
    }
    if text.len() > 128 {
        return Err("Streamed tool field exceeds its byte limit.".into());
    }
    if target.is_empty() {
        *target = text.to_owned();
    } else if target != text {
        return Err("Model changed a streamed tool call identity.".into());
    }
    Ok(())
}
impl Assembly {
    fn payload_bytes(&self) -> usize {
        self.raw_content_bytes
            + self.reasoning.as_ref().map_or(0, String::len)
            + self
                .calls
                .values()
                .map(|c| c.id.len() + c.name.len() + c.arguments.len())
                .sum::<usize>()
    }
    fn activity(&self) -> dolores_core::ModelActivity {
        use dolores_core::ModelActivity;
        if !self.calls.is_empty() {
            ModelActivity::ToolArguments
        } else if !self.content.is_empty() {
            ModelActivity::Responding
        } else if self.reasoning.as_ref().is_some_and(|r| !r.is_empty()) {
            ModelActivity::Reasoning
        } else {
            ModelActivity::Waiting
        }
    }
    // Text and thinking use separate channels. Partial names/arguments never become
    // a tool request, and no provider text can become an approval decision.
    fn push(&mut self, value: Value) -> Result<String, String> {
        if value.get("error").is_some() {
            return Err("Provider reported an error while streaming.".into());
        }
        if let Some(usage) = reported_usage(&value) {
            self.usage = Some(usage);
        }
        let choices = value["choices"].as_array().ok_or(INVALID)?;
        if let Some(reasoning) = value
            .pointer("/choices/0/delta/reasoning_content")
            .filter(|v| !v.is_null())
        {
            append(
                self.reasoning.get_or_insert_with(String::new),
                reasoning,
                super::agent::MAX_REASONING_BYTES,
            )?;
        }
        if choices.is_empty() {
            return Ok(String::new());
        }
        if choices.len() != 1 {
            return Err(INVALID.into());
        }
        let choice = &choices[0];
        if !choice["index"].is_null() && choice["index"] != 0 {
            return Err(INVALID.into());
        }
        let delta = choice["delta"].as_object().ok_or(INVALID)?;
        if delta.get("function_call").is_some_and(|v| !v.is_null()) {
            return Err("Model requested a legacy tool format. Check model support.".into());
        }
        let text = match delta.get("content") {
            None | Some(Value::Null) => "",
            Some(value) => value.as_str().ok_or(INVALID)?,
        };
        let has_calls = delta.get("tool_calls").is_some_and(|v| !v.is_null());
        if self.finish.is_some()
            && (!text.is_empty() || has_calls || !choice["finish_reason"].is_null())
        {
            return Err("Model sent response data after finishing.".into());
        }
        if self.raw_content_bytes + text.len() > MAX_OUTPUT_BYTES {
            return Err("Response exceeds the 128 KiB limit.".into());
        }
        self.raw_content_bytes += text.len();
        let mut text = self.prefix.push(text);
        if let Some(calls) = delta.get("tool_calls").filter(|v| !v.is_null()) {
            let calls = calls.as_array().ok_or(INVALID)?;
            for part in calls {
                let index = part["index"].as_u64().ok_or(INVALID)?;
                // Index is a provider label, not an allocation size or task
                // allowance. Account actual fields and slot overhead instead.
                if !self.calls.contains_key(&index) {
                    self.tool_bytes += 64;
                }
                let call = self.calls.entry(index).or_default();
                let before = call.id.len() + call.name.len() + call.arguments.len();
                if !part["type"].is_null() {
                    if part["type"] != "function" {
                        return Err("Model requested an unsupported tool type.".into());
                    }
                    call.function = true;
                }
                bind_identity(&mut call.id, &part["id"])?;
                if let Some(function) = part.get("function").filter(|v| !v.is_null()) {
                    let function = function.as_object().ok_or(INVALID)?;
                    bind_identity(&mut call.name, function.get("name").unwrap_or(&Value::Null))?;
                    append(
                        &mut call.arguments,
                        function.get("arguments").unwrap_or(&Value::Null),
                        MAX_FILE_ARGUMENT_BYTES,
                    )?;
                }
                self.tool_bytes += call.id.len() + call.name.len() + call.arguments.len() - before;
                if self.tool_bytes > MAX_OUTPUT_BYTES {
                    return Err("Streamed tool fields exceed the response byte allowance.".into());
                }
            }
        }
        if let Some(reason) = choice["finish_reason"].as_str() {
            if !matches!(reason, "stop" | "tool_calls" | "length") {
                return Err("Model finished without a complete tool response.".into());
            }
            self.finish = Some(reason.to_owned());
            text.push_str(&self.prefix.finish());
        } else if !choice["finish_reason"].is_null() {
            return Err(INVALID.into());
        }
        self.content.push_str(&text);
        Ok(text)
    }
    fn unfinished_error(&self, elapsed: Duration) -> String {
        use dolores_core::ModelActivity;
        let phase = match self.activity() {
            ModelActivity::Waiting | ModelActivity::WaitingComplete => "waiting for data",
            ModelActivity::Reasoning => "reasoning",
            ModelActivity::Responding => "response text",
            ModelActivity::ToolArguments => "tool arguments",
        };
        format!("Model provider ended an unfinished response after {}s (last activity: {phase}). No tool from this response was executed. Check the provider's streaming limits or choose another model, then retry explicitly.", elapsed.as_secs().max(1))
    }
    fn complete(self, elapsed: Duration) -> Result<AgentTurn, String> {
        if self.finish.as_deref() == Some("length") {
            // Never publish incomplete/pending tool calls as executable work.
            return Ok(AgentTurn {
                content: self.content,
                calls: vec![],
                usage: self.usage,
                output_limit: true,
            });
        }
        let expected = if self.calls.is_empty() {
            "stop"
        } else {
            "tool_calls"
        };
        if self.finish.is_none() {
            return Err(self.unfinished_error(elapsed));
        }
        if self.finish.as_deref() != Some(expected) {
            return Err("Model provider returned inconsistent stream completion. No tool from this response was executed. Check the provider's tool-stream compatibility or choose another model before retrying.".into());
        }
        let mut calls = Vec::new();
        for part in self.calls.into_values() {
            if !part.function {
                return Err(INVALID.into());
            }
            let call = ToolCall {
                id: part.id,
                name: part.name,
                arguments: part.arguments,
            };
            validate_call(&call)?;
            if !serde_json::from_str::<Value>(&call.arguments).is_ok_and(|v| v.is_object()) {
                return Err("Model returned incomplete or invalid tool arguments.".into());
            }
            if calls.iter().any(|prior: &ToolCall| prior.id == call.id) {
                return Err("Model reused a tool call ID.".into());
            }
            calls.push(call);
        }
        Ok(AgentTurn {
            output_limit: false,
            content: self.content,
            calls,
            usage: self.usage,
        })
    }
}

/// Publish only once, including on dropped/interrupted stream futures.
struct Measurements {
    slot: Option<dolores_core::StreamDiagnostics>,
    started: std::time::Instant,
    data: dolores_core::StreamMeasurements,
}
impl Drop for Measurements {
    fn drop(&mut self) {
        self.data.elapsed_ms = self.started.elapsed().as_millis().min(u64::MAX as u128) as u64;
        if let Some(slot) = &self.slot {
            if let Ok(mut value) = slot.lock() {
                *value = Some(self.data.clone());
            }
        }
    }
}
impl OpenAiProvider {
    pub(crate) async fn request_stream_tool_turn(
        &self,
        messages: &[AgentMessage],
        tools: &[ToolSpec],
        output: mpsc::Sender<String>,
        cancel: CancellationToken,
    ) -> Result<AgentTurn, String> {
        self.request_stream_tool_turn_with_activity(messages, tools, output, None, None, cancel)
            .await
    }
    pub(crate) async fn request_stream_tool_turn_with_activity(
        &self,
        messages: &[AgentMessage],
        tools: &[ToolSpec],
        output: mpsc::Sender<String>,
        activity: Option<mpsc::Sender<dolores_core::ModelActivity>>,
        thinking: Option<mpsc::Sender<String>>,
        cancel: CancellationToken,
    ) -> Result<AgentTurn, String> {
        tokio::select! { biased;
            _ = cancel.cancelled() => Err("Response stopped.".into()),
            result = self.stream_agent_request(messages, tools, output, activity, thinking, None, true, cancel.clone()) => result,
        }
    }
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn stream_agent_request(
        &self,
        messages: &[AgentMessage],
        tools: &[ToolSpec],
        output: mpsc::Sender<String>,
        activity: Option<mpsc::Sender<dolores_core::ModelActivity>>,
        thinking: Option<mpsc::Sender<String>>,
        diagnostics: Option<dolores_core::StreamDiagnostics>,
        mut include_usage: bool,
        cancel: CancellationToken,
    ) -> Result<AgentTurn, String> {
        let mut measurements = Measurements {
            slot: diagnostics,
            started: std::time::Instant::now(),
            data: Default::default(),
        };
        let messages = self.checked_wire_agent_messages(messages, tools)?;
        let specs: Vec<_> = tools.iter().map(|s| json!({"type":"function","function":{"name":s.name,"description":s.description,"parameters":s.parameters}})).collect();
        let mut body = json!({"model":self.model,"messages":messages,"tools":specs,"tool_choice":"auto","parallel_tool_calls":false,"stream":true,"max_tokens":self.settings.max_output_tokens});
        if include_usage {
            body["stream_options"] = json!({"include_usage":true});
        }
        self.apply_generation_settings(&mut body);
        let connection_deadline =
            tokio::time::Instant::now() + Duration::from_secs(self.settings.timeout_seconds.into());
        let mut response = loop {
            let mut request = self.client.post(self.endpoint.clone()).json(&body);
            if !self.api_key.is_empty() {
                request = request.bearer_auth(&self.api_key);
            }
            let mut response = tokio::time::timeout_at(connection_deadline, request.send()).await.map_err(|_| "Model connection stalled before a response. Check the provider or try again explicitly.")?.map_err(|_| {
                "Could not reach the model. Check the endpoint and whether the server is running."
            })?;
            if include_usage && tokio::time::timeout_at(connection_deadline, usage_option_rejected(&mut response, &cancel)).await.map_err(|_| "Model connection stalled before a response. Check the provider or try again explicitly.")?? {
                include_usage = false;
                body.as_object_mut().unwrap().remove("stream_options");
                continue;
            }
            break response;
        };
        if !response.status().is_success() {
            tokio::time::timeout_at(connection_deadline, crate::check_context_limit(&mut response, &cancel)).await.map_err(|_| "Model connection stalled before a response. Check the provider or try again explicitly.")??;
            return Err(match response.status().as_u16() {
                401 | 403 => "Model access denied. Check your API key and permissions.".into(),
                429 => "Model rate limit reached. Try again later.".into(),
                status if status == 408 || status >= 500 => format!("Tool request failed (HTTP {status}). The model server could not complete the request. Wait, then try again explicitly."),
                status => format!("Tool request failed (HTTP {status}). Check the endpoint, model and request settings."),
            });
        }
        if !response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with("text/event-stream"))
        {
            return Err("Model did not return a streamed tool response. Start a side chat or check model support.".into());
        }
        measurements.data.connected = true;
        let mut stream = response.bytes_stream();
        let mut decoder = SseDecoder::default();
        let mut assembly = Assembly {
            prefix: crate::content_prefix::ContentPrefix::new(self.settings.reasoning),
            ..Default::default()
        };
        let mut idle_wire_bytes = 0usize;
        let allowance = Duration::from_secs(self.settings.timeout_seconds.into());
        let mut deadline = tokio::time::Instant::now() + allowance;
        let mut preview_bytes = 0;
        loop {
            if tokio::time::Instant::now() >= deadline {
                return Err("Model stream stalled without new response data. Progress is retained; continue explicitly or check the provider.".into());
            }
            let next = tokio::time::timeout_at(deadline, stream.next()).await.map_err(|_| "Model stream stalled without new response data. Progress is retained; continue explicitly or check the provider.")?;
            let Some(chunk) = next else { break };
            let chunk =
                chunk.map_err(|_| "Connection interrupted before the response finished.")?;
            measurements.data.wire_bytes = measurements
                .data
                .wire_bytes
                .saturating_add(chunk.len() as u64);
            measurements.data.wire_chunks = measurements.data.wire_chunks.saturating_add(1);
            idle_wire_bytes = idle_wire_bytes.saturating_add(chunk.len());
            let previous_payload = assembly.payload_bytes();
            let mut done = false;
            for data in decoder.push(&chunk)? {
                measurements.data.events = measurements.data.events.saturating_add(1);
                // Event count reflects provider fragmentation, not generated work.
                // Bound fields and inactivity, not the total time of an active stream.
                if data.len() > MAX_AGENT_FRAME_BYTES {
                    return Err("Provider sent an oversized stream event (256 KiB maximum). No incomplete tool call was executed. Try a smaller generated file or check the provider's streaming support.".into());
                }
                if data == "[DONE]" {
                    done = true;
                    break;
                }
                let value = serde_json::from_str(&data)
                    .map_err(|_| "Provider returned a malformed stream.")?;
                let decoded = assembly.push(value);
                measurements.data.content_bytes = assembly.content.len();
                measurements.data.reasoning_bytes =
                    assembly.reasoning.as_ref().map_or(0, String::len);
                measurements.data.tool_bytes = assembly
                    .calls
                    .values()
                    .map(|c| c.id.len() + c.name.len() + c.arguments.len())
                    .sum();
                measurements.data.incomplete_call = Some(!assembly.calls.is_empty());
                let text = decoded?;
                let phase = assembly.activity();
                measurements.data.phase = Some(phase);
                if assembly.payload_bytes() > previous_payload {
                    if let Some(activity) = &activity {
                        // These pulses report actual decoded progress, never heartbeats.
                        let _ = activity.try_send(phase);
                    }
                    if let (Some(thinking), Some(reasoning)) = (&thinking, &assembly.reasoning) {
                        // Latest bounded snapshot: a slow observer cannot lose a delta
                        // and cannot block the provider. Full protocol text stays private.
                        let end = reasoning.len();
                        if end > preview_bytes
                            && (preview_bytes == 0
                                || end - preview_bytes >= 128
                                || phase != dolores_core::ModelActivity::Reasoning)
                            && thinking.try_send(thinking_preview(reasoning)).is_ok()
                        {
                            preview_bytes = end;
                        }
                    }
                }
                if !text.is_empty() {
                    tokio::select! { biased;
                        _ = cancel.cancelled() => return Err("Response stopped.".into()),
                        result = tokio::time::timeout(allowance, output.send(text)) => result.map_err(|_| "Conversation delivery stalled. Progress is retained; reopen the chat before continuing.")?.map_err(|_| "Conversation window closed.")?,
                    }
                }
            }
            if assembly.payload_bytes() > previous_payload {
                measurements.data.last_activity_ms = Some(
                    measurements
                        .started
                        .elapsed()
                        .as_millis()
                        .min(u64::MAX as u128) as u64,
                );
                idle_wire_bytes = 0;
                deadline = tokio::time::Instant::now() + allowance;
            }
            if idle_wire_bytes > MAX_IDLE_WIRE_BYTES {
                return Err("Provider stream sent 2 MiB without new response data. Stop and check the provider or try again explicitly. No incomplete tool call was executed.".into());
            }
            if done {
                if assembly.finish.is_none() {
                    return Err(assembly.unfinished_error(measurements.started.elapsed()));
                }
                let reasoning = assembly.reasoning.take();
                let turn = assembly.complete(measurements.started.elapsed())?;
                if !turn.output_limit {
                    measurements.data.incomplete_call = Some(false);
                }
                measurements.data.finished = true;
                self.remember_reasoning(&turn, reasoning)?;
                return Ok(turn);
            }
            // Keep deadline and Stop responsive even with continuously ready metadata.
            tokio::task::yield_now().await;
        }
        if !decoder.buffer.is_empty() || assembly.finish.is_none() {
            return Err(assembly.unfinished_error(measurements.started.elapsed()));
        }
        let reasoning = assembly.reasoning.take();
        let turn = assembly.complete(measurements.started.elapsed())?;
        if !turn.output_limit {
            measurements.data.incomplete_call = Some(false);
        }
        measurements.data.finished = true;
        self.remember_reasoning(&turn, reasoning)?;
        Ok(turn)
    }
}

#[cfg(test)]
#[path = "agent_stream_tests.rs"]
mod tests;
