//! Bounded text generation for installation-owned DSH jobs.
use crate::{permissions::PermissionGuard, run_journal::RunLog, Engine, Run};
use dolores_core::{Message, ModelProvider, RequestSettings, Role, RunSnapshot, RunState};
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

impl Drop for Job {
    fn drop(&mut self) {
        self.cancel.cancel();
    }
}

pub(super) fn describe(engine: &Engine, session: &str) -> Result<Value, String> {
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
    Ok(json!({
        "provider":"dolores", "id":model, "name":model, "inputModalities":["text"],
        "context":{"contextWindow":effective.context_window_tokens},
        "defaultMaxTokens":effective.request.max_output_tokens.unwrap_or(TOKENS).min(TOKENS),
    }))
}

pub(super) struct Start {
    pub id: String,
    pub model: String,
    pub max_tokens: Option<u32>,
    pub messages: Vec<TextMessage>,
    pub purpose: Option<Purpose>,
}

pub(super) fn start(
    engine: &Engine,
    guard: PermissionGuard,
    cancel: CancellationToken,
    request: Start,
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
    let (model, settings, provider) = {
        let connection = engine
            .connection
            .lock()
            .map_err(|_| "Model connection unavailable.")?;
        let model = engine.store.preferences()?.model;
        if request.model != model || model.is_empty() {
            return Err("Choose the model currently selected in Dolores.".into());
        }
        let mut settings = engine.effective_settings(Some(&guard.session))?.request;
        settings.max_output_tokens = Some(
            settings
                .max_output_tokens
                .unwrap_or(TOKENS)
                .min(request.max_tokens.unwrap_or(TOKENS))
                .min(TOKENS),
        );
        settings.timeout_seconds = settings.timeout_seconds.min(SECONDS);
        (model, settings, connection.foreground_provider(settings)?)
    };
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
            provider
                .context_window_tokens()
                .unwrap_or(dolores_core::DEFAULT_CONTEXT_WINDOW_TOKENS),
        ),
        settings,
    )?
    .is_some_and(|limit| input_tokens + 3 > limit)
    {
        return Err("DSH model input exceeds the selected model's context allowance.".into());
    }
    guard.recheck()?;
    let scope = engine.conversation_scope(&guard.session)?;
    let (installation, revision) = guard
        .installation
        .clone()
        .ok_or("DSH model installation is unavailable.")?;
    let client_id = engine.next_owned_conversation_id()?;
    let log = RunLog::new(engine.store.clone(), request.id.clone());
    let (unused, events) = mpsc::channel(1);
    let mut active = engine
        .active
        .lock()
        .map_err(|_| "Native run state unavailable.")?;
    let admission = active.reserve_primary(
        Run {
            thread: Some(guard.session.clone()),
            id: client_id,
            cancel: cancel.clone(),
            events,
            approvals: Arc::new(Mutex::new(None)),
        },
        scope,
    )?;
    let saved = engine.store.begin_run(&RunSnapshot {
        parent_run: None,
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
        active.remove(client_id);
        return Err(error);
    }
    drop(active);
    let active = engine.active.clone();
    let (output, text) = mpsc::channel(16);
    let (finish, outcome) = watch::channel(None);
    let control = cancel.clone();
    engine.runtime.spawn(async move {
        let _unused = unused;
        let release = ReleaseSlot(active, client_id);
        let result = async {
            let _permit = tokio::time::timeout(
                Duration::from_secs(settings.timeout_seconds.into()),
                admission.acquire(client_id, &control),
            ).await.map_err(|_| "DSH model job timed out waiting for native admission.")??;
            guard.recheck()?;
            log.record(Some(RunState::Running), "dshModelDispatch", json!({
                "installation":installation,"revision":revision,"inputTokensEstimate":input_tokens + 3,
                "purpose":match request.purpose { Some(Purpose::Compaction) => "compaction", Some(Purpose::SessionTitle) => "session-title", None => "auxiliary" },
            })).await?;
            guard.recheck()?;
            generate(provider.as_ref(), messages, &output, settings, control.clone()).await
        }.await;
        let (state, mut value) = match result {
            Ok(reply) => (RunState::Completed, json!({"usage":reply.usage,"outputLimit":reply.output_limit,"outputBytes":reply.answer.len()})),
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
    output: &mpsc::Sender<String>,
    settings: RequestSettings,
    cancel: CancellationToken,
) -> Result<dolores_core::Reply, String> {
    let child = cancel.child_token();
    let _abort = child.clone().drop_guard();
    tokio::select! { biased;
        _ = cancel.cancelled() => Err("DSH model job was stopped.".into()),
        result = tokio::time::timeout(
            Duration::from_secs(settings.timeout_seconds.into()),
            dolores_core::stream_chat_reply(provider, messages, output.clone(), child),
        ) => result.map_err(|_| "DSH model job exceeded its deadline.".to_owned())?,
    }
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
        json!({"deltas":deltas,"outcome":outcome})
    }
}
