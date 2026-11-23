use crate::Command;
use dolores_core::{history_import::Availability, SessionStore};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    io::{Cursor, Read, Write},
    net::{Ipv4Addr, TcpListener},
    sync::atomic::Ordering,
    thread,
    time::Duration,
};
use tungstenite::Message;
use zip::{write::SimpleFileOptions, ZipWriter};

fn archive(entries: &[(&str, &[u8])]) -> Vec<u8> {
    let mut writer = ZipWriter::new(Cursor::new(Vec::new()));
    for (name, bytes) in entries {
        writer
            .start_file(*name, SimpleFileOptions::default())
            .unwrap();
        writer.write_all(bytes).unwrap();
    }
    writer.finish().unwrap().into_inner()
}

fn log(values: &[Value]) -> String {
    values.iter().map(|value| format!("{value}\n")).collect()
}

fn open_request(value: Value) -> Command {
    serde_json::from_value(json!({"command": "historyImport", "request": value})).unwrap()
}

#[test]
fn history_import_dsh_zip_preserves_payloads_links_descendants_and_media_without_running_work() {
    let (engine, store, provider, profile) = crate::conversation_tests::fixture();
    let image = b"opaque fixture image";
    let digest = format!("sha256:{:x}", Sha256::digest(image));
    let media = format!("media/{digest}.png");
    let corrupt_digest = "a".repeat(64);
    let missing_digest = "b".repeat(64);
    let corrupt_media = format!("media/sha256:{corrupt_digest}.gif");
    let root = log(&[
        json!({"type":"session","id":"parent","version":4,"createdAt":300,"isSeeded":true}),
        json!({"type":"session/end-seed","seq":0,"time":301,"data":{"fixture":true}}),
        json!({"type":"user/message","seq":1,"time":302,"surfaceOp":"append","data":{
            "source":{"kind":"user"},"content":[
              {"type":"text","text":"A searchable synthetic question"},
              {"type":"image","attachment":{"attachmentId":digest,"mediaType":"image/png"}},
              {"type":"image","attachment":{"attachmentId":format!("sha256:{corrupt_digest}"),"mediaType":"image/gif"}},
              {"type":"file","attachment":{"attachmentId":format!("sha256:{missing_digest}"),"name":"notes.txt"}}
            ]
        }}),
        json!({"type":"plugin:unfamiliar/event","seq":2,"time":304,"ignorable":true,"data":{
            "nested":{"opaque":"retained"}
        }}),
        json!({"type":"compaction/summary","seq":3,"time":305,"sourceEventSeqs":[1,2],"data":{
            "summary":[{"type":"text","text":"Historical summary"}]
        }}),
        json!({"type":"assistant/message","seq":4,"time":306,"data":{"message":{"content":[
            {"type":"tool-call","id":"call-1","name":"fixture","arguments":"{}"}
        ]}}}),
        json!({"type":"tool/result","seq":5,"time":307,"data":{"message":{
            "toolCallId":"call-1","content":[{"type":"text","text":"Saved result"}]
        }}}),
        json!({"type":"tool/result","seq":6,"time":308,"data":{"message":{
            "toolCallId":"foreign","content":[{"type":"text","text":"Unmatched result"}]
        }}}),
    ]);
    let child = log(&[
        json!({"type":"session","id":"child","version":4,"createdAt":321,"origin":"subagent","parentSession":"parent"}),
        json!({"type":"assistant/message","seq":0,"time":322,"data":{"message":{"content":[
            {"type":"text","text":"Child evidence"}
        ]}}}),
    ]);
    let bytes = archive(&[
        ("session.v4.jsonl", root.as_bytes()),
        ("subagents/child/session.v4.jsonl", child.as_bytes()),
        (&media, image),
        (&corrupt_media, b"wrong bytes"),
    ]);
    let path = profile.path().join("dsh-session.zip");
    std::fs::write(&path, &bytes).unwrap();
    let stage = || {
        engine.call(open_request(
            json!({"action":"stage","format":"dsh-zip","path":path}),
        ))
    };
    let batch = stage().unwrap();
    let id = &batch["id"];
    assert_eq!(batch["published"], false);
    assert_eq!(batch["sourceVersion"], "4");
    assert_eq!(batch["recordCount"], 10);
    assert_eq!(batch["streams"][0]["kind"], "fork");
    assert_eq!(batch["streams"][1]["kind"], "subagent");
    assert_eq!(batch["streams"][1]["parent"]["stream"], "parent");
    assert_eq!(batch["resources"].as_array().unwrap().len(), 3);
    for availability in [
        Availability::Present,
        Availability::Missing,
        Availability::Corrupt,
    ] {
        assert!(batch["resources"]
            .as_array()
            .unwrap()
            .iter()
            .any(|resource| resource["availability"] == json!(availability)));
    }
    let items = || {
        engine.call(open_request(
            json!({"action":"items","id":id,"stream":"parent"}),
        ))
    };
    assert!(items().is_err());
    assert_eq!(stage().unwrap(), batch);
    assert!(engine
        .call(open_request(json!({"action":"publish","id":id})))
        .is_ok());
    let page = items().unwrap();
    assert_eq!(
        page["items"][3]["record"]["payload"]["data"]["nested"]["opaque"],
        "retained"
    );
    assert_eq!(
        page["items"][4]["record"]["links"],
        json!([
            {"stream":"parent","item":"1"}, {"stream":"parent","item":"2"}
        ])
    );
    assert_eq!(page["items"][6]["record"]["links"][0]["item"], "4");
    assert_eq!(page["items"][7]["record"]["links"], json!([]));
    assert!(batch["warnings"][0]
        .as_str()
        .unwrap()
        .contains("unambiguous call"));
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
    assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
    assert!(store.list().unwrap().is_empty());
    let preview = engine
        .call(open_request(json!({"action":"previewBranch","range":{
            "batch":id,"stream":"parent","from":0,"through":4,
        }})))
        .unwrap();
    assert_eq!(preview["included"], 1);
    assert_eq!(preview["omittedEvidence"], 4);
    assert!(preview["draft"]
        .as_str()
        .unwrap()
        .contains("A searchable synthetic question"));
    assert!(!preview["draft"]
        .as_str()
        .unwrap()
        .contains("Historical summary"));
    let create = |model| {
        engine.call(open_request(json!({
            "action":"createBranch","preview":preview,"kind":"temporary","model":model,
        })))
    };
    assert!(create("foreign-model").is_err());
    let created = create("fixture").unwrap();
    let session = created["session"]["id"].as_str().unwrap();
    assert_eq!(store.saved_draft(session).unwrap(), preview["draft"]);
    assert_eq!(
        engine
            .call(open_request(
                json!({"action":"branchInfo","session":session})
            ))
            .unwrap()["model"],
        "fixture"
    );
    assert!(engine
        .call(open_request(json!({"action":"rollback","id":id})))
        .is_err());
    assert_eq!(store.list().unwrap().len(), 1);
    assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
    let output = profile.path().join("neutral.zip");
    let export = || {
        engine.call(open_request(
            json!({"action":"export","id":id,"path":output}),
        ))
    };
    assert!(export().is_ok());
    assert!(export().is_err());
    let mut exported = zip::ZipArchive::new(std::fs::File::open(&output).unwrap()).unwrap();
    let mut original = Vec::new();
    exported
        .by_name("source/dsh-session.zip")
        .unwrap()
        .read_to_end(&mut original)
        .unwrap();
    assert_eq!(original, bytes);
    let mut events = String::new();
    exported
        .by_name("events.jsonl")
        .unwrap()
        .read_to_string(&mut events)
        .unwrap();
    assert_eq!(events.lines().count(), 10);
    assert!(events.contains("plugin:unfamiliar/event"));
    assert_eq!(std::fs::read(&path).unwrap(), bytes);
}

#[test]
fn history_import_dsh_zip_refuses_escape_and_truncation_and_retains_unknown_schema() {
    let future = log(&[json!({"type":"session","id":"future","version":5,"createdAt":100})]);
    let future_bytes = archive(&[("session.v5.jsonl", future.as_bytes())]);
    let future = super::dsh::parse(future_bytes.clone()).unwrap();
    assert_eq!(future.archive, future_bytes);
    assert!(future.records.is_empty());
    assert!(future.unsupported.unwrap().contains("format 5"));

    let valid = log(&[json!({"type":"session","id":"root","version":4,"createdAt":100})]);
    for path in ["../outside", "/absolute", "C:/drive", "media/../escape"] {
        let bad = archive(&[("session.v4.jsonl", valid.as_bytes()), (path, b"escape")]);
        assert!(matches!(super::dsh::parse(bad), Err(error) if error.contains("unsafe")));
    }
    let truncated = archive(&[("session.v4.jsonl", valid.trim_end().as_bytes())]);
    assert!(matches!(super::dsh::parse(truncated), Err(error) if error.contains("incomplete")));
    let mut broken = archive(&[("session.v4.jsonl", valid.as_bytes())]);
    broken.truncate(broken.len() - 6);
    assert!(super::dsh::parse(broken).is_err());
}

#[test]
fn history_import_codex_rollout_keeps_original_order_tool_links_and_opaque_records() {
    let raw = log(&[
        json!({"type":"session_meta","timestamp":"2026-01-01T00:00:00Z","payload":{
            "id":"fork-thread","forked_from_id":"parent-thread","cli_version":"fixture-1"
        }}),
        json!({"type":"response_item","timestamp":"2026-01-01T00:00:00.120Z","payload":{
            "type":"message","role":"user","content":[
                {"type":"input_text","text":"Preserve the source question"},
                {"type":"input_image","image_url":"https://fixture.invalid/absent.png"}
            ]
        }}),
        json!({"type":"response_item","payload":{"type":"function_call","name":"fixture","call_id":"t1"}}),
        json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"t1","output":"saved"}}),
        json!({"type":"response_item","payload":{"type":"function_call_output","call_id":"foreign","output":"unmatched"}}),
        json!({"type":"response_item","payload":{"type":"reasoning","encrypted_content":"opaque fixture bytes"}}),
        json!({"type":"compacted","payload":{"message":"Historical compaction","replacement_history":[]}}),
        json!({"type":"future_record","payload":{"unknown":"unchanged"}}),
    ]);
    let result = super::codex::offline(raw.as_bytes().to_vec()).unwrap();
    assert_eq!(result.archive, raw.as_bytes());
    assert_eq!(result.title, "Preserve the source question");
    assert_eq!(
        result.streams[0].parent.as_ref().unwrap().stream,
        "parent-thread"
    );
    assert_eq!(result.records[1].time_ms, Some(1_767_225_600_120));
    assert_eq!(
        result.records[3].links,
        vec![result.records[2].source.clone()]
    );
    assert!(result.records[4].links.is_empty());
    assert!(result.warnings[0].contains("1 tool results"));
    assert!(result.records[5].text.is_none());
    assert_eq!(
        result.records[5].payload["payload"]["encrypted_content"],
        "opaque fixture bytes"
    );
    assert_eq!(result.records[6].kind, "compacted");
    assert_eq!(result.records[7].payload["payload"]["unknown"], "unchanged");
    assert_eq!(result.resources[0].availability, Availability::Missing);
    assert!(super::codex::offline(raw.trim_end().as_bytes().to_vec()).is_err());
}

type Step = (&'static str, Value, Option<Value>);

#[test]
fn history_import_codex_capture_can_be_paused_while_a_page_is_pending() {
    use std::sync::mpsc;
    use std::time::Instant;

    let (engine, store, provider, _profile) = crate::conversation_tests::fixture();
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let (at_page, requested) = mpsc::channel();
    let (release, paused) = mpsc::channel();
    let server = thread::spawn(move || {
        let (stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(4)))
            .unwrap();
        let mut socket = tungstenite::accept(stream).unwrap();
        for (method, result) in [
            ("initialize", json!({"userAgent":"fixture"})),
            ("initialized", Value::Null),
            (
                "thread/read",
                json!({"thread":{"id":"paused","historyMode":"paginated","updatedAt":3}}),
            ),
            ("thread/turns/list", json!({"data":[],"nextCursor":null})),
        ] {
            let message = socket.read().unwrap();
            let frame: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
            assert_eq!(frame["method"], method);
            if method == "thread/turns/list" {
                at_page.send(()).unwrap();
                paused.recv_timeout(Duration::from_secs(4)).unwrap();
            }
            if result != Value::Null {
                socket
                    .send(Message::Text(
                        json!({"id":frame["id"],"result":result}).to_string().into(),
                    ))
                    .unwrap();
            }
        }
    });
    let start = || {
        engine.call(open_request(
            json!({"action":"stageCodexThread","port":port,"thread":"paused"}),
        ))
    };
    let job = start().unwrap();
    let id = &job["id"];
    requested.recv_timeout(Duration::from_secs(4)).unwrap();
    assert!(start().is_err());
    let response = engine
        .call(open_request(json!({"action":"pauseCapture","id":id})))
        .unwrap();
    assert_eq!(response["state"], "pausing");
    release.send(()).unwrap();
    server.join().unwrap();
    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let status = engine
            .call(open_request(json!({"action":"pollCapture","id":id})))
            .unwrap();
        if status["state"] == "paused" {
            break;
        }
        assert!(Instant::now() < deadline, "{status}");
        thread::sleep(Duration::from_millis(10));
    }
    assert!(!store
        .history_import_checkpoint(port, "paused")
        .unwrap()
        .is_empty());
    assert!(store
        .search_history_imports(&Default::default())
        .unwrap()
        .items
        .is_empty());
    assert_eq!(provider.calls.load(Ordering::SeqCst), 0);
}

fn codex_fixture(responses: Vec<Step>) -> (u16, thread::JoinHandle<()>) {
    codex_connections(vec![responses])
}

fn codex_connections(connections: Vec<Vec<Step>>) -> (u16, thread::JoinHandle<()>) {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = thread::spawn(move || {
        for responses in connections {
            let (stream, owner) = listener.accept().unwrap();
            assert!(owner.ip().is_loopback());
            stream
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            let mut connection = tungstenite::accept(stream).unwrap();
            let mut receive = |expected: &'static str, fields: &Value, reply: Option<Value>| {
                let message = connection.read().unwrap();
                let value: Value = serde_json::from_str(message.to_text().unwrap()).unwrap();
                assert_eq!(value["method"], expected);
                for (key, expected) in fields.as_object().into_iter().flatten() {
                    assert_eq!(&value["params"][key], expected, "{key} in {value}");
                }
                if let Some(result) = reply {
                    connection
                        .send(Message::Text(
                            json!({"id":value["id"],"result":result}).to_string().into(),
                        ))
                        .unwrap();
                }
            };
            receive(
                "initialize",
                &Value::Null,
                Some(json!({"userAgent":"fixture"})),
            );
            receive("initialized", &Value::Null, None);
            for (method, fields, result) in responses {
                receive(method, &fields, result);
            }
        }
    });
    (port, task)
}

#[test]
fn history_import_codex_checkpoint_resumes_after_restart_without_repeating_saved_pages() {
    use dolores_store_sqlite::SqliteStore;
    use tokio_util::sync::CancellationToken;

    let metadata = json!({"thread":{"id":"selected","historyMode":"paginated","updatedAt":12}});
    let (port, server) = codex_connections(vec![
        vec![
            ("thread/read", Value::Null, Some(metadata.clone())),
            (
                "thread/turns/list",
                Value::Null,
                Some(json!({"data":[{"id":"turn1"}],"nextCursor":"remaining"})),
            ),
            ("thread/turns/list", json!({"cursor":"remaining"}), None),
        ],
        vec![
            ("thread/read", Value::Null, Some(metadata.clone())),
            (
                "thread/turns/list",
                json!({"cursor":"remaining"}),
                Some(json!({"data":[],"nextCursor":null})),
            ),
            (
                "thread/items/list",
                json!({"turnId":"turn1"}),
                Some(json!({"data":[{"id":"reply","type":"agentMessage","text":"Saved"}]})),
            ),
            ("thread/read", Value::Null, Some(metadata)),
        ],
    ]);
    let directory = tempfile::tempdir().unwrap();
    let database = directory.path().join("capture.db");
    let store = SqliteStore::open(&database).unwrap();
    let result =
        super::codex_server::stage(&store, port, "selected", false, CancellationToken::new());
    assert!(matches!(result, Err(error) if error.contains("interrupted")));
    assert_eq!(
        store
            .history_import_checkpoint(port, "selected")
            .unwrap()
            .len(),
        2
    );
    assert!(store
        .search_history_imports(&Default::default())
        .unwrap()
        .items
        .is_empty());
    drop(store);
    let store = SqliteStore::open(&database).unwrap();
    let batch =
        super::codex_server::stage(&store, port, "selected", false, CancellationToken::new())
            .unwrap();
    server.join().unwrap();
    assert!(!batch.published);
    assert_eq!(batch.record_count, 3);
    assert!(store
        .history_import_checkpoint(port, "selected")
        .unwrap()
        .is_empty());
}

#[test]
fn history_import_codex_server_reads_archived_and_paged_items_without_resuming() {
    let (port, server) = codex_fixture(vec![(
        "thread/list",
        json!({"archived":true,"useStateDbOnly":true,"cursor":"previous"}),
        Some(json!({"data":[{"id":"selected","name":"Archived thread"}],"nextCursor":"older"})),
    )]);
    let items = super::codex_server::threads(port, true, Some("previous".into())).unwrap();
    server.join().unwrap();
    assert_eq!(items["items"][0]["archived"], true);
    assert_eq!(items["nextCursor"], "older");

    let meta = json!({"thread":{"id":"selected","name":"Archived thread","historyMode":"paginated",
        "updatedAt":30,"createdAt":10,"parentThreadId":"parent","status":{"type":"idle"}}});
    let (port, server) = codex_fixture(vec![
        (
            "thread/read",
            json!({"threadId":"selected","includeTurns":false}),
            Some(meta.clone()),
        ),
        (
            "thread/turns/list",
            json!({"itemsView":"notLoaded","sortDirection":"asc"}),
            Some(
                json!({"data":[{"id":"turn1","status":"interrupted","startedAt":20}],"nextCursor":"turn-next"}),
            ),
        ),
        (
            "thread/turns/list",
            json!({"cursor":"turn-next"}),
            Some(json!({"data":[{"id":"turn2","status":"completed"}],"nextCursor":null})),
        ),
        (
            "thread/items/list",
            json!({"threadId":"selected","turnId":"turn1"}),
            Some(
                json!({"data":[{"id":"first","type":"userMessage","content":[
             {"type":"text","text":"Visible source input"}, {"type":"localImage","path":"fixture.png"}
         ]}],"nextCursor":"item-next"}),
            ),
        ),
        (
            "thread/items/list",
            json!({"turnId":"turn1","cursor":"item-next"}),
            Some(
                json!({"data":[{"id":"unknown","type":"futureItem","opaque":"retained"}],"nextCursor":null}),
            ),
        ),
        (
            "thread/items/list",
            json!({"turnId":"turn2"}),
            Some(
                json!({"data":[{"id":"reply","type":"agentMessage","text":"Saved source reply"}],"nextCursor":null}),
            ),
        ),
        (
            "thread/read",
            json!({"threadId":"selected","includeTurns":false}),
            Some(meta),
        ),
    ]);
    let result = super::codex_server::snapshot(port, "selected").unwrap();
    server.join().unwrap();
    assert_eq!(result.streams[0].kind, "subagent");
    assert_eq!(result.streams[0].parent.as_ref().unwrap().stream, "parent");
    assert_eq!(result.records.len(), 6);
    assert_eq!(result.records[1].payload["status"], "interrupted");
    assert_eq!(result.records[2].time_ms, Some(20_000));
    assert_eq!(result.records[2].links[0].item, "turn:turn1");
    assert_eq!(result.records[3].payload["opaque"], "retained");
    assert_eq!(result.resources[0].availability, Availability::Missing);
    assert_eq!(
        result.records[5].text.as_deref(),
        Some("Saved source reply")
    );
    assert_eq!(
        String::from_utf8(result.archive).unwrap().lines().count(),
        6
    );
}

#[test]
fn history_import_codex_server_refuses_incomplete_and_changed_sources() {
    let original = json!({"thread":{"id":"selected","historyMode":"legacy","updatedAt":1}});
    let (port, server) = codex_fixture(vec![
        ("thread/read", Value::Null, Some(original.clone())),
        ("thread/turns/list", json!({"itemsView":"full"}), None),
    ]);
    assert!(
        matches!(super::codex_server::snapshot(port, "selected"), Err(reason) if reason.contains("interrupted"))
    );
    server.join().unwrap();

    let (port, server) = codex_fixture(vec![
        ("thread/read", Value::Null, Some(original)),
        (
            "thread/turns/list",
            json!({"itemsView":"full"}),
            Some(json!({"data":[{"id":"turn","itemsView":"full","items":[]}]})),
        ),
        (
            "thread/read",
            Value::Null,
            Some(json!({"thread":{"id":"selected","updatedAt":2}})),
        ),
    ]);
    assert!(
        matches!(super::codex_server::snapshot(port, "selected"), Err(reason) if reason.contains("changed"))
    );
    server.join().unwrap();
}
