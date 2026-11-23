use crate::{conversation::plugin_input_claimed, plugin_bundles, storage_error};
use dolores_core::{
    conversation::{
        identifier, PluginEventPage, PluginEventRef, PluginInbox, PluginJournal, PluginScope,
        PLUGIN_EVENT_BATCH, PLUGIN_EVENT_BYTES,
    },
    plugin_bundles::Ecosystem,
    skill_packages::GLOBAL_ROOT,
};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::Deserialize;
use serde_json::Value;

const SEGMENT_BYTES: usize = 64 * 1024 * 1024;
pub(super) const PAGE_EVENTS: usize = 64;
const PAGE_BYTES: usize = 192 * 1024;
const INBOX_BYTES: usize = 512 * 1024;

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
enum InboxTarget {
    NextStep,
    NextTurn,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InboxSplice {
    target: InboxTarget,
    start: usize,
    #[serde(default)]
    removed_count: usize,
    inserted: Vec<Value>,
}

pub(super) fn migrate(connection: &Connection) -> Result<(), String> {
    connection
        .execute_batch(
            "BEGIN IMMEDIATE;
         CREATE TABLE IF NOT EXISTS plugin_event_segments(
            id TEXT PRIMARY KEY, session TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,
            installation TEXT NOT NULL, revision INTEGER NOT NULL, epoch INTEGER NOT NULL,
            base INTEGER NOT NULL, next INTEGER NOT NULL, bytes INTEGER NOT NULL);
         CREATE TABLE IF NOT EXISTS plugin_events(
            segment TEXT NOT NULL REFERENCES plugin_event_segments(id) ON DELETE CASCADE,
            seq INTEGER NOT NULL, data TEXT NOT NULL, PRIMARY KEY(segment, seq));
         PRAGMA user_version=55; COMMIT;",
        )
        .map_err(storage_error)
}

pub(super) fn index_history(connection: &Connection) -> Result<(), String> {
    connection.execute_batch(
        "BEGIN IMMEDIATE;
         CREATE INDEX IF NOT EXISTS plugin_event_history
            ON plugin_event_segments(session,installation,revision);
         CREATE INDEX IF NOT EXISTS plugin_event_records
            ON plugin_events(segment,seq)
            WHERE json_extract(data,'$.ignorable')=1 AND json_extract(data,'$.type') GLOB 'plugin:*';
         PRAGMA user_version=56; COMMIT;",
    ).map_err(storage_error)
}

pub(super) fn partition_journals(connection: &Connection) -> Result<(), String> {
    let tx = rusqlite::Transaction::new_unchecked(connection, TransactionBehavior::Immediate)
        .map_err(storage_error)?;
    let exists: bool = tx
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM pragma_table_info('plugin_event_segments') WHERE name='journal')",
            [],
            |row| row.get(0),
        )
        .map_err(storage_error)?;
    if !exists {
        tx.execute_batch(
            "ALTER TABLE plugin_event_segments ADD COLUMN journal TEXT NOT NULL DEFAULT '';",
        )
        .map_err(storage_error)?;
    }
    tx.execute_batch(
        "UPDATE plugin_event_segments SET journal=id WHERE journal='';
         CREATE UNIQUE INDEX IF NOT EXISTS plugin_event_partitions ON plugin_event_segments(journal,base);
         PRAGMA user_version=57;",
    )
    .map_err(storage_error)?;
    tx.commit().map_err(storage_error)
}

pub(super) fn index_inbox(connection: &Connection) -> Result<(), String> {
    connection
        .execute_batch(
            "BEGIN IMMEDIATE;
         CREATE TABLE IF NOT EXISTS plugin_inbox_heads(
             session TEXT NOT NULL, installation TEXT NOT NULL, revision INTEGER NOT NULL,
             journal TEXT NOT NULL REFERENCES plugin_event_segments(id) ON DELETE CASCADE,
             data TEXT NOT NULL CHECK(length(CAST(data AS BLOB))<=524288),
             PRIMARY KEY(session,installation,revision));
         CREATE INDEX IF NOT EXISTS plugin_inbox_head_journal ON plugin_inbox_heads(journal);
         CREATE INDEX IF NOT EXISTS plugin_inbox_events ON plugin_events(segment,seq)
             WHERE json_extract(data,'$.type')='agent/inbox/spliced';
         PRAGMA user_version=59; COMMIT;",
        )
        .map_err(storage_error)
}

fn splice_inbox(inbox: &mut PluginInbox, data: Value) -> Result<(), String> {
    let splice: InboxSplice =
        serde_json::from_value(data).map_err(|_| "Invalid DSH inbox splice.")?;
    // Check a single insertion against the overhead of an event in a fresh
    // journal so every retained message can be checkpointed after resuming.
    for message in &splice.inserted {
        if serde_json::to_string(message).map_err(storage_error)?.len() > PLUGIN_EVENT_BYTES - 256 {
            return Err("A DSH inbox message exceeds the recovery frame size.".into());
        }
    }
    let target = match splice.target {
        InboxTarget::NextStep => &mut inbox.next_step,
        InboxTarget::NextTurn => &mut inbox.next_turn,
    };
    let end = splice.start.saturating_add(splice.removed_count);
    if end > target.len() {
        return Err("DSH inbox splice is outside its committed target.".into());
    }
    target.splice(splice.start..end, splice.inserted);
    let mut seen = std::collections::HashSet::new();
    for message in inbox.next_step.iter().chain(&inbox.next_turn) {
        let id = message["id"]
            .as_str()
            .ok_or("DSH inbox message has no ID.")?;
        identifier(id)?;
        if !seen.insert(id) {
            return Err("DSH inbox contains a duplicate pending message.".into());
        }
    }
    if serde_json::to_string(inbox).map_err(storage_error)?.len() > INBOX_BYTES {
        return Err("DSH pending inbox exceeds 512 KiB. Committed inbox is retained.".into());
    }
    Ok(())
}

fn inbox_head(
    connection: &Connection,
    journal: &PluginJournal<'_>,
) -> Result<Option<(String, String)>, String> {
    connection.query_row(
        "SELECT journal,data FROM plugin_inbox_heads WHERE session=?1 AND installation=?2 AND revision=?3",
        params![journal.session, journal.installation, journal.revision],
        |row| Ok((row.get(0)?, row.get(1)?)),
    ).optional().map_err(storage_error)
}

fn replay_inbox(connection: &Connection, segment: &str) -> Result<PluginInbox, String> {
    let mut query = connection
        .prepare(
            "SELECT e.data FROM plugin_event_segments s JOIN plugin_events e ON e.segment=s.id
         WHERE s.journal=?1 AND json_extract(e.data,'$.type')='agent/inbox/spliced'
         ORDER BY s.base,e.seq",
        )
        .map_err(storage_error)?;
    let mut rows = query.query([segment]).map_err(storage_error)?;
    let mut inbox = PluginInbox::default();
    while let Some(row) = rows.next().map_err(storage_error)? {
        let raw: String = row.get(0).map_err(storage_error)?;
        let mut event: Value = serde_json::from_str(&raw).map_err(storage_error)?;
        splice_inbox(&mut inbox, event["data"].take())?;
    }
    Ok(inbox)
}

pub(super) fn read_inbox(
    connection: &Connection,
    journal: &PluginJournal<'_>,
) -> Result<PluginInbox, String> {
    authorize(connection, journal)?;
    let inbox = if let Some((_, raw)) = inbox_head(connection, journal)? {
        serde_json::from_str(&raw).map_err(storage_error)?
    } else {
        // Profiles created before the inbox index retain the original splice
        // events, including all partitions of the most recent logical journal.
        let segment: Option<String> = connection
            .query_row(
                "SELECT s.journal FROM plugin_event_segments s
             WHERE s.session=?1 AND s.installation=?2 AND s.revision=?3
             AND EXISTS(SELECT 1 FROM plugin_events e WHERE e.segment=s.id
                        AND json_extract(e.data,'$.type')='agent/inbox/spliced')
             ORDER BY s.rowid DESC LIMIT 1",
                params![journal.session, journal.installation, journal.revision],
                |row| row.get(0),
            )
            .optional()
            .map_err(storage_error)?;
        match segment {
            Some(segment) => replay_inbox(connection, &segment)?,
            None => PluginInbox::default(),
        }
    };
    let source = format!("plugin:{}:{}", journal.installation, journal.session);
    let unclaimed = |items: Vec<Value>| -> Result<Vec<Value>, String> {
        let mut pending = Vec::new();
        for item in items {
            let id = item["id"].as_str().ok_or("DSH inbox message has no ID.")?;
            if !plugin_input_claimed(
                connection,
                &source,
                journal.installation,
                journal.session,
                id,
            )? {
                pending.push(item);
            }
        }
        Ok(pending)
    };
    Ok(PluginInbox {
        next_step: unclaimed(inbox.next_step)?,
        next_turn: unclaimed(inbox.next_turn)?,
    })
}

pub(super) fn read(
    connection: &Connection,
    reader: &PluginScope<'_>,
    before: Option<&PluginEventRef>,
    records_only: bool,
) -> Result<PluginEventPage, String> {
    authorize_scope(connection, reader)?;
    let (segment, seq) = if let Some(before) = before {
        let segment: i64 = connection
            .query_row(
                "SELECT s.rowid FROM plugin_event_segments s JOIN plugin_events e ON e.segment=s.id
             WHERE s.id=(
                 SELECT id FROM plugin_event_segments WHERE journal=?1 AND base<=?5
                 ORDER BY base DESC LIMIT 1
             ) AND s.session=?2 AND s.installation=?3 AND s.revision=?4 AND e.seq=?5",
                params![
                    before.segment,
                    reader.session,
                    reader.installation,
                    reader.revision,
                    before.sequence
                ],
                |row| row.get(0),
            )
            .optional()
            .map_err(storage_error)?
            .ok_or("Plugin event cursor is outside this journal or no longer exists.")?;
        (segment, i64::from(before.sequence))
    } else {
        (i64::MAX, i64::MAX)
    };
    let record_filter = if records_only {
        "AND json_extract(data,'$.ignorable')=1 AND json_extract(data,'$.type') GLOB 'plugin:*'"
    } else {
        ""
    };
    let mut segments = connection
        .prepare(
            "SELECT id,rowid,journal FROM plugin_event_segments WHERE session=?1 AND installation=?2
         AND revision=?3 AND rowid<=?4 ORDER BY rowid DESC",
        )
        .map_err(storage_error)?;
    let mut event_rows = connection
        .prepare(&format!(
            "SELECT seq,data FROM plugin_events WHERE segment=?1 AND seq<?2 {record_filter}
         ORDER BY seq DESC",
        ))
        .map_err(storage_error)?;
    let mut segments = segments
        .query(params![
            reader.session,
            reader.installation,
            reader.revision,
            segment
        ])
        .map_err(storage_error)?;
    let mut events = Vec::new();
    let mut cursor = None;
    let mut used = 0;
    while let Some(row) = segments.next().map_err(storage_error)? {
        let id: String = row.get(0).map_err(storage_error)?;
        let rowid: i64 = row.get(1).map_err(storage_error)?;
        let journal: String = row.get(2).map_err(storage_error)?;
        let bound = if rowid == segment { seq } else { i64::MAX };
        let mut rows = event_rows
            .query(params![id, bound])
            .map_err(storage_error)?;
        while let Some(row) = rows.next().map_err(storage_error)? {
            let sequence = row.get(0).map_err(storage_error)?;
            let data: String = row.get(1).map_err(storage_error)?;
            // Reserve overhead for the cursor and per-event provenance.
            let bytes = data.len() + 128;
            if events.len() == PAGE_EVENTS || used + bytes > PAGE_BYTES {
                return Ok(PluginEventPage {
                    events,
                    before: cursor,
                });
            }
            let event: Value = serde_json::from_str(&data).map_err(storage_error)?;
            events.push(serde_json::json!({"segment":journal,"event":event}));
            used += bytes;
            cursor = Some(PluginEventRef {
                segment: journal.clone(),
                sequence,
            });
        }
    }
    Ok(PluginEventPage {
        events,
        before: None,
    })
}

pub(super) fn authorize_scope(
    connection: &Connection,
    owner: &PluginScope<'_>,
) -> Result<(), String> {
    authorize_owner(
        connection,
        owner.installation,
        owner.session,
        owner.revision,
        owner.epoch,
    )?;
    if let Some(lease) = owner.run {
        if lease.execution.session != owner.session
            || lease.execution.epoch != owner.epoch
            || lease.execution.installation.as_deref() != Some(owner.installation)
            || lease.execution.installation_revision != Some(owner.revision)
        {
            return Err("The plugin scope does not belong to this native run.".into());
        }
        crate::conversation::check_admitted(connection, lease)?;
    }
    Ok(())
}

fn authorize(connection: &Connection, journal: &PluginJournal<'_>) -> Result<(), String> {
    authorize_owner(
        connection,
        journal.installation,
        journal.session,
        journal.revision,
        journal.epoch,
    )
}

pub(super) fn authorize_owner(
    connection: &Connection,
    id: &str,
    session: &str,
    revision: u32,
    epoch: u64,
) -> Result<(), String> {
    let current: u64 = connection
        .query_row(
            "SELECT epoch FROM conversation_owner WHERE id=1",
            [],
            |row| row.get(0),
        )
        .map_err(storage_error)?;
    let installation =
        plugin_bundles::record(connection, id)?.ok_or("Plugin installation was removed.")?;
    if current != epoch
        || installation.revision != revision
        || !installation.enabled
        || installation.ecosystem != Ecosystem::Dsh
        || installation.active().is_none()
    {
        return Err(
            "Plugin event owner changed. Inspect the durable journal before retrying.".into(),
        );
    }
    let root: Option<String> = connection.query_row(
        "SELECT w.root FROM sessions s LEFT JOIN session_workspaces w ON w.session_id=s.id WHERE s.id=?1",
        [session], |row| row.get(0),
    ).map_err(storage_error)?;
    if installation.root != GLOBAL_ROOT && root.as_deref() != Some(&installation.root) {
        return Err("Plugin installation is outside this native workspace.".into());
    }
    Ok(())
}

pub(super) fn flush(
    connection: &mut Connection,
    journal: &PluginJournal<'_>,
    base: u32,
    events: &[Value],
) -> Result<u32, String> {
    flush_with_limit(connection, journal, base, events, SEGMENT_BYTES)
}

pub(super) fn flush_with_limit(
    connection: &mut Connection,
    journal: &PluginJournal<'_>,
    base: u32,
    events: &[Value],
    limit: usize,
) -> Result<u32, String> {
    if events.is_empty() || events.len() > PLUGIN_EVENT_BATCH {
        return Err("Plugin event flush requires 1–128 events.".into());
    }
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(storage_error)?;
    authorize(&tx, journal)?;
    tx.execute(
        "INSERT OR IGNORE INTO plugin_event_segments(id,session,installation,revision,epoch,base,next,bytes,journal)
         VALUES(?1,?2,?3,?4,?5,?6,?6,0,?1)",
        params![
            journal.segment,
            journal.session,
            journal.installation,
            journal.revision,
            journal.epoch,
            base
        ],
    )
    .map_err(storage_error)?;
    let stored_base: u32 = tx
        .query_row(
            "SELECT base FROM plugin_event_segments WHERE id=?1 AND journal=?1 AND session=?2
         AND installation=?3 AND revision=?4 AND epoch=?5",
            params![
                journal.segment,
                journal.session,
                journal.installation,
                journal.revision,
                journal.epoch
            ],
            |row| row.get(0),
        )
        .map_err(storage_error)?;
    if stored_base != base {
        return Err("Plugin event journal base changed.".into());
    }
    let (mut partition, mut next, mut bytes): (String, u32, usize) = tx
        .query_row(
            "SELECT id,next,bytes FROM plugin_event_segments WHERE journal=?1 ORDER BY base DESC LIMIT 1",
            [journal.segment],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .map_err(storage_error)?;
    let mut previous = None;
    let mut inbox = None;
    for event in events {
        let seq = event["seq"]
            .as_u64()
            .and_then(|n| u32::try_from(n).ok())
            .ok_or("Invalid plugin event sequence.")?;
        if seq < base || seq > next || previous.is_some_and(|n| seq != n) {
            return Err("Plugin event sequence has a gap or is out of order.".into());
        }
        previous = seq.checked_add(1);
        if !event["type"]
            .as_str()
            .is_some_and(|value| !value.is_empty())
            || !event
                .as_object()
                .is_some_and(|value| value.contains_key("data"))
            || event["time"].as_u64().is_none()
        {
            return Err("Invalid plugin event envelope.".into());
        }
        let encoded = serde_json::to_string(event).map_err(storage_error)?;
        if encoded.len() > PLUGIN_EVENT_BYTES {
            return Err("Plugin event exceeds 64 KiB.".into());
        }
        if encoded.len() > limit {
            return Err("Plugin event exceeds the journal partition size.".into());
        }
        if seq < next {
            let stored: String = tx
                .query_row(
                    "SELECT data FROM plugin_events WHERE segment=(
                         SELECT id FROM plugin_event_segments WHERE journal=?1 AND base<=?2
                         ORDER BY base DESC LIMIT 1
                     ) AND seq=?2",
                    params![journal.segment, seq],
                    |row| row.get(0),
                )
                .map_err(storage_error)?;
            if stored != encoded {
                return Err("Plugin event does not match the durable sequence.".into());
            }
            continue;
        }
        if event["type"] == "agent/inbox/spliced" {
            if inbox.is_none() {
                let saved = inbox_head(&tx, journal)?;
                inbox = Some(match saved {
                    Some((owner, raw)) if owner == journal.segment => {
                        serde_json::from_str(&raw).map_err(storage_error)?
                    }
                    _ => replay_inbox(&tx, journal.segment)?,
                });
            }
            splice_inbox(inbox.as_mut().unwrap(), event["data"].clone())?;
        }
        if bytes + encoded.len() > limit {
            save_partition(&tx, &partition, next, bytes)?;
            partition = format!("{}:{seq}", journal.segment);
            tx.execute(
                "INSERT INTO plugin_event_segments(id,session,installation,revision,epoch,base,next,bytes,journal)
                 VALUES(?1,?2,?3,?4,?5,?6,?6,0,?7)",
                params![
                    partition, journal.session, journal.installation, journal.revision,
                    journal.epoch, seq, journal.segment,
                ],
            )
            .map_err(storage_error)?;
            bytes = 0;
        }
        bytes += encoded.len();
        next = previous.ok_or("Plugin event sequence is exhausted.")?;
        tx.execute(
            "INSERT INTO plugin_events VALUES(?1,?2,?3)",
            params![partition, seq, encoded],
        )
        .map_err(storage_error)?;
    }
    save_partition(&tx, &partition, next, bytes)?;
    if let Some(inbox) = inbox {
        tx.execute(
            "INSERT INTO plugin_inbox_heads VALUES(?1,?2,?3,?4,?5)
             ON CONFLICT(session,installation,revision) DO UPDATE SET journal=excluded.journal,data=excluded.data",
            params![journal.session, journal.installation, journal.revision, journal.segment,
                serde_json::to_string(&inbox).map_err(storage_error)?],
        ).map_err(storage_error)?;
    }
    tx.commit().map_err(storage_error)?;
    Ok(next)
}

fn save_partition(
    connection: &Connection,
    partition: &str,
    next: u32,
    bytes: usize,
) -> Result<(), String> {
    connection
        .execute(
            "UPDATE plugin_event_segments SET next=?2,bytes=?3 WHERE id=?1",
            params![partition, next, bytes],
        )
        .map_err(storage_error)?;
    Ok(())
}

pub(super) fn check_input(
    connection: &Connection,
    journal: &PluginJournal<'_>,
    seq: u32,
    message: &str,
    text: &str,
) -> Result<(), String> {
    authorize(connection, journal)?;
    accepted_input(connection, journal, seq, message, text).map(|_| ())
}

// Admission has already authorized the current installation inside its write
// transaction. A former insertion is evidence only once an edit removes it.
pub(super) fn check_pending_input(
    connection: &Connection,
    journal: &PluginJournal<'_>,
    seq: u32,
    message: &str,
    text: &str,
) -> Result<(), String> {
    let original = accepted_input(connection, journal, seq, message, text)?;
    let inbox = match inbox_head(connection, journal)? {
        Some((owner, raw)) if owner == journal.segment => {
            serde_json::from_str(&raw).map_err(storage_error)?
        }
        _ => return Err("The DSH inbox proof no longer owns the pending journal.".into()),
    };
    let inbox: PluginInbox = inbox;
    if !inbox
        .next_turn
        .iter()
        .chain(&inbox.next_step)
        .any(|item| item == &original)
    {
        return Err("The DSH message was removed or replaced before admission.".into());
    }
    Ok(())
}

// Historical callers pass the stored binding and epoch, after authorizing the
// reader for this installation revision. The SQL lookup never expands its scope.
pub(super) fn accepted_input(
    connection: &Connection,
    journal: &PluginJournal<'_>,
    seq: u32,
    message: &str,
    text: &str,
) -> Result<Value, String> {
    let encoded: Option<String> = connection
        .query_row(
            "SELECT e.data FROM plugin_events e JOIN plugin_event_segments s ON s.id=e.segment
         WHERE s.id=(
             SELECT id FROM plugin_event_segments WHERE journal=?1 AND base<=?6
             ORDER BY base DESC LIMIT 1
         ) AND s.session=?2 AND s.installation=?3 AND s.revision=?4
            AND s.epoch=?5 AND e.seq=?6",
            params![
                journal.segment,
                journal.session,
                journal.installation,
                journal.revision,
                journal.epoch,
                seq
            ],
            |row| row.get(0),
        )
        .optional()
        .map_err(storage_error)?;
    let mut event: Value =
        serde_json::from_str(&encoded.ok_or("Flush the DSH inbox event before dispatch.")?)
            .map_err(storage_error)?;
    let matches_message = |value: &Value| {
        if value["id"] != message || value["role"] != "user" {
            return false;
        }
        value["content"]
            .as_array()
            .and_then(|parts| {
                parts
                    .iter()
                    .map(|part| {
                        (part["type"] == "text")
                            .then(|| part["text"].as_str())
                            .flatten()
                    })
                    .collect::<Option<Vec<_>>>()
            })
            .is_some_and(|parts| !parts.is_empty() && parts.join("\n") == text)
    };
    if event["type"] != "agent/inbox/spliced" {
        return Err("The durable inbox event does not contain this DSH input.".into());
    }
    event["data"]["inserted"]
        .as_array_mut()
        .and_then(|messages| messages.iter_mut().find(|item| matches_message(item)))
        .map(Value::take)
        .ok_or_else(|| "The durable inbox event does not contain this DSH input.".into())
}
