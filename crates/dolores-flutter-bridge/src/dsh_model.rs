//! Bounded text generation for installation-owned DSH jobs.
use crate::{permissions::PermissionGuard, run_journal::RunLog, Engine, Run};
use dolores_core::{
    AgentMessage, AgentTurn, Message, ModelProvider, RequestSettings, Role, RunSnapshot, RunState,
    SharedTaskBudget, ToolSpec,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;

const TOKENS: u32 = 2048;
const SECONDS: u32 = 60;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Request {
    pub grant: String,
    pub session_id: String,
    pub run: Option<crate::dsh_agent::ScopedRun>,
    pub maintenance: Option<String>,
    pub request: Operation,
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    deny_unknown_fields,
    rename_all_fields = "camelCase"
)]
pub(super) enum Operation {
    Describe,
    Start {
        id: String,
        model: String,
        max_tokens: Option<u32>,
        messages: Vec<TextMessage>,
        #[serde(default)]
        tools: Vec<ToolSpec>,
        purpose: Option<Purpose>,
    },
    Poll {
        id: String,
    },
    Stop {
        id: String,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Purpose {
    Compaction,
    SessionTitle,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct TextMessage {
    role: Role,
    content: String,
}

pub(super) struct Job {
    id: String,
    cancel: CancellationToken,
    text: mpsc::Receiver<String>,
    outcome: watch::Receiver<Option<Value>>,
}

#[derive(Clone)]
pub(super) struct Generation {
    pub model: String,
    pub settings: RequestSettings,
    window: u32,
    provider: Arc<dyn ModelProvider>,
}

impl Generation {
    pub fn pin(
        engine: &Engine,
        effective: &dolores_core::EffectiveSettings,
    ) -> Result<Self, String> {
        let settings = bounded_settings(effective.request, None);
        let model = engine.store.preferences()?.model;
        let connection = engine
            .connection
            .lock()
            .map_err(|_| "Model connection unavailable.")?;
        if model.is_empty() || connection.provider.is_none() {
            return Err(
                "Reconnect the selected Dolores model before requesting DSH generation.".into(),
            );
        }
        let provider = connection.foreground_provider(settings)?;
        Ok(Self {
            model,
            settings,
            window: effective.context_window_tokens,
            provider,
        })
    }
}

#[derive(Clone)]
pub(super) struct Parent {
    pub id: String,
    pub guard: Arc<PermissionGuard>,
    pub cancel: CancellationToken,
    generation: Generation,
    budget: Option<Arc<SharedTaskBudget>>,
    conversation: Option<Arc<RunLog>>,
}

impl Parent {
    pub fn maintenance(
        id: String,
        guard: Arc<PermissionGuard>,
        cancel: CancellationToken,
        generation: Generation,
        budget: Arc<SharedTaskBudget>,
    ) -> Self {
        Self {
            id,
            guard,
            cancel,
            generation,
            budget: Some(budget),
            conversation: None,
        }
    }

    pub fn turn(log: Arc<RunLog>) -> Result<Self, String> {
        let binding = log
            .dsh_prompt
            .get()
            .ok_or("The DSH parent route is unavailable.")?;
        Ok(Self {
            id: log.id.clone(),
            guard: binding.guard.clone(),
            cancel: binding.children.clone(),
            generation: Generation {
                model: binding.model.clone(),
                settings: binding.settings,
                window: binding
                    .context_window
                    .unwrap_or(dolores_core::DEFAULT_CONTEXT_WINDOW_TOKENS),
                provider: binding.provider.clone(),
            },
            budget: binding.budget.get().cloned(),
            conversation: Some(log),
        })
    }

    fn check(&self) -> Result<(), String> {
        if self.cancel.is_cancelled() {
            return Err("The DSH model parent has ended.".into());
        }
        if let Some(log) = &self.conversation {
            log.check_conversation()?;
        }
        self.guard.recheck()
    }
}

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

pub(super) fn describe(
    engine: &Engine,
    session: &str,
    parent: Option<&Parent>,
) -> Result<Value, String> {
    if let Some(parent) = parent {
        parent.check()?;
        return Ok(model_info(
            &parent.generation.model,
            parent.generation.window,
            parent.generation.settings,
        ));
    }
    let model = engine.store.preferences()?.model;
    let effective = engine.effective_settings(Some(session))?;
    let connection = engine
        .connection
        .lock()
        .map_err(|_| "Model connection unavailable.")?;
    if connection.provider.is_none() {
        return Err(
            "Reconnect the selected Dolores model before requesting DSH generation.".into(),
        );
    }
    Ok(model_info(
        &model,
        effective.context_window_tokens,
        effective.request,
    ))
}

fn model_info(model: &str, window: u32, settings: RequestSettings) -> Value {
    json!({
        "provider":"dolores", "id":model, "name":model, "inputModalities":["text"],
        "context":{"contextWindow":window},
        "defaultMaxTokens":settings.max_output_tokens.unwrap_or(TOKENS).min(TOKENS),
    })
}

fn bounded_settings(mut settings: RequestSettings, max_tokens: Option<u32>) -> RequestSettings {
    settings.max_output_tokens = Some(
        settings
            .max_output_tokens
            .unwrap_or(TOKENS)
            .min(max_tokens.unwrap_or(TOKENS))
            .min(TOKENS),
    );
    settings.timeout_seconds = settings.timeout_seconds.min(SECONDS);
    settings
}

pub(super) struct Start {
    pub id: String,
    pub model: String,
    pub max_tokens: Option<u32>,
    pub messages: Vec<TextMessage>,
    pub tools: Vec<ToolSpec>,
    pub purpose: Option<Purpose>,
}

pub(super) fn start(
    engine: &Engine,
    guard: Arc<PermissionGuard>,
    cancel: CancellationToken,
    request: Start,
    parent: Option<Parent>,
) -> Result<Job, String> {
    if uuid::Uuid::parse_str(&request.id).is_err() || request.id.len() != 36 {
        return Err("Invalid DSH model job identity.".into());
    }
    if request.messages.is_empty()
        || request.messages.len() > 32
        || request
            .messages
            .last()
            .is_none_or(|message| message.role != Role::User)
        || request
            .messages
            .iter()
            .map(|message| message.content.len())
            .sum::<usize>()
            > dolores_core::MAX_INPUT_BYTES
        || request
            .messages
            .iter()
            .any(|message| message.content.trim().is_empty())
    {
        return Err(
            "DSH model jobs require up to 32 text messages within 16 KiB, ending with user input."
                .into(),
        );
    }
    if request.max_tokens == Some(0) {
        return Err("DSH model output limit must be positive.".into());
    }
    let (model, settings, provider) = if let Some(parent) = &parent {
        let route = &parent.generation;
        if request.model != route.model {
            return Err("Choose the model pinned by the native parent run.".into());
        }
        let settings = bounded_settings(route.settings, request.max_tokens);
        let provider = route
            .provider
            .with_generation_settings(settings)
            .or_else(|error| {
                if route.provider.request_settings() == Some(settings) {
                    Ok(route.provider.clone())
                } else {
                    Err(error)
                }
            })?;
        (route.model.clone(), settings, provider)
    } else {
        let connection = engine
            .connection
            .lock()
            .map_err(|_| "Model connection unavailable.")?;
        let model = engine.store.preferences()?.model;
        if request.model != model || model.is_empty() {
            return Err("Choose the model currently selected in Dolores.".into());
        }
        let settings = bounded_settings(
            engine.effective_settings(Some(&guard.session))?.request,
            request.max_tokens,
        );
        (model, settings, connection.foreground_provider(settings)?)
    };
    let tools = request.tools;
    let messages: Vec<_> = request
        .messages
        .into_iter()
        .map(|message| Message {
            role: message.role,
            content: message.content,
            parts: vec![],
        })
        .collect();
    let input_tokens: u64 = messages
        .iter()
        .map(|message| dolores_core::estimate_text_tokens(&message.content) + 4)
        .sum();
    if dolores_core::input_token_allowance(
        Some(
            parent
                .as_ref()
                .map(|parent| parent.generation.window)
                .or_else(|| provider.context_window_tokens())
                .unwrap_or(dolores_core::DEFAULT_CONTEXT_WINDOW_TOKENS),
        ),
        settings,
    )?
    .is_some_and(|limit| input_tokens + 3 > limit)
    {
        return Err("DSH model input exceeds the selected model's context allowance.".into());
    }
    guard.recheck()?;
    if cancel.is_cancelled() {
        return Err("DSH model job was stopped.".into());
    }
    if let Some(parent) = &parent {
        parent.check()?;
        let budget = parent
            .budget
            .as_ref()
            .ok_or("The native parent has no bound model budget.")?;
        if !budget.reserve_model(true) {
            return Err(budget
                .error()
                .unwrap_or_else(|| "The parent model budget has no auxiliary allowance.".into()));
        }
    }
    let (installation, revision) = guard
        .installation
        .clone()
        .ok_or("DSH model installation is unavailable.")?;
    let scope = parent
        .is_none()
        .then(|| engine.conversation_scope(&guard.session))
        .transpose()?;
    let client_id = engine.next_owned_conversation_id()?;
    let log = RunLog::new(engine.store.clone(), request.id.clone());
    let (unused, events) = mpsc::channel(1);
    let mut active = engine
        .active
        .lock()
        .map_err(|_| "Native run state unavailable.")?;
    let admission = if let Some(scope) = scope {
        Some(active.reserve_primary(
            Run {
                thread: Some(guard.session.clone()),
                id: client_id,
                cancel: cancel.clone(),
                events,
                approvals: Arc::new(Mutex::new(None)),
            },
            scope,
        )?)
    } else {
        None
    };
    let saved = engine.store.begin_run(&RunSnapshot {
        parent_run: parent.as_ref().map(|parent| parent.id.clone()),
        segments: 1,
        id: log.id.clone(),
        thread: guard.session.clone(),
        model,
        settings,
        input: format!("DSH model job from {installation} revision {revision}"),
        state: RunState::Prepared,
        sequence: 0,
        created_at: crate::permissions::now() as i64,
        build: env!("DOLORES_BUILD_REVISION").into(),
        tools: vec![],
        extensions: vec![],
        effective_settings: None,
    });
    if let Err(error) = saved {
        if admission.is_some() {
            active.remove(client_id);
        }
        return Err(error);
    }
    drop(active);
    let active = engine.active.clone();
    let (output, text) = mpsc::channel(16);
    let (finish, outcome) = watch::channel(None);
    let control = cancel.clone();
    engine.runtime.spawn(async move {
        let _unused = unused;
        let release = admission.as_ref().map(|_| ReleaseSlot(active, client_id));
        let result = async {
            let _permit = if let Some(admission) = &admission {
                Some(tokio::time::timeout(
                    Duration::from_secs(settings.timeout_seconds.into()),
                    admission.acquire(client_id, &control),
                ).await.map_err(|_| "DSH model job timed out waiting for native admission.")??)
            } else {
                None
            };
            if control.is_cancelled() {
                return Err("DSH model job was stopped.".into());
            }
            if let Some(parent) = &parent {
                parent.check()?;
            }
            guard.recheck()?;
            log.record(Some(RunState::Running), "dshModelDispatch", json!({
                "installation":installation,"revision":revision,"inputTokensEstimate":input_tokens + 3,
                "parentRun":parent.as_ref().map(|parent| &parent.id),
                "purpose":match request.purpose { Some(Purpose::Compaction) => "compaction", Some(Purpose::SessionTitle) => "session-title", None => "auxiliary" },
            })).await?;
            guard.recheck()?;
            generate(provider.as_ref(), messages, tools, output, settings, control.clone()).await
        }.await;
        let (state, mut value) = match result {
            Ok(reply) => (RunState::Completed, json!({"usage":reply.usage,"outputLimit":reply.output_limit,"outputBytes":reply.content.len(),"calls":reply.calls})),
            Err(error) if control.is_cancelled() => (RunState::Cancelled, json!({"cancelled":true,"error":error})),
            Err(error) => (RunState::Failed, json!({"error":error})),
        };
        if log.record(Some(state), "dshModelOutcome", value.clone()).await.is_err() {
            value = json!({"error":"Model job evidence could not be saved. Inspect the run before retrying."});
        }
        drop(release);
        let _ = finish.send(Some(value));
    });
    Ok(Job {
        id: request.id,
        cancel,
        text,
        outcome,
    })
}

struct ReleaseSlot(Arc<Mutex<crate::run_journal::RunCoordinator>>, u64);
impl Drop for ReleaseSlot {
    fn drop(&mut self) {
        self.0
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .remove(self.1);
    }
}

async fn generate(
    provider: &dyn ModelProvider,
    messages: Vec<Message>,
    tools: Vec<ToolSpec>,
    output: mpsc::Sender<String>,
    settings: RequestSettings,
    cancel: CancellationToken,
) -> Result<AgentTurn, String> {
    let child = cancel.child_token();
    let _abort = child.clone().drop_guard();
    let messages = messages
        .into_iter()
        .map(|message| AgentMessage {
            parts: message.parts,
            role: match message.role {
                Role::User => "user",
                Role::Assistant => "assistant",
                Role::System => "system",
            }
            .into(),
            content: message.content,
            calls: vec![],
            call_id: None,
        })
        .collect::<Vec<_>>();
    tokio::select! { biased;
        _ = cancel.cancelled() => Err("DSH model job was stopped.".into()),
        result = tokio::time::timeout(
            Duration::from_secs(settings.timeout_seconds.into()),
            generate_turn(provider, messages, tools.clone(), output.clone(), child),
        ) => {
            let turn = result.map_err(|_| "DSH model job exceeded its deadline.".to_owned())??;
            validate_turn(&turn, &tools)?;
            Ok(turn)
        },
    }
}

async fn generate_turn(
    provider: &dyn ModelProvider,
    messages: Vec<AgentMessage>,
    tools: Vec<ToolSpec>,
    output: mpsc::Sender<String>,
    cancel: CancellationToken,
) -> Result<AgentTurn, String> {
    if !tools.is_empty() {
        return provider
            .stream_tool_turn(&messages, &tools, output.clone(), cancel)
            .await;
    }
    let messages = messages
        .into_iter()
        .map(|message| Message {
            parts: message.parts,
            role: match message.role.as_str() {
                "user" => Role::User,
                "assistant" => Role::Assistant,
                _ => Role::System,
            },
            content: message.content,
        })
        .collect();
    let reply = dolores_core::stream_chat_reply(provider, messages, output, cancel).await?;
    Ok(AgentTurn {
        output_limit: reply.output_limit,
        content: reply.answer,
        calls: vec![],
        usage: reply.usage,
    })
}

fn validate_turn(turn: &AgentTurn, tools: &[ToolSpec]) -> Result<(), String> {
    if turn.calls.len() > dolores_core::MAX_TOOL_CALLS {
        return Err("Native DSH returned too many tool calls. No proposal was dispatched.".into());
    }
    let mut ids = std::collections::HashSet::new();
    let names: std::collections::HashSet<_> = tools.iter().map(|tool| tool.name.as_str()).collect();
    for call in &turn.calls {
        dolores_core::validate_call(call)?;
        if !ids.insert(&call.id) {
            return Err("Native DSH reused a tool call ID. No proposal was dispatched.".into());
        }
        if !names.contains(call.name.as_str()) {
            return Err(
                "Native DSH requested an unavailable tool. No proposal was dispatched.".into(),
            );
        }
        serde_json::from_str::<Value>(&call.arguments).map_err(|_| {
            "Native DSH returned malformed tool arguments. No proposal was dispatched."
        })?;
    }
    Ok(())
}

impl Job {
    pub fn owns(&self, id: &str) -> bool {
        self.id == id
    }

    pub fn poll(&mut self) -> Value {
        let mut deltas = Vec::new();
        for _ in 0..16 {
            match self.text.try_recv() {
                Ok(delta) => deltas.push(delta),
                Err(_) => break,
            }
        }
        let outcome = self
            .outcome
            .borrow()
            .clone()
            .or_else(|| {
                self.outcome.has_changed().is_err().then(|| json!({"error":"DSH model job ended without a settled receipt. Inspect the saved run before retrying."}))
            })
            .filter(|_| self.text.is_empty());
        let calls = outcome
            .as_ref()
            .and_then(|value| value.get("calls"))
            .cloned();
        json!({"deltas":deltas,"calls":calls.unwrap_or_else(|| json!([])),"outcome":outcome})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dolores_core::ToolCall;

    fn tool_call(id: &str, name: &str, arguments: &str) -> ToolCall {
        ToolCall {
            id: id.into(),
            name: name.into(),
            arguments: arguments.into(),
        }
    }

    fn turn(call: ToolCall) -> AgentTurn {
        AgentTurn {
            output_limit: false,
            content: String::new(),
            calls: vec![call],
            usage: None,
        }
    }

    fn tools() -> Vec<ToolSpec> {
        vec![ToolSpec {
            name: "lookup".into(),
            description: "lookup".into(),
            parameters: serde_json::json!({"type":"object"}),
        }]
    }

    #[test]
    fn native_tool_proposals_require_registered_names_and_lossless_arguments() {
        assert!(validate_turn(&turn(tool_call("call-1", "lookup", "{}")), &tools()).is_ok());
        assert!(
            validate_turn(&turn(tool_call("call-1", "other", "{}")), &tools())
                .unwrap_err()
                .contains("unavailable")
        );
        assert!(
            validate_turn(&turn(tool_call("call-1", "lookup", "{")), &tools())
                .unwrap_err()
                .contains("malformed")
        );
    }

    #[test]
    fn native_tool_proposals_reject_duplicate_ids_and_excess_calls() {
        let mut duplicate = turn(tool_call("call-1", "lookup", "{}"));
        duplicate.calls.push(tool_call("call-1", "lookup", "{}"));
        assert!(validate_turn(&duplicate, &tools())
            .unwrap_err()
            .contains("reused"));
        let too_many = AgentTurn {
            output_limit: false,
            content: String::new(),
            calls: (0..=dolores_core::MAX_TOOL_CALLS)
                .map(|index| tool_call(&format!("call-{index}"), "lookup", "{}"))
                .collect(),
            usage: None,
        };
        assert!(validate_turn(&too_many, &tools())
            .unwrap_err()
            .contains("too many"));
    }
}
