//! Typed native client ports. HC03 attaches an authenticated transport to these;
//! no channel identity, native session or approval grant is accepted through C ABI.
#![allow(dead_code)] // Used by the synthetic client until the DSH host is attached.
use super::*;
use dolores_core::conversation::{self as contract, Audience, ChannelBinding, MemoryKind, Receipt};
use sha2::{Digest, Sha256};

pub(super) struct Client<'a> {
    engine: &'a Engine,
    binding: String,
    revision: u32,
}

pub(super) struct Context {
    binding: String,
    revision: u32,
    message: String,
    expected_run: Option<String>,
}

pub(super) enum Request {
    Start {
        message: String,
        text: String,
    },
    Queue {
        message: String,
        text: String,
    },
    StartQueued {
        message: String,
    },
    Steer {
        message: String,
        revision: u32,
        into: String,
    },
    CancelInput {
        message: String,
        revision: u32,
    },
    Poll {
        message: String,
    },
    Read {
        message: String,
        after: Option<u32>,
    },
    Cancel {
        message: String,
    },
    Approve {
        message: String,
        call: String,
        allow: bool,
    },
    Answer {
        message: String,
        call: String,
        answers: Vec<String>,
    },
}

impl Engine {
    /// Host setup/revocation entry point; never exposed as a plugin-authored identity claim.
    pub(super) fn set_conversation_binding(
        &self,
        binding: &ChannelBinding,
        expected: Option<u32>,
    ) -> Result<(), String> {
        let active = self
            .active
            .lock()
            .map_err(|_| "Conversation state unavailable.")?;
        let old = self.store.channel_binding(&binding.id)?;
        self.store.save_channel_binding(binding, expected)?;
        if let Some(old) = old {
            active.cancel_session(&old.session);
        }
        Ok(())
    }
    pub(super) fn conversation_client(
        &self,
        binding: &str,
        revision: u32,
    ) -> Result<Client<'_>, String> {
        self.resolve_conversation_binding(binding, revision)?;
        Ok(Client {
            engine: self,
            binding: binding.into(),
            revision,
        })
    }

    pub(super) fn resolve_conversation_binding(
        &self,
        id: &str,
        revision: u32,
    ) -> Result<ChannelBinding, String> {
        let binding = self
            .store
            .channel_binding(id)?
            .ok_or("Channel binding is unavailable.")?;
        binding.validate()?;
        if self.conversation_epoch == 0 || !binding.enabled || binding.revision != revision {
            return Err(
                "Channel binding is disabled or changed. Reconnect through its native owner."
                    .into(),
            );
        }
        if self.store.owns_channel_binding(&binding)? {
            return Ok(binding);
        }
        // Retain HC01's profile-owned synthetic channel for its fixture path.
        if binding.audience != Audience::Private
            || binding.principal != "local-profile"
            || binding.memory_scope.kind != MemoryKind::Private
            || binding.memory_scope.id != "local-profile"
        {
            return Err(
                "This channel needs a qualified principal and memory scope before it can run."
                    .into(),
            );
        }
        Ok(binding)
    }

    pub(super) fn resolve_conversation_context(
        &self,
        context: &Context,
        command: &Command,
        active: &run_journal::RunCoordinator,
    ) -> Result<(conversation::Submission, Option<Receipt>), String> {
        contract::identifier(&context.message)?;
        let binding = self.resolve_conversation_binding(&context.binding, context.revision)?;
        let receipt = self
            .store
            .conversation_receipt(&format!("im:{}", binding.id), &context.message)?;
        if let Some(receipt) = &receipt {
            if receipt.lease.binding_revision != Some(binding.revision)
                || receipt.lease.execution.source != binding.source(context.message.clone())
                || receipt.lease.execution.session != binding.session
            {
                return Err(
                    "Input receipt belongs to an earlier channel binding. Inspect it in Dolores."
                        .into(),
                );
            }
        }
        match command {
            Command::Start { session, input, .. } => {
                if session.as_deref() != Some(&binding.session) {
                    return Err("Channel cannot select another native conversation.".into());
                }
                if let Some(receipt) = &receipt {
                    if receipt.lease.payload_digest
                        != format!("sha256:{:x}", Sha256::digest(input.as_bytes()))
                    {
                        return Err("This message identity was already accepted with different content. Read its original receipt.".into());
                    }
                } else if self
                    .store
                    .channel_input(&binding, &context.message)?
                    .is_some()
                {
                    return Err(
                        "This message is already queued. Inspect or start its queued input.".into(),
                    );
                }
            }
            Command::StartTaskInput { session, .. } => {
                if session != &binding.session {
                    return Err("Channel cannot select another native conversation.".into());
                }
                if receipt.is_none() {
                    let input = self
                        .store
                        .channel_input(&binding, &context.message)?
                        .ok_or("This message is not queued.")?;
                    if task_inputs::next(self.store.as_ref(), session)?.id != input.id {
                        return Err(
                            "Another input is ahead of this message. Inspect the native queue."
                                .into(),
                        );
                    }
                }
            }
            Command::EditTaskInputs { session, edit } => {
                use dolores_core::harness_task::{InputEdit, InputMode};
                if session != &binding.session {
                    return Err("Channel cannot select another native conversation.".into());
                }
                match edit {
                    InputEdit::Enqueue {
                        mode: InputMode::Queue,
                        ..
                    } => {}
                    InputEdit::Cancel { id, .. } | InputEdit::Steer { id, .. } => {
                        let input = self
                            .store
                            .channel_input(&binding, &context.message)?
                            .ok_or("This message is not queued.")?;
                        if id != &input.id {
                            return Err("Input belongs to a different message.".into());
                        }
                        if matches!(edit, InputEdit::Steer { .. })
                            && (context.expected_run.is_none()
                                || active.steering_run(session) != context.expected_run.as_deref())
                        {
                            return Err(
                                "The target run changed. Inspect it before steering.".into()
                            );
                        }
                    }
                    _ => {
                        return Err(
                            "Channel input must retain its original identity and content.".into(),
                        )
                    }
                }
            }
            Command::Poll { id }
            | Command::Cancel { id }
            | Command::ApproveTool { id, .. }
            | Command::AnswerQuestion { id, .. } => {
                let receipt = receipt
                    .as_ref()
                    .ok_or("No accepted input for this message.")?;
                let run = active
                    .get(*id)
                    .ok_or("This conversation is no longer running. Read its saved receipt.")?;
                if receipt.lease.execution.epoch != self.conversation_epoch
                    || run.thread.as_deref() != Some(&binding.session)
                    || active.input_run(*id) != Some(receipt.lease.execution.run.as_str())
                {
                    return Err(
                        "This action belongs to an earlier execution. Read the saved receipt."
                            .into(),
                    );
                }
            }
            _ => return Err("This operation is unavailable to a channel client.".into()),
        }
        Ok((
            conversation::Submission::Channel {
                binding,
                message: context.message.clone(),
            },
            receipt,
        ))
    }
}

impl Client<'_> {
    fn next_id(&self) -> Result<u64, String> {
        self.engine.next_owned_conversation_id()
    }
}

impl Engine {
    pub(super) fn next_owned_conversation_id(&self) -> Result<u64, String> {
        self.next_conversation_id
            .try_update(
                std::sync::atomic::Ordering::SeqCst,
                std::sync::atomic::Ordering::SeqCst,
                |id| (id < (1u64 << 53) - 1).then_some(id + 1),
            )
            .map_err(|_| {
                "Conversation client IDs exhausted. Restart Dolores after saving work.".into()
            })
    }
}

impl Client<'_> {
    pub(super) fn call(&self, request: Request) -> Result<Value, String> {
        use dolores_core::harness_task::{InputEdit, InputMode};
        let (message, operation) = match request {
            Request::Queue { message, text } => {
                let binding = self
                    .engine
                    .resolve_conversation_binding(&self.binding, self.revision)?;
                self.engine.call_from(
                    Command::EditTaskInputs {
                        session: binding.session,
                        edit: InputEdit::Enqueue {
                            id: String::new(),
                            text,
                            mode: InputMode::Queue,
                        },
                    },
                    Some(self.context(&message, None)),
                )?;
                return self.read(&message, None);
            }
            Request::StartQueued { message } => {
                let binding = self
                    .engine
                    .resolve_conversation_binding(&self.binding, self.revision)?;
                let id = self.next_id()?;
                self.engine.call_from(
                    Command::StartTaskInput {
                        session: binding.session,
                        id,
                    },
                    Some(self.context(&message, None)),
                )?;
                return self.read(&message, None);
            }
            Request::Steer {
                message,
                revision,
                into,
            } => {
                let binding = self
                    .engine
                    .resolve_conversation_binding(&self.binding, self.revision)?;
                let input = self
                    .engine
                    .store
                    .channel_input(&binding, &message)?
                    .ok_or("This message is not queued.")?;
                let target = self.read(&into, None)?;
                let run = target["receipt"]["lease"]["execution"]["run"]
                    .as_str()
                    .ok_or("Target message has not started a run.")?
                    .to_owned();
                self.engine.call_from(
                    Command::EditTaskInputs {
                        session: binding.session,
                        edit: InputEdit::Steer {
                            id: input.id,
                            revision,
                            run: None,
                        },
                    },
                    Some(self.context(&message, Some(run))),
                )?;
                return self.read(&message, None);
            }
            Request::CancelInput { message, revision } => {
                let binding = self
                    .engine
                    .resolve_conversation_binding(&self.binding, self.revision)?;
                let input = self
                    .engine
                    .store
                    .channel_input(&binding, &message)?
                    .ok_or("This message is not queued.")?;
                self.engine.call_from(
                    Command::EditTaskInputs {
                        session: binding.session,
                        edit: InputEdit::Cancel {
                            id: input.id,
                            revision,
                        },
                    },
                    Some(self.context(&message, None)),
                )?;
                return self.read(&message, None);
            }
            Request::Start { message, text } => {
                (message, Some(("start", Some(text), None, false, vec![])))
            }
            Request::Poll { message } => (message, Some(("poll", None, None, false, vec![]))),
            Request::Cancel { message } => (message, Some(("cancel", None, None, false, vec![]))),
            Request::Approve {
                message,
                call,
                allow,
            } => (message, Some(("approve", None, Some(call), allow, vec![]))),
            Request::Answer {
                message,
                call,
                answers,
            } => (message, Some(("answer", None, Some(call), false, answers))),
            Request::Read { message, after } => return self.read(&message, after),
        };
        let (kind, text, call, allow, answers) = operation.unwrap();
        let binding = self
            .engine
            .resolve_conversation_binding(&self.binding, self.revision)?;
        let context = self.context(&message, None);
        let command = if kind == "start" {
            let id = self.next_id()?;
            Command::Start {
                id,
                session: Some(binding.session.clone()),
                input: text.unwrap(),
                workspace: None,
                desktop_handoff: false,
                desktop_capture: None,
                desktop_grant: None,
                desktop_reconciled: false,
                observation_model: None,
                resume_run: None,
                continuation: None,
            }
        } else {
            let id = self
                .engine
                .active
                .lock()
                .map_err(|_| "Conversation state unavailable.")?
                .client_id(&binding.session);
            let Some(id) = id else {
                if kind == "poll" || kind == "cancel" {
                    return self.read(&message, None);
                }
                return Err(
                    "This conversation is no longer waiting. Read its saved receipt.".into(),
                );
            };
            match kind {
                "poll" => Command::Poll { id },
                "cancel" => Command::Cancel { id },
                "approve" => Command::ApproveTool {
                    id,
                    call_id: call.unwrap(),
                    allow,
                },
                "answer" => Command::AnswerQuestion {
                    id,
                    call_id: call.unwrap(),
                    answers,
                },
                _ => unreachable!(),
            }
        };
        let events = self.engine.call_from(command, Some(context))?;
        let mut value = self.read(&message, None)?;
        value["events"] = events;
        Ok(value)
    }

    fn context(&self, message: &str, expected_run: Option<String>) -> Context {
        Context {
            binding: self.binding.clone(),
            revision: self.revision,
            message: message.into(),
            expected_run,
        }
    }

    fn read(&self, message: &str, after: Option<u32>) -> Result<Value, String> {
        contract::identifier(message)?;
        let _active = self
            .engine
            .active
            .lock()
            .map_err(|_| "Conversation state unavailable.")?;
        let binding = self
            .engine
            .resolve_conversation_binding(&self.binding, self.revision)?;
        let input = self.engine.store.channel_input(&binding, message)?;
        let receipt = self
            .engine
            .store
            .conversation_receipt(&format!("im:{}", binding.id), message)?;
        let Some(receipt) = receipt else {
            let input = input.ok_or("No accepted input for this message.")?;
            return Ok(
                json!({"version":contract::VERSION,"input":input,"receipt":null,"reply":null,"evidence":null}),
            );
        };
        if receipt.lease.binding_revision != Some(binding.revision)
            || receipt.lease.execution.source != binding.source(message.into())
            || receipt.lease.execution.session != binding.session
        {
            return Err("Receipt belongs to an earlier binding. Inspect it in Dolores.".into());
        }
        let evidence = self.engine.store.run_events_page(
            &binding.session,
            &receipt.lease.execution.run,
            after.unwrap_or(0),
        )?;
        let reply = if let Some(id) = receipt.reply_message {
            Some(
                self.engine
                    .store
                    .messages_page(&binding.session, Some(id + 1), false, 1)?
                    .items
                    .into_iter()
                    .find(|message| message.id == id)
                    .ok_or("Saved reply reference is unavailable. Inspect the native chat.")?,
            )
        } else {
            None
        };
        Ok(
            json!({"version":contract::VERSION,"input":input,"receipt":receipt,"reply":reply,"evidence":evidence}),
        )
    }
}
