use crate::*;
use async_trait::async_trait;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, Mutex,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

struct Provider {
    calls: AtomicUsize,
    repeated: bool,
    empty: bool,
    rejected_tokens: Mutex<u64>,
    window: u32,
    protocol_pressure: u64,
}
#[async_trait]
impl ModelProvider for Provider {
    fn descriptor(&self) -> PluginDescriptor {
        PluginDescriptor {
            id: "overflow",
            kind: "provider",
            api_version: 1,
        }
    }
    fn context_window_tokens(&self) -> Option<u32> {
        Some(self.window)
    }
    fn continuation_pressure_percent(&self) -> u64 {
        self.protocol_pressure
    }
    fn context_overflow(&self, error: &str) -> bool {
        error == "Confirmed fixture context overflow"
    }
    async fn stream(
        &self,
        _: Vec<Message>,
        _: mpsc::Sender<String>,
        _: CancellationToken,
    ) -> Result<(), String> {
        unreachable!()
    }
    async fn tool_turn(
        &self,
        m: &[AgentMessage],
        t: &[ToolSpec],
        _: CancellationToken,
    ) -> Result<AgentTurn, String> {
        let n = self.calls.fetch_add(1, Ordering::SeqCst);
        assert!(m
            .iter()
            .any(|m| m.content.contains("Exact original objective 世界")));
        let tokens = estimate_agent_tokens(m, t).unwrap();
        if self.empty || n == 1 {
            *self.rejected_tokens.lock().unwrap() = tokens;
            return Err("Confirmed fixture context overflow".into());
        }
        if n > 1 {
            assert!(
                tokens < *self.rejected_tokens.lock().unwrap(),
                "Never retry an unreduced rejected envelope"
            );
            if self.repeated {
                return Err("Confirmed fixture context overflow".into());
            }
        }
        Ok(AgentTurn {
            content: if n == 0 {
                String::new()
            } else {
                "Verified complete".into()
            },
            calls: if n == 0 {
                (0..8)
                    .map(|i| ToolCall {
                        id: format!("read-{i}"),
                        name: "read_text_file".into(),
                        arguments: format!(r#"{{"path":"file-{i}"}}"#),
                    })
                    .collect()
            } else {
                vec![]
            },
            usage: None,
            output_limit: false,
        })
    }
}
struct Read(AtomicUsize);
#[async_trait]
impl ToolPlugin for Read {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "read_text_file".into(),
            description: "Read public evidence".into(),
            parameters: serde_json::json!({}),
        }
    }
    fn prepare(&self, c: &ToolCall) -> Result<ToolRequest, String> {
        Ok(ToolRequest {
            call_id: c.id.clone(),
            name: c.name.clone(),
            target: c.arguments.clone(),
            query: None,
            diff: None,
            command: None,
            mcp: None,
        })
    }
    async fn invoke(&self, r: &ToolRequest, _: CancellationToken) -> Result<String, String> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(format!(
            "{} {}",
            r.call_id,
            "Public evidence 世界. ".repeat(650)
        ))
    }
}
struct Approval(AtomicUsize);
#[async_trait]
impl ToolApproval for Approval {
    fn context_recovery_available(&self) -> bool {
        true
    }
    async fn compact_context(
        &self,
        _: &[AgentMessage],
        _: CancellationToken,
    ) -> Result<Option<context_recovery::ContextCheckpoint>, String> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(Some(context_recovery::ContextCheckpoint {
            usage: None,
            decisions: vec!["Preserve scope".into()],
            progress: vec!["Evidence saved".into()],
            remaining: vec!["Verify result".into()],
        }))
    }
    async fn authorize(&self, _: &ToolRequest, _: CancellationToken) -> Result<bool, String> {
        Ok(true)
    }
}
#[tokio::test]
async fn confirmed_context_rejection_compacts_once_before_a_smaller_retry() {
    #[derive(Default)]
    struct RecoverySeries(Mutex<Vec<(usize, bool)>>);

    #[async_trait]
    impl StepPrompt for RecoverySeries {
        fn check(&self) -> Result<(), String> {
            Ok(())
        }

        async fn prepare(
            &self,
            number: usize,
            _: usize,
            _: &[conversation::InputOrigin],
            after_compaction: bool,
            _: CancellationToken,
        ) -> Result<PromptContribution, String> {
            self.0.lock().unwrap().push((number, after_compaction));
            Ok(PromptContribution {
                context: String::new(),
                system: String::new(),
                tools: vec![],
            })
        }
    }

    for (repeated, empty) in [(false, false), (true, false), (false, true)] {
        let provider = Provider {
            calls: AtomicUsize::new(0),
            repeated,
            empty,
            rejected_tokens: Mutex::new(0),
            window: 500000,
            protocol_pressure: 0,
        };
        let tool = Arc::new(Read(AtomicUsize::new(0)));
        let approval = Approval(AtomicUsize::new(0));
        let (events, _rx) = mpsc::channel(256);
        let plugins = [tool.clone() as Arc<dyn ToolPlugin>];
        let prompt = RecoverySeries::default();
        let budget = TaskBudget::default();
        let reply = run_agent_with_step_prompt(
            &provider,
            preview_context(vec![], "Exact original objective 世界").unwrap(),
            &plugins,
            &approval,
            events,
            CancellationToken::new(),
            budget,
            Arc::new(SharedTaskBudget::new(budget)),
            false,
            Some(&prompt),
        )
        .await
        .unwrap();
        assert_eq!(approval.0.load(Ordering::SeqCst), 1);
        assert_eq!(
            tool.0.load(Ordering::SeqCst),
            if empty { 0 } else { 8 },
            "Completed effects must never replay"
        );
        assert_eq!(
            provider.calls.load(Ordering::SeqCst),
            if empty { 1 } else { 3 }
        );
        assert_eq!(reply.pause.is_some(), repeated || empty);
        assert_eq!(reply.summary.model_calls, if empty { 2 } else { 4 });
        assert_eq!(
            *prompt.0.lock().unwrap(),
            if empty {
                vec![(1, false), (2, true)]
            } else {
                vec![(1, false), (2, false), (3, true)]
            }
        );
        if !repeated && !empty {
            assert_eq!(reply.answer, "Verified complete");
        }
    }
}

#[tokio::test]
async fn prepared_context_overflow_has_no_admission_or_provider_call() {
    struct OverflowPrompt(AtomicUsize);

    #[async_trait]
    impl StepPrompt for OverflowPrompt {
        fn check(&self) -> Result<(), String> {
            Ok(())
        }

        async fn prepare(
            &self,
            _: usize,
            _: usize,
            _: &[conversation::InputOrigin],
            _: bool,
            _: CancellationToken,
        ) -> Result<PromptContribution, String> {
            self.0.fetch_add(1, Ordering::SeqCst);
            Ok(PromptContribution {
                context: "世界".repeat(2500),
                system: String::new(),
                tools: vec![],
            })
        }

        async fn admit(&self, _: usize, _: CancellationToken) -> Result<(), String> {
            panic!("Oversized context must not reach native admission");
        }
    }

    let provider = Provider {
        calls: AtomicUsize::new(0),
        repeated: false,
        empty: false,
        rejected_tokens: Mutex::new(0),
        window: 4096,
        protocol_pressure: 0,
    };
    let prompt = OverflowPrompt(AtomicUsize::new(0));
    let budget = TaskBudget::default();
    let (events, _rx) = mpsc::channel(32);
    let reply = run_agent_with_step_prompt(
        &provider,
        preview_context(vec![], "Exact original objective 世界").unwrap(),
        &[Arc::new(Read(AtomicUsize::new(0)))],
        &Approval(AtomicUsize::new(0)),
        events,
        CancellationToken::new(),
        budget,
        Arc::new(SharedTaskBudget::new(budget)),
        false,
        Some(&prompt),
    )
    .await
    .unwrap();
    assert_eq!(prompt.0.load(Ordering::SeqCst), 1);
    assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
    assert!(reply.answer.contains("context allowance"));
}

#[tokio::test]
async fn policy_deferral_uses_no_recovery_budget_and_preserves_hard_limits() {
    use context_recovery::{CompactionPolicy, CompactionTrigger, ContextCapacity};
    struct Defer {
        triggers: Mutex<Vec<CompactionTrigger>>,
        extra: String,
    }

    #[async_trait]
    impl StepPrompt for Defer {
        fn check(&self) -> Result<(), String> {
            Ok(())
        }

        async fn prepare(
            &self,
            _: usize,
            _: usize,
            _: &[conversation::InputOrigin],
            _: bool,
            _: CancellationToken,
        ) -> Result<PromptContribution, String> {
            Ok(PromptContribution {
                context: self.extra.clone(),
                system: String::new(),
                tools: vec![],
            })
        }

        async fn compaction_policy(
            &self,
            trigger: CompactionTrigger,
            capacity: &ContextCapacity,
            pressure: u64,
            _: CancellationToken,
        ) -> Result<CompactionPolicy, String> {
            assert!(capacity.recovery_available && pressure >= 80);
            self.triggers.lock().unwrap().push(trigger);
            Ok(CompactionPolicy::Defer)
        }
    }

    for (protocol_pressure, window, extra_bytes, triggers) in [
        (
            85,
            500000,
            0,
            vec![
                CompactionTrigger::Pressure,
                CompactionTrigger::ContextOverflow,
            ],
        ),
        (100, 500000, 0, vec![CompactionTrigger::Pressure]),
        (85, 32768, 16 * 1024, vec![CompactionTrigger::Pressure]),
    ] {
        let provider = Provider {
            calls: AtomicUsize::new(0),
            repeated: false,
            empty: true,
            rejected_tokens: Mutex::new(0),
            window,
            protocol_pressure,
        };
        let approval = Approval(AtomicUsize::new(0));
        let policy = Defer {
            triggers: Default::default(),
            extra: "x".repeat(extra_bytes),
        };
        let budget = TaskBudget::default();
        let shared = Arc::new(SharedTaskBudget::new(budget));
        let (events, _rx) = mpsc::channel(32);
        let reply = run_agent_with_step_prompt(
            &provider,
            preview_context(vec![], "Exact original objective 世界").unwrap(),
            &[Arc::new(Read(AtomicUsize::new(0)))],
            &approval,
            events,
            CancellationToken::new(),
            budget,
            shared.clone(),
            false,
            Some(&policy),
        )
        .await
        .unwrap();
        assert_eq!(*policy.triggers.lock().unwrap(), triggers);
        assert_eq!(approval.0.load(Ordering::SeqCst), 0);
        assert_eq!(provider.calls.load(Ordering::SeqCst), triggers.len() - 1);
        assert_eq!(
            shared.usage().model_calls,
            triggers.len() - 1 + usize::from(extra_bytes != 0),
            "Composed request preparation counts toward the native budget"
        );
        let diagnostic = if extra_bytes == 0 {
            "plugin deferred"
        } else {
            "context allowance"
        };
        assert!(reply.pause.is_some() && reply.answer.contains(diagnostic));
    }
}
