use super::*;
use dolores_core::{ConnectionPreferences, ModelProvider, RequestSettings};

#[test]
fn reasoning_continuation_uses_memory_pressure_instead_of_a_sixteen_call_ceiling() {
    let provider = provider("http://127.0.0.1:1/v1".into());
    for n in 0..20 {
        provider
            .remember_reasoning(
                &AgentTurn {
                    content: String::new(),
                    calls: vec![ToolCall {
                        id: format!("step-{n}"),
                        name: "read_text_file".into(),
                        arguments: "{}".into(),
                    }],
                    usage: None,
                    output_limit: false,
                },
                Some("Reasoning fixture".into()),
            )
            .unwrap();
    }
    assert_eq!(provider.reasoning.lock().unwrap().len(), 20);
    assert!(provider.continuation_pressure_percent() < 80);
    provider
        .remember_reasoning(
            &AgentTurn {
                content: String::new(),
                calls: vec![ToolCall {
                    id: "large".into(),
                    name: "read_text_file".into(),
                    arguments: "{}".into(),
                }],
                usage: None,
                output_limit: false,
            },
            Some("x".repeat(600_000)),
        )
        .unwrap();
    assert!(provider.continuation_pressure_percent() >= 80);
    let child_settings = RequestSettings {
        max_output_tokens: Some(48),
        timeout_seconds: 30,
        ..provider.settings
    };
    let child = provider.with_generation_settings(child_settings).unwrap();
    assert_eq!(child.request_settings(), Some(child_settings));
    assert_eq!(
        child.context_window_tokens(),
        provider.context_window_tokens()
    );
    assert_eq!(child.continuation_pressure_percent(), 0);
    assert!(provider.continuation_pressure_percent() >= 80);
    let mut large_window = provider.clone();
    large_window.context_window = Some(500000);
    assert!(
        large_window.continuation_pressure_percent() < 40,
        "The same private reasoning must use the selected window, not a fixed cache threshold"
    );
    // A compacted public context has no previous protocol calls and releases
    // old private reasoning before the next task request.
    provider.wire_agent_messages(&[]).unwrap();
    assert_eq!(provider.continuation_pressure_percent(), 0);
}

#[tokio::test]
async fn long_reasoning_is_preserved_for_followup_without_entering_public_text() {
    let reasoning = "thinking ".repeat(22000);
    let frames: Vec<_> = reasoning
        .as_bytes()
        .chunks(4096)
        .map(|part| {
            delta(
                json!({"reasoning_content":std::str::from_utf8(part).unwrap()}),
                Value::Null,
            )
        })
        .chain([delta(
            json!({"tool_calls":[call(0,"one","read_text_file","{\"path\":\"a.txt\"}")]}),
            json!("tool_calls"),
        )])
        .collect();
    let (base_url, server) = crate::tests::sequence_server(vec![
        wire(&frames, true),
        wire(&[delta(json!({"content":"done"}), json!("stop"))], true),
    ])
    .await;
    let provider = provider(base_url);
    let initial = [AgentMessage {
        role: "user".into(),
        content: "Read".into(),
        parts: vec![],
        calls: vec![],
        call_id: None,
    }];
    let (tx, mut rx) = mpsc::channel(8);
    let turn = provider
        .stream_tool_turn(&initial, &[], tx, CancellationToken::new())
        .await
        .unwrap();
    assert!(rx.recv().await.is_none());
    let followup = [
        initial[0].clone(),
        AgentMessage {
            role: "assistant".into(),
            content: turn.content,
            parts: vec![],
            calls: turn.calls,
            call_id: None,
        },
        AgentMessage {
            role: "tool".into(),
            content: "text".into(),
            parts: vec![],
            calls: vec![],
            call_id: Some("one".into()),
        },
    ];
    let (tx, _rx) = mpsc::channel(8);
    provider
        .stream_tool_turn(&followup, &[], tx, CancellationToken::new())
        .await
        .unwrap();
    let requests = server.await.unwrap();
    let bodies: Vec<Value> = requests
        .lines()
        .filter(|l| l.starts_with('{'))
        .map(|l| serde_json::from_str(l).unwrap())
        .collect();
    assert_eq!(bodies[1]["messages"][1]["reasoning_content"], reasoning);
    assert!(bodies[1].get("max_tokens").is_none());
}

fn delta(value: Value, finish: Value) -> Value {
    json!({"choices":[{"index":0,"delta":value,"finish_reason":finish}]})
}
fn call(index: usize, id: &str, name: &str, arguments: &str) -> Value {
    json!({"index":index,"id":id,"type":"function","function":{"name":name,"arguments":arguments}})
}
fn wire(frames: &[Value], done: bool) -> String {
    let mut wire = frames
        .iter()
        .map(|v| format!("data: {v}\r\n\r\n"))
        .collect::<String>();
    if done {
        wire.push_str("data: [DONE]\n\n");
    }
    format!("HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{wire}", wire.len())
}
fn provider(base_url: String) -> OpenAiProvider {
    OpenAiProvider::new(
        &ConnectionPreferences {
            base_url,
            model: "fixture".into(),
        },
        String::new(),
    )
    .unwrap()
}

#[tokio::test]
async fn coding_check_requires_a_streamed_call_and_the_result_from_the_followup() {
    let tool = |args: &str| {
        wire(
            &[delta(
                json!({"tool_calls":[call(0,"sample-id","lookup_sample",args)]}),
                json!("tool_calls"),
            )],
            true,
        )
    };
    let text = |content: &str| wire(&[delta(json!({"content":content}), json!("stop"))], true);
    let valid = tool(r#"{"color":"blue"}"#);
    for (responses, expected) in [
        (vec![valid.clone(), text("BIRCH-27")], ""),
        (vec![text("BIRCH-27")], "no tool"),
        (vec![tool(r#"{"color":"red"}"#)], "incorrect"),
        (vec![tool("{")], "Invalid tool arguments"),
        (vec![valid.clone(), text("PRIVATE_REPLY")], "follow-up"),
        (vec![valid.clone(), valid.clone()], "follow-up"),
        (
            vec![wire(
                &[delta(json!({"content":"PRIVATE_REPLY"}), Value::Null)],
                false,
            )],
            "complete tool stream",
        ),
        (
            vec![
                "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    .into(),
            ],
            "API key",
        ),
    ] {
        let count = responses.len();
        let (base, server) = crate::tests::sequence_server(responses).await;
        let result = provider(base)
            .check_coding_tools(CancellationToken::new())
            .await;
        if expected.is_empty() {
            result.unwrap();
        } else {
            let error = result.unwrap_err();
            assert!(
                error.contains(expected) && !error.contains("PRIVATE_REPLY"),
                "{error}"
            );
        }
        let requests = tokio::time::timeout(Duration::from_secs(3), server)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(requests.matches("POST ").count(), count);
        for (index, request) in requests.split("\nREQUEST\n").enumerate() {
            let body: Value =
                serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
            assert_eq!(body["stream"], true);
            assert_eq!(body["max_tokens"], 256);
            assert!(body.get("stream_options").is_none());
            assert_eq!(body["tools"].as_array().unwrap().len(), 1);
            assert_eq!(body["tools"][0]["function"]["name"], "lookup_sample");
            if index == 0 {
                assert_eq!(body["messages"].as_array().unwrap().len(), 1);
                assert!(!request.contains("BIRCH-27"));
            } else {
                assert_eq!(body["messages"][2]["tool_call_id"], "sample-id");
                assert!(request.contains("BIRCH-27"));
            }
        }
    }
}

#[tokio::test]
async fn telemetry_measures_decoded_work_and_never_retains_private_stream_text() {
    let private = "PRIVATE_THINKING 世界";
    let response = wire(
        &[
            delta(json!({"reasoning_content":private}), Value::Null),
            delta(
                json!({"content":"public","tool_calls":[call(0,"one","read_text_file",r#"{"path":"private.txt"}"#)]}),
                json!("tool_calls"),
            ),
        ],
        true,
    );
    let wire_bytes = response.split_once("\r\n\r\n").unwrap().1.len();
    let (url, server) = crate::tests::sequence_server(vec![response]).await;
    let diagnostics = dolores_core::StreamDiagnostics::default();
    let (text, _texts) = mpsc::channel(8);
    let (activity, _) = mpsc::channel(8);
    let (thinking, _) = mpsc::channel(8);
    let turn = provider(url)
        .stream_tool_turn_with_diagnostics(
            &[],
            &[],
            text,
            activity,
            thinking,
            diagnostics.clone(),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(turn.calls.len(), 1);
    let data = diagnostics.lock().unwrap().clone().unwrap();
    assert_eq!(data.wire_bytes, wire_bytes as u64);
    assert_eq!(data.events, 3);
    assert_eq!(data.reasoning_bytes, private.len());
    assert_eq!(data.content_bytes, 6);
    assert!(
        data.tool_bytes > 0 && data.connected && data.finished && data.last_activity_ms.is_some()
    );
    assert_eq!(data.incomplete_call, Some(false));
    let encoded = serde_json::to_string(&data).unwrap();
    assert!(
        !encoded.contains("PRIVATE")
            && !encoded.contains("private.txt")
            && !encoded.contains("public")
    );
    server.await.unwrap();
}

#[tokio::test]
async fn telemetry_preserves_incomplete_call_counts_on_failed_streams_and_is_request_scoped() {
    let response = wire(
        &[delta(
            json!({"content":"usable","tool_calls":[call(0,"one","read_text_file",r#"{"path":"#)]}),
            Value::Null,
        )],
        false,
    );
    let (url, server) = crate::tests::sequence_server(vec![response]).await;
    let diagnostics = dolores_core::StreamDiagnostics::default();
    let (text, _texts) = mpsc::channel(8);
    let (activity, _) = mpsc::channel(8);
    let (thinking, _) = mpsc::channel(8);
    assert!(provider(url)
        .stream_tool_turn_with_diagnostics(
            &[],
            &[],
            text,
            activity,
            thinking,
            diagnostics.clone(),
            CancellationToken::new()
        )
        .await
        .is_err());
    let data = diagnostics.lock().unwrap().clone().unwrap();
    assert_eq!(data.incomplete_call, Some(true));
    assert!(!data.finished);
    assert_eq!(data.content_bytes, 6);
    assert!(data.wire_bytes > 0);
    assert!(dolores_core::StreamDiagnostics::default()
        .lock()
        .unwrap()
        .is_none());
    server.await.unwrap();
}

#[tokio::test]
async fn active_reasoning_stream_outlives_the_inactivity_allowance() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut request = Vec::new();
        loop {
            let mut buf = [0; 4096];
            let n = socket.read(&mut buf).await.unwrap();
            request.extend_from_slice(&buf[..n]);
            if let Some(i) = request.windows(4).position(|w| w == b"\r\n\r\n") {
                let length = String::from_utf8_lossy(&request[..i])
                    .lines()
                    .find_map(|l| {
                        l.to_lowercase()
                            .strip_prefix("content-length: ")
                            .map(|v| v.parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                if request.len() >= i + 4 + length {
                    break;
                }
            }
        }
        socket
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
            )
            .await
            .unwrap();
        for frame in [
            delta(json!({"reasoning_content":"Plan the scene."}), Value::Null),
            delta(
                json!({"reasoning_content":" Check keyboard input."}),
                Value::Null,
            ),
            delta(json!({"content":"Done"}), json!("stop")),
        ] {
            if socket
                .write_all(format!("data: {frame}\n\n").as_bytes())
                .await
                .is_err()
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(600)).await;
        }
        let _ = socket.write_all(b"data: [DONE]\n\n").await;
    });
    let model = OpenAiProvider::with_settings(
        &ConnectionPreferences {
            base_url: endpoint,
            model: "fixture".into(),
        },
        String::new(),
        RequestSettings {
            timeout_seconds: 1,
            ..Default::default()
        },
    )
    .unwrap();
    let (text, mut texts) = mpsc::channel(8);
    let (activity, _activities) = mpsc::channel(8);
    let (thinking, mut thoughts) = mpsc::channel(8);
    let result = model
        .stream_tool_turn_with_thinking(
            &[],
            &[],
            text,
            activity,
            thinking,
            CancellationToken::new(),
        )
        .await;
    server.await.unwrap();
    assert_eq!(
        result.unwrap().content,
        "Done",
        "Progress must reset inactivity, rather than spend an absolute response deadline"
    );
    assert_eq!(texts.recv().await.as_deref(), Some("Done"));
    let mut preview = String::new();
    while let Some(text) = thoughts.recv().await {
        preview = text;
    }
    assert_eq!(preview, "Plan the scene. Check keyboard input.");
}

#[tokio::test]
async fn tool_reasoning_is_returned_exactly_but_never_emitted_and_new_runs_clear_it() {
    let secret = "PRIVATE_REASONING_SENTINEL 世界";
    let response = wire(
        &[
            delta(json!({"reasoning_content":secret}), Value::Null),
            delta(
                json!({"content":"Inspect file","tool_calls":[call(0,"read-1","read_text_file",r#"{"path":"game.html"}"#)]}),
                json!("tool_calls"),
            ),
        ],
        true,
    );
    let (url, _) = crate::tests::sequence_server(vec![response]).await;
    let provider = provider(url);
    let input = vec![dolores_core::AgentMessage {
        role: "user".into(),
        content: "Inspect".into(),
        parts: vec![],
        calls: vec![],
        call_id: None,
    }];
    let (tx, mut rx) = mpsc::channel(8);
    let turn = provider
        .stream_tool_turn(&input, &[], tx, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(rx.recv().await.unwrap(), "Inspect file");
    assert!(rx.recv().await.is_none());
    let message = dolores_core::AgentMessage {
        role: "assistant".into(),
        content: turn.content.clone(),
        parts: vec![],
        calls: turn.calls.clone(),
        call_id: None,
    };
    let wire = provider
        .wire_agent_messages(std::slice::from_ref(&message))
        .unwrap();
    assert_eq!(wire[0]["reasoning_content"], secret);
    assert!(!json!({"content":turn.content,"calls":turn.calls})
        .to_string()
        .contains(secret));
    let mut changed = message.clone();
    changed.calls[0].arguments = r#"{"path":"different.html"}"#.into();
    assert!(provider.wire_agent_messages(&[changed]).unwrap()[0]
        .get("reasoning_content")
        .is_none());
    provider.wire_agent_messages(&input).unwrap();
    assert!(provider.wire_agent_messages(&[message]).unwrap()[0]
        .get("reasoning_content")
        .is_none());
}

#[tokio::test]
async fn reasoning_activity_arrives_before_completion_without_private_text_and_stop_is_prompt() {
    use dolores_core::ModelActivity;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let endpoint = format!("http://{}/v1", listener.local_addr().unwrap());
    let (release, gate) = tokio::sync::oneshot::channel::<()>();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut bytes = vec![];
        loop {
            let mut buf = [0; 4096];
            let n = socket.read(&mut buf).await.unwrap();
            bytes.extend_from_slice(&buf[..n]);
            if let Some(i) = bytes.windows(4).position(|p| p == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&bytes[..i]);
                let length = headers
                    .lines()
                    .find_map(|s| {
                        s.to_lowercase()
                            .strip_prefix("content-length: ")
                            .map(|n| n.parse::<usize>().unwrap())
                    })
                    .unwrap_or(0);
                if bytes.len() >= i + 4 + length {
                    break;
                }
            }
        }
        socket
            .write_all(
                b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n",
            )
            .await
            .unwrap();
        socket
            .write_all(
                format!(
                    "data: {}\n\n",
                    delta(
                        json!({"reasoning_content":"PRIVATE_REASONING_SENTINEL"}),
                        Value::Null
                    )
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        let _ = gate.await;
    });
    let (text, mut texts) = mpsc::channel(8);
    let (activity, mut activities) = mpsc::channel(8);
    let cancel = CancellationToken::new();
    let stopped = cancel.clone();
    let task = tokio::spawn(async move {
        provider(endpoint)
            .stream_tool_turn_with_activity(&[], &[], text, activity, stopped)
            .await
    });
    assert_eq!(
        tokio::time::timeout(Duration::from_secs(2), activities.recv())
            .await
            .unwrap(),
        Some(ModelActivity::Reasoning)
    );
    assert!(texts.try_recv().is_err());
    assert!(!task.is_finished());
    cancel.cancel();
    assert!(tokio::time::timeout(Duration::from_secs(1), task)
        .await
        .unwrap()
        .unwrap()
        .err()
        .unwrap()
        .contains("stopped"));
    let _ = release.send(());
    server.await.unwrap();
}

#[tokio::test]
async fn bounded_reasoning_and_html_survive_large_fragmented_transport() {
    // Normal one-character deltas repeat provider metadata thousands of times.
    // Their HTTP size must not become a second, smaller output allowance.
    let mut frames = Vec::new();
    for _ in 0..12_000 {
        let mut frame = delta(json!({"reasoning_content":"x"}), Value::Null);
        frame["id"] = json!("chatcmpl-fragmented-provider-response");
        frame["object"] = json!("chat.completion.chunk");
        frame["model"] = json!("reasoning-model-with-small-token-deltas");
        frame["created"] = json!(1_700_000_000);
        frames.push(frame);
    }
    let arguments = json!({"path":"game.html","content":"<!doctype html><canvas></canvas><script>let x=1;</script>"}).to_string();
    frames.push(delta(
        json!({"tool_calls":[call(0,"game","create_text_file",&arguments)]}),
        json!("tool_calls"),
    ));
    let response = wire(&frames, true);
    assert!(response.len() > 2 * 1024 * 1024);
    let (url, server) = crate::tests::sequence_server(vec![response]).await;
    let (tx, _rx) = mpsc::channel(8);
    let turn = provider(url)
        .stream_tool_turn(&[], &[], tx, CancellationToken::new())
        .await
        .expect(
            "valid bounded reasoning and a small complete HTML call must survive metadata overhead",
        );
    assert_eq!(turn.calls[0].arguments, arguments);
    assert!(turn.content.is_empty());
    server.await.unwrap();
}

#[tokio::test]
async fn valid_html_tool_arguments_survive_many_small_stream_events() {
    let html = format!(
        "<!doctype html><html><body><script>{}</script></body></html>",
        "let x=1;\n".repeat(650)
    );
    assert!(html.len() < dolores_core::MAX_TOOL_BYTES);
    let arguments = json!({"path":"game.html","content":html}).to_string();
    let mut frames = vec![delta(
        json!({"tool_calls":[call(0,"html-file","create_text_file","")]}),
        Value::Null,
    )];
    for character in arguments.chars() {
        frames.push(delta(
            json!({"tool_calls":[{"index":0,"function":{"arguments":character.to_string()}}]}),
            Value::Null,
        ));
    }
    frames.push(delta(json!({}), json!("tool_calls")));
    frames.push(json!({"choices":[],"usage":{"completion_tokens":6000}}));
    assert!(frames.len() > 4096);
    let response = wire(&frames, true);
    assert!(response.len() < 2 * 1024 * 1024);
    let (base_url, server) = crate::tests::sequence_server(vec![response]).await;
    let (sender, _receiver) = mpsc::channel(8);
    let result = provider(base_url)
        .stream_tool_turn(&[], &[], sender, CancellationToken::new())
        .await;
    let requests = server.await.unwrap();
    assert_eq!(requests.split("\nREQUEST\n").count(), 1);
    let turn = result
        .expect("a bounded HTML file must not fail because its provider uses small SSE events");
    assert_eq!(turn.calls.len(), 1);
    assert_eq!(turn.calls[0].arguments, arguments);
    assert_eq!(turn.usage.unwrap().output_tokens, Some(6000));
}

#[test]
fn large_fragmented_file_json_survives_but_other_tools_and_overflow_remain_bounded() {
    let arguments = json!({"path":"main.js","content":"世界\\\"\r\n".repeat(900)}).to_string();
    assert!(arguments.len() > 4096);
    for name in [
        "create_text_file",
        "edit_text_file",
        "run_command",
        "mcp_tool_test_echo",
    ] {
        let mut assembly = Assembly::default();
        assembly
            .push(delta(
                json!({"tool_calls":[call(0,"one",name,"")]}),
                Value::Null,
            ))
            .unwrap();
        let mut part = String::new();
        for c in arguments.chars() {
            part.push(c);
            if part.len() >= 73 {
                assembly
                    .push(delta(
                        json!({"tool_calls":[{"index":0,"function":{"arguments":part}}]}),
                        Value::Null,
                    ))
                    .unwrap();
                part.clear();
            }
        }
        assembly
            .push(delta(
                json!({"tool_calls":[{"index":0,"function":{"arguments":part}}]}),
                json!("tool_calls"),
            ))
            .unwrap();
        let result = assembly.complete(Duration::ZERO);
        if matches!(name, "create_text_file" | "edit_text_file" | "run_command") {
            assert_eq!(result.unwrap().calls[0].arguments, arguments);
        } else {
            assert!(result.is_err());
        }
    }
    let mut assembly = Assembly::default();
    assert!(assembly.push(delta(json!({"tool_calls":[call(0,"one","create_text_file",&"x".repeat(MAX_FILE_ARGUMENT_BYTES+1))]}),Value::Null)).is_err());
    let mut assembly = Assembly::default();
    assembly
        .push(delta(
            json!({"tool_calls":[call(0,"one","run_command",&"x".repeat(32*1024+1))]}),
            json!("tool_calls"),
        ))
        .unwrap();
    assert!(assembly.complete(Duration::ZERO).is_err());
}

#[tokio::test]
async fn output_limit_keeps_final_text_usage_and_never_returns_partial_calls() {
    for call_parts in [
        Value::Null,
        json!([call(0, "unfinished", "create_text_file", "{\"path\":")]),
    ] {
        let frames = [
            delta(
                json!({"content":"saved 世界", "tool_calls":call_parts}),
                json!("length"),
            ),
            json!({"choices":[],"usage":{"prompt_tokens":11,"completion_tokens":64}}),
        ];
        let (endpoint, server) = crate::tests::sequence_server(vec![wire(&frames, true)]).await;
        let (output, mut receiver) = mpsc::channel(32);
        let turn = provider(endpoint)
            .stream_tool_turn(&[], &[], output, CancellationToken::new())
            .await
            .unwrap();
        assert!(turn.output_limit);
        assert!(turn.calls.is_empty());
        assert_eq!(turn.content, "saved 世界");
        assert_eq!(receiver.recv().await.unwrap(), turn.content);
        assert_eq!(turn.usage.unwrap().output_tokens, Some(64));
        server.await.unwrap();
    }
}

#[test]
fn fragmented_unicode_and_interleaved_calls_assemble_by_index() {
    let frames = [
        delta(
            json!({"content":"I will read 世界. ","tool_calls":[call(1,"two","search_text","{\"query\":\""),call(0,"one","read_text_file","{\"path\":")]}),
            Value::Null,
        ),
        delta(
            json!({"tool_calls":[{"index":0,"function":{"arguments":"\"readme.txt\"}"}},{"index":1,"function":{"arguments":"世界\",\"path\":\".\"}"}}]}),
            json!("tool_calls"),
        ),
        json!({"choices":[],"usage":{"prompt_tokens":0,"completion_tokens":5}}),
    ];
    let data = frames
        .iter()
        .map(|v| format!("data: {v}\r\n\r\n"))
        .collect::<String>();
    let mut decoder = SseDecoder::default();
    let mut assembly = Assembly::default();
    let mut text = String::new();
    for byte in data.bytes() {
        for frame in decoder.push(&[byte]).unwrap() {
            text.push_str(
                &assembly
                    .push(serde_json::from_str(&frame).unwrap())
                    .unwrap(),
            );
        }
    }
    let turn = assembly.complete(Duration::ZERO).unwrap();
    assert_eq!(turn.content, text);
    assert_eq!(turn.calls[0].id, "one");
    assert_eq!(turn.calls[1].arguments, r#"{"query":"世界","path":"."}"#);
    assert_eq!(turn.usage.unwrap().input_tokens, Some(0));
}

#[test]
fn incomplete_malformed_and_over_budget_calls_never_complete() {
    for frames in [
        vec![delta(
            json!({"tool_calls":[call(0,"one","read_text_file","{\"path\":")] }),
            Value::Null,
        )],
        vec![delta(
            json!({"tool_calls":[call(0,"one","read_text_file","{")] }),
            json!("tool_calls"),
        )],
        vec![delta(
            json!({"tool_calls":[{"index":-1,"id":"one","type":"function","function":{"name":"read_text_file","arguments":"{}"}}] }),
            json!("tool_calls"),
        )],
        vec![delta(
            json!({"tool_calls":[{"index":"1","id":"one","type":"function","function":{"name":"read_text_file","arguments":"{}"}}] }),
            json!("tool_calls"),
        )],
        vec![delta(
            json!({"tool_calls":[call(0,"one","read_text_file",&"x".repeat(4097))] }),
            json!("tool_calls"),
        )],
        vec![delta(
            json!({"tool_calls":[call(0,&"x".repeat(129),"read_text_file","{}")] }),
            json!("tool_calls"),
        )],
        vec![delta(
            json!({"tool_calls":[call(0,"one","read_text_file","{}"),call(1,"one","read_text_file","{}")] }),
            json!("tool_calls"),
        )],
        vec![delta(
            json!({"tool_calls":[call(0,"one","read_text_file","{}")] }),
            json!("stop"),
        )],
        vec![delta(
            json!({"content":"x".repeat(MAX_OUTPUT_BYTES + 1)}),
            json!("stop"),
        )],
        vec![
            delta(json!({"content":"complete"}), json!("stop")),
            delta(json!({"content":"late"}), Value::Null),
        ],
        vec![json!({"error":{"message":"fixture-private-body"}})],
    ] {
        let mut assembly = Assembly::default();
        let result = frames
            .into_iter()
            .try_for_each(|v| assembly.push(v).map(|_| ()));
        let error = result
            .and_then(|_| assembly.complete(Duration::ZERO).map(|_| ()))
            .unwrap_err();
        assert!(!error.contains("fixture-private-body"));
    }
    assert!(Assembly::default().complete(Duration::ZERO).is_err());
}

#[test]
fn sparse_large_indexes_and_batches_above_four_assemble_by_label() {
    let mut assembly = Assembly::default();
    for index in [4, 100, 900, 1200, 1_000_000] {
        assembly.push(delta(json!({"tool_calls":[call(index,&format!("call-{index}"),"read_text_file","{\"path\":")]}),Value::Null)).unwrap();
    }
    for index in [1_000_000, 1200, 900, 100, 4] {
        assembly
            .push(delta(
                json!({"tool_calls":[{"index":index,"function":{"arguments":"\"public.txt\"}"}}]}),
                Value::Null,
            ))
            .unwrap();
    }
    assembly
        .push(delta(json!({}), json!("tool_calls")))
        .unwrap();
    let turn = assembly.complete(Duration::ZERO).unwrap();
    assert_eq!(turn.calls.len(), 5);
    assert_eq!(turn.calls[0].id, "call-4");
    assert!(turn
        .calls
        .iter()
        .all(|c| c.arguments == "{\"path\":\"public.txt\"}"));
}

#[test]
fn repeated_identity_is_stable_but_conflicting_calls_never_merge() {
    for changed in [false, true] {
        let mut a = Assembly::default();
        a.push(delta(
            json!({"tool_calls":[call(900,"one","read_text_file","{\"path\":")]}),
            Value::Null,
        ))
        .unwrap();
        let result=a.push(delta(json!({"tool_calls":[call(900,if changed{"other"}else{"one"},"read_text_file","\"public.txt\"}")]}),json!("tool_calls")));
        if changed {
            assert!(result.unwrap_err().contains("identity"));
        } else {
            result.unwrap();
            let call = a.complete(Duration::ZERO).unwrap().calls.remove(0);
            assert_eq!(call.id, "one");
            assert_eq!(call.name, "read_text_file");
        }
    }
}

#[test]
fn slot_allocation_is_bounded_by_bytes_not_the_index_value() {
    let mut a = Assembly::default();
    a.push(delta(
        json!({"tool_calls":[{"index":u64::MAX}]}),
        Value::Null,
    ))
    .unwrap();
    assert_eq!(a.calls.len(), 1);
    let mut stopped = false;
    for index in 0..10000 {
        if a.push(delta(json!({"tool_calls":[{"index":index}]}), Value::Null))
            .is_err()
        {
            stopped = true;
            break;
        }
    }
    assert!(stopped);
    assert!(a.calls.len() < 3000);
}

#[tokio::test]
async fn real_http_retry_keeps_completed_calls_and_discards_incomplete_attempts() {
    use dolores_core::{AgentEvent, Message, Role, ToolApproval, ToolPlugin, ToolRequest};
    use std::sync::{Arc, Mutex};
    struct Effect(Mutex<Vec<String>>);
    #[async_trait::async_trait]
    impl ToolPlugin for Effect {
        fn spec(&self) -> ToolSpec {
            ToolSpec {
                name: "read_text_file".into(),
                description: "Public fixture".into(),
                parameters: json!({}),
            }
        }
        fn prepare(&self, c: &ToolCall) -> Result<ToolRequest, String> {
            Ok(ToolRequest {
                call_id: c.id.clone(),
                name: c.name.clone(),
                target: "public.txt".into(),
                query: None,
                diff: None,
                command: None,
                mcp: None,
            })
        }
        async fn invoke(&self, r: &ToolRequest, _: CancellationToken) -> Result<String, String> {
            self.0.lock().unwrap().push(r.call_id.clone());
            Ok(format!("Saved receipt {}", r.call_id))
        }
    }
    struct Allow;
    #[async_trait::async_trait]
    impl ToolApproval for Allow {
        async fn authorize(&self, _: &ToolRequest, _: CancellationToken) -> Result<bool, String> {
            Ok(true)
        }
    }
    let first = wire(
        &[
            delta(
                json!({"content":"First effect","tool_calls":[call(42,"completed","read_text_file","{}")] }),
                json!("tool_calls"),
            ),
            json!({"choices":[],"usage":{"prompt_tokens":100,"completion_tokens":10,"total_tokens":110}}),
        ],
        true,
    );
    let interrupted = wire(
        &[delta(
            json!({"content":"Unfinished proposal","tool_calls":[call(100,"must-not-run","read_text_file","{\"path\":")] }),
            Value::Null,
        )],
        true,
    );
    let next: Vec<_> = (0..5)
        .map(|i| call(100 + i * 10, &format!("next-{i}"), "read_text_file", "{}"))
        .collect();
    // A gateway can truncate SSE while its complete-response route works.
    // Recovery must change transport, preserving the same tools and model.
    let buffered = |value: Value| {
        let body = value.to_string();
        format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
    };
    let complete = buffered(
        json!({"choices":[{"message":{"content":"Next effects","tool_calls":next},"finish_reason":"tool_calls"}],"usage":{"prompt_tokens":200,"completion_tokens":20,"total_tokens":220}}),
    );
    let finish = buffered(
        json!({"choices":[{"message":{"content":"Verified complete"},"finish_reason":"stop"}],"usage":{"prompt_tokens":300,"completion_tokens":30,"total_tokens":330}}),
    );
    let (url, server) =
        crate::tests::sequence_server(vec![first, interrupted, complete, finish]).await;
    let p = provider(url);
    let effect = Arc::new(Effect(Mutex::new(vec![])));
    let (tx, mut rx) = mpsc::channel(256);
    let result = dolores_core::run_agent(
        &p,
        vec![
            Message {
                role: Role::System,
                content: "Host instructions".into(),
                parts: vec![],
            },
            Message {
                role: Role::User,
                content: "Original task".into(),
                parts: vec![],
            },
        ],
        &[effect.clone() as Arc<dyn ToolPlugin>],
        &Allow,
        tx,
        CancellationToken::new(),
    )
    .await
    .unwrap();
    assert_eq!(result.answer, "Verified complete");
    assert_eq!(result.summary.model_calls, 4);
    assert_eq!(
        result
            .summary
            .usage_by_call
            .iter()
            .filter(|u| u.is_none())
            .count(),
        1
    );
    assert_eq!(
        result
            .summary
            .usage_by_call
            .iter()
            .flatten()
            .map(|u| u.total_tokens.unwrap())
            .sum::<u64>(),
        660
    );
    assert_eq!(
        effect.0.lock().unwrap().as_slice(),
        [
            "completed",
            "next-0",
            "next-1",
            "next-2",
            "next-3",
            "next-4"
        ]
    );
    assert_eq!(result.summary.tools.len(), 6);
    let mut retries = 0;
    while let Ok(e) = rx.try_recv() {
        if matches!(e, AgentEvent::ModelRetry { .. }) {
            retries += 1;
        }
    }
    assert_eq!(retries, 1);
    let requests = server.await.unwrap();
    let bodies: Vec<Value> = requests
        .split("\nREQUEST\n")
        .map(|r| serde_json::from_str(r.split("\r\n\r\n").nth(1).unwrap()).unwrap())
        .collect();
    let evidence = |body: &Value| {
        body["messages"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|m| m["role"] != "system")
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(
        evidence(&bodies[1]),
        evidence(&bodies[2]),
        "Only generation is retried; tool/user evidence stays exact"
    );
    assert_eq!(
        bodies[1]["messages"][0], bodies[2]["messages"][0],
        "System prefix must remain stable during retries"
    );
    assert!(!bodies[2]["messages"].to_string().contains("must-not-run"));
    assert_eq!(bodies[0]["stream"], true);
    assert_eq!(bodies[1]["stream"], true);
    assert_eq!(bodies[2]["stream"], false);
    assert_eq!(bodies[3]["stream"], false);
    assert_eq!(bodies[1]["model"], bodies[2]["model"]);
    assert_eq!(bodies[1]["tools"], bodies[2]["tools"]);
}

#[tokio::test]
async fn http_stream_preserves_usage_and_the_real_tool_message_contract() {
    let first = wire(
        &[
            delta(
                json!({"content":"Let me inspect it.","tool_calls":[call(0,"one","read_text_file","{\"path\":")]}),
                Value::Null,
            ),
            delta(
                json!({"tool_calls":[{"index":0,"function":{"arguments":"\"readme.txt\"}"}}]}),
                json!("tool_calls"),
            ),
            json!({"choices":[],"usage":{"prompt_tokens":0,"completion_tokens":5}}),
        ],
        true,
    );
    let second = wire(
        &[
            delta(json!({"content":"Complete "}), Value::Null),
            delta(json!({"content":"answer 世界"}), json!("stop")),
            json!({"choices":[],"usage":{"prompt_tokens":30,"completion_tokens":8}}),
            json!({"choices":[],"usage":{"prompt_tokens":30,"completion_tokens":8}}),
        ],
        true,
    );
    let (base_url, server) = crate::tests::sequence_server(vec![first, second]).await;
    let provider = provider(base_url);
    let tools = [ToolSpec {
        name: "read_text_file".into(),
        description: "read".into(),
        parameters: json!({"type":"object"}),
    }];
    let mut messages = vec![AgentMessage {
        parts: vec![],
        role: "user".into(),
        content: "read".into(),
        calls: vec![],
        call_id: None,
    }];
    let (sender, mut receiver) = mpsc::channel(32);
    let turn = provider
        .stream_tool_turn(&messages, &tools, sender, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(receiver.recv().await.unwrap(), "Let me inspect it.");
    assert!(receiver.recv().await.is_none());
    assert_eq!(turn.usage.unwrap().input_tokens, Some(0));
    messages.push(AgentMessage {
        parts: vec![],
        role: "assistant".into(),
        content: turn.content,
        calls: turn.calls,
        call_id: None,
    });
    messages.push(AgentMessage {
        parts: vec![],
        role: "tool".into(),
        content: "Approved text".into(),
        calls: vec![],
        call_id: Some("one".into()),
    });
    let (sender, mut receiver) = mpsc::channel(32);
    let final_turn = provider
        .stream_tool_turn(&messages, &tools, sender, CancellationToken::new())
        .await
        .unwrap();
    let mut text = String::new();
    while let Some(delta) = receiver.recv().await {
        text.push_str(&delta);
    }
    assert_eq!(text, final_turn.content);
    assert_eq!(text, "Complete answer 世界");
    assert_eq!(final_turn.usage.unwrap().output_tokens, Some(8));
    let requests = server.await.unwrap();
    let requests: Vec<Value> = requests
        .split("\nREQUEST\n")
        .map(|r| serde_json::from_str(r.split("\r\n\r\n").nth(1).unwrap()).unwrap())
        .collect();
    assert_eq!(requests[0]["stream"], true);
    assert_eq!(requests[0]["stream_options"]["include_usage"], true);
    assert_eq!(requests[0]["parallel_tool_calls"], false);
    assert_eq!(requests[1]["messages"][1]["content"], "Let me inspect it.");
    assert_eq!(requests[1]["messages"][2]["tool_call_id"], "one");
}

#[tokio::test]
async fn incomplete_stream_and_done_without_finish_do_not_return_calls() {
    for (partial, phase) in [
        (
            json!({"reasoning_content":"Plan the next step"}),
            "reasoning",
        ),
        (json!({"content":"partial"}), "response text"),
        (
            json!({"content":"partial","tool_calls":[call(0,"one","read_text_file","{\"path\":")]}),
            "tool arguments",
        ),
    ] {
        for done in [false, true] {
            let response = wire(&[delta(partial.clone(), Value::Null)], done);
            let (base_url, server) = crate::tests::sequence_server(vec![response]).await;
            let (sender, _receiver) = mpsc::channel(8);
            let error = provider(base_url)
                .stream_tool_turn(&[], &[], sender, CancellationToken::new())
                .await
                .err()
                .unwrap();
            assert!(
                error.starts_with("Model provider ended an unfinished response"),
                "{error}"
            );
            assert!(error.contains(phase), "{error}");
            assert!(error.contains("No tool from this response was executed"));
            server.await.unwrap();
        }
    }
}

#[tokio::test]
async fn unsupported_usage_retries_only_before_stream_and_keeps_tools_enabled() {
    let rejected =
        "{\"error\":{\"param\":\"stream_options\",\"message\":\"Unsupported stream_options\"}}";
    let rejection = format!("HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{rejected}",rejected.len());
    let (base_url, server) = crate::tests::sequence_server(vec![
        rejection,
        wire(&[delta(json!({"content":"complete"}), json!("stop"))], true),
    ])
    .await;
    let (sender, _receiver) = mpsc::channel(8);
    let turn = provider(base_url)
        .stream_tool_turn(&[], &[], sender, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(turn.content, "complete");
    assert!(turn.usage.is_none());
    let requests = server.await.unwrap();
    let requests: Vec<Value> = requests
        .split("\nREQUEST\n")
        .map(|r| serde_json::from_str(r.split("\r\n\r\n").nth(1).unwrap()).unwrap())
        .collect();
    assert!(requests[1].get("stream_options").is_none());
    assert_eq!(requests[1]["stream"], true);
    assert!(requests[1].get("tools").is_some());
}

#[tokio::test]
async fn stream_delivery_is_cancelable_and_under_the_configured_deadline() {
    for stop in [false, true] {
        let (base_url, server) = crate::tests::sequence_server(vec![wire(
            &[
                delta(json!({"content":"one"}), Value::Null),
                delta(json!({"content":"two"}), json!("stop")),
            ],
            true,
        )])
        .await;
        let provider = OpenAiProvider::with_settings(
            &ConnectionPreferences {
                base_url,
                model: "fixture".into(),
            },
            String::new(),
            RequestSettings {
                max_output_tokens: Some(2048),
                timeout_seconds: 1,
                reasoning: Default::default(),
            },
        )
        .unwrap();
        let (sender, _receiver) = mpsc::channel(1);
        let cancel = CancellationToken::new();
        let token = cancel.clone();
        let timer = tokio::spawn(async move {
            if stop {
                tokio::time::sleep(Duration::from_millis(30)).await;
                token.cancel();
            }
        });
        let error = provider
            .stream_tool_turn(&[], &[], sender, cancel)
            .await
            .err()
            .unwrap();
        assert!(error.contains(if stop { "stopped" } else { "delivery stalled" }));
        timer.await.unwrap();
        server.await.unwrap();
    }
}

#[tokio::test]
async fn generic_rejections_and_stream_errors_do_not_retry_or_fall_back_to_plain_chat() {
    for response in [
        "HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
        "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}".into(),
        wire(&[delta(json!({"content":"partial"}),Value::Null),json!({"error":{"message":"fixture-private-body"}})],true),
    ] {
        let (base_url, server) = crate::tests::sequence_server(vec![response]).await;
        let (sender, _receiver) = mpsc::channel(8);
        let error = provider(base_url).stream_tool_turn(&[],&[],sender,CancellationToken::new()).await.err().unwrap();
        assert!(!error.contains("fixture-private-body"));
        assert_eq!(server.await.unwrap().split("\nREQUEST\n").count(),1);
    }
}

#[tokio::test]
async fn tool_service_outage_has_neutral_guidance_in_both_transports() {
    for streaming in [false, true] {
        let (url, server) = crate::tests::sequence_server(vec![
            "HTTP/1.1 503 Service Unavailable\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                .into(),
        ])
        .await;
        let model = provider(url);
        let result = if streaming {
            let (sender, _receiver) = mpsc::channel(8);
            model
                .stream_tool_turn(&[], &[], sender, CancellationToken::new())
                .await
        } else {
            model.tool_turn(&[], &[], CancellationToken::new()).await
        };
        let error = result.err().unwrap();
        assert!(error.contains("503"));
        assert!(!error.contains("model support"), "{error}");
        assert!(error.contains("server"), "{error}");
        assert_eq!(server.await.unwrap().split("\nREQUEST\n").count(), 1);
    }
}

#[tokio::test]
async fn idle_stream_and_individual_frame_budgets_are_enforced() {
    for (frames, expected) in [
        (
            vec![json!({"choices":[],"padding":"x".repeat(MAX_AGENT_FRAME_BYTES+1)})],
            "oversized stream event",
        ),
        // Padding cannot evade the no-progress limit, even if DONE arrives
        // in the same network chunk that crosses the allowance.
        (
            vec![json!({"choices":[],"padding":"x".repeat(200*1024)}); 11],
            "without new response data",
        ),
    ] {
        let (base_url, server) = crate::tests::sequence_server(vec![wire(&frames, true)]).await;
        let (sender, _receiver) = mpsc::channel(8);
        let error = provider(base_url)
            .stream_tool_turn(&[], &[], sender, CancellationToken::new())
            .await
            .err()
            .unwrap();
        assert!(error.contains(expected), "{error}");
        server.await.unwrap();
    }
}
#[test]
fn long_thinking_preview_keeps_current_progress_and_unicode_within_its_bound() {
    let start = "opening thought";
    assert_eq!(thinking_preview(start), start);
    let reasoning = format!("{start}{}latest plan", "思考".repeat(5000));
    let preview = thinking_preview(&reasoning);
    assert!(preview.len() <= 16 * 1024);
    assert!(preview.starts_with("[Earlier thinking omitted]"));
    assert!(!preview.contains(start));
    assert!(preview.ends_with("latest plan"));
    let next = thinking_preview(&format!("{reasoning} now implementing"));
    assert!(next.ends_with("now implementing"));
    assert_ne!(preview, next);
}
