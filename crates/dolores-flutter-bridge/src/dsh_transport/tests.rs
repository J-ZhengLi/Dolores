use super::*;
use serde_json::json;
use windows_sys::Win32::{
    Foundation::{CloseHandle, WAIT_OBJECT_0, WAIT_TIMEOUT},
    System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE},
};

fn launch(required: &str) -> Launch {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    Launch {
        runtime: std::env::var_os("DOLORES_DSH_TEST_NODE")
            .map(PathBuf::from)
            .expect("Select the pinned Windows Node executable with DOLORES_DSH_TEST_NODE."),
        directory: root.join("../../adapters/dsh").canonicalize().unwrap(),
        entrypoint: root
            .join("../../adapters/dsh/transport/fixtures/peer.mjs")
            .canonicalize()
            .unwrap(),
        capabilities: vec!["native.fixture".into()],
        required: vec![required.into()],
    }
}

#[test]
fn native_wire_codec_rejects_invalid_frames_and_preserves_split_utf8() {
    let frame = Frame::Result {
        id: 1,
        payload: json!("\u{4e2d}"),
    };
    let encoded = encode(&frame, 128).unwrap();
    assert!(encode(&frame, 4).is_err());
    let mut decoder = Decoder::default();
    let mut frames = Vec::new();
    for bytes in encoded.chunks(3) {
        decoder.append(bytes);
        if let Some(frame) = decoder.next(128).unwrap() {
            frames.push(frame);
        }
    }
    assert!(!decoder.pending());
    assert!(
        matches!(frames.as_slice(), [Frame::Result { id: 1, payload }] if *payload == json!("\u{4e2d}"))
    );
    decoder.append(&[0, 0, 0, 130]);
    assert!(decoder.next(128).is_err());
    let mut decoder = Decoder::default();
    decoder.append(&[0, 0, 0, 1, 255]);
    assert!(decoder.next(128).is_err());
}

#[tokio::test]
#[ignore = "explicit pinned Node executable and DSH dependencies required"]
async fn rust_and_node_negotiate_nested_calls_cancel_and_stop_the_job() {
    let owner = CancellationToken::new();
    let mut sidecar = Sidecar::launch(launch("fixture"), owner.clone())
        .await
        .unwrap();
    assert_eq!(
        sidecar.limits(),
        Limits {
            frame_bytes: 4096,
            event_bytes: 2048,
            pending_requests: 2
        }
    );

    let client = sidecar.client();
    let result = tokio::spawn(async move {
        client
            .call("probe.nested", json!(4), CancellationToken::new())
            .await
    });
    let request = tokio::time::timeout(Duration::from_secs(3), sidecar.next_request())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(request.method, "native.double");
    assert_eq!(request.payload, 4);
    assert!(request.respond(Ok(json!(8))));
    assert_eq!(result.await.unwrap().unwrap(), 9);

    let client = sidecar.client();
    let cancel = CancellationToken::new();
    let held_client = client.clone();
    let held_cancel = cancel.clone();
    let held = tokio::spawn(async move {
        held_client
            .call("probe.hold", Value::Null, held_cancel)
            .await
    });
    let started = tokio::time::timeout(Duration::from_secs(3), sidecar.next_request())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(started.method, "native.holdStarted");
    assert!(started.respond(Ok(Value::Null)));
    let status = client
        .call("probe.status", Value::Null, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(status, json!({"canceled":false,"inheritedOptions":null}));
    cancel.cancel();
    assert!(held.await.unwrap().unwrap_err().contains("canceled"));
    let status = client
        .call("probe.status", Value::Null, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(status["canceled"], true);
    assert!(client
        .call(
            "probe.status",
            json!("x".repeat(4096)),
            CancellationToken::new()
        )
        .await
        .unwrap_err()
        .contains("byte limit"));

    let child = client
        .call("probe.child", Value::Null, CancellationToken::new())
        .await
        .unwrap();
    let pid = child.as_u64().unwrap() as u32;
    let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, 0, pid) };
    assert!(!handle.is_null());
    assert_eq!(unsafe { WaitForSingleObject(handle, 0) }, WAIT_TIMEOUT);
    owner.cancel();
    let exit = sidecar.shutdown().await.unwrap();
    // Job accounting can report zero just before Windows signals a retired
    // process handle. Observe the fixture's exact descendant within a bound.
    let status = unsafe { WaitForSingleObject(handle, 1000) };
    unsafe {
        CloseHandle(handle);
    }
    assert_eq!(status, WAIT_OBJECT_0, "descendant {pid}: {exit:?}");
    assert!(exit.cleanup_complete && exit.error.is_none(), "{exit:?}");
    assert!(exit.diagnostic_bytes >= "fixture diagnostic\n".len() as u64);
}

#[tokio::test]
#[ignore = "explicit pinned Node executable and DSH dependencies required"]
async fn reject_incompatible_hello_and_report_unexpected_process_exit() {
    let owner = CancellationToken::new();
    let Err(error) = Sidecar::launch(launch("unavailable"), owner.clone()).await else {
        panic!("The missing required capability was accepted.");
    };
    assert!(error.contains("negotiation"), "{error}");

    let sidecar = Sidecar::launch(launch("fixture"), owner).await.unwrap();
    let error = sidecar
        .client()
        .call("probe.crash", Value::Null, CancellationToken::new())
        .await
        .unwrap_err();
    assert!(
        error.contains("closed") || error.contains("exited"),
        "{error}"
    );
    let exit = sidecar.shutdown().await.unwrap();
    assert!(exit.cleanup_complete && exit.error.is_some(), "{exit:?}");
}

#[tokio::test]
#[ignore = "explicit pinned Node executable and DSH dependencies required"]
async fn owned_broker_starts_the_pinned_cordis_host() {
    let mut launch = launch("host.describe");
    if let Some(directory) = std::env::var_os("DOLORES_DSH_TEST_RUNTIME") {
        launch.directory = PathBuf::from(directory).canonicalize().unwrap();
        launch.runtime = launch.directory.join("node.exe");
    }
    launch.entrypoint = launch.directory.join("runtime/broker.mjs");
    let sidecar = Sidecar::launch(launch, CancellationToken::new())
        .await
        .unwrap();
    let client = sidecar.client();
    let information = client
        .call("host.describe", Value::Null, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(
        information,
        json!({
            "sessionStore": true, "projections": true, "registry": true,
            "dshVersion": "0.2.2-alpha.2", "nodeVersion": "24.22.1",
        })
    );
    assert!(client
        .call("host.unavailable", Value::Null, CancellationToken::new())
        .await
        .unwrap_err()
        .contains("unknownMethod"));
    let exit = sidecar.shutdown().await.unwrap();
    assert!(exit.cleanup_complete && exit.error.is_none(), "{exit:?}");
}

fn installed_dsh(
    cache: &crate::plugin_bundles::cache::Cache,
    directory: &std::path::Path,
) -> dolores_core::plugin_bundles::Installation {
    use dolores_core::plugin_bundles::{Ecosystem, Installation, Source, SourceKind, Version};
    let inspected = crate::plugin_bundles::inspect_directory(Ecosystem::Dsh, directory).unwrap();
    cache.publish(&inspected).unwrap();
    let namespace = inspected.snapshot.manifest.name.clone();
    Installation {
        schema: 1,
        id: "dsh-installation".into(),
        root: dolores_core::skill_packages::GLOBAL_ROOT.into(),
        namespace,
        ecosystem: Ecosystem::Dsh,
        revision: 2,
        enabled: false,
        active_digest: None,
        disabled_skills: Default::default(),
        versions: vec![Version {
            snapshot: inspected.snapshot,
            source: Source {
                kind: SourceKind::Directory,
                location: directory.to_string_lossy().into_owned(),
                revision: None,
                archive_digest: None,
                subdirectory: None,
            },
            installed_at: 1,
            build: None,
        }],
    }
}

fn bundle_fixture(profile: &std::path::Path, layers: [&str; 2]) -> PathBuf {
    let source = profile.join("demo-source");
    std::fs::create_dir_all(source.join("patches")).unwrap();
    std::fs::write(
        source.join("package.json"),
        r#"{
        "name":"example-fixture", "version":"1.0.0", "type":"module",
        "exports":{".":"./index.js"},
        "dsh":{"bundle":{"patch":["./base.yml","./patches/extra.yml"]}},
        "peerDependencies":{"@deepseek-ai/cordis":"4.0.6-alpha.1"}
    }"#,
    )
    .unwrap();
    std::fs::write(source.join("base.yml"), layers[0]).unwrap();
    std::fs::write(source.join("patches/extra.yml"), layers[1]).unwrap();
    std::fs::write(
        source.join("index.js"),
        r#"
import { Context } from '@deepseek-ai/cordis';
import { appendFileSync } from 'node:fs';
export function apply(ctx, config) {
  if (!Context.is(ctx)) throw Error('wrong service identity');
  appendFileSync(config.marker, 'mounted ' + config.label + '\n');
  ctx.effect(() => () => appendFileSync(config.marker, 'disposed ' + config.label + '\n'));
}
    "#,
    )
    .unwrap();
    std::fs::copy(source.join("index.js"), source.join("extra.js")).unwrap();
    source
}

#[test]
fn mounted_plan_refuses_duplicate_rows_core_overrides_and_changed_receipts() {
    use crate::plugin_bundles::cache::Cache;
    let profile = tempfile::tempdir().unwrap();
    let cache = Cache::open(profile.path()).unwrap();
    let first = "- insert: [{id: sample, name: example-fixture}]";
    let attempts = [
        ("- insert: [{id: sample, name: ../extra.js}]", "duplicate"),
        (
            "- id: web\n  config: {provider: test}",
            "Unsupported DSH patch",
        ),
        (
            "- insert: [{id: escape, name: ../../external.js}]",
            "escapes",
        ),
        (
            "- insert: [{id: expression, name: ../extra.js, config: !js 'x'}]",
            "Unsupported DSH patch",
        ),
    ];
    for (second, expected) in attempts {
        let source = bundle_fixture(profile.path(), [first, second]);
        let installation = installed_dsh(&cache, &source);
        let snapshot = &installation.versions[0].snapshot;
        let error =
            bundles::MountPlan::prepare(&cache, &installation, &snapshot.digest).unwrap_err();
        assert!(error.contains(expected), "{error}");
    }
    let source = bundle_fixture(
        profile.path(),
        [first, "- insert: [{id: extra, name: ../extra.js}]"],
    );
    let installation = installed_dsh(&cache, &source);
    let snapshot = &installation.versions[0].snapshot;
    let plan = bundles::MountPlan::prepare(&cache, &installation, &snapshot.digest).unwrap();
    let plan = serde_json::to_value(plan).unwrap();
    assert_eq!(plan["rows"][1]["specifier"], "./extra.js");
    let receipt = cache
        .payload_path(&snapshot.digest)
        .unwrap()
        .parent()
        .unwrap()
        .join("receipt.json");
    std::fs::write(receipt, "{}").unwrap();
    assert!(bundles::MountPlan::prepare(&cache, &installation, &snapshot.digest).is_err());
}

#[tokio::test]
#[ignore = "explicit pinned Node executable and staged DSH runtime required"]
async fn installed_bundle_uses_original_modules_and_disposes_its_cordis_effects() {
    use crate::plugin_bundles::cache::Cache;
    let profile = tempfile::tempdir().unwrap();
    let cache = Cache::open(profile.path()).unwrap();
    let marker = profile.path().join("observed.txt");
    let marker_json = serde_json::to_string(&marker).unwrap();
    let first = format!("- insert: [{{id: 'first', name: 'example-fixture', config: {{marker: {marker_json}, label: 'one'}}}}]");
    let second = format!("- insert: [{{id: 'second', name: '../extra.js', config: {{marker: {marker_json}, label: 'two'}}}}]");
    let source = bundle_fixture(profile.path(), [&first, &second]);
    let installation = installed_dsh(&cache, &source);
    let snapshot = &installation.versions[0].snapshot;
    let plan = bundles::MountPlan::prepare(&cache, &installation, &snapshot.digest).unwrap();
    let dto = serde_json::to_value(plan).unwrap();
    let mut launch = launch("host.mount");
    if let Some(directory) = std::env::var_os("DOLORES_DSH_TEST_RUNTIME") {
        launch.directory = PathBuf::from(directory).canonicalize().unwrap();
        launch.runtime = launch.directory.join("node.exe");
    }
    launch.entrypoint = launch.directory.join("runtime/broker.mjs");
    let sidecar = Sidecar::launch(launch, CancellationToken::new())
        .await
        .unwrap();
    let client = sidecar.client();
    let mounted = client
        .call("host.mount", dto, CancellationToken::new())
        .await
        .unwrap();
    assert_eq!(mounted["status"], "mounted", "{mounted}");
    assert_eq!(mounted["rows"], json!(["first", "second"]));
    assert_eq!(
        std::fs::read_to_string(&marker).unwrap(),
        "mounted one\nmounted two\n"
    );

    let stale = client
        .call(
            "host.unmount",
            json!({"installation":installation.id, "revision":1}),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(stale["status"], "blocked");
    let unmounted = client
        .call(
            "host.unmount",
            json!({"installation":installation.id, "revision":installation.revision}),
            CancellationToken::new(),
        )
        .await
        .unwrap();
    assert_eq!(unmounted["status"], "unmounted", "{unmounted}");
    assert_eq!(
        std::fs::read_to_string(&marker).unwrap(),
        "mounted one\nmounted two\ndisposed two\ndisposed one\n"
    );
    assert!(sidecar.shutdown().await.unwrap().cleanup_complete);
}

#[test]
#[ignore = "explicit pinned Node executable and staged DSH runtime required"]
fn desktop_routes_dsh_tools_through_native_approval_and_durability() {
    use crate::{
        plugin_bundles::{cache::Cache, host::Request},
        Command,
    };
    use dolores_core::{
        PermissionMode, PermissionPolicy, SessionStore, SessionWorkspace, SkillScope, ToolCall,
    };
    use std::sync::atomic::Ordering::SeqCst;
    use std::sync::Arc;

    let (mut engine, store, provider, profile) = crate::conversation_tests::fixture();
    engine.dsh_runtime = Some(PathBuf::from(
        std::env::var_os("DOLORES_DSH_TEST_RUNTIME").expect("Select a staged DSH runtime."),
    ));
    let generation = dolores_core::RequestSettings {
        max_output_tokens: Some(48),
        timeout_seconds: 60,
        ..Default::default()
    };
    store.save_request_settings(&generation).unwrap();
    *provider.settings.lock().unwrap() = generation;
    *provider.usage.lock().unwrap() = Some(dolores_core::TokenUsage {
        input_tokens: Some(6),
        output_tokens: Some(2),
        ..Default::default()
    });
    store
        .create_workspace_session("review", &SessionWorkspace::default())
        .unwrap();
    store
        .create_workspace_session("synthetic-review", &SessionWorkspace::default())
        .unwrap();
    store
        .create_workspace_session("maintenance-budget", &SessionWorkspace::default())
        .unwrap();
    store
        .save_scoped_settings(
            dolores_core::SettingsScope::Thread,
            "maintenance-budget",
            0,
            &dolores_core::SettingsPatch {
                task: Some(dolores_core::TaskBudget {
                    model_calls: Some(2),
                    ..Default::default()
                }),
                ..Default::default()
            },
        )
        .unwrap();
    let workspace = steering_workspace(profile.path());
    for chat in ["allowed", "synthetic-allowed", "partial-failed", "retry"] {
        store.create_workspace_session(chat, &workspace).unwrap();
        engine
            .set_permissions(
                chat,
                0,
                PermissionPolicy {
                    mode: PermissionMode::FullAccess,
                    ..Default::default()
                },
            )
            .unwrap();
    }

    let marker = profile.path().join("fixture-tool-executed.txt");
    let directory = profile.path().join("standalone");
    std::fs::create_dir(&directory).unwrap();
    let manifest = json!({
        "name": "example-fixture", "version": "1.0.0", "type": "module",
        "exports": {".": {"import": "./index.js"}},
        "peerDependencies": {
            "@deepseek-ai/dsh-tools": "0.2.2-alpha.2",
            "@deepseek-ai/dsh-session": "0.2.2-alpha.2",
        },
    });
    std::fs::write(
        directory.join("package.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
    std::fs::write(
        directory.join("index.js"),
        r#"
import { appendFileSync } from 'node:fs';
import { defineTool } from '@deepseek-ai/dsh-tools';
import { appendPluginRecord } from '@deepseek-ai/dsh-session';
export const inject = ['agents', 'tools', 'storage', 'llm'];
export async function apply(ctx) {
  const marker = FIXTURE_MARKER;
  const unit = await ctx.storage.backend.get('dolores').kv.open({
    name: 'tool_state', version: 1, tables: ['results'], hasGlobal: false,
  });
  ctx.effect(() => () => unit.close());
  ctx.tools.register(defineTool({
    name: 'fixture_echo', description: 'Record and return synthetic text.',
    parameters: { text: { type: 'string', required: true } },
    output: {
      schema: { type: 'string' },
      render: (_args, value) => [{ type: 'text', text: value }],
    },
    async execute({ text }, { agent }) {
      await unit.putRecord('results', 'result', text);
      appendFileSync(marker, text + '\n');
      appendPluginRecord(agent.session, 'plugin:example-fixture/tool', { text });
      return 'Echo: ' + text;
    },
  }), { when: ({ modelSelection }) => modelSelection.model === 'fixture' });
  let syntheticAttempts = 0;
  ctx.on('llm/stream', (request, next) => {
    const { sessionId } = request;
    if (!sessionId?.startsWith('synthetic-') && sessionId !== 'partial-failed') return next();
    return (async function* () {
      if (++syntheticAttempts > 1) {
        yield { type: 'block-start', index: 0, blockType: 'text' };
        yield { type: 'text-delta', index: 0, text: 'Synthetic reply.' };
        yield { type: 'block-end', index: 0, block: { type: 'text', text: 'Synthetic reply.' } };
        yield { type: 'finish', reason: { kind: 'stop' } };
        return;
      }
      if (!request.tools.some(tool => tool.name === 'fixture_echo')
          || !request.messages.some(message => message.id === 'invoke-tool' && message.source.kind === 'user')) {
        throw new Error('Missing scoped tool declaration or accepted input.');
      }
      const call = { type: 'tool-call', id: 'synthetic-fixture', name: 'fixture_echo', arguments: '{"text":"synthetic"}' };
      yield { type: 'block-start', index: 0, blockType: 'tool-call' };
      yield { type: 'block-end', index: 0, block: call };
      if (sessionId === 'partial-failed') {
        yield { type: 'block-start', index: 1, blockType: 'tool-call' };
        yield { type: 'tool-call-delta', index: 1, id: 'unfinished', name: 'fixture_echo', argumentsDelta: '{' };
        throw new Error('Fixture stream failed with a partial tool.');
      }
      yield { type: 'finish', reason: { kind: 'tool-calls' } };
    })();
  });
  const handle = await ctx.agents.create({});
  if (['review', 'maintenance-budget'].includes(handle.agent.id)) {
    const summarize = async signal => {
      let finish;
      for await (const chunk of ctx.llm.stream({
        provider: 'dolores', model: 'fixture', purpose: 'compaction', signal,
        messages: [{ role: 'user', content: [{ type: 'text', text: 'Summarize the maintenance fixture.' }] }],
      })) {
        if (chunk.type === 'finish') finish = chunk.reason;
      }
      return finish;
    };
    const maintenance = handle.agent.runMaintenance(async signal => {
      const first = await summarize(signal);
      signal.throwIfAborted();
      if (first?.kind !== 'stop') throw new Error('Maintenance model request failed.');
      if (handle.agent.id === 'maintenance-budget') {
        const second = await summarize(signal);
        if (second?.kind !== 'error' || !second.failure?.message?.includes('auxiliary allowance')) {
          throw new Error('Maintenance auxiliary budget was not enforced.');
        }
      }
    });
    void maintenance.catch(() => {});
    if (handle.agent.id === 'maintenance-budget') return;
  }
  handle.agent.followup({ id: 'invoke-tool', role: 'user', source: { kind: 'user' },
    content: [{ type: 'text', text: 'Exercise a fixture tool.' }] });
}
"#
        .replace("FIXTURE_MARKER", &serde_json::to_string(&marker).unwrap()),
    )
    .unwrap();
    let mut plugin = installed_dsh(&Cache::open(profile.path()).unwrap(), &directory);
    plugin.revision = 1;
    plugin.enabled = true;
    plugin.active_digest = Some(plugin.versions[0].snapshot.digest.clone());
    store.save_plugin_installation(&plugin, None).unwrap();
    let engine = Arc::new(engine);
    for chat in [
        "review",
        "maintenance-budget",
        "synthetic-review",
        "allowed",
        "synthetic-allowed",
        "partial-failed",
        "retry",
    ] {
        let uses_provider = matches!(chat, "review" | "allowed" | "retry");
        if uses_provider {
            *provider.tool.lock().unwrap() = Some(ToolCall {
                id: "tool-fixture".into(),
                name: "dsh_fixture_echo".into(),
                arguments: r#"{"text":"portable"}"#.into(),
            });
        }
        if chat == "retry" {
            provider.retry_tool_turn_once.store(true, SeqCst);
        }
        if chat == "review" {
            provider.waiting.store(true, SeqCst);
        }
        let command = |request| {
            engine.call_with_dsh(Command::PluginBundles {
                session: chat.into(),
                scope: SkillScope::Global,
                request,
            })
        };
        command(Request::StartServices {
            id: plugin.id.clone(),
            revision: plugin.revision,
        })
        .unwrap();
        let source = format!("plugin:{}:{chat}", plugin.id);
        let deadline = Instant::now() + Duration::from_secs(8);
        if chat == "review" {
            let (maintenance, child) = loop {
                let runs = store.runs(chat).unwrap();
                if let Some(run) = runs.iter().find(|run| {
                    run.state == dolores_core::RunState::Running
                        && run.input.starts_with("DSH maintenance")
                }) {
                    if let Some(child) = runs.iter().find(|child| {
                        child.state == dolores_core::RunState::Running
                            && child.parent_run.as_deref() == Some(run.id.as_str())
                    }) {
                        break (run.clone(), child.clone());
                    }
                }
                assert!(
                    Instant::now() < deadline,
                    "Native maintenance model job did not start."
                );
                std::thread::sleep(Duration::from_millis(15));
            };
            assert!(store
                .conversation_receipt(&source, "invoke-tool")
                .unwrap()
                .is_none());
            let client = {
                let active = engine.active.lock().unwrap();
                assert!(active.check_primary(u64::MAX, Some(chat)).is_err());
                active.client_id(chat).unwrap()
            };
            engine.call(Command::Cancel { id: client }).unwrap();
            loop {
                let runs = store.runs(chat).unwrap();
                if [&maintenance.id, &child.id].into_iter().all(|id| {
                    runs.iter()
                        .any(|run| &run.id == id && run.state == dolores_core::RunState::Cancelled)
                }) {
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "Native maintenance did not settle on Stop."
                );
                std::thread::sleep(Duration::from_millis(15));
            }
            provider.waiting.store(false, SeqCst);
        }
        if chat == "maintenance-budget" {
            let runs = loop {
                let runs = store.runs(chat).unwrap();
                if runs
                    .iter()
                    .any(|run| run.input.starts_with("DSH maintenance") && run.state.terminal())
                {
                    break runs;
                }
                assert!(
                    Instant::now() < deadline,
                    "Maintenance budget fixture did not settle."
                );
                std::thread::sleep(Duration::from_millis(15));
            };
            assert_eq!(runs.len(), 2);
            let maintenance = runs.iter().find(|run| run.parent_run.is_none()).unwrap();
            assert_eq!(maintenance.state, dolores_core::RunState::Completed);
            let child = runs
                .iter()
                .find(|run| run.parent_run.as_deref() == Some(maintenance.id.as_str()))
                .unwrap();
            assert_eq!(child.state, dolores_core::RunState::Completed);
            let events = store.run_events(chat, &child.id).unwrap();
            assert_eq!(events[0].data["purpose"], "compaction");
            assert_eq!(events[1].data["usage"]["inputTokens"], 6);
            assert!(store
                .messages_page(chat, None, false, 2)
                .unwrap()
                .items
                .is_empty());
            command(Request::StopServices {
                id: plugin.id.clone(),
                revision: plugin.revision,
            })
            .unwrap();
            continue;
        }
        let finished = loop {
            if let Some(receipt) = store.conversation_receipt(&source, "invoke-tool").unwrap() {
                if receipt.outcome.is_some() {
                    break receipt;
                }
            }
            let status = engine.dsh_service_status(&plugin.id);
            assert_ne!(status["state"], "failed", "{status}");
            assert!(
                Instant::now() < deadline,
                "Tool fixture did not settle in {chat}."
            );
            std::thread::sleep(Duration::from_millis(15));
        };
        assert_eq!(
            finished.state,
            if chat == "partial-failed" {
                dolores_core::conversation::InputState::Failed
            } else {
                dolores_core::conversation::InputState::Completed
            },
            "{finished:?}"
        );
        let events = store
            .run_events(chat, &finished.lease.execution.run)
            .unwrap();
        assert_eq!(
            events
                .iter()
                .filter(|event| event.kind == "dshPrimaryProviderStarted")
                .count(),
            if chat == "retry" {
                3
            } else if uses_provider {
                2
            } else {
                0
            }
        );
        if chat == "partial-failed" {
            assert!(!events.iter().any(|event| event.kind == "toolIntent"));
            assert!(finished.outcome.as_ref().unwrap()["error"]
                .as_str()
                .unwrap()
                .contains("DSH stream middleware failed"));
            assert_eq!(
                std::fs::read_to_string(&marker).unwrap(),
                "portable\nsynthetic\n"
            );
        } else if chat.ends_with("review") {
            assert!(!marker.exists());
            assert!(events
                .iter()
                .any(|event| event.kind == "dshToolReviewUnavailable"));
            assert!(!events.iter().any(|event| event.kind == "toolIntent"));
        } else {
            let intent = events
                .iter()
                .find(|event| event.kind == "toolIntent")
                .unwrap();
            let result = events
                .iter()
                .find(|event| event.kind == "toolResult")
                .unwrap();
            assert!(intent.sequence < result.sequence);
            let expected = if uses_provider {
                "portable"
            } else {
                "synthetic"
            };
            assert_eq!(result.data["content"], format!("Echo: {expected}"));
            assert_eq!(
                std::fs::read_to_string(&marker).unwrap(),
                match chat {
                    "allowed" => "portable\n",
                    "retry" => "portable\nsynthetic\nportable\n",
                    _ => "portable\nsynthetic\n",
                }
            );
            if chat == "retry" {
                assert_eq!(
                    events
                        .iter()
                        .filter(|event| event.kind == "modelRetry")
                        .count(),
                    1
                );
                assert_eq!(
                    events
                        .iter()
                        .filter(|event| event.kind == "toolIntent")
                        .count(),
                    1
                );
            }
            let snapshot = store
                .plugin_state(
                    &dolores_core::plugin_state::Owner {
                        installation: &plugin.id,
                        session: chat,
                        revision: plugin.revision,
                        epoch: finished.lease.execution.epoch,
                        run: None,
                    },
                    &dolores_core::plugin_state::Unit {
                        name: "tool_state".into(),
                        version: 1,
                        tables: vec!["results".into()],
                        has_global: false,
                        compatible_versions: vec![],
                    },
                    dolores_core::plugin_state::Operation::Load,
                )
                .unwrap();
            assert_eq!(snapshot["tables"]["results"]["result"], expected);
        }
        command(Request::StopServices {
            id: plugin.id.clone(),
            revision: plugin.revision,
        })
        .unwrap();
    }
    assert_eq!(provider.specs.lock().unwrap().len(), 7);
    assert!(provider
        .specs
        .lock()
        .unwrap()
        .iter()
        .all(|step| step.iter().any(|tool| tool.name == "dsh_fixture_echo")));
    let contexts = provider.contexts.lock().unwrap();
    assert!(contexts[3]
        .iter()
        .any(|message| message.role == "tool" && message.content == "Echo: portable"));
    engine.call_with_dsh(Command::Shutdown).unwrap();
}

#[test]
#[ignore = "explicit pinned Node executable and staged DSH runtime required"]
fn dsh_domains_retain_state_across_worker_crash_and_isolate_installations() {
    use crate::{
        plugin_bundles::{cache::Cache, host::Request},
        Command,
    };
    use dolores_core::{SessionStore, SessionWorkspace, SkillScope};
    use std::sync::Arc;

    let (mut engine, store, provider, profile) = crate::conversation_tests::fixture();
    engine.dsh_runtime = Some(PathBuf::from(
        std::env::var_os("DOLORES_DSH_TEST_RUNTIME").expect("Select a staged DSH runtime."),
    ));
    store
        .create_workspace_session("fixture", &SessionWorkspace::default())
        .unwrap();
    let marker = profile.path().join("storage-status.txt");
    let cache = Cache::open(profile.path()).unwrap();
    let mut plugins = vec![];
    for name in ["storage-owner", "storage-neighbor"] {
        let directory = profile.path().join(name);
        std::fs::create_dir(&directory).unwrap();
        std::fs::write(directory.join("package.json"), serde_json::to_vec(&json!({
            "name": name, "version": "1.0.0", "type": "module",
            "main": "index.js",
            "peerDependencies": { "@deepseek-ai/dsh-storage-domain": "0.2.2-alpha.2", "zod": "4.4.3" },
        })).unwrap()).unwrap();
        let source = r#"
import { appendFileSync } from 'node:fs';
import { z } from 'zod';
import { defineDomain, domainTable } from '@deepseek-ai/dsh-storage-domain';
export const inject = ['storageDomain', 'storage'];
export async function apply(ctx) {
  const marker = FIXTURE_MARKER;
  const name = FIXTURE_NAME;
  const domain = await ctx.storageDomain.open(defineDomain({
    name: 'fixture', version: 1, tables: { items: domainTable(z.string()) },
    global: { schema: z.number(), initial: 0 },
  }));
  ctx.effect(() => () => domain.close());
  const items = domain.table('items');
  if (name === 'storage-neighbor') {
    if (items.size !== 0 || domain.global.get() !== 0) throw Error('Another installation read this domain.');
    await items.put('one', 'separate');
    appendFileSync(marker, 'neighbor\n');
  } else if (items.size === 0) {
    await Promise.all([items.put('one', 'retained'), items.put('__proto__', 'opaque'), domain.global.set(2)]);
    appendFileSync(marker, 'saved\n');
    process.exit(74);
  } else {
    if (items.get('one') !== 'retained' || items.get('__proto__') !== 'opaque' || domain.global.get() !== 2) {
      throw Error('Native storage did not reopen the committed domain.');
    }
    if (await items.deleteMany(['__proto__', 'missing']) !== 1) throw Error('Batch delete changed shape.');
    await domain.close();
    const backend = ctx.storage.backend.get('dolores').kv;
    const target = { name: 'fixture', version: 2, tables: ['items'], hasGlobal: true };
    const source = await backend.inspectMigration(target);
    try {
      await backend.migrate(target, source, { tables: { wrong: {} }, global: 2 });
      throw Error('Migration should have rejected the wrong table.');
    } catch (error) {
      if (error.code !== 'malformed-medium') throw error;
    }
    if ((await backend.inspectMigration(target)).digest !== source.digest) throw Error('Failed migration changed state.');
    await backend.migrate(target, source, { tables: { items: { one: { title: 'migrated' } } }, global: 3 });
    const updated = await backend.open(target);
    if ((await updated.loadAll()).tables.items.one.title !== 'migrated') throw Error('Migration was not durable.');
    await updated.close();
    const prior = await backend.open({ ...target, version: 1 });
    if ((await prior.loadAll()).tables.items.one !== 'retained') throw Error('Rollback format was not retained.');
    await prior.close();
    ctx.on('domain/changed', event => {
      appendFileSync(marker, 'unexpected change from another installation\n');
    });
    appendFileSync(marker, 'recovered\n');
  }
}
"#.replace("FIXTURE_MARKER", &serde_json::to_string(&marker).unwrap())
   .replace("FIXTURE_NAME", &serde_json::to_string(name).unwrap());
        std::fs::write(directory.join("index.js"), source).unwrap();
        let mut plugin = installed_dsh(&cache, &directory);
        plugin.id = name.into();
        plugin.revision = 1;
        plugin.enabled = true;
        plugin.active_digest = Some(plugin.versions[0].snapshot.digest.clone());
        store.save_plugin_installation(&plugin, None).unwrap();
        plugins.push(plugin);
    }
    let engine = Arc::new(engine);
    let start = |id: &str| {
        engine
            .call_with_dsh(Command::PluginBundles {
                session: "fixture".into(),
                scope: SkillScope::Global,
                request: Request::StartServices {
                    id: id.into(),
                    revision: 1,
                },
            })
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            let state = engine.dsh_service_status(id);
            if state["state"] != "starting" {
                return state;
            }
            assert!(
                Instant::now() < deadline,
                "The DSH storage fixture did not settle."
            );
            std::thread::sleep(Duration::from_millis(15));
        }
    };
    let state = start(&plugins[0].id);
    assert_eq!(state["state"], "failed", "{state}");
    assert_eq!(std::fs::read_to_string(&marker).unwrap(), "saved\n");
    for plugin in &plugins {
        let state = start(&plugin.id);
        assert_eq!(state["state"], "running", "{state}");
    }
    assert_eq!(
        std::fs::read_to_string(marker).unwrap(),
        "saved\nrecovered\nneighbor\n"
    );
    assert_eq!(provider.calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    engine.call_with_dsh(Command::Shutdown).unwrap();
}

#[test]
#[ignore = "requires explicit pinned DSH runtime and public fixture corpus"]
fn unchanged_dsh_plugins_compose_in_a_native_turn() {
    use crate::{
        plugin_bundles::{cache::Cache, host::Request, inspect_archive},
        Command,
    };
    use dolores_core::{
        conversation::PluginJournal, plugin_bundles::Ecosystem, PermissionMode, PermissionPolicy,
        SessionStore, SkillScope, ToolCall,
    };
    use sha2::{Digest, Sha256};
    use std::sync::Arc;

    let corpus = PathBuf::from(
        std::env::var_os("DOLORES_DSH_FIXTURE_CORPUS")
            .expect("Fetch the pinned DSH fixture corpus and set DOLORES_DSH_FIXTURE_CORPUS."),
    );
    let (mut engine, store, provider, profile) = crate::conversation_tests::fixture();
    engine.dsh_runtime = Some(PathBuf::from(
        std::env::var_os("DOLORES_DSH_TEST_RUNTIME").expect("Select a staged DSH runtime."),
    ));
    store
        .create_workspace_session("fixture", &steering_workspace(profile.path()))
        .unwrap();
    engine
        .set_permissions(
            "fixture",
            0,
            PermissionPolicy {
                mode: PermissionMode::FullAccess,
                ..Default::default()
            },
        )
        .unwrap();
    let directory = profile.path().join("composition");
    std::fs::create_dir_all(&directory).unwrap();
    for (file, expected) in [
        (
            "dsh-tool-todo.tgz",
            "a99bb68872c953d3fa8c1e0d9ebbb46af24ff471cbbbe600033f4e1f77669a0b",
        ),
        (
            "dsh-session-title.tgz",
            "34de80d9725b4a13bc16ac15be5184e3ceeaec65f81f68087f0cb4a90cd2b62b",
        ),
        (
            "dsh-persona.tgz",
            "505cf009515831609d30356e689446614180cf07385ae4de4d746c0b5aea8d01",
        ),
    ] {
        let bytes = std::fs::read(corpus.join(file)).unwrap();
        assert_eq!(format!("{:x}", Sha256::digest(&bytes)), expected);
        let inspected = inspect_archive(Ecosystem::Dsh, &bytes, None).unwrap();
        let destination = directory
            .join("node_modules")
            .join(&inspected.snapshot.manifest.name);
        for (path, bytes) in inspected.tree.files() {
            let file = destination.join(path);
            std::fs::create_dir_all(file.parent().unwrap()).unwrap();
            std::fs::write(file, bytes).unwrap();
        }
    }
    std::fs::write(directory.join("package.json"), r#"{
      "name":"upstream-composition", "version":"1.0.0", "type":"module", "main":"index.js",
      "dependencies": {
        "@deepseek-ai/dsh-session-title":"0.2.2-alpha.2", "@deepseek-ai/dsh-tool-todo":"0.2.2-alpha.2",
        "@deepseek-ai/dsh-persona":"0.2.2-alpha.2"
      },
      "peerDependencies": {
        "@deepseek-ai/cordis":"4.0.6-alpha.1", "@deepseek-ai/schemastery":"3.18.6-alpha.1",
        "@deepseek-ai/dsh-tools":"0.2.2-alpha.2", "@deepseek-ai/dsh-llm":"0.2.2-alpha.2",
        "@deepseek-ai/dsh-util-values":"0.2.2-alpha.2", "@deepseek-ai/dsh-session":"0.2.2-alpha.2",
        "@deepseek-ai/dsh-system-prompt":"0.2.2-alpha.2", "zod":"4.4.3"
      }
    }"#).unwrap();
    std::fs::write(
        directory.join("index.js"),
        r#"
import Title from '@deepseek-ai/dsh-session-title';
import * as Todo from '@deepseek-ai/dsh-tool-todo';
import * as Persona from '@deepseek-ai/dsh-persona';
export const inject = ['agents'];
export async function apply(ctx) {
  await ctx.plugin(Title, { fallbackMaxWords: 4, fallbackMaxBytes: 48, maxTitleBytes: 80 });
  await ctx.plugin(Todo, { allowParallelInProgress: false });
  const { agent } = await ctx.agents.create({});
  await agent.ctx.plugin(Persona, { prefix: 'Use the synthetic fixture checklist.' });
  agent.followup({ id: 'upstream', role: 'user', source: { kind: 'user' },
    content: [{ type: 'text', text: 'Create a sample synthetic task list.' }] });
  await agent.whenIdle();
}
"#,
    )
    .unwrap();
    let mut plugin = installed_dsh(&Cache::open(profile.path()).unwrap(), &directory);
    plugin.revision = 1;
    plugin.enabled = true;
    plugin.active_digest = Some(plugin.versions[0].snapshot.digest.clone());
    store.save_plugin_installation(&plugin, None).unwrap();
    *provider.tool.lock().unwrap() = Some(ToolCall {
        id: "todo-upstream".into(),
        name: "dsh_todo_write".into(),
        arguments: r#"{"todos":[{"content":"Verify the synthetic task","status":"in_progress"}]}"#
            .into(),
    });
    let engine = Arc::new(engine);
    engine
        .call_with_dsh(Command::PluginBundles {
            session: "fixture".into(),
            scope: SkillScope::Global,
            request: Request::StartServices {
                id: plugin.id.clone(),
                revision: 1,
            },
        })
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(8);
    loop {
        let status = engine.dsh_service_status(&plugin.id);
        assert_ne!(status["state"], "failed", "{status}");
        if status["state"] == "running" {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "The unchanged package composition did not settle."
        );
        std::thread::sleep(Duration::from_millis(15));
    }
    let receipt = store
        .conversation_receipt(&format!("plugin:{}:fixture", plugin.id), "upstream")
        .unwrap()
        .unwrap();
    assert_eq!(
        receipt.state,
        dolores_core::conversation::InputState::Completed,
        "{receipt:?}"
    );
    let proof = receipt.lease.plugin_event.unwrap();
    let events = store
        .read_plugin_events(
            &PluginJournal {
                segment: &proof.segment,
                session: "fixture",
                installation: &plugin.id,
                revision: 1,
                epoch: receipt.lease.execution.epoch,
            },
            None,
            false,
        )
        .unwrap();
    let title = events
        .events
        .iter()
        .find(|entry| entry["event"]["type"] == "session/title")
        .unwrap();
    let todo = events
        .events
        .iter()
        .find(|entry| entry["event"]["type"] == "todo/write")
        .unwrap();
    assert_eq!(title["event"]["data"]["title"], "Create a sample synthetic");
    assert_eq!(todo["event"]["data"]["todos"][0]["status"], "in_progress");
    assert!(title["event"]["seq"].as_u64().unwrap() < todo["event"]["seq"].as_u64().unwrap());
    let run_events = store
        .run_events("fixture", &receipt.lease.execution.run)
        .unwrap();
    let result = run_events
        .iter()
        .find(|entry| entry.kind == "toolResult")
        .unwrap();
    assert_eq!(
        result.data["content"],
        "Updated todo list: 0 pending, 1 in progress, 0 completed."
    );
    let contexts = provider.contexts.lock().unwrap();
    assert_eq!(contexts.len(), 2);
    for model_step in contexts.iter() {
        assert!(model_step.iter().any(|message| {
            message.role == "system"
                && message
                    .content
                    .contains("Use the synthetic fixture checklist.")
        }));
    }
    drop(contexts);
    engine.call_with_dsh(Command::Shutdown).unwrap();
    assert_eq!(engine.dsh_service_status(&plugin.id)["state"], "stopped");
}

#[test]
#[ignore = "explicit staged DSH runtime required"]
fn dsh_model_streams_an_attributed_agentless_job_and_cancels_a_second_job() {
    use crate::{
        plugin_bundles::{cache::Cache, host::Request},
        Command,
    };
    use dolores_core::{RequestSettings, RunState, SessionStore, SessionWorkspace, SkillScope};
    use std::sync::{atomic::Ordering::SeqCst, Arc};

    let (mut engine, store, provider, profile) = crate::conversation_tests::fixture();
    engine.dsh_runtime = Some(PathBuf::from(
        std::env::var_os("DOLORES_DSH_TEST_RUNTIME").expect("Select a staged runtime."),
    ));
    store
        .create_workspace_session("fixture", &SessionWorkspace::default())
        .unwrap();
    store.save_draft("fixture", "Keep this draft.").unwrap();
    *provider.settings.lock().unwrap() = RequestSettings {
        max_output_tokens: Some(48),
        timeout_seconds: 60,
        ..Default::default()
    };
    *provider.usage.lock().unwrap() = Some(dolores_core::TokenUsage {
        input_tokens: Some(9),
        output_tokens: Some(3),
        cached_input_tokens: Some(2),
        ..Default::default()
    });
    let directory = profile.path().join("model-job");
    std::fs::create_dir(&directory).unwrap();
    std::fs::write(
        directory.join("package.json"),
        r#"{
        "name":"model-job", "version":"1.0.0", "type":"module", "main":"index.js",
        "peerDependencies":{"@deepseek-ai/dsh-llm":"0.2.2-alpha.2"}
    }"#,
    )
    .unwrap();
    let marker = profile.path().join("job-fixture.json");
    let trigger = profile.path().join("start-held-job");
    let release = profile.path().join("cancel-held-job");
    let source = r#"
import { existsSync, writeFileSync } from 'node:fs';
import { setTimeout as wait } from 'node:timers/promises';
export const inject = ['llm'];
export function apply(ctx) {
  const lifetime = new AbortController();
  const run = async () => {
    const [model] = await ctx.llm.listModels('dolores');
    const options = { provider: 'dolores', model: model.id, maxTokens: 48,
      purpose: 'session-title', messages: [{ role: 'user', content: [{ type: 'text', text: 'Synthetic title fixture' }] }] };
    const rejected = [];
    for await (const item of ctx.llm.stream({ ...options, model: 'unselected-model' })) rejected.push(item);
    if (rejected.length !== 1 || rejected[0].reason?.kind !== 'error') {
      throw Error('Unselected model was not refused.');
    }
    const chunks = [];
    for await (const item of ctx.llm.stream(options)) chunks.push(item);
    const text = chunks.filter(chunk => chunk.type === 'text-delta').map(chunk => chunk.text).join('');
    const usage = chunks.find(chunk => chunk.type === 'usage')?.usage;
    writeFileSync(FIXTURE_MARKER, JSON.stringify({ text, usage, finish: chunks.at(-1).reason.kind }));
    while (!existsSync(FIXTURE_TRIGGER)) await wait(10, undefined, { signal: lifetime.signal });
    const controller = new AbortController();
    const signal = AbortSignal.any([lifetime.signal, controller.signal]);
    const abort = async () => {
      while (!existsSync(FIXTURE_RELEASE)) await wait(10, undefined, { signal });
      controller.abort();
    };
    void abort().catch(() => {});
    const cancelled = [];
    for await (const item of ctx.llm.stream({ ...options, signal })) cancelled.push(item);
    writeFileSync(FIXTURE_MARKER, JSON.stringify({ finish: cancelled.at(-1).reason.kind }));
  };
  const started = run().catch(error => {
    if (!lifetime.signal.aborted) writeFileSync(FIXTURE_MARKER, JSON.stringify({ error: String(error.stack) }));
  });
  ctx.effect(() => async () => { lifetime.abort(); await started; });
}
"#.replace("FIXTURE_MARKER", &serde_json::to_string(&marker).unwrap())
   .replace("FIXTURE_TRIGGER", &serde_json::to_string(&trigger).unwrap())
   .replace("FIXTURE_RELEASE", &serde_json::to_string(&release).unwrap());
    std::fs::write(directory.join("index.js"), source).unwrap();
    let mut plugin = installed_dsh(&Cache::open(profile.path()).unwrap(), &directory);
    plugin.revision = 1;
    plugin.enabled = true;
    plugin.active_digest = Some(plugin.versions[0].snapshot.digest.clone());
    store.save_plugin_installation(&plugin, None).unwrap();
    let engine = Arc::new(engine);
    engine
        .call_with_dsh(Command::PluginBundles {
            session: "fixture".into(),
            scope: SkillScope::Global,
            request: Request::StartServices {
                id: plugin.id.clone(),
                revision: 1,
            },
        })
        .unwrap();
    let wait = |condition: &dyn Fn() -> bool| {
        let deadline = Instant::now() + Duration::from_secs(8);
        while !condition() {
            let state = engine.dsh_service_status(&plugin.id);
            assert_ne!(state["state"], "failed", "{state}");
            assert!(
                Instant::now() < deadline,
                "DSH model fixture did not settle: {}",
                std::fs::read_to_string(&marker).unwrap_or_default()
            );
            std::thread::sleep(Duration::from_millis(15));
        }
    };
    wait(&|| marker.exists());
    let initial: Value = serde_json::from_slice(&std::fs::read(&marker).unwrap()).unwrap();
    assert_eq!(initial["text"], "Native Dolores reply", "{initial}");
    assert_eq!(initial["finish"], "stop");
    assert_eq!(initial["usage"]["inputTokens"], 7);
    assert_eq!(initial["usage"]["cacheReadTokens"], 2);
    provider.waiting.store(true, SeqCst);
    std::fs::write(trigger, "start").unwrap();
    wait(&|| provider.calls.load(SeqCst) == 2);
    std::fs::write(release, "stop").unwrap();
    wait(&|| {
        store
            .runs("fixture")
            .unwrap()
            .iter()
            .any(|run| run.state == RunState::Cancelled)
            && !engine.active.lock().unwrap().is_some()
    });
    wait(&|| {
        std::fs::read(&marker)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .is_some_and(|result| result["finish"] == "aborted")
    });
    assert_eq!(provider.calls.load(SeqCst), 2);
    let runs = store.runs("fixture").unwrap();
    assert_eq!(runs.len(), 2);
    let completed = runs
        .iter()
        .find(|run| run.state == RunState::Completed)
        .unwrap();
    assert_eq!(completed.settings.max_output_tokens, Some(48));
    let events = store.run_events("fixture", &completed.id).unwrap();
    assert_eq!(events[0].data["installation"], plugin.id);
    assert_eq!(events[0].data["revision"], 1);
    assert_eq!(events[0].data["purpose"], "session-title");
    assert_eq!(events[1].data["usage"]["inputTokens"], 9);
    assert_eq!(store.saved_draft("fixture").unwrap(), "Keep this draft.");
    assert!(store
        .messages_page("fixture", None, false, 2)
        .unwrap()
        .items
        .is_empty());
    engine.call_with_dsh(Command::Shutdown).unwrap();
}

fn steering_workspace(profile: &std::path::Path) -> dolores_core::SessionWorkspace {
    let root = profile.join("project");
    std::fs::create_dir(&root).unwrap();
    dolores_core::SessionWorkspace {
        kind: dolores_core::WorkspaceKind::Project,
        root: Some(root.to_string_lossy().into_owned()),
    }
}

#[test]
#[ignore = "explicit staged DSH runtime required"]
fn desktop_settings_owns_service_mount_stop_disable_and_quit() {
    use crate::{
        plugin_bundles::{cache::Cache, host::Request},
        Command,
    };
    use dolores_core::{SessionStore, SessionWorkspace, SkillScope};
    use std::sync::Arc;

    let (mut engine, store, _, profile) = crate::conversation_tests::fixture();
    let runtime = PathBuf::from(
        std::env::var_os("DOLORES_DSH_TEST_RUNTIME").expect("Select a staged DSH runtime."),
    );
    engine.dsh_runtime = Some(runtime);
    store
        .create_workspace_session("selected", &SessionWorkspace::default())
        .unwrap();
    store
        .save_draft("selected", "Keep my desktop draft.")
        .unwrap();
    let cache = Cache::open(profile.path()).unwrap();
    let marker = profile.path().join("settings-services.txt");
    let marker_json = serde_json::to_string(&marker).unwrap();
    let layer = format!("- insert: [{{id: 'service', name: 'example-fixture', config: {{marker: {marker_json}, label: fixture}}}}]");
    let source = bundle_fixture(profile.path(), [&layer, "[]"]);
    let mut plugin = installed_dsh(&cache, &source);
    plugin.revision = 1;
    store.save_plugin_installation(&plugin, None).unwrap();
    let digest = &plugin.versions[0].snapshot.digest;
    let engine = Arc::new(engine);
    let call = |request| {
        engine.call_with_dsh(Command::PluginBundles {
            session: "selected".into(),
            scope: SkillScope::Global,
            request,
        })
    };
    let activate = |revision, enabled| Request::Activate {
        id: plugin.id.clone(),
        revision,
        digest: digest.clone(),
        enabled,
    };
    let start = |revision| Request::StartServices {
        id: plugin.id.clone(),
        revision,
    };
    let status = |revision| {
        call(Request::ServiceStatus {
            id: plugin.id.clone(),
            revision,
        })
        .unwrap()
    };
    let running = |revision| {
        assert_eq!(call(start(revision)).unwrap()["state"], "starting");
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            let view = status(revision);
            if view["state"] == "running" {
                break;
            }
            assert_eq!(view["state"], "starting", "{view}");
            assert!(
                Instant::now() < deadline,
                "DSH services did not finish starting"
            );
            std::thread::sleep(Duration::from_millis(25));
        }
    };

    assert!(call(start(1)).is_err());
    call(activate(1, true)).unwrap();
    assert!(
        !marker.exists(),
        "Enabling alone must not evaluate a plugin"
    );
    assert!(call(start(1)).is_err());
    running(2);
    assert!(call(start(2)).is_err());
    call(Request::StopServices {
        id: plugin.id.clone(),
        revision: 2,
    })
    .unwrap();
    assert_eq!(status(2)["state"], "stopped");
    running(2);
    call(activate(2, false)).unwrap();
    assert_eq!(status(3)["state"], "stopped");
    call(activate(3, true)).unwrap();
    running(4);
    engine.call_with_dsh(Command::Shutdown).unwrap();
    let evidence = std::fs::read_to_string(marker).unwrap();
    assert_eq!(evidence, "mounted fixture\ndisposed fixture\n".repeat(3));
    assert_eq!(
        store.saved_draft("selected").unwrap(),
        "Keep my desktop draft."
    );
}

#[test]
#[ignore = "explicit pinned Node executable and staged DSH runtime required"]
fn native_channel_listener_delivers_one_turn_through_the_owned_dsh_host() {
    use crate::{
        plugin_bundles::{cache::Cache, host::Request},
        Command,
    };
    use dolores_core::{SessionStore, SessionWorkspace, SkillScope};
    use std::sync::{atomic::Ordering::SeqCst, Arc};
    let (mut engine, store, provider, profile) = crate::conversation_tests::fixture();
    engine.dsh_runtime = Some(PathBuf::from(
        std::env::var_os("DOLORES_DSH_TEST_RUNTIME").expect("Select a staged DSH runtime."),
    ));
    store
        .create_workspace_session("selected", &SessionWorkspace::default())
        .unwrap();
    let directory = profile.path().join("channel-package");
    let marker = profile.path().join("channel-receipt.jsonl");
    std::fs::create_dir(&directory).unwrap();
    std::fs::write(
        directory.join("package.json"),
        serde_json::to_vec(&json!({
            "name":"@xmanrui/dsh-im","version":"5.7.0","main":"index.js","type":"module","dsh":{}
        }))
        .unwrap(),
    )
    .unwrap();
    let fixture = include_str!("../../../../adapters/dsh/transport/fixtures/channel.mjs")
        .replace("FIXTURE_MARKER", &serde_json::to_string(&marker).unwrap());
    std::fs::write(directory.join("index.js"), fixture).unwrap();
    let mut plugin = installed_dsh(&Cache::open(profile.path()).unwrap(), &directory);
    plugin.revision = 1;
    plugin.enabled = true;
    plugin.active_digest = Some(plugin.versions[0].snapshot.digest.clone());
    store.save_plugin_installation(&plugin, None).unwrap();
    let engine = Arc::new(engine);
    let request = serde_json::from_value(
        json!({"action":"create","installation":plugin.id,"revision":1,
        "config":{"domain":"lark","appId":"cli_fixture","botOpenId":"ou_fixture_bot",
                  "ownerOpenId":"ou_fixture_owner","secret":"fixture-placeholder"}}),
    )
    .unwrap();
    engine
        .call_with_dsh(Command::ChannelSettings { request })
        .unwrap();
    engine
        .call_with_dsh(Command::PluginBundles {
            session: "selected".into(),
            scope: SkillScope::Global,
            request: Request::StartServices {
                id: plugin.id.clone(),
                revision: 1,
            },
        })
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(12);
    loop {
        let status = engine.dsh_service_status(&plugin.id);
        assert!(status["state"] != "failed", "{status}");
        if std::fs::read_to_string(&marker)
            .unwrap_or_default()
            .contains("delivery")
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "Channel fixture timed out. Status {status}"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let first: Vec<_> = std::fs::read_to_string(&marker)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect();
    assert_eq!(
        first,
        [
            json!({"kind":"receive","accepted":true,"deduplicated":true}),
            json!({"kind":"delivery","text":"Native Dolores reply"})
        ]
    );
    assert_eq!(provider.calls.load(SeqCst), 1);
    let settings = |value| {
        engine.call_with_dsh(Command::ChannelSettings {
            request: serde_json::from_value(value).unwrap(),
        })
    };
    let binding = store.private_channel_destinations().unwrap().remove(0);
    let route: dolores_core::channel::CompanionRoute = serde_json::from_value(settings(json!({
        "action":"companionDestination","session":binding.session,"bindingRevision":binding.revision,"revision":0,
    })).unwrap()).unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs() as i64;
    let minute = (now / 60 % 1440) as u16;
    let mut state = store.companion_state().unwrap();
    state.policy.enabled = true;
    state.policy.model = "fixture".into();
    state.policy.start = (minute + 1380) % 1440;
    state.policy.end = (minute + 60) % 1440;
    state.next_opportunity = Some(now);
    store.save_companion_state(&state, state.revision).unwrap();
    let candidate = dolores_core::companionship::CompanionCandidate {
        id: "fixture-initiative".into(),
        policy_revision: state.policy.revision,
        created: now,
        expires: now + dolores_core::companionship::EXPIRY,
        workspace: Default::default(),
        kind: "chat".into(),
        body: String::new(),
        citation: None,
        source: None,
        channel: Some(route),
    };
    assert!(store
        .claim_companion(now, true, false, 0, candidate.clone())
        .unwrap()
        .is_some());
    assert!(store
        .finish_companion(
            &candidate.id,
            Some("Would a short example help today?"),
            None,
            None,
            now,
            true,
            false
        )
        .unwrap()
        .is_some());
    let deadline = Instant::now() + Duration::from_secs(5);
    while !std::fs::read_to_string(&marker)
        .unwrap()
        .contains("Would a short example help today?")
    {
        assert!(
            Instant::now() < deadline,
            "Initiative was not delivered through the owned host."
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let connector = store.channel_accounts().unwrap().remove(0);
    settings(json!({"action":"unlink","account":connector.id,"revision":connector.revision}))
        .unwrap();
    let unlinked = settings(json!({"action":"list"})).unwrap();
    assert_eq!(unlinked["items"][0]["hasCredential"], false);
    assert_eq!(unlinked["items"][0]["account"]["enabled"], false);
    assert!(std::fs::read_to_string(&marker).unwrap().contains("closed"));
    let revision = unlinked["items"][0]["account"]["revision"]
        .as_u64()
        .unwrap();
    settings(json!({"action":"replaceSecret","account":connector.id,"revision":revision,"secret":"fixture-placeholder"})).unwrap();
    settings(
        json!({"action":"setEnabled","account":connector.id,"revision":revision,"enabled":true}),
    )
    .unwrap();
    engine
        .call_with_dsh(Command::PluginBundles {
            session: "selected".into(),
            scope: SkillScope::Global,
            request: Request::StartServices {
                id: plugin.id.clone(),
                revision: 1,
            },
        })
        .unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while std::fs::read_to_string(&marker)
        .unwrap()
        .matches("\"receive\"")
        .count()
        != 2
    {
        assert!(
            Instant::now() < deadline,
            "Listener did not recover after explicit reconnect."
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(provider.calls.load(SeqCst), 1);
    engine.call_with_dsh(Command::Shutdown).unwrap();
    assert_eq!(
        std::fs::read_to_string(&marker)
            .unwrap()
            .matches("\"closed\"")
            .count(),
        2
    );
}

#[test]
#[ignore = "explicit pinned Node executable and staged DSH runtime required"]
fn desktop_composes_reviewed_dependencies_and_revokes_dependents_without_stopping_other_mounts() {
    use crate::{
        plugin_bundles::{cache::Cache, host::Request},
        Command,
    };
    use dolores_core::{plugin_bundles::Installation, SessionStore, SessionWorkspace, SkillScope};
    use std::sync::{atomic::Ordering::SeqCst, Arc};

    let (mut engine, store, provider, profile) = crate::conversation_tests::fixture();
    engine.dsh_runtime = Some(PathBuf::from(
        std::env::var_os("DOLORES_DSH_TEST_RUNTIME").expect("Select a staged DSH runtime."),
    ));
    for chat in ["selected", "separate"] {
        let workspace = if chat == "selected" {
            steering_workspace(profile.path())
        } else {
            SessionWorkspace::default()
        };
        store.create_workspace_session(chat, &workspace).unwrap();
    }
    store
        .save_draft("selected", "Keep the selected chat draft.")
        .unwrap();
    store.set_auto_compact("selected", true).unwrap();
    provider.protocol_pressure.store(85, SeqCst);
    let child_settings = dolores_core::RequestSettings {
        max_output_tokens: Some(48),
        timeout_seconds: 60,
        ..Default::default()
    };
    store.save_request_settings(&child_settings).unwrap();
    *provider.settings.lock().unwrap() = child_settings;
    let scope = dolores_core::SettingsScope::Thread;
    let mut saved_settings = store.scoped_settings(scope, "selected").unwrap();
    saved_settings.patch.task = Some(dolores_core::TaskBudget {
        model_calls: Some(6),
        ..Default::default()
    });
    store
        .save_scoped_settings(
            scope,
            "selected",
            saved_settings.revision,
            &saved_settings.patch,
        )
        .unwrap();
    let cache = Cache::open(profile.path()).unwrap();
    let marker = profile.path().join("dependency-effects.txt");
    let install = |name: &str, dependency: Option<&str>, code: &str| {
        let layer = format!(
            "- insert: [{{id: 'service', name: '{name}', config: {{marker: {}}}}}]",
            serde_json::to_string(&marker).unwrap()
        );
        let source = bundle_fixture(&profile.path().join(name), [&layer, "[]"]);
        let manifest_path = source.join("package.json");
        let mut manifest: Value =
            serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
        manifest["name"] = json!(name);
        if let Some(dependency) = dependency {
            manifest["peerDependencies"][dependency] = json!("^1.0.0");
        }
        std::fs::write(manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
        std::fs::write(source.join("index.js"), code).unwrap();
        let mut plugin = installed_dsh(&cache, &source);
        plugin.id = name.into();
        plugin.revision = 1;
        plugin.enabled = true;
        plugin.active_digest = Some(plugin.versions[0].snapshot.digest.clone());
        store.save_plugin_installation(&plugin, None).unwrap();
        plugin
    };
    let service = install(
        "fixture-provider",
        None,
        r#"
import { appendFileSync } from 'node:fs';
export const label = 'library';
export function apply(ctx, { marker }) {
  ctx.provide('fixtureService', 42);
  appendFileSync(marker, 'provider ' + process.pid + '\n');
  ctx.effect(() => () => appendFileSync(marker, 'disposed provider\n'));
}
"#,
    );
    let consumer = install(
        "fixture-consumer",
        Some("fixture-provider"),
        r#"
import { appendFileSync, existsSync } from 'node:fs';
import { randomUUID } from 'node:crypto';
import { setTimeout as wait } from 'node:timers/promises';
import { label } from 'fixture-provider';
export const inject = ['agents', 'fixtureService', 'systemPrompt', 'llm'];
export async function apply(ctx, { marker }) {
  if (label !== 'library' || ctx.fixtureService !== 42) throw new Error('Wrong dependency.');
  appendFileSync(marker, 'consumer ' + process.pid + '\n');
  ctx.effect(() => () => appendFileSync(marker, 'disposed consumer\n'));
  ctx.systemPrompt.section({ name: 'last', order: 100, text: 'Last fixture section.' });
  ctx.systemPrompt.section({ name: 'first', order: 10, text: 'Scoped value {{fixture_value}}.' });
  ctx.systemPrompt.variable('fixture_value', () => 'global');
  let refreshes = 0;
  ctx.systemPrompt.context({ name: 'dynamic', order: 0, text: () => 'Runtime observation ' + ++refreshes });
  let assembled = false;
  const handle = await ctx.agents.create({ setup(agentCtx) {
    async function summarize(model, signal) {
      const events = [];
      for await (const event of ctx.llm.stream({ provider: 'dolores', model, signal,
        purpose: 'compaction', maxTokens: 48,
        messages: [{ role: 'user', content: [{ type: 'text', text: 'Fixture checkpoint' }] }],
      })) events.push(event);
      return events;
    }
    async function queueSteering(agent, signal, id, parts) {
      const claimed = Promise.withResolvers();
      const unlisten = agentCtx.on('agent/inbox/claimed', ({ message }) => {
        if (message.id === id) claimed.resolve();
      });
      signal.addEventListener('abort', claimed.resolve, { once: true });
      try {
        agent.steer({ id, role: 'user', source: { kind: 'user' },
          content: parts.map(text => ({ type: 'text', text })) });
        await claimed.promise;
        signal.throwIfAborted();
      } finally {
        signal.removeEventListener('abort', claimed.resolve);
        unlisten();
      }
    }
    agentCtx.systemPrompt.variable('fixture_value', () => 'local');
    agentCtx.on('agent/compaction-policy', ({ agent, trigger, capacity, protocolPressure, signal }) => {
      signal.throwIfAborted();
      if (agent.ctx !== agentCtx || trigger !== 'pressure' || !capacity.recoveryAvailable
          || protocolPressure !== 85 || !Object.isFrozen(capacity)) {
        throw new Error('Wrong native compaction proposal.');
      }
      return 'defer';
    });
    agentCtx.on('system-prompt/assemble', async (_assembly, _context, next) => {
      const assembly = await next();
      assembled = true;
      return assembly;
    });
    agentCtx.on('agent/pre-step', async ({ messages, agent, step, modelSelection, signal }, next) => {
      if (agent.ctx !== agentCtx || modelSelection.provider !== 'dolores' || !assembled) {
        throw new Error('Wrong pre-step owner or position.');
      }
      assembled = false;
      const decision = await next();
      const snapshot = decision.messages.find(message => message.source.kind === 'runtime-context');
      if (snapshot?.source.form !== 'snapshot' || snapshot.source.sections[0]?.name !== 'dynamic') {
        throw new Error('The default pre-step decision did not expose runtime context.');
      }
      if (step === 3) {
        if (messages.length !== 1 || messages[0].id !== 'cancel-steering') {
          throw new Error('Pre-step repeated a prior claim or missed new steering.');
        }
        const history = agent.session.snapshotEvents().filter(event => event.type === 'user/message');
        if (history.filter(event => event.data.source.kind === 'runtime-context').length !== 2
            || history.filter(event => event.data.source.kind === 'fixture-clock').length !== 1
            || history.filter(event => event.data.id === 'active-steering').length !== 1) {
          throw new Error('Previously admitted context or steering did not project exactly once.');
        }
        const headers = agent.session.snapshotEvents().filter(event => event.type === 'request/header');
        if (headers.map(event => event.data.reason).join(',') !== 'initial,series'
            || agent.session.requestContext()?.provider !== 'dolores'
            || agent.session.requestHeader()?.config.model !== 'fixture') {
          appendFileSync(marker, 'route mismatch ' + JSON.stringify({
            reasons: headers.map(event => event.data.reason), context: agent.session.requestContext(),
          }) + '\n');
          throw new Error('Native request series or model route was not projected.');
        }
        const canceled = () => appendFileSync(marker, 'third pre-step canceled\n');
        signal.addEventListener('abort', canceled, { once: true });
        try {
          appendFileSync(marker, 'third pre-step pending\n');
          while (!existsSync(marker + '.hold')) await wait(5, undefined, { signal });
          await summarize(modelSelection.model, signal);
          signal.throwIfAborted();
          throw new Error('The held auxiliary request should be canceled.');
        } finally {
          signal.removeEventListener('abort', canceled);
        }
      }
      if (step === 2) {
        if (messages.length !== 1 || messages[0].id !== 'active-steering'
            || messages[0].source.kind !== 'user'
            || messages[0].content.map(part => part.text).join('\n') !== 'Keep this instruction.\nSecond part.'
            || decision.messages[0]?.id !== 'active-steering') {
          throw new Error('Pre-step did not offer the claimed next-step input.');
        }
        await queueSteering(agent, signal, 'cancel-steering', ['Preserve this queued input on Stop.']);
        return { ...decision, startsRequestSeries: true };
      }
      if (step !== 1) throw new Error('Wrong pre-step number or offered input.');
      if (messages[0]?.id === 'rewrite-input') return { ...decision, messages: [] };
      if (messages[0]?.id === 'reject-step') return { kind: 'reject' };
      if (messages[0]?.id === 'oversized-context') return { ...decision, messages: [...decision.messages, {
        id: randomUUID(), role: 'user', source: { kind: 'fixture-clock' },
        content: [{ type: 'text', text: 'x'.repeat(16 * 1024) }],
      }] };
      if (decision.messages[0]?.content[0]?.text !== 'Keep this dependency-owned turn open.') {
        throw new Error('Missing admitted pre-step input.');
      }
      const auxiliary = await summarize(modelSelection.model, signal);
      if (auxiliary.at(-1).reason?.kind !== 'stop'
          || auxiliary.filter(event => event.type === 'text-delta').map(event => event.text).join('') !== 'Native Dolores reply') {
        appendFileSync(marker, 'auxiliary failed ' + JSON.stringify(auxiliary.at(-1)) + '\n');
        throw new Error('The parent-owned auxiliary request failed.');
      }
      await queueSteering(agent, signal, 'active-steering', ['Keep this instruction.', 'Second part.']);
      return { ...decision, messages: [...decision.messages, {
        id: randomUUID(), role: 'user', source: { kind: 'fixture-clock' },
        content: [{ type: 'text', text: 'Scoped observation from pre-step.' }],
      }] };
    });
  } });
  const removeInvalid = ctx.systemPrompt.section({
    name: 'fixture-invalid', order: 0, text: '{{missing_variable}}',
  });
  const unlisten = handle.agent.ctx.on('agent/error', ({ error }) => {
    if (error.message.includes('DSH prompt preparation failed')) {
      appendFileSync(marker, 'prompt failure reported\n');
    }
  });
  handle.agent.followup({ id: 'invalid-prompt', role: 'user', source: { kind: 'user' },
    content: [{ type: 'text', text: 'Stop before sending this request.' }] });
  await handle.agent.whenIdle();
  unlisten();
  removeInvalid();
  handle.agent.followup({ id: 'rewrite-input', role: 'user', source: { kind: 'user' },
    content: [{ type: 'text', text: 'This original input cannot be removed.' }] });
  await handle.agent.whenIdle();
  handle.agent.followup({ id: 'reject-step', role: 'user', source: { kind: 'user' },
    content: [{ type: 'text', text: 'This proposed request is blocked.' }] });
  await handle.agent.whenIdle();
  handle.agent.followup({ id: 'oversized-context', role: 'user', source: { kind: 'user' },
    content: [{ type: 'text', text: 'This request would exceed the contribution limit.' }] });
  await handle.agent.whenIdle();
  handle.agent.followup({ id: 'series-fixture', role: 'user', source: { kind: 'user' },
    content: [{ type: 'text', text: 'Keep this dependency-owned turn open.' }] });
}
"#,
    );
    let unrelated = install(
        "fixture-unrelated",
        None,
        r#"
import { appendFileSync } from 'node:fs';
export const inject = ['agents', 'sessions', 'systemPrompt'];
export function apply(ctx, { marker }) {
  if (ctx.get('fixtureService') !== undefined) throw new Error('Provider leaked outside its dependency scopes.');
  ctx.provide('fixtureService', 7);
  appendFileSync(marker, 'unrelated ' + process.pid + '\n');
  ctx.on('session/event', () => appendFileSync(marker, 'unexpected session event\n'));
  ctx.on('system-prompt/assemble', () => { throw new Error('Prompt assembly leaked to another mount.'); });
  ctx.on('agent/pre-step', () => { throw new Error('Pre-step leaked to another mount.'); });
  ctx.on('agent/compaction-policy', () => { throw new Error('Compaction policy leaked to another mount.'); });
  ctx.on('llm/stream', () => { throw new Error('Model stream leaked to another mount.'); });
  ctx.effect(() => {
    if (ctx.agents.list().length) appendFileSync(marker, 'unexpected agent\n');
  });
  ctx.effect(() => () => appendFileSync(marker, 'disposed unrelated\n'));
}
"#,
    );
    let engine = Arc::new(engine);
    let call = |chat: &str, request| {
        engine.call_with_dsh(Command::PluginBundles {
            session: chat.into(),
            scope: SkillScope::Global,
            request,
        })
    };
    let status = |chat: &str, plugin: &Installation, revision| {
        call(
            chat,
            Request::ServiceStatus {
                id: plugin.id.clone(),
                revision,
            },
        )
        .unwrap()
    };
    let start = |chat: &str, plugin: &Installation, revision| {
        call(
            chat,
            Request::StartServices {
                id: plugin.id.clone(),
                revision,
            },
        )
        .unwrap();
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let view = status(chat, plugin, revision);
            if view["state"] != "starting" {
                break view;
            }
            assert!(Instant::now() < deadline, "DSH startup timed out");
            std::thread::sleep(Duration::from_millis(20));
        }
    };
    assert_eq!(start("separate", &service, 1)["state"], "running");
    let denied = start("selected", &consumer, 1);
    assert_eq!(denied["state"], "failed");
    assert!(
        denied["error"]
            .as_str()
            .unwrap()
            .contains("fixture-provider"),
        "{denied}"
    );
    call(
        "separate",
        Request::StopServices {
            id: service.id.clone(),
            revision: 1,
        },
    )
    .unwrap();

    assert_eq!(start("selected", &service, 1)["state"], "running");
    assert_eq!(start("selected", &unrelated, 1)["state"], "running");
    *provider.tool.lock().unwrap() = Some(dolores_core::ToolCall {
        id: "fixture-discovery".into(),
        name: "discover_tools".into(),
        arguments: r#"{"names":["read_task_history"]}"#.into(),
    });
    let mounted = start("selected", &consumer, 1);
    assert_eq!(
        mounted["state"],
        "running",
        "{mounted}\n{}",
        std::fs::read_to_string(&marker).unwrap_or_default()
    );
    let deadline = Instant::now() + Duration::from_secs(5);
    while !std::fs::read_to_string(&marker)
        .unwrap_or_default()
        .contains("third pre-step pending")
    {
        assert!(
            Instant::now() < deadline,
            "The dependency-owned turn did not reach its next pre-step hook.\n{}\n{:?}",
            std::fs::read_to_string(&marker).unwrap_or_default(),
            store
                .conversation_receipt("plugin:fixture-consumer:selected", "series-fixture")
                .unwrap(),
        );
        std::thread::sleep(Duration::from_millis(15));
    }
    provider.waiting.store(true, SeqCst);
    std::fs::write(format!("{}.hold", marker.display()), b"").unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    while provider.calls.load(SeqCst) < 4 {
        assert!(
            Instant::now() < deadline,
            "The second DSH child did not reach its provider."
        );
        std::thread::sleep(Duration::from_millis(15));
    }
    {
        let active = engine.active.lock().unwrap();
        let client = active.client_id("selected").unwrap();
        let shared = active
            .dsh_run(client)
            .unwrap()
            .dsh_prompt
            .get()
            .unwrap()
            .budget
            .get()
            .unwrap();
        assert_eq!(shared.usage().model_calls, 5);
    }
    {
        let contexts = provider.contexts.lock().unwrap();
        assert!(contexts.len() >= 2);
        let selected = contexts
            .iter()
            .find(|context| {
                context
                    .iter()
                    .any(|message| message.content.contains("Scoped value local."))
            })
            .expect("selected DSH context");
        let system = &selected[0].content;
        assert!(system.contains("Scoped value local.\n\nLast fixture section."));
        assert!(contexts.iter().any(|context| context.iter().any(|message| {
            message.role == "user"
                && message.content.contains("Runtime observation")
                && message
                    .content
                    .contains("Scoped observation from pre-step.")
                && message
                    .content
                    .ends_with("Keep this dependency-owned turn open.")
        })));
        assert!(contexts.iter().any(|context| context.iter().any(|message| {
            message.role == "user"
                && message
                    .content
                    .ends_with("Keep this instruction.\nSecond part.")
        })));
    }
    let failed = store
        .conversation_receipt("plugin:fixture-consumer:selected", "invalid-prompt")
        .unwrap()
        .unwrap();
    assert_eq!(failed.state, dolores_core::conversation::InputState::Failed);
    assert!(failed.outcome.unwrap()["error"]
        .as_str()
        .unwrap()
        .contains("DSH prompt preparation failed"));
    for (input, expected) in [
        ("rewrite-input", "must preserve the admitted input"),
        ("reject-step", "rejected the native request"),
        (
            "oversized-context",
            "contributions exceed the native limits",
        ),
    ] {
        let receipt = store
            .conversation_receipt("plugin:fixture-consumer:selected", input)
            .unwrap()
            .unwrap();
        assert_eq!(
            receipt.state,
            dolores_core::conversation::InputState::Failed
        );
        let outcome = receipt.outcome.unwrap();
        assert!(
            outcome["error"].as_str().unwrap().contains(expected),
            "{outcome}"
        );
        let events = store
            .run_events("selected", &receipt.lease.execution.run)
            .unwrap();
        assert!(!events.iter().any(|event| event.kind == "dshPromptPrepared"));
    }
    let runs = store.runs("selected").unwrap();
    assert_eq!(runs.len(), 7);
    let running = runs
        .iter()
        .find(|run| run.input == "Keep this dependency-owned turn open.")
        .unwrap();
    let auxiliary = runs
        .iter()
        .find(|run| {
            run.parent_run.as_deref() == Some(running.id.as_str())
                && run.state == dolores_core::RunState::Completed
        })
        .unwrap();
    assert_eq!(auxiliary.state, dolores_core::RunState::Completed);
    assert_eq!(auxiliary.settings.max_output_tokens, Some(48));
    let dispatch = store
        .run_events("selected", &auxiliary.id)
        .unwrap()
        .into_iter()
        .find(|event| event.kind == "dshModelDispatch")
        .unwrap();
    assert_eq!(dispatch.data["installation"], "fixture-consumer");
    assert_eq!(dispatch.data["parentRun"], running.id);
    assert_eq!(dispatch.data["purpose"], "compaction");
    let events = store.run_events("selected", &running.id).unwrap();
    let prompt = events
        .iter()
        .find(|event| event.kind == "dshPromptPrepared")
        .unwrap();
    let compaction_policies: Vec<_> = events
        .iter()
        .filter(|event| event.kind == "dshCompactionPolicy")
        .collect();
    assert_eq!(compaction_policies.len(), 3);
    assert!(compaction_policies
        .iter()
        .all(|event| event.data["policy"] == "defer"
            && event.data["trigger"] == "pressure"
            && event.data["protocolPressure"] == 85));
    assert!(compaction_policies[0].sequence < prompt.sequence);
    assert_eq!(prompt.data["installation"], "fixture-consumer");
    assert_eq!(prompt.data["number"], 1);
    assert_eq!(prompt.data["steering"], json!([]));
    assert_eq!(prompt.data["sections"][0]["name"], "first");
    assert!(prompt.data["contexts"]
        .as_array()
        .unwrap()
        .iter()
        .any(|context| {
            context["name"] == "agent/pre-step/fixture-clock"
                && context["digest"].as_str().unwrap().starts_with("sha256:")
        }));
    call(
        "selected",
        Request::Activate {
            id: service.id.clone(),
            revision: 1,
            digest: service.active_digest.clone().unwrap(),
            enabled: false,
        },
    )
    .unwrap();
    assert_eq!(status("selected", &consumer, 1)["state"], "stopped");
    assert_eq!(status("selected", &unrelated, 1)["state"], "running");
    let deadline = Instant::now() + Duration::from_secs(5);
    while engine.active.lock().unwrap().has_session("selected") {
        assert!(
            Instant::now() < deadline,
            "The dependent kept its revoked native run."
        );
        std::thread::sleep(Duration::from_millis(15));
    }
    let evidence = std::fs::read_to_string(&marker).unwrap();
    let lines: Vec<_> = evidence.lines().collect();
    let pid = lines[2].strip_prefix("provider ").unwrap();
    assert_eq!(lines[3], format!("unrelated {pid}"));
    assert_eq!(lines[4], format!("consumer {pid}"));
    assert_eq!(
        &lines[5..],
        [
            "prompt failure reported",
            "third pre-step pending",
            "third pre-step canceled",
            "disposed consumer",
            "disposed provider",
        ]
    );
    assert_eq!(
        store.saved_draft("selected").unwrap(),
        "Keep the selected chat draft."
    );
    let cancelled = store
        .runs("selected")
        .unwrap()
        .into_iter()
        .find(|run| run.id == running.id)
        .unwrap();
    assert_eq!(cancelled.state, dolores_core::RunState::Cancelled);
    let deadline = Instant::now() + Duration::from_secs(3);
    while !store.runs("selected").unwrap().iter().any(|run| {
        run.parent_run.as_deref() == Some(running.id.as_str())
            && run.state == dolores_core::RunState::Cancelled
    }) {
        assert!(
            Instant::now() < deadline,
            "The held DSH child did not record cancellation."
        );
        std::thread::sleep(Duration::from_millis(15));
    }
    let task_inputs = store.task_inputs("selected").unwrap();
    let steering = task_inputs
        .entries
        .iter()
        .find(|input| {
            input
                .origin
                .as_ref()
                .is_some_and(|origin| origin.message == "active-steering")
        })
        .unwrap();
    assert_eq!(steering.run.as_deref(), Some(running.id.as_str()));
    assert_eq!(
        steering.state,
        dolores_core::harness_task::InputState::Applied
    );
    assert_eq!(steering.text, "Keep this instruction.\nSecond part.");
    let events = store.run_events("selected", &running.id).unwrap();
    let prompts: Vec<_> = events
        .iter()
        .filter(|event| event.kind == "dshPromptPrepared")
        .collect();
    assert_eq!(prompts.len(), 2);
    let proof = steering
        .origin
        .as_ref()
        .unwrap()
        .plugin_event
        .as_ref()
        .unwrap();
    assert_eq!(prompts[1].data["number"], 2);
    assert_eq!(prompts[1].data["segment"], proof.segment);
    assert_eq!(
        prompts[1].data["steering"],
        json!([{"message":"active-steering","event":proof.sequence}])
    );
    let projected = store
        .recent_plugin_conversation_inputs("plugin:fixture-consumer:selected", 1)
        .unwrap()
        .into_iter()
        .find(|turn| turn.receipt.lease.execution.run == running.id)
        .unwrap();
    assert_eq!(
        projected
            .messages
            .iter()
            .map(|message| message["source"]["kind"].as_str().unwrap())
            .collect::<Vec<_>>(),
        [
            "user",
            "runtime-context",
            "fixture-clock",
            "user",
            "runtime-context",
            "user"
        ]
    );
    assert_eq!(projected.messages[3]["id"], "active-steering");
    assert_eq!(projected.messages[5]["id"], "cancel-steering");
    assert_eq!(projected.context_times.len(), 3);
    assert_eq!(projected.requests.len(), 2);
    assert_eq!(projected.requests[0].position, 1);
    assert!(!projected.requests[0].request.starts_series);
    assert_eq!(projected.requests[1].position, 4);
    assert_eq!(projected.requests[1].request.model, "fixture");
    assert!(projected.requests[1].request.starts_series);
    assert_eq!(
        events
            .iter()
            .filter(|event| event.kind == "dshContextAdmitted")
            .count(),
        2
    );
    assert!(store
        .messages("selected")
        .unwrap()
        .iter()
        .all(|message| !message
            .content
            .contains("Scoped observation from pre-step.")));
    assert_eq!(provider.calls.load(SeqCst), 4);
    engine.call_with_dsh(Command::Shutdown).unwrap();
    assert!(std::fs::read_to_string(marker)
        .unwrap()
        .ends_with("disposed unrelated\n"));
}

#[test]
#[ignore = "explicit pinned Node executable and staged DSH runtime required"]
fn dsh_policy_can_defer_initial_history_compaction_without_model_work() {
    use crate::{
        plugin_bundles::{cache::Cache, host::Request},
        Command,
    };
    use dolores_core::{conversation::InputState, SessionStore, SkillScope};
    use std::sync::{atomic::Ordering::SeqCst, Arc};

    let (mut engine, store, provider, profile) = crate::conversation_tests::fixture();
    engine.dsh_runtime = Some(PathBuf::from(
        std::env::var_os("DOLORES_DSH_TEST_RUNTIME").expect("Select a staged DSH runtime."),
    ));
    let session = "history-policy";
    store
        .create_workspace_session(session, &steering_workspace(profile.path()))
        .unwrap();
    let old_text = "Historical source text. ".repeat(600);
    for index in 0..24 {
        store
            .commit_turn(session, &format!("Source {index}. {old_text}"), &old_text)
            .unwrap();
    }
    store.set_auto_compact(session, true).unwrap();
    store.save_draft(session, "Keep this draft.").unwrap();
    let history = store.messages(session).unwrap();
    assert_eq!(history.len(), 48);

    let cache = Cache::open(profile.path()).unwrap();
    let source = bundle_fixture(
        &profile.path().join("policy"),
        ["- insert: [{id: 'service', name: 'example-fixture'}]", "[]"],
    );
    std::fs::write(
        source.join("index.js"),
        r#"
export const inject = ['agents'];
export async function apply(ctx) {
  let offers = 0;
  const handle = await ctx.agents.create({ setup(agentCtx) {
    agentCtx.on('agent/compaction-policy', ({ agent, trigger, capacity, omittedTurns, signal }) => {
      signal.throwIfAborted();
      if (agent.ctx !== agentCtx || trigger !== 'history-omission' || !capacity.recoveryAvailable
          || !Object.isFrozen(capacity) || !(omittedTurns > 0 && omittedTurns < 24)) {
        throw new Error('Unexpected initial history compaction offer.');
      }
      return ++offers === 1 ? 'defer' : 'invalid';
    });
  } });
  for (const id of ['history-defer', 'history-invalid']) {
    handle.agent.followup({ id, role: 'user', source: { kind: 'user' },
      content: [{ type: 'text', text: 'Read the saved history.' }] });
    await handle.agent.whenIdle();
  }
}
"#,
    )
    .unwrap();
    let mut installation = installed_dsh(&cache, &source);
    installation.revision = 1;
    installation.enabled = true;
    installation.active_digest = Some(installation.versions[0].snapshot.digest.clone());
    store.save_plugin_installation(&installation, None).unwrap();
    let engine = Arc::new(engine);
    let service = |request| {
        engine
            .call_with_dsh(Command::PluginBundles {
                session: session.into(),
                scope: SkillScope::Global,
                request,
            })
            .unwrap()
    };
    service(Request::StartServices {
        id: installation.id.clone(),
        revision: 1,
    });
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let view = service(Request::ServiceStatus {
            id: installation.id.clone(),
            revision: 1,
        });
        if view["state"] != "starting" {
            assert_eq!(view["state"], "running", "{view}");
            break;
        }
        assert!(
            Instant::now() < deadline,
            "Initial compaction fixture timed out."
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    let source = format!("plugin:{}:{session}", installation.id);
    for (message, error) in [
        (
            "history-defer",
            "plugin deferred automatic compaction of saved history",
        ),
        ("history-invalid", "Choose use-native or defer"),
    ] {
        let receipt = store
            .conversation_receipt(&source, message)
            .unwrap()
            .unwrap();
        assert_eq!(receipt.state, InputState::Failed);
        let outcome = receipt.outcome.unwrap();
        assert!(
            outcome["error"].as_str().unwrap().contains(error),
            "{outcome}"
        );
        let events = store
            .run_events(session, &receipt.lease.execution.run)
            .unwrap();
        assert!(!events.iter().any(|event| event.kind == "compacting"));
        if message == "history-defer" {
            let policy = events
                .iter()
                .find(|event| event.kind == "dshCompactionPolicy")
                .unwrap();
            assert_eq!(policy.data["trigger"], "history-omission");
            assert_eq!(policy.data["policy"], "defer");
            assert!(policy.data["omittedTurns"].as_u64().unwrap() > 0);
        }
    }
    assert_eq!(provider.calls.load(SeqCst), 0);
    assert!(store.session_summary(session).unwrap().is_none());
    assert_eq!(json!(store.messages(session).unwrap()), json!(history));
    assert_eq!(store.saved_draft(session).unwrap(), "Keep this draft.");
    engine.call_with_dsh(Command::Shutdown).unwrap();
}

#[test]
fn disconnect_after_installation_removal_cancels_and_releases_the_native_slot() {
    use crate::plugin_bundles::cache::Cache;
    use dolores_core::{conversation::InputState, harness_task, SessionStore};

    let (engine, store, provider, profile) = crate::conversation_tests::fixture();
    store
        .create_workspace_session("dsh-local", &steering_workspace(profile.path()))
        .unwrap();
    let cache = Cache::open(profile.path()).unwrap();
    let source = bundle_fixture(profile.path(), ["[]", "[]"]);
    let mut installation = installed_dsh(&cache, &source);
    installation.revision = 1;
    installation.enabled = true;
    installation.active_digest = Some(installation.versions[0].snapshot.digest.clone());
    store.save_plugin_installation(&installation, None).unwrap();
    let port = crate::dsh_agent::Port::new(
        &engine,
        installation.id.clone(),
        installation.revision,
        "dsh-local".into(),
        "assigned".into(),
    )
    .unwrap();
    let send = |method: &str, payload: Value| {
        let mut envelope = port.mount_authority();
        envelope
            .as_object_mut()
            .unwrap()
            .extend(payload.as_object().unwrap().clone());
        let (reply, mut response) = oneshot::channel();
        port.answer(Request {
            method: format!("native.agent.{method}"),
            payload: envelope,
            cancel: CancellationToken::new(),
            reply,
        });
        response.try_recv().unwrap().unwrap()
    };
    provider
        .waiting
        .store(true, std::sync::atomic::Ordering::SeqCst);
    let archive = send("open", json!({}));
    let archive = archive["value"]["segment"].as_str().unwrap();
    let payload = "x".repeat(48_000);
    let records: Vec<_> = (0_u32..7)
        .map(|seq| {
            json!({
                "seq":seq, "type":"plugin:fixture/state", "ignorable":true, "time":1,
                "data":{"content":payload},
            })
        })
        .collect();
    let archived = send(
        "flush",
        json!({"segment":archive,"base":0,"events":records}),
    );
    assert_eq!(archived["value"]["next"], 7);
    assert_eq!(send("close", json!({"segment":archive}))["ok"], true);
    let opened = send("open", json!({}));
    let segment = opened["value"]["segment"].as_str().unwrap();
    let event = |seq, id: &str, text: &str| {
        json!({
            "seq":seq, "type":"agent/inbox/spliced", "time":1,
            "data":{"target":if seq == 0 { "next-turn" } else { "next-step" },
                "start":0,"removedCount":0,
                "inserted":[{"id":id,"role":"user","content":[{"type":"text","text":text}]}]}
        })
    };
    let held = "Keep the provider pending until disconnect.";
    let turn = json!({"segment":segment,"event":0,"message":"held-input","text":held});
    let first = event(0, "held-input", held);
    let failed = send(
        "flush",
        json!({"segment":segment,"base":0,"events":[first, event(2, "gap", "Rejected")]}),
    );
    assert_eq!(failed["ok"], false);
    assert_eq!(
        send("turn", turn.clone())["ok"],
        false,
        "A partial flush cannot authorize work"
    );
    assert!(store.runs("dsh-local").unwrap().is_empty());
    let flushed = send(
        "flush",
        json!({"segment":segment,"base":0,"events":[first]}),
    );
    assert_eq!(flushed["value"]["next"], 1);
    assert_eq!(
        send(
            "flush",
            json!({"segment":segment,"base":0,"events":[first]})
        ),
        flushed
    );
    assert_eq!(
        send(
            "flush",
            json!({"segment":segment,"base":0,"events":[event(0, "held-input", "changed")]})
        )["ok"],
        false
    );
    let accepted = send("turn", turn);
    assert_eq!(accepted["ok"], true, "{accepted}");
    assert!(engine.active.lock().unwrap().has_session("dsh-local"));
    let deadline = Instant::now() + Duration::from_secs(5);
    while provider.calls.load(std::sync::atomic::Ordering::SeqCst) == 0 {
        assert!(Instant::now() < deadline, "Fixture provider never entered");
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut before = Value::Null;
    let mut seen = Vec::new();
    loop {
        let response = send(
            "events",
            json!({"segment":segment,"recordsOnly":true,"before":before}),
        );
        let page = &response["value"];
        let events = page["events"].as_array().expect("scoped event page");
        assert!(events.len() <= 4);
        assert!(page.to_string().len() < 192 * 1024);
        for item in events {
            assert_eq!(item["segment"], archive);
            seen.push(item["event"]["seq"].as_u64().unwrap());
        }
        before = page["before"].clone();
        if before.is_null() {
            break;
        }
    }
    assert_eq!(seen, (0..7).rev().collect::<Vec<_>>());

    let instruction = "Do not carry this to another run.";
    let steer = json!({"segment":segment,"event":1,"into":"held-input", "message":"held-steering", "text":instruction});
    assert_eq!(send("steer", steer.clone())["ok"], false);
    assert_eq!(
        send(
            "flush",
            json!({"segment":segment,"base":0,"events":[event(1, "held-steering", instruction)]})
        )["value"]["next"],
        2
    );
    let response = send("steer", steer.clone());
    assert_eq!(response["value"]["state"], "pending", "{response}");
    assert_eq!(send("steer", steer.clone()), response);
    let mut changed = steer;
    changed["text"] = json!("Different text");
    assert_eq!(send("steer", changed)["ok"], false);
    let input = store
        .task_inputs("dsh-local")
        .unwrap()
        .entries
        .pop()
        .unwrap();
    assert_eq!(input.run.as_deref(), accepted["value"]["run"].as_str());
    let origin = input.origin.as_ref().unwrap();
    let evidence = origin.plugin_event.as_ref().unwrap();
    assert_eq!(evidence.segment, segment);
    assert_eq!(evidence.sequence, 1);
    assert!(store
        .claim_task_input("dsh-local", &input.id, input.revision, "different-run")
        .is_err());
    assert!(store
        .edit_task_inputs(
            "dsh-local",
            &harness_task::InputEdit::Steer {
                id: input.id.clone(),
                revision: input.revision,
                run: Some("different-run".into()),
            }
        )
        .is_err());

    store
        .remove_plugin_installation(&installation.id, installation.revision)
        .unwrap();
    let receipt = store
        .conversation_receipt(
            &format!("plugin:{}:dsh-local", installation.id),
            "held-input",
        )
        .unwrap()
        .unwrap();
    assert_eq!(receipt.state, InputState::Cancelled);
    let evidence = receipt.lease.plugin_event.as_ref().unwrap();
    assert_eq!(evidence.segment, segment);
    assert_eq!(evidence.sequence, 0);
    assert_eq!(receipt.outcome.unwrap()["cancelled"], true);
    assert!(receipt.reply_message.is_none());
    let input = store
        .task_inputs("dsh-local")
        .unwrap()
        .entries
        .pop()
        .unwrap();
    assert_eq!(input.state, harness_task::InputState::Cancelled);
    assert_eq!(input.run.as_deref(), accepted["value"]["run"].as_str());

    drop(port);
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    while engine.active.lock().unwrap().has_session("dsh-local") {
        assert!(
            std::time::Instant::now() < deadline,
            "Disconnected DSH turn retained the native slot"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
    assert!(store.messages("dsh-local").unwrap().is_empty());
}

#[test]
#[ignore = "explicit pinned Node executable and staged DSH runtime required"]
fn dsh_factory_projects_a_saved_native_turn_and_refuses_unowned_sessions() {
    use crate::plugin_bundles::cache::Cache;
    use dolores_core::{conversation::SourceIdentity, harness_task, SessionStore};
    use std::sync::atomic::Ordering::SeqCst;

    let (engine, store, provider, profile) = crate::conversation_tests::fixture();
    store
        .create_workspace_session("dsh-local", &steering_workspace(profile.path()))
        .unwrap();
    store
        .save_draft("dsh-local", "Keep the desktop draft.")
        .unwrap();
    let cache = Cache::open(profile.path()).unwrap();
    let marker = profile.path().join("factory-observed.json");
    let marker_json = serde_json::to_string(&marker).unwrap();
    let first = format!(
        "- insert: [{{id: 'factory', name: 'example-fixture', config: {{marker: {marker_json}}}}}]"
    );
    let sources = bundle_fixture(profile.path(), [&first, "[]"]);
    let manifest_path = sources.join("package.json");
    let mut manifest: Value =
        serde_json::from_slice(&std::fs::read(&manifest_path).unwrap()).unwrap();
    manifest["peerDependencies"]["@deepseek-ai/dsh-session"] = json!("0.2.2-alpha.2");
    std::fs::write(&manifest_path, serde_json::to_vec(&manifest).unwrap()).unwrap();
    std::fs::write(
        sources.join("index.js"),
        r#"
import assert from 'node:assert/strict';
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { appendPluginRecord, pluginRecordOf } from '@deepseek-ai/dsh-session';
export const inject = ['agents', 'sessions', 'sessionQuery'];
export async function apply(ctx, { marker }) {
  try {
    const message = {id: 'fixture-input', role: 'user', source: {kind: 'user'},
      content: [{type: 'text', text: 'A plugin-owned native input.'}]};
    const events = agent => agent.session.snapshotEvents().filter(
      event => event.type === 'turn/end' || event.type === 'assistant/message');
    const idle = {...message, id: 'idle-injected',
      content: [{type: 'text', text: 'Pending idle'}, {type: 'text', text: 'context.'}]};
    const surviving = {...message, id: 'after-reopen',
      content: [{type: 'text', text: 'Committed pending context.'}]};
    if (!existsSync(marker)) {
      let rejected = false;
      try {
        await ctx.agents.create({sessionId: 'other-native-chat'});
      } catch (error) {
        rejected = String(error).includes('did not grant');
      }
      const handle = await ctx.agents.create({sessionId: 'assigned'});
      handle.agent.inject(idle);
      await handle.agent.whenIdle();
      if (events(handle.agent).length || handle.agent.status !== 'idle'
          || handle.agent.inbox.nextStep[0]?.id !== idle.id) throw new Error('Idle injection woke the driver.');
      handle.agent.followup(message);
      await handle.agent.whenIdle();
      const first = events(handle.agent);
      appendPluginRecord(handle.agent.session, 'plugin:example-fixture/state', { value: 'retained' });
      handle.agent.inject(surviving);
      handle.agent.inject({...surviving, id: 'removed-before-crash'});
      handle.agent.inbox.remove('removed-before-crash');
      await ctx.sessions.flush(handle.agent.session);
      const original = handle.agent.session.snapshotEvents().find(
        event => event.type === 'plugin:example-fixture/state');
      writeFileSync(marker, JSON.stringify({ rejected, first, original }));
      process.exit(73);
    }
    const { rejected, first, original } = JSON.parse(readFileSync(marker, 'utf8'));
    const published = [];
    const stopObserving = ctx.on('session/event', (_session, event) => published.push(event));
    assert.deepEqual(await ctx.sessionQuery.listSessions(), []);
    const journal = await ctx.sessionQuery.readJournal('assigned');
    const saved = journal.events.find(({ event }) => event.type === original.type);
    assert.deepEqual(saved.event, original);
    assert.ok(journal.events.every(({ segment }) => segment === saved.segment));
    const older = await ctx.sessionQuery.readJournal('assigned', {
      before: { segment: saved.segment, sequence: saved.event.seq },
    });
    assert.deepEqual(older.events, journal.events.filter(({ event }) => event.seq < saved.event.seq));
    await assert.rejects(ctx.sessionQuery.readJournal('other-native-chat'), {
      code: 'SESSION_QUERY_SESSION_NOT_FOUND',
    });
    await assert.rejects(ctx.sessionQuery.readJournal('assigned', {
      before: { segment: 'foreign-segment', sequence: saved.event.seq },
    }), /cursor is outside this journal/);
    await assert.rejects(ctx.sessionQuery.readJournal('assigned', {
      signal: AbortSignal.abort(),
    }), { name: 'AbortError' });
    await assert.rejects(ctx.sessionQuery.searchSessions({ query: 'retained' }), {
      code: 'SESSION_QUERY_SEARCH_DISABLED',
    });
    let resumed = await ctx.agents.resume({resumeSessionId: 'assigned'});
    const second = events(resumed.agent);
    const restoredInputs = resumed.agent.session.snapshotEvents().filter(event => event.type === 'user/message')
      .map(event => event.data.id);
    const restoredParts = resumed.agent.session.snapshotEvents()
      .find(event => event.type === 'user/message' && event.data.id === idle.id)?.data.content;
    const restoredRecords = resumed.agent.session.snapshotEvents().map(pluginRecordOf).filter(Boolean);
    const sessions = await ctx.sessionQuery.listSessions();
    assert.deepEqual(sessions.map(({ header, live }) => [header.id, live]), [['assigned', true]]);
    const reply = second[0];
    const observed = await resumed.agent.ctx.sessionQuery.readEvent({ sessionId: 'assigned', seq: reply.seq });
    assert.deepEqual(observed.target, reply);
    assert.deepEqual(published, []);
    stopObserving();
    resumed.agent.followup(message);
    resumed.agent.inject(idle);
    await resumed.agent.whenIdle();
    const noDuplicate = second.length === events(resumed.agent).length;
    const restoredPending = resumed.agent.inbox.nextStep.map(item => item.id);
    let changedRefused = false;
    try {
      resumed.agent.followup({...message, content: [{type: 'text', text: 'Changed input.'}]});
    } catch (error) {
      changedRefused = String(error).includes('already owns different input');
    }
    resumed.agent.followup({...message, id: 'steered-turn', content: [{type: 'text', text: 'Keep this turn open for steering.'}]});
    resumed.agent.steer({...message, id: 'steering-input', content: [{type: 'text', text: 'Steering reached the next native model boundary.'}]});
    resumed.agent.inject({...message, id: 'injected-input', content: [{type: 'text', text: 'Injection was applied to the same run.'}]});
    const immediate = resumed.agent.inbox.nextStep.map(item => item.id);
    await resumed.agent.whenIdle();
    const steered = resumed.agent.session.snapshotEvents().filter(event => event.type === 'user/message').map(event => event.data.id);
    const afterSteering = await ctx.sessionQuery.readJournal('assigned');
    assert.ok(afterSteering.events.some(({ segment }) => segment !== saved.segment));
    assert.deepEqual(afterSteering.events.find(({ event }) => event.type === original.type), saved);
    await resumed.dispose();
    resumed = await ctx.agents.resume({resumeSessionId: 'assigned'});
    const restoredSteering = resumed.agent.session.snapshotEvents().filter(event => event.type === 'user/message')
      .map(event => event.data.id);
    const admitted = Promise.withResolvers();
    const unregister = resumed.agent.ctx.on('session/event', (_session, event) => {
      if (event.type === 'user/message' && event.data.id === 'stop-this') admitted.resolve();
    });
    resumed.agent.followup({...message, id: 'stop-this', content: [{type: 'text', text: 'Stop the held turn.'}]});
    await admitted.promise;
    unregister();
    resumed.agent.cancel({kind: 'user'});
    await resumed.agent.whenIdle();
    const stop = resumed.agent.session.snapshotEvents().at(-1).data.reason;
    resumed.agent.followup({...message, id: 'revoked', content: [{type: 'text', text: 'Cancel a revoked turn.'}]});
    resumed.agent.steer({...message, id: 'revoke-steering', content: [{type: 'text', text: 'Retain this receipt on revocation.'}]});
    await resumed.agent.whenIdle();
    const revoked = resumed.agent.session.snapshotEvents().at(-1).data.reason;
    const revokedProjected = resumed.agent.session.snapshotEvents().some(
      event => event.type === 'user/message' && event.data.id === 'revoke-steering');
    await resumed.dispose();
    writeFileSync(marker, JSON.stringify({ rejected, first, second, saved, restoredInputs, restoredParts, restoredPending, restoredRecords, noDuplicate, changedRefused, immediate, steered, restoredSteering, stop, revoked, revokedProjected }));
  } catch (error) {
    writeFileSync(marker, String(error.stack ?? error));
    throw error;
  }
}
    "#,
    )
    .unwrap();
    let mut installation = installed_dsh(&cache, &sources);
    installation.revision = 1;
    installation.enabled = true;
    let digest = installation.versions[0].snapshot.digest.clone();
    installation.active_digest = Some(digest.clone());
    store.save_plugin_installation(&installation, None).unwrap();
    let plan =
        serde_json::to_value(bundles::MountPlan::prepare(&cache, &installation, &digest).unwrap())
            .unwrap();

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .unwrap();
    let original_segment = rt.block_on(async {
        let mut original_segment = None;
        for pass in 0..2 {
            let port = crate::dsh_agent::Port::new(
                &engine, installation.id.clone(), installation.revision,
                "dsh-local".into(), "assigned".into(),
            ).unwrap();
            let mut plan = plan.clone();
            plan["authority"] = port.mount_authority();
            let mut launch = launch("host.mount");
            if let Some(directory) = std::env::var_os("DOLORES_DSH_TEST_RUNTIME") {
                launch.directory = PathBuf::from(directory).canonicalize().unwrap();
                launch.runtime = launch.directory.join("node.exe");
            }
            launch.entrypoint = launch.directory.join("runtime/broker.mjs");
            let mut sidecar = Sidecar::launch(launch, CancellationToken::new()).await.unwrap();
            let client = sidecar.client();
            let result = client.call("host.mount", plan, CancellationToken::new());
            tokio::pin!(result);
            let mut held_calls = None;
            let mounted = loop {
                tokio::select! {
                    result = &mut result => break result,
                    request = sidecar.next_request() => {
                        let Some(request) = request else { break Err("Owned transport closed".into()) };
                        let message = request.payload["message"].as_str();
                        if pass == 0 && request.method == "native.agent.flush"
                            && request.payload["events"].as_array().unwrap().iter()
                                .any(|event| event["type"] == "plugin:example-fixture/state")
                        {
                            original_segment = Some(request.payload["segment"].clone());
                        }
                        if request.method == "native.agent.turn" && message == Some("steered-turn") {
                            assert_eq!(provider.calls.load(SeqCst), 1, "Read and resume must not start a model call");
                        }
                        if request.method == "native.agent.turn" && matches!(message, Some("steered-turn" | "stop-this" | "revoked")) {
                            held_calls = Some(provider.calls.load(SeqCst));
                            provider.waiting.store(true, SeqCst);
                        }
                        if matches!((request.method.as_str(), message),
                            ("native.agent.stop", Some("stop-this"))
                                | ("native.agent.steer", Some("steering-input" | "revoke-steering"))) {
                            if let Some(before) = held_calls.take() {
                                tokio::time::timeout(Duration::from_secs(2), async {
                                    while provider.calls.load(SeqCst) == before {
                                        tokio::time::sleep(Duration::from_millis(10)).await;
                                    }
                                }).await.expect("Fixture must exercise a provider request already in flight");
                            }
                        }
                        if request.method == "native.agent.status" && message == Some("revoked")
                            && store.plugin_installation(&installation.id).unwrap().unwrap().enabled {
                            let mut disabled = installation.clone();
                            disabled.revision += 1;
                            disabled.enabled = false;
                            store.save_plugin_installation(&disabled, Some(installation.revision)).unwrap();
                            let revoked = store.conversation_receipt(
                                &format!("plugin:{}:dsh-local", installation.id), "revoked",
                            ).unwrap().unwrap();
                            assert_eq!(revoked.state, dolores_core::conversation::InputState::Cancelled);
                            assert_eq!(revoked.outcome.unwrap()["cancelled"], true);
                            let saved = store.conversation_receipt(
                                &format!("plugin:{}:dsh-local", installation.id), "fixture-input",
                            ).unwrap().unwrap();
                            assert_eq!(saved.state, dolores_core::conversation::InputState::Completed);
                            assert_eq!(saved.learning, dolores_core::conversation::LearningState::Finished);
                            assert!(saved.reply_message.is_some());
                        }
                        let release = request.method == "native.agent.steer" && message == Some("injected-input");
                        port.answer(request);
                        if release { provider.waiting.store(false, SeqCst); }
                    },
                }
            };
            if pass == 0 {
                assert!(mounted.is_err(), "Crash fixture unexpectedly mounted: {mounted:?}\n{}", std::fs::read_to_string(&marker).unwrap_or_default());
                assert_eq!(provider.calls.load(SeqCst), 1);
                assert!(marker.is_file(), "{mounted:?}");
            } else {
                let mounted = mounted.unwrap();
                assert_eq!(mounted["status"], "mounted", "{mounted}\n{}", std::fs::read_to_string(&marker).unwrap_or_default());
            }
            assert!(sidecar.shutdown().await.unwrap().cleanup_complete);
        }
        original_segment.unwrap()
    });
    let evidence: Value = serde_json::from_slice(&std::fs::read(&marker).unwrap()).unwrap();
    assert_eq!(evidence["saved"]["segment"], original_segment);
    assert_eq!(evidence["rejected"], true);
    assert_eq!(evidence["noDuplicate"], true);
    assert_eq!(evidence["restoredPending"], json!(["after-reopen"]));
    assert_eq!(
        evidence["restoredInputs"],
        json!(["idle-injected", "fixture-input"])
    );
    assert_eq!(
        evidence["restoredParts"],
        json!([
            {"type": "text", "text": "Pending idle"}, {"type": "text", "text": "context."}
        ])
    );
    assert_eq!(evidence["restoredRecords"].as_array().unwrap().len(), 1);
    assert_eq!(evidence["restoredRecords"][0]["data"]["value"], "retained");
    assert_eq!(evidence["changedRefused"], true);
    assert_eq!(
        evidence["immediate"],
        json!(["after-reopen", "steering-input", "injected-input"])
    );
    assert_eq!(
        evidence["steered"],
        json!([
            "idle-injected",
            "fixture-input",
            "after-reopen",
            "steered-turn",
            "steering-input",
            "injected-input"
        ])
    );
    assert_eq!(evidence["restoredSteering"], evidence["steered"]);
    for pass in ["first", "second"] {
        assert_eq!(
            evidence[pass][0]["data"]["message"]["content"][0]["text"],
            "Native Dolores reply"
        );
        assert_eq!(evidence[pass][1]["data"]["reason"]["kind"], "completed");
    }
    assert_eq!(evidence["stop"]["kind"], "aborted");
    assert_eq!(evidence["revoked"]["kind"], "aborted");
    assert_eq!(evidence["revokedProjected"], false);
    let runs = store.runs("dsh-local").unwrap();
    assert_eq!(runs.len(), 4);
    assert_eq!(
        runs.iter()
            .filter(|run| run.input == "Pending idle\ncontext.\n\nA plugin-owned native input.")
            .count(),
        1
    );
    let contexts = provider.contexts.lock().unwrap();
    assert!(contexts[0].iter().any(|message| {
        message.content == "Pending idle\ncontext.\n\nA plugin-owned native input."
    }));
    assert!(contexts.iter().any(|messages| {
        messages
            .iter()
            .any(|message| message.content == "Steering reached the next native model boundary.")
            && messages
                .iter()
                .any(|message| message.content == "Injection was applied to the same run.")
    }));
    let inputs = store.task_inputs("dsh-local").unwrap();
    assert_eq!(inputs.entries.len(), 3);
    assert_eq!(inputs.entries[0].state, harness_task::InputState::Applied);
    assert_eq!(inputs.entries[1].state, harness_task::InputState::Applied);
    assert_eq!(inputs.entries[0].run, inputs.entries[1].run);
    assert_eq!(inputs.entries[2].state, harness_task::InputState::Cancelled);
    for message in ["stop-this", "revoked"] {
        let receipt = store
            .conversation_receipt(&format!("plugin:{}:dsh-local", installation.id), message)
            .unwrap()
            .unwrap();
        assert_eq!(
            receipt.state,
            dolores_core::conversation::InputState::Cancelled
        );
        assert!(receipt.reply_message.is_none());
    }
    assert_eq!(
        store.saved_draft("dsh-local").unwrap(),
        "Keep the desktop draft."
    );
    let receipt = store
        .conversation_receipt(
            &format!("plugin:{}:dsh-local", installation.id),
            "fixture-input",
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        receipt.lease.execution.source,
        SourceIdentity::Plugin {
            installation: installation.id,
            revision: installation.revision,
        }
    );
    assert!(receipt.reply_message.is_some());
    assert_eq!(
        receipt
            .lease
            .plugin_inputs
            .iter()
            .map(|input| input.message.as_str())
            .collect::<Vec<_>>(),
        ["idle-injected", "fixture-input"]
    );
}
