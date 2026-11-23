use super::{history_search::Budget, now, storage_error, workspace, SqliteStore};
use dolores_core::history_import::{
    self as history, ArchiveSummary, Batch, Branch, BranchPreview, Item, Page, Range, Record, Role,
    Search, SearchPage, Snapshot, MAX_MANIFEST_BYTES, MAX_PROJECTION_BYTES, MAX_RECORD_BYTES,
    PAGE_BYTES, PAGE_ITEMS,
};
use dolores_core::{Session, SessionWorkspace, MAX_INPUT_BYTES};
use rusqlite::{params, Connection, OptionalExtension};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::io::Write;
use std::time::Duration;

const INDEXABLE: &str = "json_extract(record,'$.role') IN ('user','assistant','tool') AND json_type(record,'$.text')='text'";

pub(super) fn migrate(connection: &Connection) -> Result<(), String> {
    connection
        .execute_batch(
            "BEGIN IMMEDIATE;
             CREATE TABLE IF NOT EXISTS history_imports(
               id TEXT PRIMARY KEY,
               format TEXT NOT NULL,
               digest TEXT NOT NULL,
               source BLOB NOT NULL,
               manifest TEXT NOT NULL,
               published INTEGER NOT NULL DEFAULT 0 CHECK(published IN (0,1)),
               UNIQUE(format,digest)
             );
             CREATE TABLE IF NOT EXISTS history_import_items(
               batch TEXT NOT NULL REFERENCES history_imports(id) ON DELETE CASCADE,
               stream TEXT NOT NULL,
               position INTEGER NOT NULL,
               item TEXT NOT NULL,
               record TEXT NOT NULL,
               PRIMARY KEY(batch,stream,position),
               UNIQUE(batch,stream,item)
             );
             CREATE VIRTUAL TABLE IF NOT EXISTS history_import_text USING fts5(text,content='',tokenize='trigram');
             CREATE TABLE IF NOT EXISTS history_import_branches(
               session TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
               batch TEXT NOT NULL REFERENCES history_imports(id) ON DELETE RESTRICT,
               selection TEXT NOT NULL
             );
             CREATE INDEX IF NOT EXISTS history_import_branch_source ON history_import_branches(batch);
             CREATE TABLE IF NOT EXISTS history_import_checkpoints(
               port INTEGER NOT NULL CHECK(port>0 AND port<=65535),
               thread TEXT NOT NULL,
               position INTEGER NOT NULL CHECK(position>=0 AND position<2048),
               frame BLOB NOT NULL CHECK(length(frame)>0 AND length(frame)<=3145728),
               PRIMARY KEY(port,thread,position)
             );
             PRAGMA user_version=61; COMMIT;",
        )
        .map_err(storage_error)
}

fn decode(manifest: &str, published: bool) -> Result<Batch, String> {
    let mut batch: Batch = serde_json::from_str(manifest).map_err(storage_error)?;
    if batch.version != history::VERSION {
        return Err("This history snapshot uses a newer manifest version.".into());
    }
    batch.published = published;
    Ok(batch)
}

fn find(connection: &Connection, id: &str) -> Result<Option<Batch>, String> {
    connection
        .query_row(
            "SELECT manifest,published FROM history_imports WHERE id=?1",
            [id],
            |row| Ok((row.get::<_, String>(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(storage_error)?
        .map(|(manifest, published)| decode(&manifest, published))
        .transpose()
}

pub(super) fn get(store: &SqliteStore, id: &str) -> Result<Option<Batch>, String> {
    find(&*store.lock()?, id)
}

pub(super) fn search(store: &SqliteStore, query: &Search) -> Result<SearchPage, String> {
    let text = query.text.trim();
    if text.len() > 256
        || text.chars().any(char::is_control)
        || query.before.is_some_and(|row| row <= 0)
    {
        return Err(
            "Keep imported-history searches within 256 bytes and use a saved page cursor.".into(),
        );
    }
    let connection = store.lock()?;
    let _budget = Budget::new(&connection, Duration::from_secs(1));
    let (value, match_items) = if text.chars().count() >= 3 {
        (format!("\"{}\"", text.replace('"', "\"\"")),
         "b.id IN (SELECT i.batch FROM history_import_text t JOIN history_import_items i ON i.rowid=t.rowid WHERE history_import_text MATCH ?3)".into())
    } else {
        (text.to_owned(), format!(
            "EXISTS(SELECT 1 FROM history_import_items WHERE batch=b.id AND {INDEXABLE} AND instr(lower(json_extract(record,'$.text')),lower(?3))>0)"
        ))
    };
    let sql = format!(
        "SELECT b.rowid,b.manifest,b.published FROM history_imports b
         WHERE (?1 IS NULL OR b.rowid<?1) AND
           (?2='' OR (b.published=1 AND (instr(lower(json_extract(b.manifest,'$.title')),lower(?2))>0 OR {match_items})))
         ORDER BY b.rowid DESC LIMIT {}",
        PAGE_ITEMS + 1
    );
    let mut statement = connection.prepare(&sql).map_err(storage_error)?;
    let mut rows = statement
        .query(params![query.before, text, value])
        .map_err(storage_error)?;
    let mut items = Vec::new();
    let mut last = None;
    while let Some(row) = rows
        .next()
        .map_err(|_| "Could not finish imported-history search. Try a narrower phrase.")?
    {
        if items.len() == PAGE_ITEMS {
            return Ok(SearchPage {
                items,
                next_before: last,
            });
        }
        last = Some(row.get::<_, i64>(0).map_err(storage_error)?);
        let manifest: String = row.get(1).map_err(storage_error)?;
        let batch = decode(&manifest, row.get(2).map_err(storage_error)?)?;
        items.push(ArchiveSummary {
            id: batch.id,
            title: batch.title,
            format: batch.format,
            published: batch.published,
            record_count: batch.record_count,
            unsupported: batch.unsupported,
        });
    }
    Ok(SearchPage {
        items,
        next_before: None,
    })
}

pub(super) fn stage(store: &SqliteStore, snapshot: Snapshot) -> Result<Batch, String> {
    snapshot.validate()?;
    let format = snapshot.format.id();
    let digest = format!("sha256:{:x}", Sha256::digest(&snapshot.archive));
    let mut connection = store.lock()?;
    let transaction = connection.transaction().map_err(storage_error)?;
    if let Some((manifest, published)) = transaction
        .query_row(
            "SELECT manifest,published FROM history_imports WHERE format=?1 AND digest=?2",
            params![format, digest],
            |row| Ok((row.get::<_, String>(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(storage_error)?
    {
        return decode(&manifest, published);
    }
    let batch = Batch {
        version: history::VERSION,
        id: uuid::Uuid::new_v4().to_string(),
        format: snapshot.format,
        source_session: snapshot.source_session,
        source_version: snapshot.source_version,
        importer_version: snapshot.importer_version,
        title: snapshot.title,
        digest,
        archive_bytes: snapshot.archive.len(),
        streams: snapshot.streams,
        record_count: snapshot.records.len(),
        resources: snapshot.resources,
        warnings: snapshot.warnings,
        unsupported: snapshot.unsupported,
        published: false,
    };
    let manifest = serde_json::to_string(&batch).map_err(storage_error)?;
    if manifest.len() > MAX_MANIFEST_BYTES {
        return Err("The history snapshot has too much metadata to import.".into());
    }
    transaction
        .execute(
            "INSERT INTO history_imports(id,format,digest,source,manifest) VALUES(?1,?2,?3,?4,?5)",
            params![batch.id, format, batch.digest, snapshot.archive, manifest],
        )
        .map_err(storage_error)?;
    {
        let mut insert = transaction.prepare_cached(
            "INSERT INTO history_import_items(batch,stream,position,item,record) VALUES(?1,?2,?3,?4,?5)",
        ).map_err(storage_error)?;
        let mut used = 0;
        for (position, record) in snapshot.records.into_iter().enumerate() {
            let data = serde_json::to_string(&record).map_err(storage_error)?;
            used += data.len();
            if data.len() > MAX_RECORD_BYTES || used > MAX_PROJECTION_BYTES {
                return Err("The decoded history exceeds the import limits.".into());
            }
            insert
                .execute(params![
                    batch.id,
                    record.source.stream,
                    position as u32,
                    record.source.item,
                    data
                ])
                .map_err(storage_error)?;
        }
    }
    transaction.commit().map_err(storage_error)?;
    Ok(batch)
}

pub(super) fn publish(store: &SqliteStore, id: &str) -> Result<Batch, String> {
    let mut connection = store.lock()?;
    let transaction = connection.transaction().map_err(storage_error)?;
    let mut batch = find(&transaction, id)?.ok_or("The staged history snapshot is unavailable.")?;
    if let Some(reason) = &batch.unsupported {
        return Err(format!(
            "{reason} The original archive remains available for inspection."
        ));
    }
    if !batch.published {
        transaction.execute(&format!(
            "INSERT INTO history_import_text(rowid,text)
             SELECT rowid,json_extract(record,'$.text') FROM history_import_items WHERE batch=?1 AND {INDEXABLE}"
        ), [id]).map_err(|_| "History could not be indexed. The staged archive remains available.")?;
        transaction
            .execute("UPDATE history_imports SET published=1 WHERE id=?1", [id])
            .map_err(|_| "History could not be published. The staged archive remains available.")?;
        batch.published = true;
    }
    transaction.commit().map_err(storage_error)?;
    Ok(batch)
}

pub(super) fn page(
    store: &SqliteStore,
    id: &str,
    stream: &str,
    after: Option<u32>,
) -> Result<Page, String> {
    if !history::identifier(stream) {
        return Err("Choose a stream from the imported history.".into());
    }
    let connection = store.lock()?;
    let batch = find(&connection, id)?
        .filter(|batch| batch.published)
        .ok_or("Publish the staged snapshot before opening its history.")?;
    if !batch.streams.iter().any(|entry| entry.id == stream) {
        return Err("This stream does not belong to the selected history snapshot.".into());
    }
    let mut statement = connection
        .prepare_cached(
            "SELECT position,record FROM history_import_items
             WHERE batch=?1 AND stream=?2 AND position>?3 ORDER BY position LIMIT ?4",
        )
        .map_err(storage_error)?;
    let mut rows = statement
        .query(params![
            id,
            stream,
            after.map_or(-1, i64::from),
            PAGE_ITEMS + 1
        ])
        .map_err(storage_error)?;
    let mut items: Vec<Item> = Vec::new();
    let mut used = 0;
    while let Some(row) = rows.next().map_err(storage_error)? {
        let data: String = row.get(1).map_err(storage_error)?;
        used += data.len() + 64;
        if items.len() == PAGE_ITEMS || used > PAGE_BYTES {
            return Ok(Page {
                next_after: items.last().map(|item| item.position),
                items,
            });
        }
        items.push(Item {
            position: row.get(0).map_err(storage_error)?,
            record: serde_json::from_str(&data).map_err(storage_error)?,
        });
    }
    Ok(Page {
        items,
        next_after: None,
    })
}

fn branch_preview(
    connection: &Connection,
    range: &Range,
) -> Result<(Batch, BranchPreview), String> {
    if range.from > range.through || !history::identifier(&range.stream) {
        return Err("Choose the first and last items in one imported stream.".into());
    }
    let batch = find(connection, &range.batch)?
        .filter(|batch| batch.published)
        .ok_or("Publish the imported history before continuing.")?;
    let mut query = connection
        .prepare_cached(
            "SELECT position,record FROM history_import_items
         WHERE batch=?1 AND stream=?2 AND position BETWEEN ?3 AND ?4 ORDER BY position",
        )
        .map_err(storage_error)?;
    let mut rows = query
        .query(params![
            range.batch,
            range.stream,
            range.from,
            range.through
        ])
        .map_err(storage_error)?;
    let intro = "Selected history for context\n\n";
    // Leave room for the user to add a new task to the editable draft.
    let limit = (MAX_INPUT_BYTES * 3 / 4).saturating_sub(intro.len());
    let mut reserved = 0;
    let mut excerpt = VecDeque::new();
    let mut evidence = 0u32;
    let mut size = 0u32;
    let mut first = None;
    let mut last = None;
    while let Some(row) = rows.next().map_err(storage_error)? {
        let position: u32 = row.get(0).map_err(storage_error)?;
        first.get_or_insert(position);
        last = Some(position);
        let record: Record = serde_json::from_str(&row.get::<_, String>(1).map_err(storage_error)?)
            .map_err(storage_error)?;
        let (label, body) = match (
            record.role,
            record.text.filter(|text| !text.trim().is_empty()),
        ) {
            (Some(Role::User), Some(body)) => ("User", body),
            (Some(Role::Assistant), Some(body)) => ("Assistant", body),
            _ => {
                evidence += 1;
                continue;
            }
        };
        let mut quote = format!("{label}\n");
        for line in body.replace('\0', "\u{fffd}").lines() {
            quote.push_str("> ");
            quote.push_str(line);
            quote.push('\n');
        }
        quote.push('\n');
        if quote.len() > limit {
            size += 1;
            continue;
        }
        while reserved + quote.len() > limit {
            let discarded: String = excerpt.pop_front().ok_or("Invalid continuation size.")?;
            reserved -= discarded.len();
            size += 1;
        }
        reserved += quote.len();
        excerpt.push_back(quote);
    }
    if first != Some(range.from) || last != Some(range.through) {
        return Err("One of the selected endpoints is outside the imported stream.".into());
    }
    let included = excerpt.len() as u32;
    let draft = if excerpt.is_empty() {
        String::new()
    } else {
        intro.to_owned() + &excerpt.into_iter().collect::<String>()
    };
    let preview = BranchPreview {
        range: range.clone(),
        source_digest: batch.digest.clone(),
        included,
        omitted_evidence: evidence,
        omitted_for_size: size,
        draft,
    };
    Ok((batch, preview))
}

pub(super) fn preview(store: &SqliteStore, range: &Range) -> Result<BranchPreview, String> {
    branch_preview(&*store.lock()?, range).map(|(_, preview)| preview)
}

pub(super) fn create_branch(
    store: &SqliteStore,
    session: &str,
    workspace_selection: &SessionWorkspace,
    branch: &Branch,
) -> Result<Session, String> {
    if !history::identifier(&branch.model) || branch.base_url.is_empty() {
        return Err("Choose an enabled Dolores model before continuing.".into());
    }
    let mut connection = store.lock()?;
    let tx = connection.transaction().map_err(storage_error)?;
    let (batch, current) = branch_preview(&tx, &branch.preview.range)?;
    if current != branch.preview || current.draft.is_empty() {
        return Err("Review a range with visible messages before continuing.".into());
    }
    let title = batch.title.chars().take(80).collect::<String>();
    let target = Session {
        id: session.to_owned(),
        title: format!("Continued · {title}"),
        updated_at: now(),
    };
    workspace::insert_session(&tx, &target, workspace_selection)?;
    tx.execute(
        "INSERT INTO session_drafts(session_id,text) VALUES(?1,?2)",
        params![session, current.draft],
    )
    .map_err(storage_error)?;
    let provenance = serde_json::to_string(branch).map_err(storage_error)?;
    tx.execute(
        "INSERT INTO history_import_branches(session,batch,selection) VALUES(?1,?2,?3)",
        params![session, batch.id, provenance],
    )
    .map_err(storage_error)?;
    tx.commit().map_err(storage_error)?;
    Ok(target)
}

pub(super) fn branch(store: &SqliteStore, session: &str) -> Result<Option<Branch>, String> {
    store
        .lock()?
        .query_row(
            "SELECT selection FROM history_import_branches WHERE session=?1",
            [session],
            |row| row.get::<_, String>(0),
        )
        .optional()
        .map_err(storage_error)?
        .map(|data| serde_json::from_str(&data).map_err(storage_error))
        .transpose()
}

pub(super) fn rollback(store: &SqliteStore, id: &str) -> Result<(), String> {
    let mut connection = store.lock()?;
    let transaction = connection.transaction().map_err(storage_error)?;
    if transaction
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM history_import_branches WHERE batch=?1)",
            [id],
            |row| row.get::<_, bool>(0),
        )
        .map_err(storage_error)?
    {
        return Err("This snapshot is retained by a native continuation.".into());
    }
    transaction.execute(&format!(
        "INSERT INTO history_import_text(history_import_text,rowid,text)
         SELECT 'delete',rowid,json_extract(record,'$.text') FROM history_import_items
         WHERE batch=?1 AND {INDEXABLE} AND EXISTS(SELECT 1 FROM history_imports WHERE id=?1 AND published=1)"
    ), [id]).map_err(storage_error)?;
    transaction
        .execute("DELETE FROM history_imports WHERE id=?1", [id])
        .map_err(storage_error)?;
    transaction.commit().map_err(storage_error)
}

pub(super) fn export(store: &SqliteStore, id: &str) -> Result<history::ExportArchive, String> {
    let connection = store.lock()?;
    let batch = find(&connection, id)?.ok_or("This history snapshot is unavailable.")?;
    let source: Vec<u8> = connection
        .query_row(
            "SELECT source FROM history_imports WHERE id=?1",
            [id],
            |row| row.get(0),
        )
        .map_err(storage_error)?;
    if format!("sha256:{:x}", Sha256::digest(&source)) != batch.digest {
        return Err("The retained history snapshot failed its digest check.".into());
    }
    let mut statement = connection
        .prepare_cached(
            "SELECT position,record FROM history_import_items WHERE batch=?1 ORDER BY position",
        )
        .map_err(storage_error)?;
    let mut rows = statement.query([id]).map_err(storage_error)?;
    let mut events_jsonl = Vec::new();
    while let Some(row) = rows.next().map_err(storage_error)? {
        let position: u32 = row.get(0).map_err(storage_error)?;
        let record: String = row.get(1).map_err(storage_error)?;
        writeln!(
            events_jsonl,
            "{{\"position\":{position},\"record\":{record}}}"
        )
        .map_err(storage_error)?;
    }
    Ok(history::ExportArchive {
        batch,
        source,
        events_jsonl,
    })
}

pub(super) fn checkpoint(
    store: &SqliteStore,
    port: u16,
    thread: &str,
) -> Result<Vec<Vec<u8>>, String> {
    let connection = store.lock()?;
    let mut statement = connection.prepare_cached(
        "SELECT frame FROM history_import_checkpoints WHERE port=?1 AND thread=?2 ORDER BY position"
    ).map_err(storage_error)?;
    let mut rows = statement
        .query(params![port, thread])
        .map_err(storage_error)?;
    let mut frames = Vec::new();
    let mut used = 0;
    while let Some(row) = rows.next().map_err(storage_error)? {
        let frame: Vec<u8> = row.get(0).map_err(storage_error)?;
        used += frame.len() + 1;
        if used > history::MAX_ARCHIVE_BYTES {
            return Err(
                "The saved Codex checkpoint exceeds the import limit. Restart the capture.".into(),
            );
        }
        frames.push(frame);
    }
    Ok(frames)
}

pub(super) fn checkpoint_append(
    store: &SqliteStore,
    port: u16,
    thread: &str,
    position: usize,
    frame: &[u8],
) -> Result<(), String> {
    let connection = store.lock()?;
    let added = connection
        .execute(
            "INSERT INTO history_import_checkpoints(port,thread,position,frame)
         SELECT ?1,?2,?3,?4 WHERE ?3=COALESCE((SELECT max(position)+1
             FROM history_import_checkpoints WHERE port=?1 AND thread=?2),0)",
            params![port, thread, position, frame],
        )
        .map_err(storage_error)?;
    if added != 1 {
        return Err("The Codex checkpoint changed. Resume the saved capture.".into());
    }
    Ok(())
}

pub(super) fn checkpoint_discard(
    store: &SqliteStore,
    port: u16,
    thread: &str,
) -> Result<(), String> {
    store
        .lock()?
        .execute(
            "DELETE FROM history_import_checkpoints WHERE port=?1 AND thread=?2",
            params![port, thread],
        )
        .map_err(storage_error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use dolores_core::{
        history_import::{Availability, Format, ItemRef, Record, Resource, Role, Stream},
        SessionStore,
    };
    use serde_json::json;
    use std::path::Path;

    fn fixture(payload: &[u8], count: usize) -> Snapshot {
        Snapshot {
            format: Format::DshZip,
            source_version: "4".into(),
            importer_version: "1".into(),
            source_session: "source".into(),
            title: "Synthetic history".into(),
            archive: payload.to_vec(),
            streams: vec![Stream {
                id: "source".into(),
                parent: None,
                kind: "session".into(),
            }],
            records: (0..count)
                .map(|position| Record {
                    source: ItemRef {
                        stream: "source".into(),
                        item: position.to_string(),
                    },
                    kind: "user/message".into(),
                    time_ms: Some(100),
                    role: Some(Role::User),
                    text: Some(format!("Synthetic message {position}")),
                    links: Vec::new(),
                    payload: json!({"unknownField": position}),
                })
                .collect(),
            resources: vec![Resource {
                id: "image-id".into(),
                entry: None,
                availability: Availability::Missing,
            }],
            warnings: vec!["The source references an unavailable image.".into()],
            unsupported: None,
        }
    }

    #[test]
    fn history_import_rolls_back_failed_publication_and_reuses_exact_source_after_restart() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("history.db");
        let store = SqliteStore::open(&path).unwrap();
        store.create("native").unwrap();
        store
            .save_draft("native", "Retain the native draft.")
            .unwrap();
        let original = b"original archive bytes\x00\r\n";
        let first = store
            .stage_history_import(fixture(original, PAGE_ITEMS + 1))
            .unwrap();
        assert!(!first.published);
        let text = Search {
            text: "MESSAGE 3".into(),
            before: None,
        };
        assert!(store
            .search_history_imports(&text)
            .unwrap()
            .items
            .is_empty());
        assert!(store
            .history_import_items(&first.id, "source", None)
            .is_err());
        assert_eq!(
            store.stage_history_import(fixture(original, 1)).unwrap(),
            first
        );
        store.lock().unwrap().execute_batch(
            "CREATE TRIGGER reject_history_publish BEFORE UPDATE OF published ON history_imports
             BEGIN SELECT RAISE(ABORT,'fixture'); END;",
        ).unwrap();
        assert!(store.publish_history_import(&first.id).is_err());
        assert_eq!(store.history_import(&first.id).unwrap().unwrap(), first);
        assert!(store
            .search_history_imports(&text)
            .unwrap()
            .items
            .is_empty());
        drop(store);

        let store = SqliteStore::open(&path).unwrap();
        {
            let database = store.lock().unwrap();
            let retained: Vec<u8> = database
                .query_row(
                    "SELECT source FROM history_imports WHERE id=?1",
                    [&first.id],
                    |r| r.get(0),
                )
                .unwrap();
            assert_eq!(retained, original);
            database
                .execute_batch("DROP TRIGGER reject_history_publish;")
                .unwrap();
        }
        let published = store.publish_history_import(&first.id).unwrap();
        assert!(published.published);
        assert_eq!(published.resources[0].availability, Availability::Missing);
        assert_eq!(store.publish_history_import(&first.id).unwrap(), published);
        assert_eq!(
            store.search_history_imports(&text).unwrap().items[0].id,
            first.id
        );
        let page = store
            .history_import_items(&first.id, "source", None)
            .unwrap();
        assert_eq!(page.items.len(), PAGE_ITEMS);
        let rest = store
            .history_import_items(&first.id, "source", page.next_after)
            .unwrap();
        assert_eq!(rest.items.len(), 1);
        assert_eq!(rest.items[0].record.payload["unknownField"], PAGE_ITEMS);
        assert!(rest.next_after.is_none());
        assert!(store
            .history_import_items(&first.id, "other", None)
            .is_err());
        assert_eq!(
            store.saved_draft("native").unwrap(),
            "Retain the native draft."
        );
    }

    #[test]
    fn history_import_keeps_linked_snapshots_and_refuses_invalid_projection_atomically() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        let mut bad = fixture(b"bad", 1);
        bad.records[0].payload = json!({"large": "x".repeat(MAX_RECORD_BYTES)});
        assert!(store.stage_history_import(bad).is_err());
        let recovered = store.stage_history_import(fixture(b"bad", 1)).unwrap();
        assert_eq!(recovered.record_count, 1);
        let source = store.stage_history_import(fixture(b"linked", 1)).unwrap();
        store.publish_history_import(&source.id).unwrap();
        let range = Range {
            batch: source.id.clone(),
            stream: "source".into(),
            from: 0,
            through: 0,
        };
        let preview = store.preview_history_branch(&range).unwrap();
        assert_eq!(preview.included, 1);
        let branch = Branch {
            preview,
            model: "fixture".into(),
            base_url: "http://localhost/v1".into(),
        };
        let mut tampered = branch.clone();
        tampered.preview.draft = "Other draft".into();
        assert!(store
            .create_history_branch("invalid", &SessionWorkspace::default(), &tampered)
            .is_err());
        assert!(store.list().unwrap().is_empty());
        store
            .create_history_branch("branch", &SessionWorkspace::default(), &branch)
            .unwrap();
        assert_eq!(store.saved_draft("branch").unwrap(), branch.preview.draft);
        assert_eq!(store.history_branch("branch").unwrap().unwrap(), branch);
        assert!(store.rollback_history_import(&source.id).is_err());
        store.rollback_history_import(&recovered.id).unwrap();
        assert!(store.history_import(&recovered.id).unwrap().is_none());
        assert!(store.history_import(&source.id).unwrap().unwrap().published);
        store.delete("branch").unwrap();
        store.rollback_history_import(&source.id).unwrap();
        assert!(store
            .search_history_imports(&Search {
                text: "message".into(),
                before: None
            })
            .unwrap()
            .items
            .is_empty());
        let mut unsupported = fixture(b"new format", 0);
        unsupported.unsupported = Some("This source version needs a newer reader.".into());
        let archived = store.stage_history_import(unsupported).unwrap();
        assert!(store.publish_history_import(&archived.id).is_err());
        assert!(store.history_import(&archived.id).unwrap().is_some());
    }

    #[test]
    fn history_import_pages_a_large_snapshot_with_stable_positions() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        let count = 1025;
        let mut source = fixture(b"large synthetic archive", count);
        for (index, record) in source.records.iter_mut().enumerate() {
            record.text = Some(format!("Item {index} {}", "fixture ".repeat(128)));
        }
        let archive = store.stage_history_import(source).unwrap();
        store.publish_history_import(&archive.id).unwrap();
        let mut cursor = None;
        let mut expected = 0;
        loop {
            let page = store
                .history_import_items(&archive.id, "source", cursor)
                .unwrap();
            assert!(!page.items.is_empty() && page.items.len() <= PAGE_ITEMS);
            for item in page.items {
                assert_eq!(item.position, expected);
                expected += 1;
            }
            let Some(next) = page.next_after else { break };
            assert_eq!(next, expected - 1);
            cursor = Some(next);
        }
        assert_eq!(expected as usize, count);
    }
}
