use crate::OpenAiProvider;
use dolores_core::{AgentMessage, AgentTurn, RequestSettings, ToolSpec};
use serde_json::{json, Value};
use std::time::Duration;
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

impl OpenAiProvider {
    /// One synthetic round trip, with no project tools, persistence or generation retries.
    pub async fn check_coding_tools(&self, cancel: CancellationToken) -> Result<(), String> {
        let provider = self.clone_for_generation(RequestSettings {
            max_output_tokens: Some(256),
            timeout_seconds: 15,
            ..Default::default()
        });
        let tool = ToolSpec {
            name: "lookup_sample".into(),
            description: "Return the code for a sample color.".into(),
            parameters: json!({"type":"object","properties":{"color":{"type":"string","enum":["blue"]}},
                "required":["color"],"additionalProperties":false}),
        };
        let mut messages = vec![AgentMessage {
            role: "user".into(),
            content: "Call lookup_sample exactly once with color blue. After receiving its result, reply with only the returned code.".into(),
            calls: vec![], call_id: None, parts: vec![],
        }];
        let first = provider
            .check_turn(&messages, &tool, &cancel)
            .await
            .map_err(|e| format!("Tool request failed. {e}"))?;
        let [call] = first.calls.as_slice() else {
            return Err(if first.calls.is_empty() {
                "Streaming worked, but no tool was called. Enable function calling or choose a tool-capable model."
            } else {
                "Streaming worked, but the model requested multiple tools. Choose a model that supports a single function call."
            }.into());
        };
        if call.name != tool.name
            || serde_json::from_str::<Value>(&call.arguments).ok() != Some(json!({"color":"blue"}))
        {
            return Err("Streaming worked, but the tool name or arguments were incorrect. Check function calling and JSON schema support.".into());
        }
        let id = call.id.clone();
        messages.push(AgentMessage {
            role: "assistant".into(),
            content: first.content,
            calls: first.calls,
            call_id: None,
            parts: vec![],
        });
        messages.push(AgentMessage {
            role: "tool".into(),
            content: r#"{"code":"BIRCH-27"}"#.into(),
            calls: vec![],
            call_id: Some(id),
            parts: vec![],
        });
        let answer = provider
            .check_turn(&messages, &tool, &cancel)
            .await
            .map_err(|e| format!("Streaming and the tool call worked. Follow-up failed. {e}"))?;
        if !answer.calls.is_empty() || answer.content.trim() != "BIRCH-27" {
            return Err("Streaming and the tool call worked. The follow-up did not return the sample code. Check tool-result handling or try another model.".into());
        }
        Ok(())
    }

    async fn check_turn(
        &self,
        messages: &[AgentMessage],
        tool: &ToolSpec,
        cancel: &CancellationToken,
    ) -> Result<AgentTurn, String> {
        let (tx, mut rx) = mpsc::channel(1);
        // Omit optional usage reporting so rejection cannot trigger an extra POST.
        let request = self.stream_agent_request(
            messages,
            std::slice::from_ref(tool),
            tx,
            None,
            None,
            None,
            false,
            cancel.clone(),
        );
        let receive = async {
            let (turn, _) = tokio::join!(request, async { while rx.recv().await.is_some() {} });
            turn
        };
        tokio::select! {
            biased;
            _ = cancel.cancelled() => Err("Check stopped.".into()),
            result = tokio::time::timeout(Duration::from_secs(15), receive) => match result {
                Ok(Ok(turn)) if turn.output_limit => Err("The 256-token check ended early. Try a model with shorter responses.".into()),
                Ok(Ok(turn)) => Ok(turn),
                Ok(Err(error)) if error.contains("tool arguments") => Err("Invalid tool arguments. Check the model’s JSON function calling support.".into()),
                Ok(Err(error)) if error.starts_with("Model access denied") || error.starts_with("Model rate limit") ||
                    error.starts_with("Could not reach the model") || error.starts_with("Tool request failed (HTTP") => Err(error),
                Ok(Err(_)) => Err("Could not confirm a complete tool stream. Check streaming and function calling support on the endpoint.".into()),
                Err(_) => Err("No complete response within 15 seconds. Check the server or try a faster model.".into()),
            }
        }
    }
}
