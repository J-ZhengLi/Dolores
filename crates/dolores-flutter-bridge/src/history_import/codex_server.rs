//! The user selects an existing loopback app-server. This client only
//! initializes and reads history through the public v2 protocol.
use dolores_core::history_import::{
    identifier, Availability, Format, ItemRef, Record, Resource, Role, Snapshot, Stream,
    MAX_ARCHIVE_BYTES, MAX_RECORDS,
};
use dolores_core::SessionStore;
use serde_json::{json, Value};
use std::{
    collections::{HashSet, VecDeque},
    io::{self, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpStream},
    time::{Duration, Instant},
};
use tokio_util::sync::CancellationToken;
use tungstenite::{protocol::WebSocketConfig, Message, WebSocket};

const MAX_FRAME: usize = 2 * 1024 * 1024;
const MAX_REQUESTS: u64 = 2048;
const CAPTURE_TIMEOUT: Duration = Duration::from_secs(45);
const IO_TIMEOUT: Duration = Duration::from_secs(5);
const PAGE_SIZE: u32 = 32;

struct DeadlineStream {
    stream: TcpStream,
    deadline: Instant,
    cancel: CancellationToken,
}

impl DeadlineStream {
    fn timeout(&self) -> io::Result<Duration> {
        if self.cancel.is_cancelled() {
            return Err(io::Error::new(
                io::ErrorKind::ConnectionAborted,
                "History capture paused",
            ));
        }
        self.deadline
            .checked_duration_since(Instant::now())
            .filter(|timeout| !timeout.is_zero())
            .map(|timeout| timeout.min(IO_TIMEOUT))
            .ok_or_else(|| io::Error::new(io::ErrorKind::TimedOut, "History read expired"))
    }
}

impl Read for DeadlineStream {
    fn read(&mut self, data: &mut [u8]) -> io::Result<usize> {
        self.stream.set_read_timeout(Some(self.timeout()?))?;
        self.stream.read(data)
    }
}

impl Write for DeadlineStream {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.stream.set_write_timeout(Some(self.timeout()?))?;
        self.stream.write(data)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.stream.flush()
    }
}

struct Reader {
    connection: WebSocket<DeadlineStream>,
    next_id: u64,
}

impl Reader {
    fn connect(port: u16, cancel: CancellationToken) -> Result<Self, String> {
        if port == 0 {
            return Err("Enter the port of a local Codex app-server.".into());
        }
        let deadline = Instant::now() + CAPTURE_TIMEOUT;
        let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
        let stream = TcpStream::connect_timeout(&address, IO_TIMEOUT)
            .map_err(|_| "Could not connect to the selected local Codex app-server.")?;
        let request = format!("ws://{address}");
        let config = WebSocketConfig::default()
            .max_message_size(Some(MAX_FRAME))
            .max_frame_size(Some(MAX_FRAME));
        let (connection, _) = tungstenite::client::client_with_config(
            request,
            DeadlineStream {
                stream,
                deadline,
                cancel,
            },
            Some(config),
        )
        .map_err(|_| "The selected port did not accept the Codex WebSocket handshake.")?;
        let mut reader = Self {
            connection,
            next_id: 1,
        };
        reader.request("initialize", &json!({
            "clientInfo": { "name": "dolores_history", "title": "Dolores History", "version": env!("CARGO_PKG_VERSION") }
        }))?;
        reader.send(&json!({"method":"initialized"}))?;
        Ok(reader)
    }

    fn send(&mut self, value: &Value) -> Result<(), String> {
        self.connection
            .send(Message::Text(value.to_string().into()))
            .map_err(|_| "The local Codex connection closed or timed out.".into())
    }

    fn request(&mut self, method: &'static str, parameters: &Value) -> Result<Value, String> {
        let id = self.next_id;
        if id > MAX_REQUESTS {
            return Err("The Codex history needs too many pages. Use a smaller export.".into());
        }
        self.next_id += 1;
        self.send(&json!({"id": id, "method": method, "params": parameters}))?;
        for _ in 0..32 {
            let response = self
                .connection
                .read()
                .map_err(|_| "The local Codex history read was interrupted or timed out.")?;
            let Message::Text(data) = response else {
                if matches!(response, Message::Ping(_) | Message::Pong(_)) {
                    continue;
                }
                return Err("The Codex server returned an unsupported message.".into());
            };
            let mut response: Value = serde_json::from_str(data.as_str())
                .map_err(|_| "Invalid Codex JSON-RPC response.")?;
            if response.get("id").is_none() && response["method"].is_string() {
                continue;
            }
            if response["id"].as_u64() != Some(id) || response.get("method").is_some() {
                return Err("The Codex reply did not match the history request.".into());
            }
            if let Some(error) = response.get("error") {
                let code = error["code"]
                    .as_i64()
                    .map_or_else(|| "unknown".into(), |code| code.to_string());
                return Err(format!("Codex refused {method} ({code}). Check this source's history support and retry."));
            }
            return response
                .get_mut("result")
                .map(Value::take)
                .ok_or_else(|| "The Codex response omitted its history result.".into());
        }
        Err("The Codex server sent too many unrelated notifications during the read.".into())
    }
}

struct Capture<'a> {
    reader: Reader,
    bytes: Vec<u8>,
    store: Option<&'a dyn SessionStore>,
    port: u16,
    thread: &'a str,
    saved: VecDeque<Vec<u8>>,
    position: usize,
}

impl Capture<'_> {
    fn read(&mut self, method: &'static str, params: &Value) -> Result<Value, String> {
        if self.reader.connection.get_ref().cancel.is_cancelled() {
            return Err("Codex history capture paused.".into());
        }
        let (value, row) = match self.saved.pop_front() {
            Some(row) => {
                let mut envelope: Value = serde_json::from_slice(&row).map_err(|_| {
                    "The saved Codex checkpoint is unreadable. Restart the capture."
                })?;
                if envelope["method"] != method || envelope["params"] != *params {
                    return Err("The saved Codex checkpoint no longer matches this reader. Restart the capture.".into());
                }
                let result = envelope
                    .get_mut("result")
                    .map(Value::take)
                    .ok_or("The saved Codex checkpoint omitted its result. Restart the capture.")?;
                (result, row)
            }
            None => {
                let result = self.reader.request(method, params)?;
                let row =
                    serde_json::to_vec(&json!({"method":method,"params":params,"result":&result}))
                        .map_err(|_| "Could not encode the Codex capture.")?;
                if self.bytes.len() + row.len() + 1 > MAX_ARCHIVE_BYTES {
                    return Err("The Codex capture exceeds 64 MiB. Use a smaller export.".into());
                }
                if let Some(store) = self.store {
                    store.append_history_import_checkpoint(
                        self.port,
                        self.thread,
                        self.position,
                        &row,
                    )?;
                }
                (result, row)
            }
        };
        if self.bytes.len() + row.len() + 1 > MAX_ARCHIVE_BYTES {
            return Err("The Codex capture exceeds 64 MiB. Use a smaller export.".into());
        }
        self.bytes.extend(row);
        self.bytes.push(b'\n');
        self.position += 1;
        Ok(value)
    }

    fn pages(&mut self, method: &'static str, mut params: Value) -> Result<Vec<Value>, String> {
        let mut cursor_history = HashSet::new();
        let mut items = Vec::new();
        loop {
            let mut page = self.read(method, &params)?;
            let data = page["data"]
                .as_array_mut()
                .ok_or("The Codex history page omitted its data.")?;
            if data.len() > PAGE_SIZE as usize || items.len() + data.len() > MAX_RECORDS {
                return Err("The Codex history page exceeds the import limits.".into());
            }
            items.append(data);
            let Some(cursor) = next_cursor(&page)? else {
                return Ok(items);
            };
            if !cursor_history.insert(cursor.to_owned()) {
                return Err("The Codex history cursor repeated. Retry the selected source.".into());
            }
            params["cursor"] = json!(cursor);
        }
    }
}

fn next_cursor(response: &Value) -> Result<Option<&str>, String> {
    match response.get("nextCursor") {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(cursor)) if !cursor.is_empty() && cursor.len() <= 4096 => {
            Ok(Some(cursor))
        }
        _ => Err("The Codex history cursor is invalid.".into()),
    }
}

pub(super) fn threads(port: u16, archived: bool, cursor: Option<String>) -> Result<Value, String> {
    if cursor
        .as_ref()
        .is_some_and(|value| value.len() > 4096 || value.is_empty())
    {
        return Err("The Codex history cursor is invalid.".into());
    }
    let mut reader = Reader::connect(port, CancellationToken::new())?;
    let result = reader.request(
        "thread/list",
        &json!({
            "archived": archived, "cursor": cursor, "limit": PAGE_SIZE, "useStateDbOnly": true,
        }),
    )?;
    let rows = result["data"]
        .as_array()
        .filter(|rows| rows.len() <= PAGE_SIZE as usize)
        .ok_or("The Codex thread page did not return a bounded list.")?;
    let items: Vec<_> = rows
        .iter()
        .filter_map(|entry| {
            let id = entry["id"].as_str().filter(|id| identifier(id))?;
            Some(json!({
                "id": id,
                "title": super::codex::display_title(entry["name"].as_str()
                    .or_else(|| entry["preview"].as_str()).unwrap_or("Codex thread")),
                "archived": archived,
                "updatedAt": entry["updatedAt"].as_i64(),
            }))
        })
        .collect();
    Ok(json!({"items":items,"nextCursor":next_cursor(&result)?}))
}

#[cfg(test)]
pub(super) fn snapshot(port: u16, thread_id: &str) -> Result<Snapshot, String> {
    capture_snapshot(None, port, thread_id, CancellationToken::new())
}

pub(super) fn stage(
    store: &dyn SessionStore,
    port: u16,
    thread: &str,
    restart: bool,
    cancel: CancellationToken,
) -> Result<dolores_core::history_import::Batch, String> {
    if restart {
        store.discard_history_import_checkpoint(port, thread)?;
    }
    let snapshot = capture_snapshot(Some(store), port, thread, cancel.clone())?;
    if cancel.is_cancelled() {
        return Err("Codex history capture paused.".into());
    }
    let batch = store.stage_history_import(snapshot)?;
    // The stage is already durable. If cleanup fails, retry deduplication
    // still identifies the same immutable snapshot.
    let _ = store.discard_history_import_checkpoint(port, thread);
    Ok(batch)
}

fn capture_snapshot(
    store: Option<&dyn SessionStore>,
    port: u16,
    thread_id: &str,
    cancel: CancellationToken,
) -> Result<Snapshot, String> {
    if !identifier(thread_id) {
        return Err("Choose a thread from the selected Codex source.".into());
    }
    let mut capture = Capture {
        reader: Reader::connect(port, cancel)?,
        bytes: Vec::new(),
        store,
        port,
        thread: thread_id,
        saved: store
            .map(|store| store.history_import_checkpoint(port, thread_id))
            .transpose()?
            .unwrap_or_default()
            .into(),
        position: 0,
    };
    let read_params = json!({"threadId":thread_id, "includeTurns":false});
    if let Some(first) = capture.saved.front() {
        let saved: Value = serde_json::from_slice(first)
            .map_err(|_| "The saved Codex checkpoint is unreadable. Restart the capture.")?;
        let live = capture.reader.request("thread/read", &read_params)?;
        let anchor = &saved["result"]["thread"];
        let latest = &live["thread"];
        if latest["id"] != thread_id
            || latest["updatedAt"] != anchor["updatedAt"]
            || latest["historyMode"] != anchor["historyMode"]
            || latest["status"]["type"] == "active"
        {
            return Err(
                "The Codex source changed since the checkpoint. Restart the capture.".into(),
            );
        }
    }
    let result = capture.read("thread/read", &read_params)?;
    let thread = &result["thread"];
    let updated = thread["updatedAt"]
        .as_i64()
        .filter(|_| thread["id"] == thread_id)
        .ok_or("Codex omitted the selected thread's snapshot identity.")?;
    if thread["status"]["type"] == "active" {
        return Err(
            "Wait for the active Codex thread to settle before capturing its history.".into(),
        );
    }
    let mode = thread["historyMode"].as_str();
    let legacy = mode == Some("legacy");
    let turns = capture.pages(
        "thread/turns/list",
        json!({
            "threadId":thread_id, "limit":PAGE_SIZE, "sortDirection":"asc",
            "itemsView": if legacy { "full" } else { "notLoaded" },
        }),
    )?;
    let (parent, kind) = if let Some(parent) = thread["parentThreadId"].as_str() {
        (Some(parent), "subagent")
    } else if let Some(parent) = thread["forkedFromId"].as_str() {
        (Some(parent), "fork")
    } else {
        (None, "thread")
    };
    let stream = Stream {
        id: thread_id.to_owned(),
        parent: parent.map(|id| reference(id, "thread".into())),
        kind: kind.into(),
    };
    let mut records = vec![Record {
        source: reference(thread_id, "thread".into()),
        kind: "thread".into(),
        time_ms: millis(&thread["createdAt"]),
        role: None,
        text: None,
        links: Vec::new(),
        payload: thread.clone(),
    }];
    let mut resources = Vec::new();
    for turn in turns {
        let id = turn["id"]
            .as_str()
            .filter(|id| id.len() <= 240 && identifier(id))
            .ok_or("A Codex turn is missing its stable identity.")?;
        let items = if legacy {
            if turn["itemsView"] != "full" {
                return Err(
                    "Codex returned summarized legacy turns. Choose a full rollout export.".into(),
                );
            }
            turn["items"]
                .as_array()
                .cloned()
                .ok_or("A Codex turn omitted its items.")?
        } else {
            capture.pages(
                "thread/items/list",
                json!({
                    "threadId":thread_id, "turnId":id, "limit":PAGE_SIZE, "sortDirection":"asc",
                }),
            )?
        };
        if records.len() + items.len() + 1 > MAX_RECORDS {
            return Err("The Codex history has too many records.".into());
        }
        let turn_ref = reference(thread_id, format!("turn:{id}"));
        let time = millis(&turn["startedAt"]);
        let mut turn_metadata = turn;
        turn_metadata
            .as_object_mut()
            .ok_or("Invalid Codex turn record.")?
            .remove("items");
        records.push(Record {
            source: turn_ref.clone(),
            kind: "turn".into(),
            time_ms: time,
            role: None,
            text: None,
            links: Vec::new(),
            payload: turn_metadata,
        });
        for item in items {
            records.push(project_item(
                thread_id,
                &turn_ref,
                time,
                item,
                &mut resources,
            )?);
        }
    }
    let after = capture.reader.request("thread/read", &read_params)?;
    let after = &after["thread"];
    if after["updatedAt"].as_i64() != Some(updated)
        || after["id"] != thread_id
        || thread["status"]["type"] == "active"
        || after["status"]["type"] == "active"
    {
        return Err(
            "The Codex thread changed during the read. Wait for it to settle and retry.".into(),
        );
    }
    if !capture.saved.is_empty() {
        return Err("The saved Codex checkpoint has extra responses. Restart the capture.".into());
    }
    Ok(Snapshot {
        format: Format::CodexAppServer,
        source_version: thread["cliVersion"]
            .as_str()
            .filter(|value| identifier(value))
            .unwrap_or("app-server-v2")
            .to_owned(),
        importer_version: "codex-app-server/1".into(),
        source_session: thread_id.to_owned(),
        title: super::codex::display_title(
            thread["name"]
                .as_str()
                .or_else(|| thread["preview"].as_str())
                .unwrap_or("Imported Codex thread"),
        ),
        archive: capture.bytes,
        streams: vec![stream],
        records,
        resources,
        warnings: Vec::new(),
        unsupported: None,
    })
}

fn project_item(
    thread_id: &str,
    turn: &ItemRef,
    time_ms: Option<i64>,
    payload: Value,
    resources: &mut Vec<Resource>,
) -> Result<Record, String> {
    let id = payload["id"]
        .as_str()
        .filter(|id| id.len() <= 240 && identifier(id))
        .ok_or("A Codex item is missing its stable identity.")?;
    let kind = payload["type"]
        .as_str()
        .filter(|kind| identifier(kind))
        .ok_or("A Codex item has no readable type.")?;
    let (role, text) = match kind {
        "userMessage" => {
            for part in payload["content"].as_array().into_iter().flatten() {
                if matches!(part["type"].as_str(), Some("image" | "localImage" | "file")) {
                    resources.push(Resource {
                        id: format!("resource:{}", resources.len()),
                        entry: None,
                        availability: if part["url"]
                            .as_str()
                            .is_some_and(|url| url.starts_with("data:"))
                        {
                            Availability::Unsupported
                        } else {
                            Availability::Missing
                        },
                    });
                }
            }
            (
                Some(Role::User),
                super::codex::content_text(&payload["content"]),
            )
        }
        "agentMessage" => (Some(Role::Assistant), string_text(&payload["text"])),
        "commandExecution" => (Some(Role::Tool), string_text(&payload["aggregatedOutput"])),
        "contextCompaction" => (Some(Role::Context), None),
        _ => (None, None),
    };
    Ok(Record {
        source: reference(thread_id, format!("item:{id}")),
        kind: kind.to_owned(),
        time_ms: millis(&payload["startedAt"]).or(time_ms),
        role,
        text,
        links: vec![turn.clone()],
        payload,
    })
}

fn string_text(value: &Value) -> Option<String> {
    value
        .as_str()
        .map(|text| super::codex::bound_text(text.to_owned()))
}

fn reference(stream: &str, item: String) -> ItemRef {
    ItemRef {
        stream: stream.to_owned(),
        item,
    }
}

fn millis(value: &Value) -> Option<i64> {
    value.as_i64().and_then(|seconds| seconds.checked_mul(1000))
}
