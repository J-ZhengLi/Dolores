use super::*;

struct RecoveringModel {
    attempts: [ToolCall; 2],
    expected_hint: &'static str,
}
#[async_trait]
impl ModelProvider for RecoveringModel {
    fn descriptor(&self) -> PluginDescriptor {
        PluginDescriptor {
            id: "test",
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
        let count = messages.iter().filter(|m| m.role == "tool").count();
        let calls = if let Some(mut next) = self.attempts.get(count).cloned() {
            next.id = format!("recover-{count}");
            if count == 1 {
                let feedback = &messages
                    .iter()
                    .rev()
                    .find(|m| m.role == "tool")
                    .unwrap()
                    .content;
                assert!(feedback.contains(self.expected_hint), "{feedback}");
            }
            vec![next]
        } else {
            vec![]
        };
        Ok(AgentTurn {
            output_limit: false,
            content: if calls.is_empty() {
                "Finished".into()
            } else {
                String::new()
            },
            calls,
            usage: None,
        })
    }
}
struct AllowEdit;
#[async_trait]
impl ToolApproval for AllowEdit {
    async fn authorize(&self, request: &ToolRequest, _: CancellationToken) -> Result<bool, String> {
        assert!(request.diff.as_ref().unwrap().contains("-before\n"));
        Ok(true)
    }
}
async fn recover(
    root: &Path,
    model: RecoveringModel,
    approval: &dyn ToolApproval,
) -> dolores_core::AgentReply {
    let context = vec![
        Message {
            parts: vec![],
            role: Role::System,
            content: "Local rules".into(),
        },
        Message {
            parts: vec![],
            role: Role::User,
            content: "Work on the note".into(),
        },
    ];
    let (events, _receiver) = mpsc::channel(32);
    dolores_core::run_agent(
        &model,
        context,
        &crate::folder_tools(root).unwrap(),
        approval,
        events,
        CancellationToken::new(),
    )
    .await
    .unwrap()
}
#[tokio::test]
async fn blocked_edit_returns_specific_safe_feedback_then_only_a_valid_reviewed_retry_can_write() {
    let root = tempfile::tempdir().unwrap();
    std::fs::write(root.path().join("note"), "before").unwrap();
    let model = RecoveringModel {
        attempts: [
            call("note", "wrong match", "after"),
            call("note", "before", "after"),
        ],
        expected_hint: "Exact old_text was not found.",
    };
    let result = recover(root.path(), model, &AllowEdit).await;
    assert_eq!(result.summary.model_calls, 3);
    assert_eq!(result.summary.tools[0].status, "blocked");
    assert!(result.summary.tools[0]
        .content
        .starts_with("Exact old_text was not found."));
    assert!(result.summary.tools[0].diff.is_none());
    assert_eq!(result.summary.tools[1].status, "edited");
    assert!(result.summary.tools[1].diff.is_some());
    assert_eq!(
        std::fs::read_to_string(root.path().join("note")).unwrap(),
        "after"
    );
}

struct AllowRead;
#[async_trait]
impl ToolApproval for AllowRead {
    async fn authorize(&self, request: &ToolRequest, _: CancellationToken) -> Result<bool, String> {
        assert_eq!(request.name, "read_text_file");
        assert_eq!(request.target, "src/note");
        Ok(true)
    }
}

#[tokio::test]
async fn read_failures_teach_valid_retries_without_disclosing_paths_or_file_existence() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("src")).unwrap();
    std::fs::write(root.path().join("src/note"), "世界").unwrap();
    std::fs::write(root.path().join(".env"), "private-data").unwrap();
    let read = |args: serde_json::Value| ToolCall {
        id: "read".into(),
        name: "read_text_file".into(),
        arguments: args.to_string(),
    };
    let mut generic = None;
    for (bad, status, expected_hint) in [
        (json!({"path":42}), "blocked", "string path"),
        (
            json!({"path":"src/note","end_line":2}),
            "blocked",
            "string path",
        ),
        (
            json!({"path":"src/note","start_line":1,"max_bytes":4}),
            "blocked",
            "one range",
        ),
        (
            json!({"path":"src/note","line_count":1}),
            "blocked",
            "start_line",
        ),
        (
            json!({"path":"src/note","start_line":1048578}),
            "blocked",
            "1048577",
        ),
        (
            json!({"path":"src/note","start_line":1,"line_count":121}),
            "blocked",
            "1–120",
        ),
        (
            json!({"path":"src/note","max_bytes":65537}),
            "blocked",
            "1–65536",
        ),
        (
            json!({"path":"src/note","start_line":2}),
            "error",
            "earlier",
        ),
        (
            json!({"path":"src/note","start_byte":1}),
            "error",
            "nextByte",
        ),
        (json!({"path":"missing-note"}), "blocked", "list_folder"),
        (json!({"path":".env"}), "blocked", "list_folder"),
        (json!({"path":"/work/src/note"}), "blocked", "list_folder"),
        (json!({"path":"src"}), "blocked", "list_folder"),
    ] {
        let model = RecoveringModel {
            attempts: [read(bad), read(json!({"path":"src/note"}))],
            expected_hint,
        };
        let result = recover(root.path(), model, &AllowRead).await;
        let [failure, retry] = result.summary.tools.as_slice() else {
            panic!("Expected one failure and one corrected read");
        };
        assert_eq!(failure.status, status);
        if expected_hint == "list_folder" {
            assert_eq!(
                &failure.content,
                generic.get_or_insert_with(|| failure.content.clone())
            );
            assert!(failure.content.contains("project-relative"));
            assert!(!failure.content.contains("missing-note"));
            assert!(!failure.content.contains("private-data"));
        }
        assert_eq!(retry.status, "read");
        assert_eq!(retry.content, "世界");
    }
}
