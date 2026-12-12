use async_trait::async_trait;
use dolores_core::{
    ConnectionPreferences, Message, ModelProvider, PluginDescriptor, RequestSettings, TokenUsage,
};
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;
use url::{Host, Url};
mod agent;
mod agent_stream;
#[cfg(test)]
mod attachment_tests;
mod compatibility;
#[cfg(test)]
mod generation_tests;
mod model_retry;

const MAX_FRAME_BYTES: usize = 1024 * 1024;
mod content_prefix;
#[cfg(test)]
mod content_prefix_tests;
pub const OUTPUT_LIMIT_ERROR: &str =
    "Response reached the model output limit. Try a shorter request.";
const CONTEXT_LIMIT_ERROR: &str = "Model context limit reached. Check this model’s context window, shorten the message, or start a new chat.";

fn is_context_limit(value: &Value) -> bool {
    [value.pointer("/error/code"), value.pointer("/error/type")]
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .any(|code| {
            matches!(
                code,
                "context_length_exceeded"
                    | "context_window_exceeded"
                    | "max_context_length_exceeded"
            )
        })
}
fn check_generation_rejection(value: &Value) -> Result<(), String> {
    let param = value
        .pointer("/error/param")
        .and_then(Value::as_str)
        .unwrap_or("");
    let message = value
        .pointer("/error/message")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    if (param.contains("image") || message.contains("image") || message.contains("vision"))
        && [
            "unsupported",
            "not supported",
            "does not support",
            "not permitted",
            "text only",
        ]
        .iter()
        .any(|word| message.contains(word))
    {
        return Err("Model rejected image input. Choose a capable model in Model connection, or remove the image. Conversion/OCR requires an explicit adapter; your draft remains and nothing was retried.".into());
    }
    if [
        "thinking",
        "reasoning_effort",
        "max_tokens",
        "max_completion_tokens",
    ]
    .iter()
    .any(|field| {
        param == *field || param.starts_with(&format!("{field}.")) || message.contains(field)
    }) {
        return Err("Model rejected generation settings. Open Request settings for this model and choose Provider default or a supported output limit. Your draft and completed file changes are retained; no settings were changed automatically.".into());
    }
    Ok(())
}
async fn request_error_json(
    response: &mut reqwest::Response,
    cancel: &CancellationToken,
) -> Result<Option<Value>, String> {
    if !matches!(response.status().as_u16(), 400 | 413 | 422) {
        return Ok(None);
    }
    let mut bytes = Vec::new();
    loop {
        let chunk = tokio::select! { _=cancel.cancelled()=>return Err("Response stopped.".into()), chunk=response.chunk()=>chunk };
        match chunk {
            Ok(Some(chunk)) if bytes.len() + chunk.len() <= 8192 => bytes.extend_from_slice(&chunk),
            Ok(None) => break,
            _ => return Ok(None),
        }
    }
    Ok(serde_json::from_slice(&bytes).ok())
}
async fn check_context_limit(
    response: &mut reqwest::Response,
    cancel: &CancellationToken,
) -> Result<(), String> {
    if let Some(value) = request_error_json(response, cancel).await? {
        if is_context_limit(&value) {
            return Err(CONTEXT_LIMIT_ERROR.into());
        }
        check_generation_rejection(&value)?;
    }
    Ok(())
}

fn reported_usage(value: &Value) -> Option<TokenUsage> {
    let value = value.get("usage")?.as_object()?;
    let number = |key: &str| {
        value
            .get(key)
            .and_then(Value::as_u64)
            .filter(|n| *n <= 9_007_199_254_740_991)
    };
    let detail = |key: &str, field: &str| {
        value
            .get(key)
            .and_then(|v| v.get(field))
            .and_then(Value::as_u64)
            .filter(|n| *n <= 9_007_199_254_740_991)
    };
    let usage = TokenUsage {
        input_tokens: number("prompt_tokens"),
        output_tokens: number("completion_tokens"),
        total_tokens: number("total_tokens"),
        cached_input_tokens: detail("prompt_tokens_details", "cached_tokens"),
        reasoning_tokens: detail("completion_tokens_details", "reasoning_tokens"),
    };
    (usage != TokenUsage::default()).then_some(usage)
}

// Retry only an explicit pre-stream parameter rejection, never a transport,
// authorization, generic validation or mid-stream failure. Never surface bodies.
async fn usage_option_rejected(
    response: &mut reqwest::Response,
    cancel: &CancellationToken,
) -> Result<bool, String> {
    let Some(value) = request_error_json(response, cancel).await? else {
        return Ok(false);
    };
    if is_context_limit(&value) {
        return Err(CONTEXT_LIMIT_ERROR.into());
    }
    check_generation_rejection(&value)?;
    if !matches!(response.status().as_u16(), 400 | 422) {
        return Ok(false);
    }
    let parameter = value
        .pointer("/error/param")
        .and_then(Value::as_str)
        .unwrap_or("");
    let message = value
        .pointer("/error/message")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_ascii_lowercase();
    let named = parameter == "stream_options"
        || parameter == "stream_options.include_usage"
        || message.contains("stream_options")
        || message.contains("include_usage");
    Ok(named
        && [
            "unsupported",
            "not supported",
            "unknown",
            "unrecognized",
            "unexpected",
            "not permitted",
        ]
        .iter()
        .any(|word| message.contains(word)))
}

#[derive(Clone)]
pub struct OpenAiProvider {
    // Protocol-only continuation, never serialized into core turns or journals.
    reasoning: std::sync::Arc<std::sync::Mutex<std::collections::BTreeMap<String, String>>>,
    assets: std::sync::Arc<std::collections::BTreeMap<String, dolores_core::AttachmentData>>,
    images: bool,
    resolver: Option<std::sync::Arc<dyn dolores_core::AttachmentResolver>>,
    client: reqwest::Client,
    endpoint: Url,
    model: String,
    api_key: String,
    settings: RequestSettings,
    context_window: Option<u32>,
}

pub fn validate_model(model: &str) -> Result<(), String> {
    if model.trim().is_empty() || model.len() > 200 || model.chars().any(char::is_control) {
        return Err("Enter a model ID (up to 200 bytes).".into());
    }
    Ok(())
}
pub fn validate_base_url(base_url: &str) -> Result<Url, String> {
    if base_url.len() > 2048 {
        return Err("Endpoint URL is too long.".into());
    }
    let url = Url::parse(base_url.trim()).map_err(|_| "Enter a valid endpoint URL.".to_string())?;
    if !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(
            "Keep credentials, query parameters and fragments out of the endpoint URL.".into(),
        );
    }
    let local = match url.host() {
        Some(Host::Domain(host)) => host == "localhost",
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        None => false,
    };
    if url.scheme() != "https" && !(url.scheme() == "http" && local) {
        return Err("Use HTTPS, or HTTP with a loopback address for a local model.".into());
    }
    Ok(url)
}
pub fn validate_preferences(preferences: &ConnectionPreferences) -> Result<Url, String> {
    validate_model(&preferences.model)?;
    let mut url = validate_base_url(&preferences.base_url)?;
    let path = format!("{}/chat/completions", url.path().trim_end_matches('/'));
    url.set_path(&path);
    Ok(url)
}

impl OpenAiProvider {
    fn wire_content(
        &self,
        text: &str,
        parts: &[dolores_core::AttachmentRef],
    ) -> Result<Value, String> {
        if !parts.iter().any(|p| p.is_image()) {
            return Ok(json!(text));
        }
        if !self.images {
            return Err("Image input is disabled for this model. Choose a capable model or remove the image; your draft remains.".into());
        }
        let mut content = vec![json!({"type":"text","text":text})];
        use base64::Engine;
        for part in parts.iter().filter(|p| p.is_image()) {
            part.validate()?;
            let resolved;
            let asset = if let Some(asset) = self.assets.get(&part.digest) {
                asset
            } else {
                resolved = self
                    .resolver
                    .as_ref()
                    .ok_or("Image snapshot is missing. Reattach it or remove it before sending.")?
                    .resolve(part)?;
                if resolved.reference != *part
                    || resolved.data.len() != part.bytes
                    || resolved.data.len() > 512 * 1024
                {
                    return Err("Fresh desktop evidence changed or exceeded its bound. Inspect before continuing.".into());
                }
                &resolved
            };
            content.push(json!({"type":"image_url","image_url":{"url":format!("data:{};base64,{}",part.mime,base64::engine::general_purpose::STANDARD.encode(&asset.data)),"detail":"low"}}));
        }
        Ok(json!(content))
    }
    fn apply_generation_settings(&self, body: &mut Value) {
        if self.settings.max_output_tokens.is_none() {
            body.as_object_mut().unwrap().remove("max_tokens");
        }
        use dolores_core::ReasoningControl::*;
        match self.settings.reasoning {
            ProviderDefault => {}
            DeepseekThinkingOff => {
                body["thinking"] = json!({"type":"disabled"});
            }
            GlmLow => {
                body["thinking"] = json!({"type":"enabled"});
                body["reasoning_effort"] = json!("low");
            }
            OpenaiLow | OpenaiMedium | OpenaiHigh => {
                let effort = match self.settings.reasoning {
                    OpenaiLow => "low",
                    OpenaiMedium => "medium",
                    _ => "high",
                };
                body.as_object_mut().unwrap().remove("max_tokens");
                if let Some(limit) = self.settings.max_output_tokens {
                    body["max_completion_tokens"] = json!(limit);
                }
                body["reasoning_effort"] = json!(effort);
            }
        }
    }
    pub fn new(preferences: &ConnectionPreferences, api_key: String) -> Result<Self, String> {
        Self::with_settings(preferences, api_key, RequestSettings::default())
    }
    pub fn with_settings(
        preferences: &ConnectionPreferences,
        api_key: String,
        settings: RequestSettings,
    ) -> Result<Self, String> {
        settings.validate()?;
        let endpoint = validate_preferences(preferences)?;
        if api_key.len() > 4096 || api_key.contains(['\r', '\n']) {
            return Err("Invalid API key.".into());
        }
        let client = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(10))
            .build()
            .map_err(|_| "Could not initialize the connection.".to_string())?;
        Ok(Self {
            reasoning: Default::default(),
            assets: Default::default(),
            images: false,
            resolver: None,
            client,
            endpoint,
            model: preferences.model.trim().into(),
            api_key,
            settings,
            context_window: Some(dolores_core::DEFAULT_CONTEXT_WINDOW_TOKENS),
        })
    }
    pub fn with_context_window(mut self, tokens: Option<u32>) -> Self {
        self.context_window = Some(tokens.unwrap_or(dolores_core::DEFAULT_CONTEXT_WINDOW_TOKENS));
        self
    }
}

#[derive(Default)]
struct SseDecoder {
    buffer: Vec<u8>,
}
impl SseDecoder {
    fn push(&mut self, bytes: &[u8]) -> Result<Vec<String>, String> {
        self.buffer.extend_from_slice(bytes);
        let mut frames = Vec::new();
        let mut consumed = 0;
        loop {
            let remaining = &self.buffer[consumed..];
            // One scan stops at the first delimiter in either line-ending style.
            // Two independent scans repeatedly traversed the rest of CRLF batches.
            let boundary = remaining.windows(2).enumerate().find_map(|(index, pair)| {
                if pair == b"\n\n" {
                    Some((index, 2))
                } else if pair == b"\r\n" && remaining.get(index + 2..index + 4) == Some(b"\r\n") {
                    Some((index, 4))
                } else {
                    None
                }
            });
            let Some((index, length)) = boundary else {
                break;
            };
            if index > MAX_FRAME_BYTES {
                return Err("Provider stream frame exceeds the limit.".into());
            }
            let frame = String::from_utf8(remaining[..index].to_vec())
                .map_err(|_| "Provider returned invalid UTF-8.".to_string())?;
            consumed += index + length;
            let data = frame
                .lines()
                .filter_map(|line| {
                    line.strip_prefix("data:")
                        .map(|text| text.strip_prefix(' ').unwrap_or(text))
                })
                .collect::<Vec<_>>()
                .join("\n");
            if !data.is_empty() {
                frames.push(data);
            }
        }
        self.buffer.drain(..consumed);
        if self.buffer.len() > MAX_FRAME_BYTES {
            return Err("Provider stream frame exceeds the limit.".into());
        }
        Ok(frames)
    }
}

impl OpenAiProvider {
    fn clone_for_generation(&self, settings: RequestSettings) -> Self {
        Self {
            reasoning: Default::default(),
            resolver: self.resolver.clone(),
            assets: self.assets.clone(),
            images: self.images,
            client: self.client.clone(),
            endpoint: self.endpoint.clone(),
            model: self.model.clone(),
            api_key: self.api_key.clone(),
            settings,
            context_window: self.context_window,
        }
    }
}

#[async_trait]
impl ModelProvider for OpenAiProvider {
    fn model_retry_delay(&self, error: &str) -> Option<std::time::Duration> {
        model_retry::delay(error)
    }
    fn buffered_tool_retry(&self, error: &str) -> bool {
        model_retry::stream_interrupted(error)
    }
    fn context_overflow(&self, error: &str) -> bool {
        error == CONTEXT_LIMIT_ERROR
    }
    fn manages_stream_inactivity(&self) -> bool {
        true
    }
    fn with_attachment_resolver(
        &self,
        resolver: std::sync::Arc<dyn dolores_core::AttachmentResolver>,
    ) -> Result<std::sync::Arc<dyn ModelProvider>, String> {
        let mut next = self.clone();
        next.resolver = Some(resolver);
        Ok(std::sync::Arc::new(next))
    }
    fn with_attachment_assets(
        &self,
        assets: Vec<dolores_core::AttachmentData>,
        images: bool,
    ) -> Result<std::sync::Arc<dyn ModelProvider>, String> {
        if assets.len() > 16 || assets.iter().map(|a| a.data.len()).sum::<usize>() > 8 * 1024 * 1024
        {
            return Err("Included attachments exceed 16 assets or 8 MiB. Compact history, remove attachments or start a new chat.".into());
        }
        if !images && assets.iter().any(|a| a.reference.is_image()) {
            return Err("This model has image input disabled. Select an image-capable model, enable its image adapter in model settings, or remove the image. Your draft and attachments are retained.".into());
        }
        let mut next = self.clone();
        next.images = images;
        let mut combined = (*self.assets).clone();
        combined.extend(assets.into_iter().map(|a| (a.reference.digest.clone(), a)));
        if combined.len() > 16
            || combined.values().map(|a| a.data.len()).sum::<usize>() > 8 * 1024 * 1024
        {
            return Err("Included attachments exceed 16 assets or 8 MiB. Compact history, remove attachments or start a new chat.".into());
        }
        next.assets = std::sync::Arc::new(combined);
        Ok(std::sync::Arc::new(next))
    }

    async fn stream_tool_turn(
        &self,
        messages: &[dolores_core::AgentMessage],
        tools: &[dolores_core::ToolSpec],
        output: mpsc::Sender<String>,
        cancel: CancellationToken,
    ) -> Result<dolores_core::AgentTurn, String> {
        self.request_stream_tool_turn(messages, tools, output, cancel)
            .await
    }
    async fn stream_tool_turn_with_activity(
        &self,
        messages: &[dolores_core::AgentMessage],
        tools: &[dolores_core::ToolSpec],
        output: mpsc::Sender<String>,
        activity: mpsc::Sender<dolores_core::ModelActivity>,
        cancel: CancellationToken,
    ) -> Result<dolores_core::AgentTurn, String> {
        self.request_stream_tool_turn_with_activity(
            messages,
            tools,
            output,
            Some(activity),
            None,
            cancel,
        )
        .await
    }
    async fn stream_tool_turn_with_thinking(
        &self,
        messages: &[dolores_core::AgentMessage],
        tools: &[dolores_core::ToolSpec],
        output: mpsc::Sender<String>,
        activity: mpsc::Sender<dolores_core::ModelActivity>,
        thinking: mpsc::Sender<String>,
        cancel: CancellationToken,
    ) -> Result<dolores_core::AgentTurn, String> {
        self.request_stream_tool_turn_with_activity(
            messages,
            tools,
            output,
            Some(activity),
            Some(thinking),
            cancel,
        )
        .await
    }
    async fn stream_tool_turn_with_diagnostics(
        &self,
        messages: &[dolores_core::AgentMessage],
        tools: &[dolores_core::ToolSpec],
        output: mpsc::Sender<String>,
        activity: mpsc::Sender<dolores_core::ModelActivity>,
        thinking: mpsc::Sender<String>,
        diagnostics: dolores_core::StreamDiagnostics,
        cancel: CancellationToken,
    ) -> Result<dolores_core::AgentTurn, String> {
        tokio::select! { biased;
            _ = cancel.cancelled() => Err("Response stopped.".into()),
            result = self.stream_agent_request(messages, tools, output, Some(activity), Some(thinking), Some(diagnostics), true, cancel.clone()) => result,
        }
    }
    async fn tool_turn(
        &self,
        messages: &[dolores_core::AgentMessage],
        tools: &[dolores_core::ToolSpec],
        cancel: CancellationToken,
    ) -> Result<dolores_core::AgentTurn, String> {
        self.request_tool_turn(messages, tools, cancel).await
    }
    fn request_settings(&self) -> Option<RequestSettings> {
        Some(self.settings)
    }
    fn context_window_tokens(&self) -> Option<u32> {
        self.context_window
    }
    fn continuation_pressure_percent(&self) -> u64 {
        let allowance = dolores_core::input_token_allowance(
            Some(
                self.context_window
                    .unwrap_or(dolores_core::DEFAULT_CONTEXT_WINDOW_TOKENS),
            ),
            self.settings,
        )
        .ok()
        .flatten()
        .unwrap_or(1)
        .max(1);
        self.continuation_tokens().saturating_mul(100) / allowance
    }
    fn with_model(&self, model: &str) -> Result<std::sync::Arc<dyn ModelProvider>, String> {
        validate_model(model)?;
        let mut provider = self.clone_for_generation(self.settings);
        if model.trim() != provider.model {
            provider.model = model.trim().into();
            provider.context_window = Some(dolores_core::DEFAULT_CONTEXT_WINDOW_TOKENS);
        }
        Ok(std::sync::Arc::new(provider))
    }
    fn with_generation_settings(
        &self,
        settings: RequestSettings,
    ) -> Result<std::sync::Arc<dyn ModelProvider>, String> {
        settings.validate()?;
        Ok(std::sync::Arc::new(self.clone_for_generation(settings)))
    }
    async fn list_models(&self) -> Result<Vec<String>, String> {
        let mut endpoint = self.endpoint.clone();
        let prefix = endpoint
            .path()
            .strip_suffix("/chat/completions")
            .ok_or("Invalid model endpoint.")?;
        endpoint.set_path(&format!("{prefix}/models"));
        let mut request = self.client.get(endpoint).timeout(Duration::from_secs(20));
        if !self.api_key.is_empty() {
            request = request.bearer_auth(&self.api_key);
        }
        let mut response = request
            .send()
            .await
            .map_err(|_| "Could not fetch models. Check the endpoint or add a model manually.")?;
        if !response.status().is_success() {
            return Err(match response.status().as_u16() {
                401 | 403 => "Model listing denied. Check your key and permissions.".into(),
                404 | 405 | 501 => {
                    "This server does not support model listing. Add a model manually.".into()
                }
                429 => "Model listing rate limited. Try again later.".into(),
                status => {
                    format!("Could not list models (HTTP {status}). Add a model manually or retry.")
                }
            });
        }
        let mut bytes = Vec::new();
        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|_| "Model listing was interrupted. Try again.")?
        {
            if bytes.len() + chunk.len() > MAX_FRAME_BYTES {
                return Err("Model list exceeds the 1 MiB limit. Add a model manually.".into());
            }
            bytes.extend_from_slice(&chunk);
        }
        let value: Value = serde_json::from_slice(&bytes)
            .map_err(|_| "Server returned an invalid model list. Add a model manually.")?;
        let data = value
            .get("data")
            .and_then(Value::as_array)
            .ok_or("Server returned an invalid model list. Add a model manually.")?;
        if data.len() > 512 {
            return Err(
                "Server returned too many models (limit 512). Add a model manually.".into(),
            );
        }
        let models: std::collections::BTreeSet<String> = data
            .iter()
            .filter_map(|item| item.get("id").and_then(Value::as_str))
            .filter(|id| validate_model(id).is_ok())
            .map(|id| id.trim().to_string())
            .collect();
        if models.is_empty() {
            return Err("No usable models were listed. Add a model manually.".into());
        }
        Ok(models.into_iter().collect())
    }
    fn descriptor(&self) -> PluginDescriptor {
        PluginDescriptor {
            id: "dolores.provider.openai-compatible",
            kind: "provider",
            api_version: 1,
        }
    }
    async fn stream(
        &self,
        messages: Vec<Message>,
        output: mpsc::Sender<String>,
        cancel: CancellationToken,
    ) -> Result<(), String> {
        self.stream_with_usage(messages, output, cancel)
            .await
            .map(|_| ())
    }
    async fn stream_with_usage(
        &self,
        messages: Vec<Message>,
        output: mpsc::Sender<String>,
        cancel: CancellationToken,
    ) -> Result<Option<TokenUsage>, String> {
        let outcome = self.stream_chat_outcome(messages, output, cancel).await?;
        if outcome.output_limit {
            return Err(OUTPUT_LIMIT_ERROR.into());
        }
        Ok(outcome.usage)
    }
    async fn stream_chat_outcome(
        &self,
        messages: Vec<Message>,
        output: mpsc::Sender<String>,
        cancel: CancellationToken,
    ) -> Result<dolores_core::StreamOutcome, String> {
        tokio::select! { biased;
            _ = cancel.cancelled() => Err("Response stopped.".into()),
            result = self.stream_request(messages, output, cancel.clone()) => result,
        }
    }
}

impl OpenAiProvider {
    async fn stream_request(
        &self,
        messages: Vec<Message>,
        output: mpsc::Sender<String>,
        cancel: CancellationToken,
    ) -> Result<dolores_core::StreamOutcome, String> {
        let messages: Vec<_> = messages
            .iter()
            .map(|m| Ok(json!({"role":m.role,"content":self.wire_content(&m.content,&m.parts)?})))
            .collect::<Result<_, String>>()?;
        let mut include_usage = true;
        let connection_deadline =
            tokio::time::Instant::now() + Duration::from_secs(self.settings.timeout_seconds.into());
        let mut response = loop {
            let mut body = json!({ "model": self.model, "messages": messages, "stream": true, "max_tokens": self.settings.max_output_tokens });
            self.apply_generation_settings(&mut body);
            if include_usage {
                body["stream_options"] = json!({"include_usage":true});
            }
            let mut request = self.client.post(self.endpoint.clone()).json(&body);
            if !self.api_key.is_empty() {
                request = request.bearer_auth(&self.api_key);
            }
            let mut response = tokio::select! {
                _ = cancel.cancelled() => return Err("Response stopped.".into()),
                result = tokio::time::timeout_at(connection_deadline, request.send()) => result.map_err(|_| "Model request timed out. Adjust the request timeout or try again.".to_string())?.map_err(|failure| if failure.is_timeout() { "Model request timed out. Adjust the request timeout or try again.".to_string() } else { "Could not reach the model. Check the endpoint and whether the server is running.".to_string() })?,
            };
            if include_usage
                && tokio::time::timeout_at(
                    connection_deadline,
                    usage_option_rejected(&mut response, &cancel),
                )
                .await
                .map_err(|_| {
                    "Model request timed out. Adjust the request timeout or try again."
                })??
            {
                include_usage = false;
                continue;
            }
            break response;
        };
        if !response.status().is_success() {
            tokio::time::timeout_at(
                connection_deadline,
                check_context_limit(&mut response, &cancel),
            )
            .await
            .map_err(|_| "Model request timed out. Adjust the request timeout or try again.")??;
            return Err(match response.status().as_u16() {
                401 | 403 => "Model access denied. Check your API key and permissions.".into(),
                404 => "Model endpoint not found. Check the base URL and model ID.".into(),
                429 => "Model rate limit reached. Try again later.".into(),
                status => {
                    format!("Model request failed (HTTP {status}). Check your connection settings.")
                }
            });
        }
        if !response
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .is_some_and(|v| v.starts_with("text/event-stream"))
        {
            return Err("Provider did not return a text/event-stream response.".into());
        }
        let mut stream = response.bytes_stream();
        let mut decoder = SseDecoder::default();
        let mut prefix = content_prefix::ContentPrefix::new(self.settings.reasoning);
        let mut finished = false;
        let mut output_limit = false;
        let mut usage = None;
        let allowance = Duration::from_secs(self.settings.timeout_seconds.into());
        let mut deadline = tokio::time::Instant::now() + allowance;
        loop {
            if tokio::time::Instant::now() >= deadline {
                return Err(
                    "Model request timed out. Adjust the request timeout or try again.".into(),
                );
            }
            let chunk = tokio::select! {
                _ = cancel.cancelled() => return Err("Response stopped.".into()),
                next = tokio::time::timeout_at(deadline, stream.next()) => next.map_err(|_| "Model request timed out. Adjust the request timeout or try again.".to_string())?,
            };
            let Some(chunk) = chunk else { break };
            for data in decoder.push(&chunk.map_err(|_| {
                "Connection interrupted before the response finished.".to_string()
            })?)? {
                if data == "[DONE]" {
                    if !finished {
                        return Err("Connection ended before the response finished.".into());
                    }
                    return Ok(dolores_core::StreamOutcome {
                        usage,
                        output_limit,
                    });
                }
                let value: Value = serde_json::from_str(&data)
                    .map_err(|_| "Provider returned a malformed stream.".to_string())?;
                if value.get("error").is_some() {
                    return Err("Provider reported an error while streaming.".into());
                }
                if let Some(reported) = reported_usage(&value) {
                    usage = Some(reported);
                }
                let Some(choice) = value
                    .get("choices")
                    .and_then(Value::as_array)
                    .and_then(|choices| choices.first())
                else {
                    continue;
                };
                if [
                    "/delta/content",
                    "/delta/reasoning_content",
                    "/delta/reasoning",
                ]
                .iter()
                .any(|path| {
                    choice
                        .pointer(path)
                        .and_then(Value::as_str)
                        .is_some_and(|s| !s.is_empty())
                }) || !choice["finish_reason"].is_null()
                {
                    deadline = tokio::time::Instant::now() + allowance;
                }
                if finished
                    && (choice
                        .pointer("/delta/content")
                        .and_then(Value::as_str)
                        .is_some_and(|s| !s.is_empty())
                        || !choice["finish_reason"].is_null())
                {
                    return Err("Provider sent text after the response finished.".into());
                }
                if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
                    output_limit = reason == "length";
                    if reason != "stop" && !output_limit {
                        return Err("Provider finished without a complete text response.".into());
                    }
                    finished = true;
                }
                let mut content = prefix.push(
                    choice
                        .pointer("/delta/content")
                        .and_then(Value::as_str)
                        .unwrap_or(""),
                );
                if finished {
                    content.push_str(&prefix.finish());
                }
                if !content.is_empty() {
                    tokio::select! {
                        _ = cancel.cancelled() => return Err("Response stopped.".into()),
                        result = tokio::time::timeout(allowance, output.send(content)) => result.map_err(|_| "Conversation delivery stalled. Reopen the chat before continuing.".to_string())?.map_err(|_| "Conversation window closed.".to_string())?,
                    }
                }
            }
        }
        if finished && decoder.buffer.is_empty() {
            Ok(dolores_core::StreamOutcome {
                usage,
                output_limit,
            })
        } else {
            Err("Connection ended before the response finished.".into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::{
        io::{AsyncReadExt, AsyncWriteExt},
        net::TcpListener,
    };
    #[test]
    fn decodes_fragmented_unicode_and_crlf() {
        let wire =
            "data: {\"choices\":[{\"delta\":{\"content\":\"你好\"}}]}\r\n\r\ndata: [DONE]\n\n";
        let mut decoder = SseDecoder::default();
        let mut frames = Vec::new();
        for byte in wire.as_bytes() {
            frames.extend(decoder.push(&[*byte]).unwrap());
        }
        assert_eq!(frames.len(), 2);
        assert!(frames[0].contains("你好"));
        assert_eq!(frames[1], "[DONE]");
    }
    #[test]
    fn rejects_secret_urls_and_remote_plaintext() {
        for base_url in [
            "http://example.com/v1",
            "https://user:secret@example.com/v1",
            "https://example.com/v1?key=secret",
            "file:///v1",
        ] {
            assert!(validate_preferences(&ConnectionPreferences {
                base_url: base_url.into(),
                model: "test".into()
            })
            .is_err());
        }
        assert!(validate_preferences(&ConnectionPreferences {
            base_url: "http://[::1]:8080/v1/".into(),
            model: "test".into()
        })
        .is_ok());
    }
    #[test]
    fn rejects_oversized_stream_frames() {
        assert!(SseDecoder::default()
            .push(&vec![b'x'; MAX_FRAME_BYTES + 1])
            .is_err());
    }
    async fn server(response: &'static str) -> (String, tokio::task::JoinHandle<String>) {
        sequence_server(vec![response.to_string()]).await
    }
    pub(super) async fn sequence_server(
        responses: Vec<String>,
    ) -> (String, tokio::task::JoinHandle<String>) {
        timed_server(
            responses
                .into_iter()
                .map(|response| (Duration::ZERO, response))
                .collect(),
        )
        .await
    }
    async fn timed_server(
        responses: Vec<(Duration, String)>,
    ) -> (String, tokio::task::JoinHandle<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let task = tokio::spawn(async move {
            let mut requests = Vec::new();
            for (delay, response) in responses {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut bytes = Vec::new();
                loop {
                    let mut chunk = [0u8; 4096];
                    let count = socket.read(&mut chunk).await.unwrap();
                    if count == 0 {
                        break;
                    }
                    bytes.extend_from_slice(&chunk[..count]);
                    if let Some(index) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
                        let headers = String::from_utf8_lossy(&bytes[..index]);
                        let length: usize = headers
                            .lines()
                            .find_map(|line| {
                                line.to_ascii_lowercase()
                                    .strip_prefix("content-length: ")
                                    .map(|n| n.parse().unwrap())
                            })
                            .unwrap_or(0);
                        if bytes.len() >= index + 4 + length {
                            break;
                        }
                    }
                }
                tokio::time::sleep(delay).await;
                // A timeout may close the peer before this scripted response.
                let _ = socket.write_all(response.as_bytes()).await;
                requests.push(String::from_utf8(bytes).unwrap());
            }
            requests.join("\nREQUEST\n")
        });
        (format!("http://{address}/v1"), task)
    }
    #[tokio::test]
    async fn configured_output_limit_survives_model_switch_and_reaches_the_request() {
        let response = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"reply\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n";
        let (base_url, server) = server(response).await;
        let settings = RequestSettings {
            max_output_tokens: Some(4096),
            timeout_seconds: 8,
            reasoning: Default::default(),
        };
        let provider = OpenAiProvider::with_settings(
            &ConnectionPreferences {
                base_url,
                model: "first".into(),
            },
            String::new(),
            settings,
        )
        .unwrap()
        .with_model("second")
        .unwrap();
        assert_eq!(provider.request_settings(), Some(settings));
        let (tx, _rx) = mpsc::channel(32);
        provider
            .stream(vec![], tx, CancellationToken::new())
            .await
            .unwrap();
        let request = server.await.unwrap();
        let body: Value = serde_json::from_str(request.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(body["max_tokens"], 4096);
        assert_eq!(body["model"], "second");
    }
    #[tokio::test]
    async fn context_defaults_and_named_provider_overflow_are_sanitized_without_retry() {
        for mode in 0..3 {
            let body = r#"{"error":{"code":"context_length_exceeded","message":"private provider diagnostic"}}"#;
            let response=format!("HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",body.len(),body);
            let (base_url, server) = sequence_server(vec![response]).await;
            let provider = OpenAiProvider::new(
                &ConnectionPreferences {
                    base_url,
                    model: "test".into(),
                },
                "".into(),
            )
            .unwrap()
            .with_context_window(Some(8192));
            assert_eq!(
                provider
                    .with_model("other")
                    .unwrap()
                    .context_window_tokens(),
                Some(dolores_core::DEFAULT_CONTEXT_WINDOW_TOKENS)
            );
            assert_eq!(
                provider.with_model("test").unwrap().context_window_tokens(),
                Some(8192)
            );
            let (sender, _receiver) = mpsc::channel(32);
            let cancel = CancellationToken::new();
            let error = match mode {
                0 => provider.stream(vec![], sender, cancel).await.err().unwrap(),
                1 => provider
                    .stream_tool_turn(&[], &[], sender, cancel)
                    .await
                    .err()
                    .unwrap(),
                _ => provider.tool_turn(&[], &[], cancel).await.err().unwrap(),
            };
            assert_eq!(error, CONTEXT_LIMIT_ERROR);
            assert!(!error.contains("private"));
            assert!(!server.await.unwrap().contains("\nREQUEST\n"));
        }
    }
    #[tokio::test]
    async fn deadline_covers_waiting_for_headers_and_usage_compatibility_attempt_together() {
        let rejection =
            r#"{"error":{"param":"stream_options","message":"unsupported stream_options"}}"#;
        let rejected = format!("HTTP/1.1 400 Bad Request\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{rejection}", rejection.len());
        let success = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: [DONE]\n\n".to_string();
        for fallback in [false, true] {
            let responses = if fallback {
                vec![
                    (Duration::from_millis(650), rejected.clone()),
                    (Duration::from_millis(650), success.clone()),
                ]
            } else {
                vec![(Duration::from_millis(1300), success.clone())]
            };
            let (base_url, server) = timed_server(responses).await;
            let provider = OpenAiProvider::with_settings(
                &ConnectionPreferences {
                    base_url,
                    model: "fixture".into(),
                },
                String::new(),
                RequestSettings {
                    max_output_tokens: Some(2048),
                    timeout_seconds: 1,
                    reasoning: Default::default(),
                },
            )
            .unwrap();
            let (tx, _rx) = mpsc::channel(32);
            let started = tokio::time::Instant::now();
            let error = provider
                .stream(vec![], tx, CancellationToken::new())
                .await
                .unwrap_err();
            assert!(error.starts_with("Model request timed out."));
            assert!(
                started.elapsed() < Duration::from_millis(1250),
                "Compatibility must not start a fresh deadline"
            );
            let requests = server.await.unwrap();
            assert_eq!(
                requests.matches("POST ").count(),
                if fallback { 2 } else { 1 }
            );
        }
    }
    #[tokio::test]
    async fn stalled_consumer_expires_after_delivery_stops_and_stop_stays_prompt() {
        for stop in [false, true] {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = [0; 4096];
                let _ = socket.read(&mut request).await;
                socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n").await.unwrap();
                loop {
                    if socket
                        .write_all(
                            b"data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\n",
                        )
                        .await
                        .is_err()
                    {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(150)).await;
                }
            });
            let provider = OpenAiProvider::with_settings(
                &ConnectionPreferences {
                    base_url: format!("http://{address}/v1"),
                    model: "fixture".into(),
                },
                String::new(),
                RequestSettings {
                    max_output_tokens: Some(2048),
                    timeout_seconds: 1,
                    reasoning: Default::default(),
                },
            )
            .unwrap();
            let (tx, mut rx) = mpsc::channel(32);
            let cancel = CancellationToken::new();
            let started = tokio::time::Instant::now();
            let stream = provider.stream(vec![], tx, cancel.clone());
            tokio::pin!(stream);
            let result = tokio::select! {
                result = &mut stream => result,
                _ = tokio::time::sleep(Duration::from_millis(100)), if stop => { cancel.cancel(); stream.await },
            };
            assert_eq!(
                result.unwrap_err(),
                if stop {
                    "Response stopped."
                } else {
                    "Conversation delivery stalled. Reopen the chat before continuing."
                }
            );
            assert_eq!(rx.recv().await.as_deref(), Some("partial"));
            if stop {
                assert!(started.elapsed() < Duration::from_millis(500));
            }
            server.abort();
        }
    }
    #[tokio::test]
    async fn usage_only_final_chunk_preserves_zero_and_partial_counts_without_summing() {
        let response = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"hello\"}}],\"usage\":null}\n\ndata: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: {\"choices\":[],\"usage\":{\"prompt_tokens\":12,\"completion_tokens\":0,\"total_tokens\":12,\"prompt_tokens_details\":{\"cached_tokens\":0}}}\n\ndata: {\"choices\":[],\"usage\":{\"prompt_tokens\":12,\"completion_tokens\":0,\"total_tokens\":12,\"prompt_tokens_details\":{\"cached_tokens\":0}}}\n\ndata: [DONE]\n\n";
        let (base_url, server) = server(response).await;
        let provider = OpenAiProvider::new(
            &ConnectionPreferences {
                base_url,
                model: "fixture".into(),
            },
            String::new(),
        )
        .unwrap();
        let (tx, mut rx) = mpsc::channel(32);
        let usage = provider
            .stream_with_usage(vec![], tx, CancellationToken::new())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(usage.input_tokens, Some(12));
        assert_eq!(usage.output_tokens, Some(0));
        assert_eq!(usage.total_tokens, Some(12));
        assert_eq!(usage.cached_input_tokens, Some(0));
        assert_eq!(usage.reasoning_tokens, None);
        assert_eq!(rx.recv().await.as_deref(), Some("hello"));
        assert!(rx.recv().await.is_none());
        let request = server.await.unwrap();
        let body: Value = serde_json::from_str(request.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(body["stream_options"]["include_usage"], true);
    }
    #[test]
    fn absent_invalid_and_partial_usage_never_become_invented_totals() {
        for value in [
            json!({}),
            json!({"usage":null}),
            json!({"usage":{"prompt_tokens":-1,"completion_tokens":"4","total_tokens":1.5}}),
            json!({"usage":{"total_tokens":9_007_199_254_740_992_u64}}),
        ] {
            assert!(reported_usage(&value).is_none());
        }
        let usage =
            reported_usage(&json!({"usage":{"prompt_tokens":0,"completion_tokens":-1}})).unwrap();
        assert_eq!(usage.input_tokens, Some(0));
        assert!(usage.output_tokens.is_none() && usage.total_tokens.is_none());
    }
    #[tokio::test]
    async fn explicitly_unsupported_usage_option_retries_once_before_streaming() {
        let (base_url, server) = sequence_server(vec![
            "HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n{\"error\":{\"param\":\"stream_options\",\"message\":\"Unsupported parameter: stream_options\"}}".into(),
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"hello\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n".into(),
        ]).await;
        let provider = OpenAiProvider::new(
            &ConnectionPreferences {
                base_url,
                model: "fixture".into(),
            },
            String::new(),
        )
        .unwrap();
        let (tx, mut rx) = mpsc::channel(32);
        assert!(provider
            .stream_with_usage(vec![], tx, CancellationToken::new())
            .await
            .unwrap()
            .is_none());
        assert_eq!(rx.recv().await.as_deref(), Some("hello"));
        let requests = server.await.unwrap();
        let bodies: Vec<Value> = requests
            .split("\nREQUEST\n")
            .map(|request| serde_json::from_str(request.split("\r\n\r\n").nth(1).unwrap()).unwrap())
            .collect();
        assert_eq!(bodies.len(), 2);
        assert!(bodies[0].get("stream_options").is_some());
        assert!(bodies[1].get("stream_options").is_none());
    }
    #[tokio::test]
    async fn generic_validation_and_denial_are_not_retried_or_exposed() {
        for response in [
            "HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n{\"error\":{\"message\":\"fixture-secret: invalid model\"}}",
            "HTTP/1.1 401 Unauthorized\r\nConnection: close\r\n\r\n{\"error\":{\"message\":\"Unsupported stream_options fixture-secret\"}}",
        ] {
            let (base_url, server) = server(response).await;
            let provider = OpenAiProvider::new(
                &ConnectionPreferences {
                    base_url,
                    model: "fixture".into(),
                },
                String::new(),
            )
            .unwrap();
            let (tx, _rx) = mpsc::channel(32);
            let error = provider.stream_with_usage(vec![], tx, CancellationToken::new()).await.unwrap_err();
            assert!(!error.contains("fixture-secret") && !error.contains("Could not reach"));
            server.await.unwrap();
        }
    }
    #[tokio::test]
    async fn streams_from_real_http_and_sends_expected_contract() {
        let (base_url, server) = server("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\ndata: {\"choices\":[{\"delta\":{\"content\":\"hello\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n").await;
        let provider = OpenAiProvider::new(
            &ConnectionPreferences {
                base_url,
                model: "local-test".into(),
            },
            "test-key".into(),
        )
        .unwrap();
        let (tx, mut rx) = mpsc::channel(32);
        provider
            .stream(
                vec![Message {
                    parts: vec![],
                    role: dolores_core::Role::User,
                    content: "hi".into(),
                }],
                tx,
                CancellationToken::new(),
            )
            .await
            .unwrap();
        assert_eq!(rx.recv().await.as_deref(), Some("hello"));
        let request = server.await.unwrap();
        assert!(request.starts_with("POST /v1/chat/completions "));
        assert!(request
            .to_ascii_lowercase()
            .contains("authorization: bearer test-key"));
        let body: Value = serde_json::from_str(request.split("\r\n\r\n").nth(1).unwrap()).unwrap();
        assert_eq!(body["stream"], true);
        assert_eq!(body["messages"][0]["content"], "hi");
    }
    #[tokio::test]
    async fn discovers_sorted_unique_models_with_auth_without_a_model_name() {
        let (base_url, server) = server("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\n\r\n{\"data\":[{\"id\":\"z-model\"},{\"id\":\"a-model\"},{\"id\":\"z-model\"},{\"id\":\"\"},{\"id\":12}]}").await;
        let provider = OpenAiProvider::new(
            &ConnectionPreferences {
                base_url,
                model: "discovery".into(),
            },
            "test-key".into(),
        )
        .unwrap();
        assert_eq!(
            provider.list_models().await.unwrap(),
            vec!["a-model", "z-model"]
        );
        let request = server.await.unwrap();
        assert!(request.starts_with("GET /v1/models "));
        assert!(request
            .to_ascii_lowercase()
            .contains("authorization: bearer test-key"));
    }
    #[tokio::test]
    async fn listing_errors_are_sanitized_and_do_not_follow_redirects() {
        for response in [
            "HTTP/1.1 401 Unauthorized\r\nConnection: close\r\n\r\nfixture-secret-denial",
            "HTTP/1.1 404 Not Found\r\nConnection: close\r\n\r\nfixture-secret-denial",
            "HTTP/1.1 302 Found\r\nLocation: https://example.com/v1/models\r\nConnection: close\r\n\r\n",
            "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\nnot-json",
            "HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n{\"data\":[]}",
        ] {
            let (base_url, server) = server(response).await;
            let provider = OpenAiProvider::new(
                &ConnectionPreferences {
                    base_url,
                    model: "discovery".into(),
                },
                "test-key".into(),
            )
            .unwrap();
            let error = provider.list_models().await.unwrap_err();
            assert!(!error.contains("fixture-secret-denial") && !error.contains("test-key"));
            server.await.unwrap();
        }
    }
    #[tokio::test]
    async fn rejects_truncated_and_business_error_streams() {
        for body in [
            "data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\n",
            "data: {\"choices\":[{\"delta\":{\"content\":\"partial\"}}]}\n\ndata: {\"usage\":{\"prompt_tokens\":12},\"choices\":[]}\n\n",
            "data: {\"error\":{\"message\":\"secret\"}}\n\n",
        ] {
            let response: &'static str = Box::leak(format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n{body}").into_boxed_str());
            let (base_url, task) = server(response).await;
            let provider = OpenAiProvider::new(
                &ConnectionPreferences {
                    base_url,
                    model: "test".into(),
                },
                String::new(),
            )
            .unwrap();
            let (tx, _receiver) = mpsc::channel(32);
            let error = provider
                .stream(vec![], tx, CancellationToken::new())
                .await
                .unwrap_err();
            assert!(!error.contains("secret"));
            task.await.unwrap();
        }
    }
    #[tokio::test]
    async fn cancelled_request_does_not_wait_for_network() {
        let provider = OpenAiProvider::new(
            &ConnectionPreferences {
                base_url: "http://127.0.0.1:9/v1".into(),
                model: "test".into(),
            },
            String::new(),
        )
        .unwrap();
        let cancel = CancellationToken::new();
        cancel.cancel();
        let (tx, _) = mpsc::channel(32);
        let result = tokio::time::timeout(
            Duration::from_millis(100),
            provider.stream(vec![], tx, cancel),
        )
        .await
        .unwrap();
        assert!(result.is_err());
    }
}
