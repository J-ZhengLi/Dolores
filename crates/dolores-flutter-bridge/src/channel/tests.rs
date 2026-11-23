use super::*;
use dolores_core::{MemoryDraft, SessionStore};
use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

fn event(account: &Account, message: &str, audience: &str, text: &str) -> Value {
    json!({"version":1, "channel":account.channel,"botId":account.bot_id,
        "fingerprint":account.fingerprint,"eventId":format!("event-{message}"),"messageId":message,
        "actor":{"kind":"user","id":"synthetic-principal"},
        "conversation":{"kind":audience,"id":"synthetic-chat"},"mentionedAccount":true,
        "at":"2026-11-24T00:00:00Z","text":text,
        "reply":{"messageId":message,"conversationId":"synthetic-chat","actorId":"synthetic-principal"}})
}

fn wait<T>(mut body: impl FnMut() -> Option<T>) -> T {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        if let Some(value) = body() {
            return value;
        }
        assert!(
            Instant::now() < deadline,
            "native text channel fixture timed out"
        );
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn finish(connector: &Connector<'_>, work: &PendingInput) {
    wait(|| {
        let receipt = connector.poll(work).unwrap();
        receipt["events"]
            .as_array()?
            .iter()
            .any(|event| event["type"] == "done")
            .then_some(())
    });
}

#[test]
fn connector_runs_native_turn_and_learning_once_and_keeps_scope_isolated() {
    let (engine, store, fixture, _directory) = crate::conversation_tests::fixture();
    store
        .save_memory_preference(
            None,
            &MemoryDraft {
                id: "fixture-desktop".into(),
                revision: None,
                title: "Style: desktop format".into(),
                text: "Desktop fixture uses a secret violet template".into(),
                enabled: true,
                origin: None,
            },
        )
        .unwrap();
    let account = Account {
        id: "native-account".into(),
        revision: 1,
        installation: "fixture-installation".into(),
        installation_revision: 1,
        channel: "feishu".into(),
        bot_id: "fixture-bot".into(),
        tenant: "fixture-tenant".into(),
        fingerprint: "c".repeat(64),
        enabled: true,
        allow_groups: true,
    };
    engine.store.save_channel_account(&account, None).unwrap();
    let lifetime = CancellationToken::new();
    let connector = Connector::new(&engine, account.clone(), lifetime.clone());
    let receive = |event| connector.accept(event, &CancellationToken::new()).unwrap();
    let private = event(
        &account,
        "first",
        "dm",
        "I prefer concise replies with one short example.",
    );
    assert_eq!(receive(private.clone())["accepted"], true);
    assert_eq!(receive(private.clone())["input"]["duplicate"], true);
    let first = connector.next_input().unwrap().unwrap();
    connector.start(&first).unwrap();
    finish(&connector, &first);
    let send = connector.claim_delivery().unwrap().unwrap();
    assert_eq!(send.intent.text, "Native Dolores reply");
    connector
        .settle_delivery(
            &send,
            &DeliveryOutcome::Accepted {
                message_id: Some("external-reply".into()),
            },
        )
        .unwrap();
    assert_eq!(receive(private)["input"]["duplicate"], true);
    assert!(connector.claim_delivery().unwrap().is_none());
    assert!(connector.next_input().unwrap().is_none());
    assert_eq!(fixture.calls.load(Ordering::SeqCst), 1);
    wait(|| {
        let memory = engine
            .store
            .session_memory_preferences(Some(&first.session))
            .unwrap();
        memory
            .into_iter()
            .find(|memory| memory.text.contains("one short example"))
    });
    assert_eq!(store.memory_preferences(None).unwrap().len(), 1);
    assert!(store
        .session_memory_preferences(Some(&first.session))
        .unwrap()
        .iter()
        .all(|item| item.id != "fixture-desktop"));
    let group = receive(event(&account, "group", "group", "hello"));
    let group_id = group["input"]["binding"].as_str().unwrap();
    let group_binding = store.channel_binding(group_id).unwrap().unwrap();
    assert!(engine
        .channel_share_profile_memory(group_id, group_binding.revision, true)
        .is_err());
    assert!(store
        .session_memory_preferences(Some(&group_binding.session))
        .unwrap()
        .is_empty());

    engine
        .channel_share_profile_memory(&first.binding, first.revision, true)
        .unwrap();
    let linked = store
        .session_memory_preferences(Some(&first.session))
        .unwrap();
    assert_eq!(linked.len(), 1);
    assert_eq!(linked[0].id, "fixture-desktop");
    engine
        .channel_share_profile_memory(&first.binding, first.revision + 1, false)
        .unwrap();
    let unlinked = store
        .session_memory_preferences(Some(&first.session))
        .unwrap();
    assert_eq!(unlinked.len(), 1);
    assert!(unlinked[0].text.contains("one short example"));
    lifetime.cancel();
    assert!(connector.next_input().unwrap().is_none());
    assert!(connector
        .accept(
            event(&account, "late", "dm", "late message"),
            &CancellationToken::new()
        )
        .is_err());
}

#[test]
fn channel_stop_requires_the_original_private_principal_and_exact_run() {
    let (engine, store, fixture, _) = crate::conversation_tests::fixture();
    let account = Account {
        id: "stop-fixture".into(),
        revision: 1,
        installation: "fixture".into(),
        installation_revision: 1,
        channel: "feishu".into(),
        bot_id: "bot".into(),
        tenant: "tenant".into(),
        fingerprint: "e".repeat(64),
        enabled: true,
        allow_groups: false,
    };
    store.save_channel_account(&account, None).unwrap();
    let lifetime = CancellationToken::new();
    let connector = Connector::new(&engine, account.clone(), lifetime.clone());
    let token = CancellationToken::new();
    fixture.waiting.store(true, Ordering::SeqCst);
    connector
        .accept(
            event(&account, "original", "dm", "A retained request"),
            &token,
        )
        .unwrap();
    let work = connector.next_input().unwrap().unwrap();
    let started = connector.start(&work).unwrap();
    let run = started["receipt"]["lease"]["execution"]["run"]
        .as_str()
        .unwrap();
    wait(|| (fixture.calls.load(Ordering::SeqCst) == 1).then_some(()));
    let mut stop = event(&account, "stop", "dm", &format!("/stop {run}"));
    stop["reply"]["parentId"] = json!("original");
    let mut forged = stop.clone();
    forged["actor"]["id"] = json!("different-principal");
    forged["reply"]["actorId"] = json!("different-principal");
    assert!(connector
        .accept(forged, &token)
        .unwrap_err()
        .contains("different principal"));
    let mut stale = stop.clone();
    stale["text"] = json!(format!("/stop {}", uuid::Uuid::new_v4()));
    assert!(connector
        .accept(stale, &token)
        .unwrap_err()
        .contains("earlier run"));
    assert_eq!(
        connector.accept(stop.clone(), &token).unwrap()["accepted"],
        true
    );
    finish(&connector, &work);
    assert_eq!(connector.accept(stop, &token).unwrap()["accepted"], true);
    assert_eq!(fixture.calls.load(Ordering::SeqCst), 1);
    assert!(connector.claim_delivery().unwrap().is_none());
}
