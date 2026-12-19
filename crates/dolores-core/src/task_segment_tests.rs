use crate::*;
use std::sync::{
    atomic::{AtomicBool, AtomicUsize, Ordering},
    Arc,
};
use tokio::sync::mpsc;
use tokio_util::sync::CancellationToken;

struct Worker(AtomicUsize);
#[async_trait::async_trait]
impl ModelProvider for Worker {
    fn descriptor(&self) -> PluginDescriptor {
        PluginDescriptor {
            id: "fixture",
            kind: "provider",
            api_version: 1,
        }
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
        _: &[ToolSpec],
        _: CancellationToken,
    ) -> Result<AgentTurn, String> {
        let n = self.0.fetch_add(1, Ordering::SeqCst);
        if n >= 24 {
            assert!(m
                .iter()
                .any(|m| m.content.contains("Preserve correction 世界")));
        }
        Ok(AgentTurn {
            content: String::new(),
            calls: vec![ToolCall {
                id: format!("call-{n}"),
                name: "read_text_file".into(),
                arguments: format!("{{\"path\":\"{n}\"}}"),
            }],
            usage: None,
            output_limit: false,
        })
    }
}
struct Tool(AtomicUsize);
#[async_trait::async_trait]
impl ToolPlugin for Tool {
    fn spec(&self) -> ToolSpec {
        ToolSpec {
            name: "read_text_file".into(),
            description: "Read".into(),
            parameters: serde_json::json!({}),
        }
    }
    fn prepare(&self, c: &ToolCall) -> Result<ToolRequest, String> {
        let args: serde_json::Value = serde_json::from_str(&c.arguments).unwrap();
        Ok(ToolRequest {
            call_id: c.id.clone(),
            name: c.name.clone(),
            target: args["path"].as_str().unwrap().into(),
            query: args["line_count"].as_u64().map(|n| format!("104:{n}")),
            diff: None,
            command: None,
            mcp: None,
        })
    }
    async fn invoke(&self, request: &ToolRequest, _: CancellationToken) -> Result<String, String> {
        self.0.fetch_add(1, Ordering::SeqCst);
        if let Some(query) = &request.query {
            let count: usize = query.strip_prefix("104:").unwrap().parse().unwrap();
            return Ok(serde_json::json!({
                "snapshot": "a".repeat(64), "startLine": 104, "lineCount": count,
                "text": "line\n".repeat(count)
            })
            .to_string());
        }
        Ok("Evidence".into())
    }
}

struct CoveredReads {
    turns: AtomicUsize,
    summaries: AtomicUsize,
    saves: AtomicUsize,
    result: Result<Option<context_recovery::ContextCheckpoint>, String>,
}

#[async_trait::async_trait]
impl ModelProvider for CoveredReads {
    fn descriptor(&self) -> PluginDescriptor {
        PluginDescriptor {
            id: "covered-reads",
            kind: "provider",
            api_version: 1,
        }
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
        _: &[ToolSpec],
        _: CancellationToken,
    ) -> Result<AgentTurn, String> {
        let n = self.turns.fetch_add(1, Ordering::SeqCst);
        assert!(m
            .iter()
            .any(|m| m.role == "user" && m.content.contains("Original task 世界")));
        if self.saves.load(Ordering::SeqCst) == 0 {
            assert_eq!(m.iter().filter(|m| m.role == "tool").count(), n);
        } else {
            assert!(m.iter().any(|m| m.content.contains("Verify the repair")));
        }
        Ok(AgentTurn {
            content: if n < 15 {
                String::new()
            } else {
                "Finished".into()
            },
            calls: if n < 15 {
                vec![ToolCall {
                    id: format!("page-{n}"),
                    name: "read_text_file".into(),
                    arguments:
                        serde_json::json!({"path":"src.js","start_line":104,"line_count":20-n})
                            .to_string(),
                }]
            } else {
                vec![]
            },
            usage: None,
            output_limit: false,
        })
    }
}

#[async_trait::async_trait]
impl ToolApproval for CoveredReads {
    fn task_segments_available(&self) -> bool {
        true
    }
    fn context_recovery_available(&self) -> bool {
        true
    }
    async fn compact_context(
        &self,
        m: &[AgentMessage],
        _: CancellationToken,
    ) -> Result<Option<context_recovery::ContextCheckpoint>, String> {
        // One original read followed by six fully covered, distinct ranges.
        assert_eq!(self.turns.load(Ordering::SeqCst), 7);
        assert_eq!(m.iter().filter(|m| m.role == "tool").count(), 7);
        assert_eq!(self.summaries.fetch_add(1, Ordering::SeqCst), 0);
        self.result.clone()
    }
    async fn save_task_segment(
        &self,
        summary: &AgentSummary,
        m: &[AgentMessage],
        _: CancellationToken,
    ) -> Result<(String, u32), String> {
        assert_eq!(self.turns.load(Ordering::SeqCst), 7);
        assert_eq!(summary.tools.len(), 7);
        assert!(m.iter().any(|m| m.content.contains("Verify the repair")));
        self.saves.fetch_add(1, Ordering::SeqCst);
        Ok(("fixture-run".into(), 1))
    }
    async fn authorize(&self, _: &ToolRequest, _: CancellationToken) -> Result<bool, String> {
        Ok(true)
    }
}

#[tokio::test]
async fn covered_ranges_refresh_once_when_automatic_and_continue_on_failed_summary() {
    let valid = context_recovery::ContextCheckpoint::parse(
        r#"{"decisions":["Keep constraints"],"progress":["Read source"],"remaining":["Verify the repair"]}"#
    ).unwrap();
    for (result, cap) in [
        (Ok(Some(valid.clone())), None),
        (Ok(None), None),
        (Err("Unavailable".into()), None),
        (Ok(Some(valid)), Some(25)),
    ] {
        let attempted = usize::from(cap.is_none());
        let saved = usize::from(attempted == 1 && matches!(result, Ok(Some(_))));
        let host = CoveredReads {
            turns: 0.into(),
            summaries: 0.into(),
            saves: 0.into(),
            result,
        };
        let tool = Arc::new(Tool(AtomicUsize::new(0)));
        let (tx, _rx) = mpsc::channel(256);
        let reply = run_agent_with_budget(
            &host,
            preview_context(vec![], "Original task 世界").unwrap(),
            &[tool.clone() as Arc<dyn ToolPlugin>],
            &host,
            tx,
            CancellationToken::new(),
            TaskBudget {
                model_calls: cap,
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(reply.pause, None);
        assert_eq!(host.summaries.load(Ordering::SeqCst), attempted);
        assert_eq!(host.saves.load(Ordering::SeqCst), saved);
        assert_eq!(reply.summary.model_calls, 16 + attempted);
        assert_eq!(tool.0.load(Ordering::SeqCst), 15);
        assert_eq!(
            reply.summary.tools.len() + reply.summary.archive.as_ref().map_or(0, |a| a.tool_count),
            15
        );
    }
}
struct Host {
    stop: bool,
    fail: bool,
    pending: AtomicBool,
    saves: AtomicUsize,
}

struct RepeatedRead {
    recover: bool,
    queued: bool,
}

#[async_trait::async_trait]
impl ModelProvider for RepeatedRead {
    fn descriptor(&self) -> PluginDescriptor {
        PluginDescriptor {
            id: "read-loop",
            kind: "provider",
            api_version: 1,
        }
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
        messages: &[AgentMessage],
        _: &[ToolSpec],
        _: CancellationToken,
    ) -> Result<AgentTurn, String> {
        let n = messages.iter().filter(|m| m.role == "tool").count();
        let status = &messages.last().unwrap().content;
        assert_eq!(messages.iter().filter(|m| m.role == "user").count(), 1);
        assert_eq!(
            status.contains("returned unchanged evidence"),
            (2..=7).contains(&n)
        );
        assert_eq!(status.contains("Change course now"), n == 7);
        assert!(n <= 8 && (n != 8 || self.recover));
        let request = |id: usize, path: &str| ToolCall {
            id: format!("item-{id}"),
            name: "read_text_file".into(),
            arguments: format!(r#"{{"path":"{path}"}}"#),
        };
        let mut calls = vec![];
        if n < 8 {
            calls.push(request(
                n,
                if n == 7 && self.recover {
                    "new"
                } else {
                    "same"
                },
            ));
            if n == 6 && self.queued {
                calls.push(request(n + 1, "must-not-run"));
            }
        }
        Ok(AgentTurn {
            content: if calls.is_empty() {
                "Finished".into()
            } else {
                String::new()
            },
            calls,
            usage: None,
            output_limit: false,
        })
    }
}

#[tokio::test]
async fn automatic_read_loop_warns_then_allows_one_change_of_course_only_between_batches() {
    for (recover, queued, capped, attempts) in [
        (true, false, false, 8),
        (false, false, false, 8),
        (true, true, false, 7),
        (true, false, true, 7),
    ] {
        let tool = Arc::new(Tool(AtomicUsize::new(0)));
        let host = Host {
            stop: false,
            fail: false,
            pending: AtomicBool::new(false),
            saves: AtomicUsize::new(0),
        };
        let (tx, _rx) = mpsc::channel(128);
        let reply = run_agent_with_budget(
            &RepeatedRead { recover, queued },
            preview_context(vec![], "Original task").unwrap(),
            &[tool.clone() as Arc<dyn ToolPlugin>],
            &host,
            tx,
            CancellationToken::new(),
            TaskBudget {
                tool_calls: capped.then_some(7),
                ..Default::default()
            },
        )
        .await
        .unwrap();
        assert_eq!(tool.0.load(Ordering::SeqCst), attempts);
        assert_eq!(reply.summary.tools.len(), attempts);
        assert_eq!(
            reply.pause,
            if recover && !queued && !capped {
                None
            } else {
                Some(PauseReason::NoProgress)
            }
        );
    }
}
#[async_trait::async_trait]
impl ToolApproval for Host {
    fn task_segments_available(&self) -> bool {
        true
    }
    fn context_recovery_available(&self) -> bool {
        true
    }
    async fn compact_context(
        &self,
        _: &[AgentMessage],
        _: CancellationToken,
    ) -> Result<Option<context_recovery::ContextCheckpoint>, String> {
        panic!("Evidence pagination must not compact a mostly empty model context")
    }
    fn take_steering(&self) -> Result<Vec<SteeringInput>, String> {
        Ok(if self.pending.swap(false, Ordering::SeqCst) {
            vec![SteeringInput {
                text: "Preserve correction 世界".into(),
                skills: vec![],
                origin: None,
            }]
        } else {
            vec![]
        })
    }
    async fn save_task_segment(
        &self,
        _: &AgentSummary,
        _: &[AgentMessage],
        c: CancellationToken,
    ) -> Result<(String, u32), String> {
        self.pending.store(true, Ordering::SeqCst);
        let n = self.saves.fetch_add(1, Ordering::SeqCst) + 1;
        if self.stop {
            c.cancel();
        }
        if self.fail {
            return Err("Fixture checkpoint storage failed".into());
        }
        Ok(("fixture-run".into(), n as u32))
    }
    async fn authorize(&self, _: &ToolRequest, _: CancellationToken) -> Result<bool, String> {
        Ok(true)
    }
}
#[tokio::test]
async fn rolling_honors_cumulative_caps_stop_storage_failure_and_mid_maintenance_steering() {
    for (stop, fail) in [(false, false), (true, false), (false, true)] {
        let provider = Worker(AtomicUsize::new(0));
        let tool = Arc::new(Tool(AtomicUsize::new(0)));
        let host = Host {
            stop,
            fail,
            pending: AtomicBool::new(false),
            saves: AtomicUsize::new(0),
        };
        let budget = TaskBudget {
            model_calls: Some(60),
            tool_calls: Some(100),
            ..Default::default()
        };
        let shared = Arc::new(SharedTaskBudget::new(budget));
        let (tx, _rx) = mpsc::channel(1024);
        let result = run_agent_with_shared_budget(
            &provider,
            preview_context(vec![], "Original task").unwrap(),
            &[tool.clone() as Arc<dyn ToolPlugin>],
            &host,
            tx,
            CancellationToken::new(),
            budget,
            shared.clone(),
            false,
        )
        .await;
        if stop {
            assert!(result.err().unwrap().contains("stopped"));
            assert_eq!(provider.0.load(Ordering::SeqCst), 24);
        } else if fail {
            let reply = result.unwrap();
            assert_eq!(reply.pause, Some(PauseReason::Checkpoint));
            assert!(reply.answer.contains("storage failed"));
            assert_eq!(provider.0.load(Ordering::SeqCst), 24);
            assert_eq!(reply.summary.tools.len(), 24);
        } else {
            let reply = result.unwrap();
            assert!(reply.pause.is_some());
            assert_eq!(shared.usage().model_calls, 60);
            assert_eq!(reply.summary.model_calls, 60);
            assert!(reply.summary.archive.is_some());
        }
        assert!(host.saves.load(Ordering::SeqCst) > 0);
    }
}
