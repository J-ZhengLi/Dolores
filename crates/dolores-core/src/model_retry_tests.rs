use crate::*;
use async_trait::async_trait;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

struct Transport {
    modes: std::sync::Mutex<Vec<bool>>,
    fail_buffered: bool,
}
impl Transport {
    fn reply(&self, buffered: bool) -> Result<AgentTurn, String> {
        let mut modes = self.modes.lock().unwrap();
        let n = modes.len();
        modes.push(buffered);
        if n == 1 {
            return Err("Interrupted fixture stream".into());
        }
        if buffered && self.fail_buffered {
            return Err("Buffered fixture timeout".into());
        }
        Ok(AgentTurn {
            content: "Public result".into(),
            calls: if n == 0 || n == 2 {
                vec![ToolCall {
                    id: format!("effect-{n}"),
                    name: "fixture_action".into(),
                    arguments: "{}".into(),
                }]
            } else {
                vec![]
            },
            usage: None,
            output_limit: false,
        })
    }
}
#[async_trait]
impl ModelProvider for Transport {
    fn descriptor(&self) -> PluginDescriptor {
        PluginDescriptor {
            id: "fixture",
            kind: "provider",
            api_version: 1,
        }
    }
    fn buffered_tool_retry(&self, e: &str) -> bool {
        e == "Interrupted fixture stream"
    }
    fn model_retry_delay(&self, e: &str) -> Option<std::time::Duration> {
        ["Interrupted fixture stream", "Buffered fixture timeout"]
            .contains(&e)
            .then_some(std::time::Duration::from_millis(1))
    }
    async fn stream(
        &self,
        _: Vec<Message>,
        _: mpsc::Sender<String>,
        _: CancellationToken,
    ) -> Result<(), String> {
        unreachable!()
    }
    async fn stream_tool_turn(
        &self,
        _: &[AgentMessage],
        _: &[ToolSpec],
        output: mpsc::Sender<String>,
        _: CancellationToken,
    ) -> Result<AgentTurn, String> {
        let turn = self.reply(false)?;
        output
            .send(turn.content.clone())
            .await
            .map_err(|_| "closed")?;
        Ok(turn)
    }
    async fn tool_turn(
        &self,
        _: &[AgentMessage],
        _: &[ToolSpec],
        _: CancellationToken,
    ) -> Result<AgentTurn, String> {
        self.reply(true)
    }
}
#[tokio::test]
async fn complete_response_recovery_is_visible_and_returns_to_streaming_after_failure() {
    for fail_buffered in [true, false] {
        let p = Transport {
            modes: Default::default(),
            fail_buffered,
        };
        let effect = Arc::new(Effect(AtomicUsize::new(0)));
        let (events, mut rx) = mpsc::channel(256);
        let reply = run_agent(
            &p,
            context(),
            &[effect.clone() as Arc<dyn ToolPlugin>],
            &Allow,
            events,
            CancellationToken::new(),
        )
        .await
        .unwrap();
        assert_eq!(
            *p.modes.lock().unwrap(),
            vec![false, false, true, !fail_buffered]
        );
        assert!(reply.pause.is_none());
        assert_eq!(
            effect.0.load(Ordering::SeqCst),
            if fail_buffered { 1 } else { 2 }
        );
        let mut complete_wait = false;
        while let Ok(event) = rx.try_recv() {
            if matches!(
                event,
                AgentEvent::ModelActivity {
                    phase: ModelActivity::WaitingComplete,
                    ..
                }
            ) {
                complete_wait = true;
            }
        }
        assert!(
            complete_wait,
            "Complete-response silence must have an explicit public phase"
        );
    }
}

struct Worker {
    calls: AtomicUsize,
    failures: usize,
    retry: bool,
}
#[async_trait]
impl ModelProvider for Worker {
    fn descriptor(&self) -> PluginDescriptor {
        PluginDescriptor {
            id: "fixture",
            kind: "provider",
            api_version: 1,
        }
    }
    fn model_retry_delay(&self, e: &str) -> Option<std::time::Duration> {
        (self.retry && e == "Transient fixture generation failure")
            .then_some(std::time::Duration::from_millis(1))
    }
    async fn stream(
        &self,
        _: Vec<Message>,
        _: mpsc::Sender<String>,
        _: CancellationToken,
    ) -> Result<(), String> {
        unreachable!()
    }
    async fn stream_tool_turn(
        &self,
        m: &[AgentMessage],
        _: &[ToolSpec],
        out: mpsc::Sender<String>,
        _: CancellationToken,
    ) -> Result<AgentTurn, String> {
        let n = self.calls.fetch_add(1, Ordering::SeqCst);
        assert!(
            !m.iter().any(|v| v.content.contains("Unfinished proposal")),
            "Failed response must not become executable context"
        );
        if n > 0 && n <= self.failures {
            assert_eq!(m.iter().filter(|v| v.role == "tool").count(), 1);
            out.send("Unfinished proposal".into()).await.unwrap();
            return Err("Transient fixture generation failure".into());
        }
        let content = if n == 0 {
            "One action"
        } else {
            "Verified complete"
        };
        out.send(content.into()).await.unwrap();
        Ok(AgentTurn {
            content: content.into(),
            calls: if n == 0 {
                vec![ToolCall {
                    id: "completed-once".into(),
                    name: "fixture_action".into(),
                    arguments: "{}".into(),
                }]
            } else {
                vec![]
            },
            usage: None,
            output_limit: false,
        })
    }
}
struct Effect(AtomicUsize);
#[async_trait]
impl ToolPlugin for Effect {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "fixture_action".into(),
            description: "Public fixture".into(),
            parameters: serde_json::json!({}),
        }
    }
    fn prepare(&self, c: &ToolCall) -> Result<ToolRequest, String> {
        Ok(ToolRequest {
            call_id: c.id.clone(),
            name: c.name.clone(),
            target: "public".into(),
            query: None,
            diff: None,
            command: None,
            mcp: None,
        })
    }
    async fn invoke(&self, _: &ToolRequest, _: CancellationToken) -> Result<String, String> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok("Completed effect evidence".into())
    }
}
struct Allow;
#[async_trait]
impl ToolApproval for Allow {
    async fn authorize(&self, _: &ToolRequest, _: CancellationToken) -> Result<bool, String> {
        Ok(true)
    }
}
fn context() -> Vec<Message> {
    vec![
        Message {
            role: Role::System,
            content: "Host instructions".into(),
            parts: vec![],
        },
        Message {
            role: Role::User,
            content: "Original task 世界".into(),
            parts: vec![],
        },
    ]
}

#[tokio::test]
async fn generation_retry_preserves_effects_partial_evidence_and_cumulative_attempts() {
    #[derive(Default)]
    struct RecordingPrompt(std::sync::Mutex<Vec<(usize, usize)>>);

    #[async_trait]
    impl StepPrompt for RecordingPrompt {
        fn check(&self) -> Result<(), String> {
            Ok(())
        }

        async fn prepare(
            &self,
            number: usize,
            step: usize,
            steering: &[conversation::InputOrigin],
            after_compaction: bool,
            _: CancellationToken,
        ) -> Result<PromptContribution, String> {
            assert!(steering.is_empty());
            assert!(!after_compaction);
            self.0.lock().unwrap().push((number, step));
            Ok(PromptContribution {
                system: String::new(),
                context: String::new(),
                tools: vec![],
            })
        }
    }

    for (failures, cap, expected_calls, paused) in [
        (1, None, 3, false),
        (9, None, 4, true),
        (9, Some(3), 3, true),
    ] {
        let p = Worker {
            calls: AtomicUsize::new(0),
            failures,
            retry: true,
        };
        let effect = Arc::new(Effect(AtomicUsize::new(0)));
        let budget = TaskBudget {
            model_calls: cap,
            ..Default::default()
        };
        let shared = Arc::new(SharedTaskBudget::new(budget));
        let (events, mut rx) = mpsc::channel(256);
        let prompt = RecordingPrompt::default();
        let reply = run_agent_with_step_prompt(
            &p,
            context(),
            &[effect.clone() as Arc<dyn ToolPlugin>],
            &Allow,
            events,
            CancellationToken::new(),
            budget,
            shared.clone(),
            false,
            Some(&prompt),
        )
        .await
        .unwrap();
        assert_eq!(p.calls.load(Ordering::SeqCst), expected_calls);
        assert_eq!(shared.usage().model_calls, expected_calls);
        assert_eq!(reply.summary.model_calls, expected_calls);
        assert_eq!(
            *prompt.0.lock().unwrap(),
            (1..=expected_calls)
                .map(|number| (number, number.min(2)))
                .collect::<Vec<_>>()
        );
        assert_eq!(
            effect.0.load(Ordering::SeqCst),
            1,
            "Completed action must never be replayed"
        );
        assert_eq!(reply.summary.tools.len(), 1);
        assert_eq!(reply.pause.is_some(), paused);
        if paused {
            assert!(reply.answer.contains("known totals are incomplete"));
        }
        assert!(reply
            .summary
            .steps
            .iter()
            .any(|s| s.text.contains("interrupted before tool dispatch")));
        let mut retries = 0;
        while let Ok(e) = rx.try_recv() {
            if matches!(e, AgentEvent::ModelRetry { .. }) {
                retries += 1;
            }
        }
        assert!(retries <= 2);
        assert!(retries > 0);
    }
}
#[tokio::test]
async fn stop_in_retry_wait_prevents_the_next_generation() {
    let p = Worker {
        calls: AtomicUsize::new(0),
        failures: 9,
        retry: true,
    };
    let effect = Arc::new(Effect(AtomicUsize::new(0)));
    let cancel = CancellationToken::new();
    let stop = cancel.clone();
    let (events, mut rx) = mpsc::channel(256);
    let listener = tokio::spawn(async move {
        while let Some(e) = rx.recv().await {
            if matches!(e, AgentEvent::ModelRetry { .. }) {
                stop.cancel();
                break;
            }
        }
    });
    assert!(run_agent(
        &p,
        context(),
        &[effect.clone() as Arc<dyn ToolPlugin>],
        &Allow,
        events,
        cancel
    )
    .await
    .err()
    .unwrap()
    .contains("stopped"));
    listener.await.unwrap();
    assert_eq!(p.calls.load(Ordering::SeqCst), 2);
    assert_eq!(effect.0.load(Ordering::SeqCst), 1);
}
#[tokio::test]
async fn unknown_adapter_failure_does_not_opt_into_retry() {
    let p = Worker {
        calls: AtomicUsize::new(0),
        failures: 9,
        retry: false,
    };
    let effect = Arc::new(Effect(AtomicUsize::new(0)));
    let (events, _receiver) = mpsc::channel(256);
    let result = run_agent(
        &p,
        context(),
        &[effect],
        &Allow,
        events,
        CancellationToken::new(),
    )
    .await;
    // Keep the consumer alive, as a real host does.
    assert!(result.is_err());
    assert_eq!(p.calls.load(Ordering::SeqCst), 2);
}
