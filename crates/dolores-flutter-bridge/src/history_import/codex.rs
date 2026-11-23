use dolores_core::history_import::{
    identifier, Availability, Format, ItemRef, Record, Resource, Role, Snapshot, Stream,
    MAX_RECORDS, MAX_RECORD_BYTES,
};
use serde_json::Value;
use std::collections::HashMap;

pub(super) fn offline(bytes: Vec<u8>) -> Result<Snapshot, String> {
    let text = std::str::from_utf8(&bytes).map_err(|_| "Codex rollout files must use UTF-8.")?;
    if !text.ends_with('\n') {
        return Err("The Codex rollout appears incomplete. Choose a stable copy and retry.".into());
    }
    let mut lines = text.lines().enumerate();
    let (_, first) = lines.next().ok_or("The Codex rollout is empty.")?;
    let metadata = line(first)?;
    let owner = &metadata["payload"];
    let id = owner["id"]
        .as_str()
        .filter(|value| metadata["type"] == "session_meta" && identifier(value))
        .ok_or("The file needs a Codex session metadata record at its start.")?
        .to_owned();
    let version = owner["cli_version"]
        .as_str()
        .filter(|value| identifier(value))
        .unwrap_or("legacy-rollout")
        .to_owned();
    let mut title = owner["name"].as_str().map(display_title);
    let parent = owner["forked_from_id"].as_str().map(|parent| ItemRef {
        stream: parent.to_owned(),
        item: "line:0".into(),
    });
    let kind = if parent.is_some() { "fork" } else { "thread" };
    let mut records = vec![Record {
        source: reference(&id, 0),
        kind: "session_meta".into(),
        time_ms: timestamp(&metadata),
        role: None,
        text: None,
        links: Vec::new(),
        payload: metadata,
    }];
    let mut calls = HashMap::new();
    let mut unmatched = 0usize;
    let mut resources = Vec::new();
    for (position, input) in lines {
        if records.len() >= MAX_RECORDS {
            return Err("The Codex rollout exceeds 50,000 records.".into());
        }
        let value = line(input)?;
        let variant = value["type"]
            .as_str()
            .filter(|kind| identifier(kind))
            .ok_or("A Codex rollout record has no readable type.")?;
        let payload = &value["payload"];
        let source = reference(&id, position);
        let mut links = Vec::new();
        let mut body = None;
        let role = match (variant, payload["type"].as_str()) {
            ("response_item", Some("message")) => {
                body = content_text(&payload["content"]);
                for block in payload["content"].as_array().into_iter().flatten() {
                    if !matches!(block["type"].as_str(), Some("input_image" | "input_file")) {
                        continue;
                    }
                    let item = format!("{}:resource:{}", source.item, resources.len());
                    let availability = if block["image_url"]
                        .as_str()
                        .is_some_and(|url| url.starts_with("data:"))
                        || block["file_data"].is_string()
                    {
                        Availability::Unsupported
                    } else {
                        Availability::Missing
                    };
                    resources.push(Resource {
                        id: item,
                        entry: None,
                        availability,
                    });
                }
                match payload["role"].as_str() {
                    Some("user") => Some(Role::User),
                    Some("assistant") => Some(Role::Assistant),
                    Some("developer" | "system") => Some(Role::System),
                    _ => None,
                }
            }
            ("response_item", Some("function_call" | "custom_tool_call")) => {
                if let Some(call_id) = payload["call_id"].as_str() {
                    calls.insert(call_id.to_owned(), source.clone());
                }
                body = payload["name"]
                    .as_str()
                    .map(|name| bound_text(name.to_owned()));
                Some(Role::Tool)
            }
            ("response_item", Some("function_call_output" | "custom_tool_call_output")) => {
                if let Some(call) = payload["call_id"].as_str().and_then(|id| calls.get(id)) {
                    links.push(call.clone());
                } else {
                    unmatched += 1;
                }
                body = payload["output"]
                    .as_str()
                    .map(|value| bound_text(value.to_owned()));
                Some(Role::Tool)
            }
            ("compacted", _) => {
                body = payload["message"]
                    .as_str()
                    .map(|message| bound_text(message.to_owned()));
                Some(Role::Context)
            }
            _ => None,
        };
        if title.is_none() && role == Some(Role::User) {
            title = body.as_deref().map(display_title);
        }
        records.push(Record {
            source,
            kind: variant.to_owned(),
            time_ms: timestamp(&value),
            role,
            text: body,
            links,
            payload: value,
        });
    }
    let mut warnings = Vec::new();
    if unmatched > 0 {
        warnings.push(format!(
            "{unmatched} tool results have no preceding call in this snapshot."
        ));
    }
    if !resources.is_empty() {
        warnings.push("Codex media is retained as source evidence. Preview availability depends on the export.".into());
    }
    Ok(Snapshot {
        format: Format::CodexJsonl,
        source_version: version,
        importer_version: "codex-jsonl/1".into(),
        source_session: id.clone(),
        title: title.unwrap_or_else(|| "Imported Codex thread".into()),
        archive: bytes,
        streams: vec![Stream {
            id,
            parent,
            kind: kind.into(),
        }],
        records,
        resources,
        warnings,
        unsupported: None,
    })
}

fn line(text: &str) -> Result<Value, String> {
    if text.len() > MAX_RECORD_BYTES {
        return Err("A Codex rollout record exceeds 256 KiB.".into());
    }
    serde_json::from_str(text)
        .map_err(|_| "A Codex rollout record is malformed or incomplete.".into())
}

fn reference(id: &str, line: usize) -> ItemRef {
    ItemRef {
        stream: id.to_owned(),
        item: format!("line:{line}"),
    }
}

fn timestamp(value: &Value) -> Option<i64> {
    value["timestamp"]
        .as_str()
        .and_then(dolores_core::history_import::rfc3339_millis)
}

pub(super) fn display_title(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(80)
        .collect()
}

pub(super) fn content_text(value: &Value) -> Option<String> {
    let joined = value
        .as_array()?
        .iter()
        .filter(|block| {
            matches!(
                block["type"].as_str(),
                Some("text" | "input_text" | "output_text")
            )
        })
        .filter_map(|block| block["text"].as_str())
        .collect::<Vec<_>>()
        .join("\n");
    (!joined.is_empty()).then(|| bound_text(joined))
}

pub(super) fn bound_text(mut text: String) -> String {
    if text.len() > 64 * 1024 {
        text.truncate(text.floor_char_boundary(64 * 1024));
    }
    text
}
