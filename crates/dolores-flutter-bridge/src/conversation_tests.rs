use super::*;
use conversation_ports::{Client, Request};
use dolores_core::{conversation::*, AgentMessage, AgentTurn, Message, PluginDescriptor, ToolSpec};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

pub(super) struct Fixture {
    pub(super) calls: AtomicUsize,
    pub(super) protocol_pressure: AtomicUsize,
    pub(super) waiting: AtomicBool,
    pub(super) contexts: Mutex<Vec<Vec<AgentMessage>>>,
    pub(super) specs: Mutex<Vec<Vec<ToolSpec>>>,
    pub(super) tool: Mutex<Option<dolores_core::ToolCall>>,
    pub(super) retry_tool_turn_once: AtomicBool,
    pub(super) settings: Mutex<RequestSettings>,
    pub(super) usage: Mutex<Option<dolores_core::TokenUsage>>,
}
impl Default for Fixture {
    fn default() -> Self {
        Self {
            calls: AtomicUsize::new(0),
            protocol_pressure: AtomicUsize::new(0),
            waiting: AtomicBool::new(false),
            contexts: Mutex::new(vec![]),
            specs: Mutex::new(vec![]),
            tool: Mutex::new(None),
            retry_tool_turn_once: AtomicBool::new(false),
            settings: Mutex::new(RequestSettings::default()),
            usage: Mutex::new(None),
        }
    }
}
#[async_trait::async_trait]
impl ModelProvider for Fixture {
    fn model_retry_delay(&self, error: &str) -> Option<std::time::Duration> {
        (error == "Transient conversation fixture failure.").then_some(std::time::Duration::ZERO)
    }

    fn continuation_pressure_percent(&self) -> u64 {
        self.protocol_pressure.load(Ordering::SeqCst) as u64
    }
    fn request_settings(&self) -> Option<RequestSettings> {
        Some(*self.settings.lock().unwrap())
    }
    fn descriptor(&self) -> PluginDescriptor {
        PluginDescriptor {
            id: "conversation-fixture",
            kind: "provider",
            api_version: 1,
        }
    }
    async fn stream(
        &self,
        _: Vec<Message>,
        sender: mpsc::Sender<String>,
        cancel: CancellationToken,
    ) -> Result<(), String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        while self.waiting.load(Ordering::SeqCst) {
            tokio::select! {_ = cancel.cancelled()=>return Err(stopped()),_=tokio::time::sleep(std::time::Duration::from_millis(2))=>{}}
        }
        sender
            .send("Native Dolores reply".into())
            .await
            .map_err(|_| "closed".into())
    }
    async fn stream_with_usage(
        &self,
        messages: Vec<Message>,
        sender: mpsc::Sender<String>,
        cancel: CancellationToken,
    ) -> Result<Option<dolores_core::TokenUsage>, String> {
        self.stream(messages, sender, cancel).await?;
        Ok(self.usage.lock().unwrap().clone())
    }
    async fn tool_turn(
        &self,
        messages: &[AgentMessage],
        specs: &[ToolSpec],
        cancel: CancellationToken,
    ) -> Result<AgentTurn, String> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.contexts.lock().unwrap().push(messages.to_vec());
        self.specs.lock().unwrap().push(specs.to_vec());
        if self.retry_tool_turn_once.swap(false, Ordering::SeqCst) {
            return Err("Transient conversation fixture failure.".into());
        }
        while self.waiting.load(Ordering::SeqCst) {
            tokio::select! {_ = cancel.cancelled()=>return Err(stopped()),_=tokio::time::sleep(std::time::Duration::from_millis(2))=>{}}
        }
        Ok(AgentTurn {
            content: "Native Dolores reply".into(),
            calls: self.tool.lock().unwrap().take().into_iter().collect(),
            usage: None,
            output_limit: false,
        })
    }
}

pub(super) fn fixture() -> (Engine, Arc<SqliteStore>, Arc<Fixture>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let store = Arc::new(SqliteStore::open(&dir.path().join("fixture.db")).unwrap());
    let mut engine = Engine::new(
        store.clone(),
        Arc::new(connection::testing::MemoryCredentials::default()),
    )
    .unwrap();
    engine.workspace_directory = Some(dir.path().join("workspaces"));
    engine
        .call(Command::Configure {
            preferences: ConnectionPreferences {
                base_url: "http://localhost/v1".into(),
                model: "fixture".into(),
            },
            api_key: Some(String::new()),
            remember: false,
            enabled_models: None,
            model_contexts: None,
        })
        .unwrap();
    let provider = Arc::new(Fixture::default());
    engine.connection.lock().unwrap().provider = Some(provider.clone());
    (engine, store, provider, dir)
}

fn bind(store: &SqliteStore, session: &str) -> ChannelBinding {
    bind_at(store, session, dolores_core::SessionWorkspace::default())
}

fn bind_at(
    store: &SqliteStore,
    session: &str,
    workspace: dolores_core::SessionWorkspace,
) -> ChannelBinding {
    store.create_workspace_session(session, &workspace).unwrap();
    store.save_draft(session, "Keep my desktop draft").unwrap();
    let binding = ChannelBinding {
        version: VERSION,
        id: format!("binding-{session}"),
        revision: 0,
        account: "fixture-account".into(),
        tenant: "fixture-tenant".into(),
        conversation: format!("remote-{session}"),
        principal: "local-profile".into(),
        audience: Audience::Private,
        session: session.into(),
        memory_scope: MemoryScope {
            kind: MemoryKind::Private,
            id: "local-profile".into(),
        },
        enabled: true,
    };
    store.save_channel_binding(&binding, None).unwrap();
    binding
}

fn wait_for(mut test: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    while !test() {
        assert!(std::time::Instant::now() < deadline, "fixture timed out");
        std::thread::sleep(std::time::Duration::from_millis(3));
    }
}

fn finish(client: &Client<'_>, message: &str) -> Value {
    let mut final_value = Value::Null;
    wait_for(|| {
        let value = client
            .call(Request::Poll {
                message: message.into(),
            })
            .unwrap();
        let done = value["events"]
            .as_array()
            .is_some_and(|events| events.iter().any(|event| event["type"] == "done"));
        final_value = value;
        done
    });
    final_value
}

#[test]
fn conversation_desktop_and_channel_share_context_policy_save_and_learning_path() {
    let (engine, store, provider, _dir) = fixture();
    let binding = bind(&store, "channel");
    store
        .create_workspace_session("desktop", &Default::default())
        .unwrap();
    for session in ["desktop", "channel"] {
        store
            .commit_turn(session, "prior user context", "native history marker")
            .unwrap();
    }
    engine
        .call(
            serde_json::from_value(
                json!({"command":"start","id":31,"session":"desktop","input":"same public prompt"}),
            )
            .unwrap(),
        )
        .unwrap();
    wait_for(|| {
        engine
            .call(Command::Poll { id: 31 })
            .unwrap()
            .as_array()
            .unwrap()
            .iter()
            .any(|event| event["type"] == "done")
    });
    let client = engine.conversation_client(&binding.id, 0).unwrap();
    let accepted = client
        .call(Request::Start {
            message: "m1".into(),
            text: "same public prompt".into(),
        })
        .unwrap();
    assert!(
        accepted["receipt"]["replyMessage"].is_null()
            || accepted["receipt"]["state"] == "completed"
    );
    let done = finish(&client, "m1");
    assert_eq!(done["receipt"]["state"], "completed");
    assert_eq!(done["receipt"]["learning"], "finished");
    assert_eq!(done["reply"]["content"], "Native Dolores reply");
    assert_eq!(
        store.saved_draft("channel").unwrap(),
        "Keep my desktop draft"
    );
    let desktop = store.runs("desktop").unwrap().remove(0);
    let channel = store.runs("channel").unwrap().remove(0);
    assert_eq!(desktop.tools, channel.tools);
    assert_eq!(desktop.settings, channel.settings);
    let contexts = provider.contexts.lock().unwrap();
    assert_eq!(contexts.len(), 2);
    for messages in contexts.iter() {
        assert!(messages
            .iter()
            .any(|message| message.content.contains("native history marker")));
        assert!(messages
            .iter()
            .any(|message| message.content.contains("same public prompt")));
    }
    drop(contexts);
    for _ in 0..3 {
        assert_eq!(
            client
                .call(Request::Start {
                    message: "m1".into(),
                    text: "same public prompt".into()
                })
                .unwrap()["reply"]["content"],
            "Native Dolores reply"
        );
        client
            .call(Request::Read {
                message: "m1".into(),
                after: None,
            })
            .unwrap();
    }
    assert_eq!(provider.calls.load(Ordering::SeqCst), 2);
    assert!(client
        .call(Request::Start {
            message: "m1".into(),
            text: "changed".into()
        })
        .is_err());
    assert_eq!(store.messages("channel").unwrap().len(), 4);
}

#[test]
fn conversation_concurrent_duplicate_and_stop_use_the_existing_owner() {
    let (engine, store, provider, _dir) = fixture();
    let binding = bind(&store, "chat");
    provider.waiting.store(true, Ordering::SeqCst);
    std::thread::scope(|scope| {
        let a = scope.spawn(|| {
            engine
                .conversation_client(&binding.id, 0)
                .unwrap()
                .call(Request::Start {
                    message: "m1".into(),
                    text: "hello".into(),
                })
        });
        let b = scope.spawn(|| {
            engine
                .conversation_client(&binding.id, 0)
                .unwrap()
                .call(Request::Start {
                    message: "m1".into(),
                    text: "hello".into(),
                })
        });
        assert_eq!(
            a.join().unwrap().unwrap()["receipt"]["lease"]["execution"]["run"],
            b.join().unwrap().unwrap()["receipt"]["lease"]["execution"]["run"]
        );
    });
    wait_for(|| provider.calls.load(Ordering::SeqCst) == 1);
    let client = engine.conversation_client(&binding.id, 0).unwrap();
    assert!(client
        .call(Request::Start {
            message: "m2".into(),
            text: "another turn".into()
        })
        .is_err());
    client
        .call(Request::Cancel {
            message: "m1".into(),
        })
        .unwrap();
    let done = finish(&client, "m1");
    assert_eq!(done["receipt"]["state"], "cancelled");
    assert!(store.messages("chat").unwrap().is_empty());
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
    assert_eq!(store.saved_draft("chat").unwrap(), "Keep my desktop draft");
}

#[test]
fn conversation_queue_preserves_provenance_and_uses_native_dispatch() {
    let (engine, store, provider, _dir) = fixture();
    let binding = bind(&store, "chat");
    let client = engine.conversation_client(&binding.id, 0).unwrap();
    let queued = client
        .call(Request::Queue {
            message: "queued".into(),
            text: "queued prompt".into(),
        })
        .unwrap();
    assert_eq!(queued["input"]["state"], "pending");
    assert_eq!(
        queued["input"]["origin"]["source"]["principal"],
        "local-profile"
    );
    assert!(queued["reply"].is_null());
    assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
    assert_eq!(store.saved_draft("chat").unwrap(), "Keep my desktop draft");
    client
        .call(Request::Queue {
            message: "queued".into(),
            text: "queued prompt".into(),
        })
        .unwrap();
    assert_eq!(store.task_inputs("chat").unwrap().entries.len(), 1);
    assert!(client
        .call(Request::Start {
            message: "queued".into(),
            text: "queued prompt".into()
        })
        .is_err());
    client
        .call(Request::StartQueued {
            message: "queued".into(),
        })
        .unwrap();
    let done = finish(&client, "queued");
    assert_eq!(done["receipt"]["state"], "completed");
    assert_eq!(done["input"]["state"], "applied");
    assert_eq!(
        done["receipt"]["lease"]["execution"]["source"]["kind"],
        "im"
    );
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
}

#[test]
fn conversation_storage_failure_retains_unsaved_result_and_learning_failure_keeps_saved_reply() {
    for fail_save in [true, false] {
        let (engine, store, provider, dir) = fixture();
        let binding = bind(&store, "chat");
        let connection = rusqlite::Connection::open(dir.path().join("fixture.db")).unwrap();
        connection.execute_batch(if fail_save {"CREATE TRIGGER reject_save BEFORE INSERT ON messages BEGIN SELECT RAISE(ABORT,'fixture'); END;"}
            else {"CREATE TRIGGER reject_learning BEFORE UPDATE ON conversation_inputs WHEN json_extract(NEW.data,'$.learning')='claimed' BEGIN SELECT RAISE(ABORT,'fixture'); END;"}).unwrap();
        let client = engine.conversation_client(&binding.id, 0).unwrap();
        client
            .call(Request::Start {
                message: "m1".into(),
                text: "hello".into(),
            })
            .unwrap();
        let done = finish(&client, "m1");
        if fail_save {
            assert_eq!(done["receipt"]["state"], "failed");
            assert!(store.messages("chat").unwrap().is_empty());
            assert!(done["events"]
                .as_array()
                .unwrap()
                .iter()
                .any(|e| e["unsavedAnswer"] == "Native Dolores reply"));
        } else {
            assert_eq!(done["receipt"]["state"], "completed");
            assert_eq!(done["reply"]["content"], "Native Dolores reply");
            assert!(done["receipt"]["outcome"]["learningUpdate"].is_string());
        }
        assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
        assert_eq!(store.saved_draft("chat").unwrap(), "Keep my desktop draft");
    }
}

#[test]
fn conversation_admission_keeps_two_active_four_waiting_and_queued_stop_has_no_effect() {
    let (engine, store, provider, _dir) = fixture();
    provider.waiting.store(true, Ordering::SeqCst);
    let bindings: Vec<_> = (0..7).map(|i| bind(&store, &format!("chat-{i}"))).collect();
    for binding in &bindings[..6] {
        engine
            .conversation_client(&binding.id, 0)
            .unwrap()
            .call(Request::Start {
                message: "m1".into(),
                text: "hello".into(),
            })
            .unwrap();
    }
    wait_for(|| provider.calls.load(Ordering::SeqCst) == 2);
    let full = engine
        .conversation_client(&bindings[6].id, 0)
        .unwrap()
        .call(Request::Start {
            message: "m1".into(),
            text: "hello".into(),
        })
        .unwrap_err();
    assert!(full.contains("queue is full"));
    assert!(store
        .conversation_receipt(&format!("im:{}", bindings[6].id), "m1")
        .unwrap()
        .is_none());
    for binding in bindings[2..6].iter().chain(bindings[..2].iter()) {
        let client = engine.conversation_client(&binding.id, 0).unwrap();
        client
            .call(Request::Cancel {
                message: "m1".into(),
            })
            .unwrap();
        assert_eq!(finish(&client, "m1")["receipt"]["state"], "cancelled");
    }
    assert_eq!(provider.calls.load(Ordering::SeqCst), 2);
}

#[test]
fn conversation_same_workspace_serializes_across_different_channels() {
    let (engine, store, provider, dir) = fixture();
    provider.waiting.store(true, Ordering::SeqCst);
    let root = dir.path().join("project");
    std::fs::create_dir(&root).unwrap();
    let workspace = dolores_core::SessionWorkspace {
        kind: dolores_core::WorkspaceKind::Project,
        root: Some(root.to_string_lossy().into()),
    };
    let a = bind_at(&store, "a", workspace.clone());
    let b = bind_at(&store, "b", workspace);
    let a = engine.conversation_client(&a.id, 0).unwrap();
    let b = engine.conversation_client(&b.id, 0).unwrap();
    a.call(Request::Start {
        message: "a1".into(),
        text: "first".into(),
    })
    .unwrap();
    b.call(Request::Start {
        message: "b1".into(),
        text: "second".into(),
    })
    .unwrap();
    wait_for(|| provider.calls.load(Ordering::SeqCst) == 1);
    assert_eq!(
        b.call(Request::Read {
            message: "b1".into(),
            after: None
        })
        .unwrap()["receipt"]["state"],
        "accepted"
    );
    b.call(Request::Cancel {
        message: "b1".into(),
    })
    .unwrap();
    finish(&b, "b1");
    a.call(Request::Cancel {
        message: "a1".into(),
    })
    .unwrap();
    finish(&a, "a1");
    assert_eq!(provider.calls.load(Ordering::SeqCst), 1);
}

fn decision(client: &Client<'_>, message: &str, event_type: &str) -> Value {
    let mut found = Value::Null;
    wait_for(|| {
        let value = client
            .call(Request::Poll {
                message: message.into(),
            })
            .unwrap();
        if let Some(events) = value["events"].as_array() {
            if let Some(event) = events.iter().find(|event| event["type"] == event_type) {
                found = event.clone();
            }
            assert!(
                !events.iter().any(|e| e["type"] == "done"),
                "Finished before decision: {events:?}"
            );
        }
        !found.is_null()
    });
    found
}

#[test]
fn conversation_questions_and_approvals_are_bound_to_current_run_and_single_use() {
    for question in [true, false] {
        let (engine, store, provider, dir) = fixture();
        let root = dir.path().join("project");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("public.txt"), "public fixture evidence").unwrap();
        let binding = bind_at(
            &store,
            "chat",
            dolores_core::SessionWorkspace {
                kind: dolores_core::WorkspaceKind::Project,
                root: Some(root.to_string_lossy().into()),
            },
        );
        *provider.tool.lock().unwrap() = Some(dolores_core::ToolCall {
            id: "decision-1".into(),
            name: if question {
                "request_user_input"
            } else {
                "read_text_file"
            }
            .into(),
            arguments: if question {
                json!({"questions":[{"id":"choice","question":"Choose a color","options":[{"label":"Blue"},{"label":"Green"}]}]}).to_string()
            } else {
                json!({"path":"public.txt"}).to_string()
            },
        });
        let client = engine.conversation_client(&binding.id, 0).unwrap();
        client
            .call(Request::Start {
                message: "m1".into(),
                text: "public prompt".into(),
            })
            .unwrap();
        let event = decision(
            &client,
            "m1",
            if question {
                "userQuestion"
            } else {
                "toolApproval"
            },
        );
        let call = event["request"]["callId"]
            .as_str()
            .expect("decision ID")
            .to_owned();
        if question {
            assert!(client
                .call(Request::Approve {
                    message: "m1".into(),
                    call: call.clone(),
                    allow: true
                })
                .is_err());
            assert!(client
                .call(Request::Answer {
                    message: "m1".into(),
                    call: call.clone(),
                    answers: vec![]
                })
                .is_err());
            client
                .call(Request::Answer {
                    message: "m1".into(),
                    call: call.clone(),
                    answers: vec!["Blue".into()],
                })
                .unwrap();
            assert!(client
                .call(Request::Answer {
                    message: "m1".into(),
                    call,
                    answers: vec!["Green".into()]
                })
                .is_err());
        } else {
            assert!(client
                .call(Request::Approve {
                    message: "m1".into(),
                    call: "wrong-call".into(),
                    allow: true
                })
                .is_err());
            client
                .call(Request::Approve {
                    message: "m1".into(),
                    call: call.clone(),
                    allow: true,
                })
                .unwrap();
            assert!(client
                .call(Request::Approve {
                    message: "m1".into(),
                    call,
                    allow: true
                })
                .is_err());
        }
        assert_eq!(finish(&client, "m1")["receipt"]["state"], "completed");
    }
}

#[test]
fn conversation_revocation_and_stop_during_approval_refuse_pending_effects() {
    for revoke in [false, true] {
        let (engine, store, provider, dir) = fixture();
        let root = dir.path().join("project");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(root.join("public.txt"), "fixture").unwrap();
        let binding = bind_at(
            &store,
            "chat",
            dolores_core::SessionWorkspace {
                kind: dolores_core::WorkspaceKind::Project,
                root: Some(root.to_string_lossy().into()),
            },
        );
        *provider.tool.lock().unwrap() = Some(dolores_core::ToolCall {
            id: "read".into(),
            name: "read_text_file".into(),
            arguments: json!({"path":"public.txt"}).to_string(),
        });
        let client = engine.conversation_client(&binding.id, 0).unwrap();
        client
            .call(Request::Start {
                message: "m1".into(),
                text: "read".into(),
            })
            .unwrap();
        let event = decision(&client, "m1", "toolApproval");
        let call = event["request"]["callId"].as_str().unwrap().to_owned();
        if revoke {
            let revision = store
                .scoped_settings(dolores_core::SettingsScope::Thread, "chat")
                .unwrap()
                .revision;
            engine
                .call(Command::SetTaskPermissions {
                    session: "chat".into(),
                    revision,
                    policy: Default::default(),
                })
                .unwrap();
        } else {
            client
                .call(Request::Cancel {
                    message: "m1".into(),
                })
                .unwrap();
        }
        assert!(client
            .call(Request::Approve {
                message: "m1".into(),
                call,
                allow: true
            })
            .is_err());
        let done = finish(&client, "m1");
        let run = done["receipt"]["lease"]["execution"]["run"]
            .as_str()
            .unwrap();
        assert!(!store
            .run_events("chat", run)
            .unwrap()
            .iter()
            .any(|event| event.kind == "toolResult"));
        assert!(store.messages("chat").unwrap().is_empty());
    }
}

#[test]
fn conversation_binding_revocation_fences_queued_input_and_old_client() {
    let (engine, store, _provider, _dir) = fixture();
    let mut binding = bind(&store, "chat");
    let client = engine.conversation_client(&binding.id, 0).unwrap();
    let queued = client
        .call(Request::Queue {
            message: "q".into(),
            text: "queued".into(),
        })
        .unwrap();
    binding.revision = 1;
    binding.enabled = false;
    engine.set_conversation_binding(&binding, Some(0)).unwrap();
    assert!(client
        .call(Request::StartQueued {
            message: "q".into()
        })
        .is_err());
    assert!(engine
        .call(Command::StartTaskInput {
            session: "chat".into(),
            id: 34
        })
        .is_err());
    assert_eq!(
        store.task_inputs("chat").unwrap().entries[0].id,
        queued["input"]["id"].as_str().unwrap()
    );
    assert!(store.runs("chat").unwrap().is_empty());
}

#[test]
fn conversation_channel_steering_reaches_one_native_run_and_queue_remains_bounded() {
    let (engine, store, provider, _dir) = fixture();
    let binding = bind(&store, "chat");
    *provider.tool.lock().unwrap()=Some(dolores_core::ToolCall{id:"choice".into(),name:"request_user_input".into(),
        arguments:json!({"questions":[{"id":"q","question":"Choose","options":[{"label":"A"},{"label":"B"}]}]}).to_string()});
    let client = engine.conversation_client(&binding.id, 0).unwrap();
    client
        .call(Request::Start {
            message: "m1".into(),
            text: "Initial objective".into(),
        })
        .unwrap();
    let question = decision(&client, "m1", "userQuestion");
    let queued = client
        .call(Request::Queue {
            message: "m2".into(),
            text: "HC01 steering directive".into(),
        })
        .unwrap();
    let revision = queued["input"]["revision"].as_u64().unwrap() as u32;
    assert!(client
        .call(Request::Steer {
            message: "m2".into(),
            revision,
            into: "missing".into()
        })
        .is_err());
    client
        .call(Request::Steer {
            message: "m2".into(),
            revision,
            into: "m1".into(),
        })
        .unwrap();
    client
        .call(Request::Answer {
            message: "m1".into(),
            call: question["request"]["callId"].as_str().unwrap().into(),
            answers: vec!["A".into()],
        })
        .unwrap();
    finish(&client, "m1");
    let read = client
        .call(Request::Read {
            message: "m2".into(),
            after: None,
        })
        .unwrap();
    assert_eq!(read["input"]["state"], "applied");
    assert!(read["receipt"].is_null());
    assert!(provider
        .contexts
        .lock()
        .unwrap()
        .last()
        .unwrap()
        .iter()
        .any(|message| message.content.contains("HC01 steering directive")));
    assert!(client
        .call(Request::StartQueued {
            message: "m2".into()
        })
        .is_err());
    for n in 0..8 {
        client
            .call(Request::Queue {
                message: format!("pending-{n}"),
                text: "retained input".into(),
            })
            .unwrap();
    }
    assert!(client
        .call(Request::Queue {
            message: "overflow".into(),
            text: "retain this at source".into()
        })
        .unwrap_err()
        .contains("queue is full"));
    let pending = client
        .call(Request::Read {
            message: "pending-0".into(),
            after: None,
        })
        .unwrap();
    client
        .call(Request::CancelInput {
            message: "pending-0".into(),
            revision: pending["input"]["revision"].as_u64().unwrap() as u32,
        })
        .unwrap();
    assert_eq!(
        client
            .call(Request::Read {
                message: "pending-0".into(),
                after: None
            })
            .unwrap()["input"]["state"],
        "cancelled"
    );
    assert_eq!(store.saved_draft("chat").unwrap(), "Keep my desktop draft");
}
