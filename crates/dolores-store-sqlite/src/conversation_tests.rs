use crate::SqliteStore;
use dolores_core::{
    conversation::*, ContextSummary, RunSnapshot, RunState, SessionStore, TurnMetadata,
};
use sha2::{Digest, Sha256};

pub(super) fn fixture() -> (tempfile::TempDir, SqliteStore, Lease, RunSnapshot) {
    let dir = tempfile::tempdir().unwrap();
    let store = SqliteStore::open(&dir.path().join("conversation.db")).unwrap();
    store.create("chat").unwrap();
    store.save_draft("chat", "keep this draft").unwrap();
    let epoch = store.recover_conversations().unwrap();
    let run = RunSnapshot {
        parent_run: None,
        segments: 1,
        id: uuid::Uuid::new_v4().to_string(),
        thread: "chat".into(),
        model: "fixture".into(),
        settings: Default::default(),
        input: "hello".into(),
        state: RunState::Prepared,
        sequence: 0,
        created_at: 1,
        build: "fixture".into(),
        tools: vec![],
        extensions: vec![],
        effective_settings: None,
    };
    let lease = Lease {
        execution: ExecutionBinding {
            version: VERSION,
            source: SourceIdentity::Desktop {
                profile: "local-profile".into(),
            },
            session: run.thread.clone(),
            run: run.id.clone(),
            parent_run: None,
            installation: None,
            installation_revision: None,
            epoch,
            permission_revision: 0,
            accounting_owner: "local-profile".into(),
            memory_scope: MemoryScope {
                kind: MemoryKind::Private,
                id: "local-profile".into(),
            },
        },
        source_key: "desktop:local-profile".into(),
        input_key: "input-1".into(),
        payload_digest: format!("sha256:{:x}", Sha256::digest(run.input.as_bytes())),
        binding_revision: None,
        plugin_event: None,
        plugin_inputs: vec![],
    };
    (dir, store, lease, run)
}

fn metadata() -> TurnMetadata {
    TurnMetadata {
        model: "fixture".into(),
        usage: None,
        context: ContextSummary::from_messages(&[], Some(0)),
        request_settings: None,
        agent: None,
        paused: None,
    }
}

fn receipt(store: &SqliteStore, lease: &Lease) -> Receipt {
    store
        .conversation_receipt(&lease.source_key, &lease.input_key)
        .unwrap()
        .unwrap()
}

#[test]
fn conversation_accept_admit_save_and_learning_are_separate_durable_boundaries() {
    let (_dir, store, lease, run) = fixture();
    store.begin_conversation_run(&run, &lease).unwrap();
    assert_eq!(receipt(&store, &lease).state, InputState::Accepted);
    assert!(store
        .commit_conversation_turn(&lease, "hello", "reply", &metadata(), None, true)
        .is_err());
    store.admit_conversation(&lease).unwrap();
    assert!(store.admit_conversation(&lease).is_err());
    assert!(!store.claim_conversation_learning(&lease).unwrap());
    store
        .commit_conversation_turn(&lease, "hello", "reply", &metadata(), None, false)
        .unwrap();
    assert_eq!(receipt(&store, &lease).state, InputState::Completed);
    assert!(receipt(&store, &lease).reply_message.is_some());
    assert_eq!(store.saved_draft("chat").unwrap(), "keep this draft");
    assert!(store
        .commit_conversation_turn(&lease, "hello", "duplicate", &metadata(), None, true)
        .is_err());
    assert_eq!(store.messages("chat").unwrap().len(), 2);
    assert!(store.claim_conversation_learning(&lease).unwrap());
    assert!(!store.claim_conversation_learning(&lease).unwrap());
    store.finish_conversation(&lease,&serde_json::json!({"answer":"reply","learningUpdate":"fixture learning failed; no retry"})).unwrap();
    let saved = receipt(&store, &lease);
    assert_eq!(saved.state, InputState::Completed);
    assert_eq!(saved.learning, LearningState::Finished);
    assert!(saved.outcome.unwrap().get("answer").is_none());
    assert!(store
        .finish_conversation(&lease, &serde_json::json!({}))
        .is_err());
}

#[test]
fn conversation_receipt_failure_rolls_back_run_and_completed_pair() {
    let (_dir, store, lease, run) = fixture();
    store.lock().unwrap().execute_batch("CREATE TRIGGER reject_receipt BEFORE INSERT ON conversation_inputs BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
    assert!(store.begin_conversation_run(&run, &lease).is_err());
    assert!(store.runs("chat").unwrap().is_empty());
    store
        .lock()
        .unwrap()
        .execute_batch("DROP TRIGGER reject_receipt;")
        .unwrap();
    store.begin_conversation_run(&run, &lease).unwrap();
    store.admit_conversation(&lease).unwrap();
    store.lock().unwrap().execute_batch("CREATE TRIGGER reject_completion BEFORE UPDATE ON conversation_inputs WHEN json_extract(NEW.data,'$.state')='completed' BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
    assert!(store
        .commit_conversation_turn(&lease, "hello", "unsaved reply", &metadata(), None, true)
        .is_err());
    assert!(store.messages("chat").unwrap().is_empty());
    assert_eq!(store.saved_draft("chat").unwrap(), "keep this draft");
    assert_eq!(receipt(&store, &lease).state, InputState::Admitted);
    store
        .lock()
        .unwrap()
        .execute_batch("DROP TRIGGER reject_completion;")
        .unwrap();
    store
        .commit_conversation_turn(&lease, "hello", "reply", &metadata(), None, true)
        .unwrap();
    assert_eq!(store.messages("chat").unwrap().len(), 2);
}

#[test]
fn conversation_restart_fences_old_completion_and_never_replays_learning() {
    let (dir, store, lease, run) = fixture();
    store.begin_conversation_run(&run, &lease).unwrap();
    store.admit_conversation(&lease).unwrap();
    drop(store);
    let store = SqliteStore::open(&dir.path().join("conversation.db")).unwrap();
    assert!(store.recover_conversations().unwrap() > lease.execution.epoch);
    assert_eq!(receipt(&store, &lease).state, InputState::Interrupted);
    assert!(store
        .commit_conversation_turn(&lease, "hello", "stale", &metadata(), None, true)
        .is_err());
    assert!(store.admit_conversation(&lease).is_err());
    assert!(store.messages("chat").unwrap().is_empty());
    let (_dir, store, lease, run) = fixture();
    store.begin_conversation_run(&run, &lease).unwrap();
    store.admit_conversation(&lease).unwrap();
    store
        .commit_conversation_turn(&lease, "hello", "saved", &metadata(), None, true)
        .unwrap();
    store.claim_conversation_learning(&lease).unwrap();
    store.recover_conversations().unwrap();
    for _ in 0..3 {
        let saved = receipt(&store, &lease);
        assert_eq!(saved.state, InputState::Completed);
        assert_eq!(saved.learning, LearningState::Interrupted);
        assert!(store.claim_conversation_learning(&lease).is_err());
    }
    assert_eq!(store.messages("chat").unwrap().len(), 2);
}

#[test]
fn conversation_duplicate_identity_cannot_start_a_second_run_or_change_payload() {
    let (_dir, store, lease, run) = fixture();
    store.begin_conversation_run(&run, &lease).unwrap();
    let mut second = run.clone();
    second.id = uuid::Uuid::new_v4().to_string();
    let mut duplicate = lease.clone();
    duplicate.execution.run = second.id.clone();
    assert!(store.begin_conversation_run(&second, &duplicate).is_err());
    second.input = "changed".into();
    duplicate.payload_digest = format!("sha256:{:x}", Sha256::digest(second.input.as_bytes()));
    assert!(store.begin_conversation_run(&second, &duplicate).is_err());
    assert_eq!(store.runs("chat").unwrap().len(), 1);
    assert_eq!(
        receipt(&store, &lease).lease.payload_digest,
        lease.payload_digest
    );
    store
        .finish_conversation(&lease, &serde_json::json!({"cancelled":true}))
        .unwrap();
    assert_eq!(receipt(&store, &lease).state, InputState::Cancelled);
    assert!(store.admit_conversation(&lease).is_err());
}

#[test]
fn conversation_channel_revision_principal_and_group_scope_are_host_bound() {
    let (_dir, store, mut lease, run) = fixture();
    let mut binding = ChannelBinding {
        version: VERSION,
        id: "fixture-channel".into(),
        revision: 0,
        account: "account".into(),
        tenant: "tenant".into(),
        conversation: "remote-chat".into(),
        principal: "local-profile".into(),
        audience: Audience::Private,
        session: "chat".into(),
        memory_scope: lease.execution.memory_scope.clone(),
        enabled: true,
    };
    store.save_channel_binding(&binding, None).unwrap();
    lease.execution.source = binding.source(lease.input_key.clone());
    lease.source_key = "im:fixture-channel".into();
    lease.binding_revision = Some(0);
    let mut forged = lease.clone();
    if let SourceIdentity::Im { principal, .. } = &mut forged.execution.source {
        *principal = "stranger".into();
    }
    assert!(store.begin_conversation_run(&run, &forged).is_err());
    store.begin_conversation_run(&run, &lease).unwrap();
    store.admit_conversation(&lease).unwrap();
    let mut saved_lease = lease.clone();
    let mut saved_run = run.clone();
    saved_run.id = uuid::Uuid::new_v4().to_string();
    saved_lease.execution.run = saved_run.id.clone();
    saved_lease.input_key = "saved-before-revocation".into();
    saved_lease.execution.source = binding.source(saved_lease.input_key.clone());
    store
        .begin_conversation_run(&saved_run, &saved_lease)
        .unwrap();
    store.admit_conversation(&saved_lease).unwrap();
    store
        .commit_conversation_turn(
            &saved_lease,
            "hello",
            "retained reply",
            &metadata(),
            None,
            false,
        )
        .unwrap();
    store.claim_conversation_learning(&saved_lease).unwrap();
    binding.revision = 1;
    binding.enabled = false;
    store.save_channel_binding(&binding, Some(0)).unwrap();
    assert_eq!(receipt(&store, &lease).state, InputState::Cancelled);
    assert_eq!(receipt(&store, &saved_lease).state, InputState::Completed);
    assert_eq!(
        receipt(&store, &saved_lease).learning,
        LearningState::Interrupted
    );
    assert!(receipt(&store, &saved_lease).reply_message.is_some());
    assert_eq!(store.messages("chat").unwrap().len(), 2);
    assert!(store
        .finish_conversation(&lease, &serde_json::json!({}))
        .is_err());
    assert!(store
        .commit_conversation_turn(&lease, "hello", "stale", &metadata(), None, true)
        .is_err());
    assert!(store.save_channel_binding(&binding, Some(0)).is_err());
    binding.audience = Audience::Group;
    assert!(binding.validate().is_err());
    binding.memory_scope.kind = MemoryKind::Group;
    assert!(binding.validate().is_ok());
}
