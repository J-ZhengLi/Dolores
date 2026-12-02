//! Exclusive native admission for an installation's idle maintenance callback.
use crate::{dsh_model, permissions::PermissionGuard, run_journal::RunCoordinator, Engine, Run};
use dolores_core::{RunSnapshot, RunState, SessionStore, SharedTaskBudget};
use serde::Deserialize;
use serde_json::json;
use std::sync::{Arc, Mutex};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Request {
    pub grant: String,
    pub session_id: String,
    pub segment: String,
    pub id: String,
    pub operation: Operation,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub(super) enum Operation {
    Begin,
    Status,
    Finish { success: bool, cancelled: bool },
}

pub(super) struct Lease {
    pub id: String,
    pub cancel: CancellationToken,
    pub model_parent: Result<dsh_model::Parent, String>,
    client: u64,
    sequence: Option<u32>,
    session: String,
    store: Arc<dyn SessionStore>,
    active: Arc<Mutex<RunCoordinator>>,
    _events: mpsc::Sender<serde_json::Value>,
}

impl Lease {
    pub fn begin(
        engine: &Engine,
        guard: Arc<PermissionGuard>,
        id: String,
        cancel: CancellationToken,
    ) -> Result<Self, String> {
        let (installation, revision) = guard
            .installation
            .as_ref()
            .ok_or("The DSH maintenance installation is unavailable.")?;
        let session = guard.session.as_str();
        let effective = engine.effective_settings(Some(session));
        let generation = effective
            .as_ref()
            .map_err(Clone::clone)
            .and_then(|effective| dsh_model::Generation::pin(engine, effective));
        let model = generation
            .as_ref()
            .map(|route| route.model.clone())
            .unwrap_or_default();
        let settings = generation
            .as_ref()
            .map(|route| route.settings)
            .unwrap_or_default();
        let budget = effective
            .as_ref()
            .map(|settings| settings.task)
            .unwrap_or_default();
        let client = engine.next_owned_conversation_id()?;
        let scope = engine.conversation_scope(session)?;
        let (sender, events) = mpsc::channel(1);
        engine
            .active
            .lock()
            .map_err(|_| "Native run state unavailable.")?
            .reserve_idle_primary(
                Run {
                    id: client,
                    thread: Some(session.into()),
                    cancel: cancel.clone(),
                    events,
                    approvals: Arc::new(Mutex::new(None)),
                },
                scope,
            )?;
        let mut lease = Self {
            model_parent: generation.map(|route| {
                dsh_model::Parent::maintenance(
                    id.clone(),
                    guard.clone(),
                    cancel.clone(),
                    route,
                    Arc::new(SharedTaskBudget::new(budget)),
                )
            }),
            id,
            cancel,
            client,
            sequence: None,
            session: session.into(),
            store: engine.store.clone(),
            active: engine.active.clone(),
            _events: sender,
        };
        lease.store.begin_run(&RunSnapshot {
            id: lease.id.clone(),
            thread: lease.session.clone(),
            parent_run: None,
            segments: 1,
            model,
            settings,
            input: format!("DSH maintenance from {installation} revision {revision}"),
            state: RunState::Prepared,
            sequence: 0,
            created_at: crate::permissions::now() as i64,
            build: env!("DOLORES_BUILD_REVISION").into(),
            tools: vec![],
            extensions: vec![],
            effective_settings: None,
        })?;
        lease.sequence = Some(0);
        lease.sequence = Some(lease.store.append_run_event(
            &lease.id,
            0,
            Some(RunState::Running),
            "dshMaintenanceStarted",
            &json!({"installation":installation,"revision":revision}),
        )?);
        Ok(lease)
    }

    pub fn finish(&mut self, success: bool) -> Result<bool, String> {
        let active = self.active.clone();
        let _guard = active.lock().map_err(|_| "Native run state unavailable.")?;
        let cancelled = self.cancel.is_cancelled();
        let state = if cancelled {
            RunState::Cancelled
        } else if success {
            RunState::Completed
        } else {
            RunState::Failed
        };
        self.settle(state)?;
        Ok(cancelled)
    }

    fn settle(&mut self, state: RunState) -> Result<(), String> {
        if let Some(sequence) = self.sequence {
            let data = json!({"state":state});
            self.store.append_run_event(
                &self.id,
                sequence,
                Some(state),
                "dshMaintenanceFinished",
                &data,
            )?;
            self.sequence = None;
        }
        Ok(())
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.cancel.cancel();
        let _ = self.settle(RunState::Cancelled);
        if let Ok(mut active) = self.active.lock() {
            active.remove(self.client);
        }
    }
}
