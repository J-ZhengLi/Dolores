//! A sidecar can ask for work only on a session granted by the native owner.
use crate::{conversation, dsh_transport, run_journal::RunCoordinator, Engine};
use dolores_core::{
    conversation::{
        identifier, plugin_turn_text, PluginEventRef, PluginHistoryTurn, PluginJournal,
        PluginTurnInput, Receipt, SourceIdentity,
    },
    plugin_bundles::Ecosystem,
    plugin_state,
    skill_packages::GLOBAL_ROOT,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const HISTORY_BYTES: usize = 512 * 1024;

pub(super) struct Port<'a> {
    engine: &'a Engine,
    installation: String,
    revision: u32,
    session: String,
    alias: String,
    grant: String,
    dependencies: Vec<(String, u32)>,
    owned_run: std::sync::Mutex<Option<(u64, String)>>,
    segment: std::sync::Mutex<Option<String>>,
    lifetime: tokio_util::sync::CancellationToken,
    prompt_client: Option<dsh_transport::Client>,
    model_job: std::sync::Mutex<Option<crate::dsh_model::Job>>,
    maintenance: std::sync::Mutex<Option<crate::dsh_maintenance::Lease>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Open {
    grant: String,
    session_id: String,
    #[serde(default)]
    restore: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Storage {
    grant: String,
    session_id: String,
    run: Option<ScopedRun>,
    unit: plugin_state::Unit,
    operation: plugin_state::Operation,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ScopedRun {
    id: String,
    message: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ReadJournals {
    grant: String,
    session_id: String,
    run: Option<ScopedRun>,
    before: Option<PluginEventRef>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Turn {
    grant: String,
    session_id: String,
    message: String,
    text: String,
    segment: String,
    event: u32,
    #[serde(default)]
    inputs: Vec<ClaimedInput>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClaimedInput {
    message: String,
    text: String,
    event: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Steer {
    grant: String,
    session_id: String,
    into: String,
    message: String,
    text: String,
    segment: String,
    event: u32,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Flush {
    grant: String,
    session_id: String,
    segment: String,
    base: u32,
    events: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Close {
    grant: String,
    session_id: String,
    segment: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct ReadEvents {
    grant: String,
    session_id: String,
    segment: String,
    before: Option<PluginEventRef>,
    #[serde(default)]
    records_only: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Status {
    grant: String,
    session_id: String,
    message: String,
    segment: String,
    #[serde(default)]
    steering: bool,
}

impl<'a> Port<'a> {
    pub fn new(
        engine: &'a Engine,
        installation: String,
        revision: u32,
        session: String,
        alias: String,
    ) -> Result<Self, String> {
        identifier(&alias)?;
        let value = Self {
            engine,
            installation,
            revision,
            session,
            alias,
            grant: uuid::Uuid::new_v4().to_string(),
            dependencies: vec![],
            owned_run: Default::default(),
            segment: Default::default(),
            lifetime: tokio_util::sync::CancellationToken::new(),
            prompt_client: None,
            model_job: Default::default(),
            maintenance: Default::default(),
        };
        value.current()?;
        Ok(value)
    }

    pub fn mount_authority(&self) -> Value {
        json!({"grant": self.grant, "sessionId": self.alias})
    }

    pub(super) fn owns_callback(&self, payload: &Value) -> bool {
        payload["grant"].as_str() == Some(self.grant.as_str())
    }

    pub(super) fn bind_lifetime(&mut self, lifetime: tokio_util::sync::CancellationToken) {
        self.lifetime = lifetime;
    }
    pub(super) fn bind_prompt_client(&mut self, client: dsh_transport::Client) {
        self.prompt_client = Some(client);
    }
    pub(super) fn bind_dependencies(
        &mut self,
        dependencies: Vec<(String, u32)>,
    ) -> Result<(), String> {
        crate::permissions::check_dependencies(
            self.engine.store.as_ref(),
            &self.session,
            &dependencies,
        )?;
        self.dependencies = dependencies;
        Ok(())
    }

    fn authorize(&self, grant: &str, alias: &str) -> Result<(), String> {
        if grant != self.grant || alias != self.alias {
            return Err("The native owner did not grant this DSH session.".into());
        }
        Ok(())
    }

    pub(super) fn current(&self) -> Result<(), String> {
        if self.lifetime.is_cancelled()
            || self.engine.conversation_epoch == 0
            || self
                .engine
                .native_leaving
                .load(std::sync::atomic::Ordering::SeqCst)
            || (self.engine.native_startup.is_some() && !self.engine.native_ready()?)
        {
            return Err("The native conversation owner is unavailable.".into());
        }
        let installation = self
            .engine
            .store
            .plugin_installation(&self.installation)?
            .ok_or("The DSH installation was removed.")?;
        if installation.revision != self.revision
            || !installation.enabled
            || installation.ecosystem != Ecosystem::Dsh
            || installation.active().is_none()
        {
            return Err("The DSH installation changed or was disabled.".into());
        }
        let workspace = self.engine.store.workspace(&self.session)?;
        if installation.root != GLOBAL_ROOT
            && workspace.root.as_deref() != Some(installation.root.as_str())
        {
            return Err("The DSH installation is outside this native workspace.".into());
        }
        crate::permissions::check_dependencies(
            self.engine.store.as_ref(),
            &self.session,
            &self.dependencies,
        )?;
        Ok(())
    }

    fn source_key(&self) -> String {
        format!("plugin:{}:{}", self.installation, self.session)
    }

    fn with_journal<T>(
        &self,
        segment: &str,
        operation: impl FnOnce(&PluginJournal<'_>) -> Result<T, String>,
    ) -> Result<T, String> {
        let current = self
            .segment
            .lock()
            .map_err(|_| "DSH event owner unavailable.")?;
        if current.as_deref() != Some(segment) {
            return Err("This DSH event segment is no longer owned.".into());
        }
        operation(&PluginJournal {
            segment,
            session: &self.session,
            installation: &self.installation,
            revision: self.revision,
            epoch: self.engine.conversation_epoch,
        })
    }

    fn receipt(&self, message: &str) -> Result<Option<Receipt>, String> {
        identifier(message)?;
        let receipt = self
            .engine
            .store
            .conversation_receipt(&self.source_key(), message)?;
        if let Some(actual) = &receipt {
            let expected = SourceIdentity::Plugin {
                installation: self.installation.clone(),
                revision: self.revision,
            };
            if actual.lease.execution.session != self.session
                || actual.lease.execution.source != expected
            {
                return Err("The native input belongs to another installation revision.".into());
            }
        }
        Ok(receipt)
    }

    fn history(&self) -> Result<Vec<Value>, String> {
        let records = self
            .engine
            .store
            .recent_plugin_conversation_inputs(&self.source_key(), self.revision)?;
        let mut history = Vec::new();
        let mut bytes = 0;
        for PluginHistoryTurn {
            receipt,
            text,
            created_at,
            messages,
            context_times,
            requests,
        } in records
        {
            let mut item = json!({
                "message": receipt.lease.input_key, "run": receipt.lease.execution.run,
                "text": text, "state": receipt.state, "reply": self.reply(&receipt)?, "createdAt": created_at,
            });
            if !messages.is_empty() {
                item["messages"] = json!(messages);
            }
            if !context_times.is_empty() {
                item["messageTimes"] = json!(context_times);
            }
            if !requests.is_empty() {
                item["requests"] = json!(requests);
            }
            bytes += item.to_string().len() + 1;
            if bytes > HISTORY_BYTES {
                if history.is_empty() {
                    return Err("The most recent DSH turn exceeds the resume payload. The full turn remains in Dolores history.".into());
                }
                break;
            }
            history.push(item);
        }
        history.reverse();
        self.current()?;
        Ok(history)
    }

    fn start(&self, request: Turn) -> Result<Value, String> {
        let Turn {
            message,
            text,
            segment,
            event,
            inputs,
            ..
        } = request;
        let proof = PluginEventRef {
            segment,
            sequence: event,
        };
        if inputs.len() > dolores_core::conversation::PLUGIN_TURN_INPUTS {
            return Err("A DSH turn can claim at most 16 inbox messages.".into());
        }
        let inputs: Vec<_> = inputs
            .into_iter()
            .map(|input| PluginTurnInput {
                message: input.message,
                text: input.text,
                event: PluginEventRef {
                    segment: proof.segment.clone(),
                    sequence: input.event,
                },
            })
            .collect();
        let text = if inputs.is_empty() {
            text
        } else {
            if inputs.len() < 2
                || !inputs.iter().any(|input| {
                    input.message == message && input.text == text && input.event == proof
                })
            {
                return Err("Grouped DSH input does not match the primary inbox receipt.".into());
            }
            plugin_turn_text(&inputs)?
        };
        if text.len() > dolores_core::MAX_INPUT_BYTES || text.trim().is_empty() {
            return Err("Choose nonempty native input within 16 KiB.".into());
        }
        let mut active = self
            .engine
            .active
            .lock()
            .map_err(|_| "Native conversation state unavailable.")?;
        self.current()?;
        if let Some(previous) = self.receipt(&message)? {
            if previous.lease.payload_digest
                != format!("sha256:{:x}", Sha256::digest(text.as_bytes()))
                || previous.lease.plugin_inputs != inputs
            {
                return Err("This DSH message ID already owns different input.".into());
            }
            return Ok(json!({"run": previous.lease.execution.run}));
        }
        let mut owned_run = self
            .owned_run
            .lock()
            .map_err(|_| "DSH run owner unavailable.")?;
        let id = self.engine.next_owned_conversation_id()?;
        self.engine.start_conversation(
            &mut active,
            conversation::Start {
                id,
                session: Some(self.session.clone()),
                input: text,
                workspace: None,
                desktop_handoff: false,
                desktop_capture: None,
                desktop_grant: None,
                desktop_reconciled: false,
                observation_model: None,
                resume_run: None,
                continuation: None,
            },
            None,
            None,
            false,
            Some(conversation::Submission::Plugin {
                installation: self.installation.clone(),
                revision: self.revision,
                session: self.session.clone(),
                message,
                event: proof,
                inputs,
                dependencies: self.dependencies.clone(),
                lifetime: self.lifetime.clone(),
                prompt: self
                    .prompt_client
                    .as_ref()
                    .map(|client| crate::dsh_prompt::Route {
                        client: client.clone(),
                        grant: self.grant.clone(),
                        alias: self.alias.clone(),
                    }),
            }),
        )?;
        let run = active
            .input_run(id)
            .ok_or("The native start receipt is unavailable.")?;
        *owned_run = Some((id, run.to_owned()));
        Ok(json!({"run":run}))
    }

    fn active_id(&self, active: &RunCoordinator, receipt: &Receipt) -> Option<u64> {
        let id = active.client_id(&self.session)?;
        (active.input_run(id) == Some(receipt.lease.execution.run.as_str())).then_some(id)
    }

    fn steer(&self, args: &Steer) -> Result<Value, String> {
        let active = self
            .engine
            .active
            .lock()
            .map_err(|_| "Native conversation state unavailable.")?;
        self.current()?;
        let target = self
            .receipt(&args.into)?
            .ok_or("No accepted DSH input for the steering target.")?;
        let run = target.lease.execution.run.as_str();
        let owner = self
            .owned_run
            .lock()
            .map_err(|_| "DSH run owner unavailable.")?;
        if owner
            .as_ref()
            .is_none_or(|(id, owned)| owned != run || active.input_run(*id) != Some(run))
            || active.steering_run(&self.session) != Some(run)
        {
            return Err("The DSH steering target is no longer active.".into());
        }
        let input = self.engine.store.queue_plugin_steering(
            &target.lease,
            &args.message,
            &args.text,
            &PluginEventRef {
                segment: args.segment.clone(),
                sequence: args.event,
            },
        )?;
        Ok(json!({"message":args.message,"state":input.state}))
    }

    fn stop(&self, active: &RunCoordinator, id: u64, run: &str) -> Result<(), String> {
        active
            .get(id)
            .ok_or("The native turn ended.")?
            .cancel
            .cancel();
        self.engine
            .store
            .stop_conversation(run, self.engine.conversation_epoch)
    }

    fn status(&self, message: &str, cancel: bool, include_steering: bool) -> Result<Value, String> {
        let mut active = self
            .engine
            .active
            .lock()
            .map_err(|_| "Native conversation state unavailable.")?;
        let receipt = self
            .receipt(message)?
            .ok_or("No accepted DSH input for this message.")?;
        let authority = self.current();
        if let Some(id) = self.active_id(&active, &receipt) {
            if cancel || authority.is_err() {
                self.stop(&active, id, &receipt.lease.execution.run)?;
            }
            // Drain the run's transient queue so a completed owned run releases
            // its slot. The sidecar receives only its saved receipt and reply.
            active.poll(id);
        }
        let receipt = self
            .receipt(message)?
            .ok_or("The native input receipt disappeared.")?;
        if receipt.reply_message.is_some() {
            self.current()?;
        }
        let still_active = self.active_id(&active, &receipt).is_some();
        let reply = self.reply(&receipt)?;
        let failure = receipt
            .outcome
            .as_ref()
            .filter(|_| receipt.state == dolores_core::conversation::InputState::Failed)
            .and_then(|outcome| outcome["error"].as_str());
        let steering = if include_steering {
            self.engine
                .store
                .task_inputs(&self.session)?
                .entries
                .into_iter()
                .filter(|input| input.run.as_deref() == Some(receipt.lease.execution.run.as_str()))
                .filter_map(|input| input.origin.map(|origin| (origin, input.state)))
                .filter(|(origin, _)| origin.source == receipt.lease.execution.source)
                .map(|(origin, state)| json!({"message":origin.message,"state":state}))
                .collect::<Vec<_>>()
        } else {
            vec![]
        };
        Ok(json!({
            "run": receipt.lease.execution.run, "active": still_active,
            "state": receipt.state, "reply": reply, "steering": steering, "error": failure,
        }))
    }

    fn reply(&self, receipt: &Receipt) -> Result<Option<Value>, String> {
        receipt
            .reply_message
            .map(|message| {
                self.engine
                    .store
                    .messages_page(&self.session, Some(message + 1), false, 1)?
                    .items
                    .into_iter()
                    .find(|item| item.id == message)
                    .and_then(|item| {
                        item.metadata.map(|meta| {
                            json!({
                                "text": item.content, "model": meta.model,
                            })
                        })
                    })
                    .ok_or_else(|| {
                        "The native reply reference or model metadata is unavailable.".to_owned()
                    })
            })
            .transpose()
    }

    pub fn answer(&self, request: dsh_transport::Request) {
        use dsh_transport::ServiceError::UnknownMethod;
        let outcome = match request.method.as_str() {
            "native.agent.maintenance" => {
                parsed::<crate::dsh_maintenance::Request>(&request.payload)
                    .and_then(|args| self.maintenance_request(args, &request.cancel))
            }
            "native.model.request" => parsed::<crate::dsh_model::Request>(&request.payload)
                .and_then(|args| self.model_request(args, &request.cancel)),
            "native.model.primary" => parsed::<crate::dsh_primary::Request>(&request.payload)
                .and_then(|args| {
                    self.authorize(&args.grant, &args.session_id)?;
                    self.current()?;
                    let parent = self.model_parent(args.run)?;
                    let binding = parent
                        .dsh_prompt
                        .get()
                        .ok_or("The DSH primary route is unavailable.")?;
                    binding.guard.recheck()?;
                    let slot = binding
                        .primary
                        .lock()
                        .map_err(|_| "DSH stream owner is unavailable.")?;
                    if request.cancel.is_cancelled() || self.lifetime.is_cancelled() {
                        return Err("DSH stream was stopped.".into());
                    }
                    slot.as_ref()
                        .ok_or("The DSH stream has ended.")?
                        .respond(&args.id, args.operation)
                }),
            "native.storage.apply" => parsed::<Storage>(&request.payload).and_then(|args| {
                self.authorize(&args.grant, &args.session_id)?;
                self.current()?;
                let lease = self.scoped_lease(args.run)?;
                if request.cancel.is_cancelled() || self.lifetime.is_cancelled() {
                    return Err("DSH storage was canceled before commit.".into());
                }
                let owner = self.scope(lease.as_ref());
                Ok(
                    match self
                        .engine
                        .store
                        .plugin_state(&owner, &args.unit, args.operation)
                    {
                        Ok(value) => json!({"value":value}),
                        Err(error) => json!({"error":error}),
                    },
                )
            }),
            "native.session.read" => parsed::<ReadJournals>(&request.payload).and_then(|args| {
                self.authorize(&args.grant, &args.session_id)?;
                self.current()?;
                let lease = self.scoped_lease(args.run)?;
                if request.cancel.is_cancelled() || self.lifetime.is_cancelled() {
                    return Err("DSH journal read was canceled.".into());
                }
                let page = self.engine.store.read_plugin_journals(
                    &self.scope(lease.as_ref()),
                    args.before.as_ref(),
                    false,
                )?;
                self.current()?;
                serde_json::to_value(page).map_err(|_| "Could not encode DSH event history.".into())
            }),
            "native.agent.open" => parsed::<Open>(&request.payload).and_then(|args| {
                self.authorize(&args.grant, &args.session_id)?;
                self.current()?;
                let history = if args.restore {
                    self.history()?
                } else {
                    vec![]
                };
                let mut current = self
                    .segment
                    .lock()
                    .map_err(|_| "DSH event owner unavailable.")?;
                if current.is_some() {
                    return Err("Dispose the current DSH handle before opening it again.".into());
                }
                let segment = uuid::Uuid::new_v4().to_string();
                *current = Some(segment.clone());
                Ok(json!({"sessionId": self.alias, "history": history, "segment":segment}))
            }),
            "native.agent.flush" => parsed::<Flush>(&request.payload).and_then(|args| {
                self.authorize(&args.grant, &args.session_id)?;
                self.current()?;
                if request.cancel.is_cancelled() {
                    return Err("DSH event flush was canceled before commit.".into());
                }
                let next = self.with_journal(&args.segment, |journal| {
                    self.engine
                        .store
                        .flush_plugin_events(journal, args.base, &args.events)
                })?;
                Ok(json!({"next":next}))
            }),
            "native.agent.events" => parsed::<ReadEvents>(&request.payload).and_then(|args| {
                self.authorize(&args.grant, &args.session_id)?;
                self.current()?;
                if request.cancel.is_cancelled() {
                    return Err("DSH event read was canceled.".into());
                }
                self.with_journal(&args.segment, |journal| {
                    let page = self.engine.store.read_plugin_events(
                        journal,
                        args.before.as_ref(),
                        args.records_only,
                    )?;
                    serde_json::to_value(page)
                        .map_err(|_| "Could not encode DSH event history.".into())
                })
            }),
            "native.agent.pending" => parsed::<Close>(&request.payload).and_then(|args| {
                self.authorize(&args.grant, &args.session_id)?;
                self.current()?;
                if request.cancel.is_cancelled() {
                    return Err("DSH inbox recovery was canceled.".into());
                }
                self.with_journal(&args.segment, |journal| {
                    let inbox = self.engine.store.read_plugin_inbox(journal)?;
                    serde_json::to_value(inbox)
                        .map_err(|_| "Could not encode the pending DSH inbox.".into())
                })
            }),
            "native.agent.close" => parsed::<Close>(&request.payload).and_then(|args| {
                self.authorize(&args.grant, &args.session_id)?;
                let mut current = self
                    .segment
                    .lock()
                    .map_err(|_| "DSH event owner unavailable.")?;
                if current.as_deref() == Some(&args.segment) {
                    *current = None;
                    self.maintenance
                        .lock()
                        .map_err(|_| "DSH maintenance owner is unavailable.")?
                        .take();
                }
                Ok(Value::Null)
            }),
            "native.agent.turn" => parsed::<Turn>(&request.payload).and_then(|args| {
                self.authorize(&args.grant, &args.session_id)?;
                if request.cancel.is_cancelled() {
                    return Err("DSH input was canceled before admission.".into());
                }
                let segment = args.segment.clone();
                self.with_journal(&segment, |journal| {
                    self.engine.store.check_plugin_event(
                        journal,
                        args.event,
                        &args.message,
                        &args.text,
                    )?;
                    self.start(args)
                })
            }),
            "native.agent.steer" => parsed::<Steer>(&request.payload).and_then(|args| {
                self.authorize(&args.grant, &args.session_id)?;
                if request.cancel.is_cancelled() {
                    return Err("DSH steering was canceled before admission.".into());
                }
                self.with_journal(&args.segment, |_| self.steer(&args))
            }),
            "native.agent.status" | "native.agent.stop" => parsed::<Status>(&request.payload)
                .and_then(|args| {
                    self.authorize(&args.grant, &args.session_id)?;
                    self.with_journal(&args.segment, |_| {
                        self.status(
                            &args.message,
                            request.method.ends_with(".stop"),
                            args.steering,
                        )
                    })
                }),
            _ => {
                request.respond(Err(UnknownMethod));
                return;
            }
        };
        request.respond(Ok(match outcome {
            Ok(value) => json!({"ok":true,"value":value}),
            Err(error) => json!({"ok":false,"error":error}),
        }));
    }

    fn scoped_lease(
        &self,
        run: Option<ScopedRun>,
    ) -> Result<Option<dolores_core::conversation::Lease>, String> {
        run.map(|run| {
            let receipt = self
                .receipt(&run.message)?
                .ok_or("The DSH run is unavailable.")?;
            if receipt.lease.execution.run != run.id {
                return Err("The DSH call does not belong to this native run.".into());
            }
            Ok(receipt.lease)
        })
        .transpose()
    }

    fn scope<'b>(
        &'b self,
        run: Option<&'b dolores_core::conversation::Lease>,
    ) -> dolores_core::conversation::PluginScope<'b> {
        dolores_core::conversation::PluginScope {
            installation: &self.installation,
            session: &self.session,
            revision: self.revision,
            epoch: self.engine.conversation_epoch,
            run,
        }
    }

    fn maintenance_request(
        &self,
        args: crate::dsh_maintenance::Request,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<Value, String> {
        use crate::dsh_maintenance::{Lease, Operation};
        self.authorize(&args.grant, &args.session_id)?;
        self.with_journal(&args.segment, |_| {
            let mut current = self
                .maintenance
                .lock()
                .map_err(|_| "DSH maintenance owner is unavailable.")?;
            if let Operation::Finish { success, cancelled } = args.operation {
                let Some(lease) = current.as_mut() else {
                    return Ok(json!({"released":true,"cancelled":true}));
                };
                if lease.id != args.id {
                    return Err("This DSH maintenance claim is no longer active.".into());
                }
                if cancelled || self.current().is_err() {
                    lease.cancel.cancel();
                }
                let cancelled = lease.finish(success)?;
                current.take();
                return Ok(json!({"released":true,"cancelled":cancelled}));
            }
            self.current()?;
            if cancel.is_cancelled() {
                return Err("DSH maintenance was stopped.".into());
            }
            if let Operation::Status = args.operation {
                return Ok(Value::Bool(current.as_ref().is_some_and(|lease| {
                    lease.id == args.id && !lease.cancel.is_cancelled()
                })));
            }
            if current.is_some() || args.id.len() != 36 || uuid::Uuid::parse_str(&args.id).is_err()
            {
                return Err("This DSH maintenance claim is invalid or busy.".into());
            }
            let lease = Lease::begin(
                self.engine,
                self.model_guard()?,
                args.id,
                self.lifetime.child_token(),
            )?;
            self.current()?;
            if cancel.is_cancelled() {
                return Err("DSH maintenance was stopped before admission.".into());
            }
            *current = Some(lease);
            Ok(Value::Bool(true))
        })
    }

    fn model_request(
        &self,
        args: crate::dsh_model::Request,
        request_cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<Value, String> {
        use crate::dsh_model::{self, Operation};
        self.authorize(&args.grant, &args.session_id)?;
        let mut job = self
            .model_job
            .lock()
            .map_err(|_| "DSH model job state is unavailable.")?;
        if let Operation::Stop { id } = args.request {
            if job.as_ref().is_some_and(|job| job.owns(&id)) {
                job.take();
            }
            return Ok(Value::Null);
        }
        self.current()?;
        if request_cancel.is_cancelled() {
            return Err("DSH model request was canceled.".into());
        }
        match args.request {
            Operation::Describe => {
                let parent = self.auxiliary_parent(args.run, args.maintenance)?;
                dsh_model::describe(self.engine, &self.session, parent.as_ref())
            }
            Operation::Poll { id } => {
                let current = job
                    .as_mut()
                    .filter(|job| job.owns(&id))
                    .ok_or("The DSH model job is not active.")?;
                Ok(current.poll())
            }
            Operation::Start {
                id,
                model,
                max_tokens,
                messages,
                tools,
                purpose,
            } => {
                if job.is_some() {
                    return Err("Finish or stop the current DSH model request first.".into());
                }
                let parent = self.auxiliary_parent(args.run, args.maintenance)?;
                let (guard, cancel) = if let Some(parent) = &parent {
                    (parent.guard.clone(), parent.cancel.child_token())
                } else {
                    (self.model_guard()?, self.lifetime.child_token())
                };
                *job = Some(dsh_model::start(
                    self.engine,
                    guard,
                    cancel,
                    dsh_model::Start {
                        id,
                        model,
                        max_tokens,
                        messages,
                        tools,
                        purpose,
                    },
                    parent,
                )?);
                Ok(Value::Null)
            }
            Operation::Stop { .. } => unreachable!(),
        }
    }

    fn model_guard(&self) -> Result<std::sync::Arc<crate::permissions::PermissionGuard>, String> {
        let permissions = self
            .engine
            .store
            .scoped_settings(dolores_core::SettingsScope::Thread, &self.session)?;
        Ok(std::sync::Arc::new(crate::permissions::PermissionGuard {
            store: self.engine.store.clone(),
            session: self.session.clone(),
            revision: permissions.revision,
            policy: permissions.patch.permissions.unwrap_or_default(),
            installation: Some((self.installation.clone(), self.revision)),
            dependencies: self.dependencies.clone(),
        }))
    }

    fn auxiliary_parent(
        &self,
        run: Option<ScopedRun>,
        maintenance: Option<String>,
    ) -> Result<Option<crate::dsh_model::Parent>, String> {
        match (run, maintenance) {
            (Some(run), None) => crate::dsh_model::Parent::turn(self.model_parent(run)?).map(Some),
            (None, Some(id)) => {
                let current = self
                    .maintenance
                    .lock()
                    .map_err(|_| "DSH maintenance owner is unavailable.")?;
                let lease = current
                    .as_ref()
                    .filter(|lease| lease.id == id && !lease.cancel.is_cancelled())
                    .ok_or("The DSH maintenance parent has ended.")?;
                lease.model_parent.clone().map(Some)
            }
            (None, None) => Ok(None),
            (Some(_), Some(_)) => Err("A DSH model job must have a single native parent.".into()),
        }
    }

    fn model_parent(
        &self,
        run: ScopedRun,
    ) -> Result<std::sync::Arc<crate::run_journal::RunLog>, String> {
        let lease = self
            .scoped_lease(Some(run))?
            .ok_or("The DSH model parent is unavailable.")?;
        self.engine.store.check_conversation(&lease)?;
        let active = self
            .engine
            .active
            .lock()
            .map_err(|_| "Native run state unavailable.")?;
        let id = active
            .client_id(&self.session)
            .ok_or("The DSH model parent has ended.")?;
        if active.steering_run(&self.session) != Some(lease.execution.run.as_str()) {
            return Err("The DSH model parent is no longer usable.".into());
        }
        active
            .dsh_run(id)
            .cloned()
            .ok_or_else(|| "The native DSH model parent is unavailable.".into())
    }
}

impl Drop for Port<'_> {
    fn drop(&mut self) {
        let Some((id, run)) = self
            .owned_run
            .get_mut()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        else {
            return;
        };
        let Ok(active) = self.engine.active.lock() else {
            return;
        };
        if active.input_run(id) != Some(run.as_str()) {
            return;
        }
        let _ = self.stop(&active, id, &run);
        drop(active);

        // With no sidecar left to read status, drain the bounded event channel
        // until native teardown finishes and releases the conversation slot.
        let coordinator = self.engine.active.clone();
        self.engine.runtime.spawn(async move {
            loop {
                {
                    let Ok(mut active) = coordinator.lock() else {
                        return;
                    };
                    active.poll(id);
                    let Some(run) = active.get(id) else {
                        return;
                    };
                    if run.events.is_closed() {
                        active.remove(id);
                        return;
                    }
                }
                tokio::time::sleep(std::time::Duration::from_millis(25)).await;
            }
        });
    }
}

fn parsed<T: serde::de::DeserializeOwned>(payload: &Value) -> Result<T, String> {
    serde_json::from_value(payload.clone()).map_err(|_| "Invalid native DSH agent request.".into())
}
