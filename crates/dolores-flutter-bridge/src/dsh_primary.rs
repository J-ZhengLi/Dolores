//! A single lazy provider stream inside an admitted DSH model attempt.
use crate::run_journal::RunLog;
use dolores_core::{AgentTurn, ModelTurnSource, ToolCall, MAX_OUTPUT_BYTES, MAX_TOOL_CALLS};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    future::Future,
    sync::{Arc, Mutex},
};
use tokio::sync::{mpsc, Notify};
use tokio_util::sync::CancellationToken;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Request {
    pub grant: String,
    pub session_id: String,
    pub run: crate::dsh_agent::ScopedRun,
    pub id: String,
    pub operation: Operation,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub(super) enum Operation {
    Pull,
    Text { text: String },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Finish {
    output_limit: bool,
    calls: Vec<ToolCall>,
}

struct State {
    source: mpsc::Receiver<String>,
    outcome: Option<Result<AgentTurn, String>>,
    started: bool,
    terminal: bool,
    provider_text: String,
    text: String,
}

pub(super) struct Stream {
    id: String,
    state: Mutex<State>,
    start: Notify,
    output: mpsc::Sender<String>,
    cancel: CancellationToken,
}

impl Stream {
    pub(super) fn respond(&self, id: &str, operation: Operation) -> Result<Value, String> {
        if id != self.id || self.cancel.is_cancelled() {
            return Err("This DSH stream attempt is no longer active.".into());
        }
        let mut state = self
            .state
            .lock()
            .map_err(|_| "DSH stream is unavailable.")?;
        match operation {
            Operation::Text { text } => {
                if state.text.len() + text.len() > MAX_OUTPUT_BYTES {
                    return Err("DSH stream exceeds the 128 KiB output limit.".into());
                }
                if !text.is_empty() {
                    self.output
                        .try_send(text.clone())
                        .map_err(|_| "The native DSH text queue is unavailable or full.")?;
                    state.text.push_str(&text);
                }
                Ok(Value::Null)
            }
            Operation::Pull => {
                if state.terminal {
                    return Err("The native model source already ended.".into());
                }
                if !state.started {
                    state.started = true;
                    self.start.notify_one();
                }
                if let Ok(text) = state.source.try_recv() {
                    if state.provider_text.len() + text.len() > MAX_OUTPUT_BYTES {
                        return Err("Native model source exceeds the 128 KiB output limit.".into());
                    }
                    state.provider_text.push_str(&text);
                    return Ok(json!({"text":text}));
                }
                let Some(outcome) = &state.outcome else {
                    return Ok(Value::Null);
                };
                let terminal = match outcome {
                    Ok(turn)
                        if turn.content == state.provider_text
                            || turn.output_limit && state.provider_text.trim().is_empty() =>
                    {
                        json!({"outputLimit":turn.output_limit,"calls":turn.calls,"usage":turn.usage})
                    }
                    Ok(_) | Err(_) => json!({"failed":true}),
                };
                state.terminal = true;
                Ok(json!({"finish":terminal}))
            }
        }
    }
}

struct Registration<'a>(&'a Mutex<Option<Arc<Stream>>>);

impl Drop for Registration<'_> {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.0.lock() {
            slot.take();
        }
    }
}

pub(super) async fn run<F>(
    slot: &Mutex<Option<Arc<Stream>>>,
    log: &Arc<RunLog>,
    number: usize,
    source: ModelTurnSource<'_>,
    output: mpsc::Sender<String>,
    cancel: CancellationToken,
    invoke: impl FnOnce(String) -> F,
) -> Result<AgentTurn, String>
where
    F: Future<Output = Result<Value, String>>,
{
    let id = uuid::Uuid::new_v4().to_string();
    let (sender, receiver) = mpsc::channel(16);
    let child = cancel.child_token();
    let _stop = child.clone().drop_guard();
    let stream = Arc::new(Stream {
        id: id.clone(),
        state: Mutex::new(State {
            source: receiver,
            outcome: None,
            started: false,
            terminal: false,
            provider_text: String::new(),
            text: String::new(),
        }),
        start: Notify::new(),
        output,
        cancel: child.clone(),
    });
    {
        let mut current = slot
            .lock()
            .map_err(|_| "DSH stream owner is unavailable.")?;
        if current.is_some() {
            return Err("This native run already owns a stream attempt.".into());
        }
        *current = Some(stream.clone());
    }
    let _registration = Registration(slot);
    let worker = invoke(id);
    let provider = async {
        stream.start.notified().await;
        log.record(None, "dshPrimaryProviderStarted", json!({"number":number}))
            .await?;
        log.check_conversation()?;
        source(sender, child.clone()).await
    };
    tokio::pin!(worker, provider);
    let mut settled = false;
    let worker_result = loop {
        tokio::select! { biased;
            _ = cancel.cancelled() => return Err("Response stopped.".into()),
            result = &mut provider, if !settled => {
                stream.state.lock().map_err(|_| "DSH stream is unavailable.")?.outcome = Some(result);
                settled = true;
            }
            result = &mut worker => break result,
        }
    };
    let (outcome, started, terminal, text, provider_text) = {
        let mut state = stream
            .state
            .lock()
            .map_err(|_| "DSH stream is unavailable.")?;
        (
            state.outcome.take(),
            state.started,
            state.terminal,
            std::mem::take(&mut state.text),
            std::mem::take(&mut state.provider_text),
        )
    };
    let native = outcome.transpose()?;
    if let Some(turn) = &native {
        log.record(
            None,
            "dshPrimaryProviderFinished",
            json!({"number":number,"usage":turn.usage}),
        )
        .await?;
        if turn.content != provider_text && !(turn.output_limit && provider_text.trim().is_empty())
        {
            return Err("Native model stream text did not match the completed response.".into());
        }
    }
    let result = worker_result.map_err(|error| format!("DSH stream middleware failed. {error}"))?;
    if started && !terminal {
        return Err("DSH stream middleware left a provider stream unfinished.".into());
    }
    let finish: Finish = serde_json::from_value(result)
        .map_err(|_| "DSH stream middleware did not settle a valid result.")?;
    let output_limit = finish.output_limit || native.as_ref().is_some_and(|turn| turn.output_limit);
    if finish.calls.len() > MAX_TOOL_CALLS || output_limit && !finish.calls.is_empty() {
        return Err("DSH stream middleware returned invalid tool proposals.".into());
    }
    for call in &finish.calls {
        dolores_core::validate_call(call)?;
        if !serde_json::from_str::<Value>(&call.arguments).is_ok_and(|value| value.is_object()) {
            return Err("DSH stream middleware returned malformed tool arguments.".into());
        }
    }
    Ok(AgentTurn {
        content: text,
        calls: finish.calls,
        output_limit,
        usage: native.and_then(|turn| turn.usage),
    })
}
