use dolores_core::history_import::{
    archive_entry, identifier, Availability, Format, ItemRef, Record, Resource, Role, Snapshot,
    Stream, MAX_RECORDS, MAX_RECORD_BYTES,
};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    io::{Cursor, Read},
};
use zip::{read::ZipFile, ZipArchive};

const FORMAT_VERSION: u64 = 4;
const MAX_EXPANDED_BYTES: u64 = 128 * 1024 * 1024;
const MAX_LOG_BYTES: u64 = 32 * 1024 * 1024;
const MAX_ENTRIES: usize = 4096;

type Archive<'a> = ZipArchive<Cursor<&'a [u8]>>;

fn filename_version(name: &str) -> Option<u64> {
    if name == "session.jsonl" {
        return Some(1);
    }
    name.strip_prefix("session.v")?
        .strip_suffix(".jsonl")?
        .parse()
        .ok()
}

fn entries(archive: &mut Archive<'_>) -> Result<BTreeMap<String, usize>, String> {
    if archive.len() > MAX_ENTRIES {
        return Err("The DSH ZIP has too many entries.".into());
    }
    let mut paths = HashSet::new();
    let mut expanded = 0u64;
    let mut files = BTreeMap::new();
    for index in 0..archive.len() {
        let entry = archive
            .by_index(index)
            .map_err(|_| "Could not read the DSH ZIP directory.")?;
        let path =
            std::str::from_utf8(entry.name_raw()).map_err(|_| "ZIP entry names must be UTF-8.")?;
        let directory = path.ends_with('/');
        let name = path.strip_suffix('/').unwrap_or(path);
        if !archive_entry(name) || !paths.insert(name.to_lowercase()) {
            return Err("The DSH ZIP contains an unsafe or repeated path.".into());
        }
        let expected_kind = if directory { 0o040000 } else { 0o100000 };
        if entry.unix_mode().is_some_and(|mode| {
            let kind = mode & 0o170000;
            kind != 0 && kind != expected_kind
        }) || (directory && entry.size() != 0)
        {
            return Err("The DSH ZIP contains a link or non-file entry.".into());
        }
        expanded = expanded.saturating_add(entry.size());
        if expanded > MAX_EXPANDED_BYTES {
            return Err("The DSH ZIP expands beyond 128 MiB.".into());
        }
        if !directory {
            files.insert(name.to_owned(), index);
        }
    }
    Ok(files)
}

fn log_text(archive: &mut Archive<'_>, index: usize) -> Result<String, String> {
    let entry = archive
        .by_index(index)
        .map_err(|_| "The DSH log is unreadable.")?;
    let size = entry.size();
    if size > MAX_LOG_BYTES {
        return Err("A DSH session log exceeds 32 MiB.".into());
    }
    let mut bytes = Vec::new();
    entry
        .take(size + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "The DSH log is damaged or incomplete.")?;
    if bytes.len() as u64 != size || bytes.last() != Some(&b'\n') {
        return Err("The DSH log is incomplete. Export the session again.".into());
    }
    String::from_utf8(bytes).map_err(|_| "The DSH log must use UTF-8.".into())
}

fn json_line(line: Option<&str>) -> Result<Value, String> {
    let line = line
        .filter(|line| line.len() <= MAX_RECORD_BYTES)
        .ok_or("A DSH log entry is missing or exceeds 256 KiB.")?;
    serde_json::from_str(line).map_err(|_| "A DSH log entry is malformed.".into())
}

fn header(value: &Value) -> Result<(&str, u64), String> {
    let id = value["id"].as_str().filter(|id| identifier(id));
    match (value["type"].as_str(), id, value["version"].as_u64()) {
        (Some("session"), Some(id), Some(version)) => Ok((id, version)),
        _ => Err("The DSH log has no readable session header.".into()),
    }
}

pub(super) fn parse(bytes: Vec<u8>) -> Result<Snapshot, String> {
    let mut archive = ZipArchive::new(Cursor::new(bytes.as_slice()))
        .map_err(|_| "The DSH ZIP is damaged or incomplete. Export it again.")?;
    let files = entries(&mut archive)?;
    let mut roots = files
        .iter()
        .filter(|(name, _)| filename_version(name).is_some());
    let (filename, index) = roots
        .next()
        .ok_or("The ZIP has no canonical DSH session log.")?;
    if roots.next().is_some() {
        return Err("The ZIP has more than one root DSH session log.".into());
    }
    let text = log_text(&mut archive, *index)?;
    let root = json_line(text.lines().next())?;
    let (id, version) = header(&root)?;
    let mut snapshot = Snapshot {
        format: Format::DshZip,
        source_version: version.to_string(),
        importer_version: "dsh-zip/1".into(),
        source_session: id.to_owned(),
        title: "Imported DSH session".into(),
        archive: Vec::new(),
        streams: Vec::new(),
        records: Vec::new(),
        resources: Vec::new(),
        warnings: Vec::new(),
        unsupported: None,
    };
    if version != FORMAT_VERSION {
        snapshot.unsupported = Some(format!("DSH session format {version} has no reader."));
    } else {
        if filename_version(filename) != Some(version) {
            return Err("The DSH log name and declared schema version disagree.".into());
        }
        let mut references = BTreeMap::new();
        let mut unmatched = append_log(&mut snapshot, &text, &mut references)?;
        for (name, &index) in &files {
            let descendant = name
                .strip_prefix("subagents/")
                .and_then(|path| path.split_once('/'))
                .and_then(|(_, name)| filename_version(name));
            if let Some(version) = descendant {
                if version != FORMAT_VERSION {
                    return Err("A descendant log uses a different DSH session format.".into());
                }
                unmatched += append_log(
                    &mut snapshot,
                    &log_text(&mut archive, index)?,
                    &mut references,
                )?;
            }
        }
        if unmatched > 0 {
            snapshot.warnings.push(format!(
                "{unmatched} tool results have no unambiguous call in this archive."
            ));
        }
        snapshot.resources = references
            .into_iter()
            .map(|(entry, digest)| {
                let availability = match files.get(&entry) {
                    None => Availability::Missing,
                    Some(&index)
                        if archive
                            .by_index(index)
                            .is_ok_and(|file| checksum(file, &digest)) =>
                    {
                        Availability::Present
                    }
                    Some(_) => Availability::Corrupt,
                };
                Resource {
                    id: format!("sha256:{:x}", Sha256::digest(entry.as_bytes())),
                    entry: Some(entry),
                    availability,
                }
            })
            .collect();
    }
    drop(archive);
    snapshot.archive = bytes;
    Ok(snapshot)
}

fn append_log(
    snapshot: &mut Snapshot,
    text: &str,
    references: &mut BTreeMap<String, String>,
) -> Result<usize, String> {
    let mut lines = text.lines();
    let metadata = json_line(lines.next())?;
    let (stream, version) = header(&metadata)?;
    if version != FORMAT_VERSION {
        return Err("A descendant log uses a different DSH session format.".into());
    }
    if snapshot.streams.len() >= 256 || snapshot.records.len() >= MAX_RECORDS {
        return Err("The DSH ZIP includes too many descendant logs.".into());
    }
    let parent = metadata["parentSession"].as_str().map(|id| ItemRef {
        stream: id.to_owned(),
        item: "header".into(),
    });
    let kind = match (metadata["origin"].as_str(), metadata["isSeeded"].as_bool()) {
        (Some("subagent"), _) => "subagent",
        (_, Some(true)) => "fork",
        _ => "session",
    };
    snapshot.streams.push(Stream {
        id: stream.to_owned(),
        parent,
        kind: kind.into(),
    });
    snapshot.records.push(Record {
        source: ItemRef {
            stream: stream.to_owned(),
            item: "header".into(),
        },
        kind: "session".into(),
        time_ms: metadata["createdAt"].as_i64(),
        role: None,
        text: None,
        links: Vec::new(),
        payload: metadata.clone(),
    });
    let mut previous = None;
    let mut tool_calls = HashMap::new();
    let mut unmatched = 0;
    for line in lines {
        if snapshot.records.len() == MAX_RECORDS {
            return Err("The DSH ZIP includes too many event records.".into());
        }
        let payload = json_line(Some(line))?;
        let sequence = payload["seq"]
            .as_u64()
            .filter(|seq| previous.is_none_or(|seen| *seq > seen))
            .ok_or("The DSH log has a missing or out-of-order sequence.")?;
        previous = Some(sequence);
        let kind = payload["type"]
            .as_str()
            .filter(|kind| identifier(kind))
            .ok_or("The DSH event type is missing or invalid.")?;
        let data = &payload["data"];
        if kind == "turn/start" {
            tool_calls.clear();
        }
        if kind == "session/title" && stream == snapshot.source_session {
            if let Some(title) = data["title"].as_str().filter(|title| title.len() <= 1024) {
                snapshot.title = title.to_owned();
            }
        }
        let (role, content) = match kind {
            "user/message" => (
                Some(if data["source"]["kind"] == "user" {
                    Role::User
                } else {
                    Role::Context
                }),
                &data["content"],
            ),
            "assistant/message" => (Some(Role::Assistant), &data["message"]["content"]),
            "tool/result" => (Some(Role::Tool), &data["message"]["content"]),
            "system/message" | "developer/message" => {
                (Some(Role::System), &data["message"]["content"])
            }
            "compaction/summary" => (Some(Role::Context), &data["summary"]),
            _ => (None, &Value::Null),
        };
        let text = content.as_array().and_then(|blocks| {
            let mut text = blocks
                .iter()
                .filter(|block| block["type"] == "text")
                .filter_map(|block| block["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n");
            if text.len() > 64 * 1024 {
                text.truncate(text.floor_char_boundary(64 * 1024));
            }
            (!text.is_empty()).then_some(text)
        });
        collect_attachments(kind, data, content, references)?;
        let event_ref = |seq: u64| ItemRef {
            stream: stream.to_owned(),
            item: seq.to_string(),
        };
        let mut links: Vec<_> = payload["sourceEventSeqs"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|value| value.as_u64().map(event_ref))
            .collect();
        if kind == "assistant/message" {
            for block in content
                .as_array()
                .into_iter()
                .flatten()
                .filter(|block| block["type"] == "tool-call")
            {
                if let Some(id) = block["id"].as_str() {
                    tool_calls
                        .entry(id.to_owned())
                        .and_modify(|old| *old = None)
                        .or_insert(Some(sequence));
                }
            }
        } else if kind == "tool/result" {
            if let Some(link) = data["message"]["toolCallId"]
                .as_str()
                .and_then(|id| tool_calls.get(id).copied().flatten())
                .map(event_ref)
            {
                if !links.contains(&link) {
                    links.push(link);
                }
            } else {
                unmatched += 1;
            }
        }
        snapshot.records.push(Record {
            source: event_ref(sequence),
            kind: kind.to_owned(),
            time_ms: payload["time"].as_i64(),
            role,
            text,
            links,
            payload,
        });
    }
    Ok(unmatched)
}

fn collect_attachments(
    kind: &str,
    data: &Value,
    content: &Value,
    references: &mut BTreeMap<String, String>,
) -> Result<(), String> {
    let mut blocks = content
        .as_array()
        .map_or(Vec::new(), |values| values.iter().collect());
    match kind {
        "agent/inbox/spliced" => {
            for message in data["inserted"].as_array().into_iter().flatten() {
                blocks.extend(message["content"].as_array().into_iter().flatten());
            }
        }
        "compaction/summary" => blocks.extend(data["rawOutput"].as_array().into_iter().flatten()),
        "tool/ptc-dispatch" => blocks.extend(data["content"].as_array().into_iter().flatten()),
        "team/message/queued" => {
            blocks.extend(data["message"]["content"].as_array().into_iter().flatten())
        }
        "assistant/message" | "assistant/attempt" => {
            for event in data["stream"].as_array().into_iter().flatten() {
                if event["type"] == "chunk" && event["chunk"]["type"] == "block-end" {
                    blocks.push(&event["chunk"]["block"]);
                }
            }
        }
        _ => {}
    }
    for block in blocks {
        let attachment = &block["attachment"];
        let Some(id) = attachment["attachmentId"].as_str() else {
            continue;
        };
        let Some(hash) = id.strip_prefix("sha256:").filter(|hex| {
            hex.len() == 64
                && hex
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        }) else {
            continue;
        };
        let path = match block["type"].as_str() {
            Some("image") => {
                let extension = match attachment["mediaType"].as_str() {
                    Some("image/png") => "png",
                    Some("image/jpeg") => "jpg",
                    Some("image/webp") => "webp",
                    Some("image/gif") => "gif",
                    _ => continue,
                };
                format!("media/{id}.{extension}")
            }
            Some("file") => {
                let name = attachment["name"].as_str().unwrap_or_default().replace(
                    |character: char| {
                        character.is_ascii_control() || matches!(character, '/' | '\\')
                    },
                    "_",
                );
                let name = if matches!(name.as_str(), "" | "." | "..") {
                    "file"
                } else {
                    &name
                };
                format!("files/{}/{hash}/{name}", &hash[..2])
            }
            _ => continue,
        };
        if !archive_entry(&path) {
            return Err("A DSH event declares an unsafe attachment path.".into());
        }
        references.entry(path).or_insert_with(|| hash.to_owned());
        if references.len() > MAX_ENTRIES {
            return Err("The DSH archive references too many attachments.".into());
        }
    }
    Ok(())
}

fn checksum(mut file: ZipFile<'_>, expected: &str) -> bool {
    let mut digest = Sha256::new();
    let size = file.size();
    std::io::copy(&mut file.by_ref().take(size + 1), &mut digest)
        .is_ok_and(|count| count == size && format!("{:x}", digest.finalize()) == expected)
}
