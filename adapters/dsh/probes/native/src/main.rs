//! HC00 native authority fixture, not a production conversation dispatcher.
//! All effects are synthetic. Fault switches exist only in this executable.
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use serde_json::{json, Value};
use std::io::{self, BufRead, Write};

const FRAME_BYTES: usize = 1_048_576;
const EVENT_BYTES: usize = 65_536;
const BATCH_EVENTS: usize = 128;
const SESSION_BYTES: i64 = 67_108_864;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;

fn text<'a>(v: &'a Value, key: &str) -> Result<&'a str> {
    let s = v[key].as_str().ok_or("missing string")?;
    if s.is_empty() || s.len() > 256 {
        return Err("invalid identity".into());
    }
    Ok(s)
}
fn number(v: &Value, key: &str) -> Result<i64> {
    v[key]
        .as_i64()
        .filter(|n| *n >= 0)
        .ok_or_else(|| "invalid integer".into())
}
fn binding(tx: &Transaction<'_>, v: &Value) -> Result<(String, i64, bool)> {
    let id = text(v, "session")?;
    let row: (i64, i64, bool, bool) = tx.query_row(
        "SELECT epoch, watermark, stopped, live FROM sessions WHERE id=?1",
        [id],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    if row.0 != number(v, "epoch")? {
        return Err("stale_epoch".into());
    }
    if !row.3 {
        return Err("owner_released".into());
    }
    Ok((id.to_owned(), row.1, row.2))
}

fn read_page(tx: &Transaction<'_>, id: &str, from: i64) -> Result<Value> {
    let mut q = tx.prepare(
        "SELECT payload FROM events WHERE session=?1 AND seq>=?2 ORDER BY seq LIMIT 128",
    )?;
    let mut events = Vec::new();
    let mut bytes = 0;
    for row in q.query_map(params![id, from], |r| r.get::<_, String>(0))? {
        let payload = row?;
        if bytes + payload.len() > FRAME_BYTES / 2 {
            break;
        }
        bytes += payload.len();
        events.push(serde_json::from_str::<Value>(&payload)?);
    }
    let next = from + events.len() as i64;
    let last: i64 = tx.query_row("SELECT watermark FROM sessions WHERE id=?1", [id], |r| {
        r.get(0)
    })?;
    Ok(json!({"events":events,"nextOffset":next,"hasMore":next<=last}))
}

fn dispatch(db: &mut Connection, v: &Value) -> Result<Value> {
    let tx = db.transaction()?;
    let answer = match text(v, "op")? {
        "hello" => {
            if v["protocol"] != 1 {
                return Err("protocol_mismatch".into());
            }
            json!({"protocol":1,"eventSchema":1,"maxFrameBytes":FRAME_BYTES,
                "maxEventBytes":EVENT_BYTES,"maxBatchEvents":BATCH_EVENTS})
        }
        "open" => {
            let id = text(v, "session")?;
            let live: Option<bool> = tx
                .query_row("SELECT live FROM sessions WHERE id=?1", [id], |r| r.get(0))
                .optional()?;
            if live == Some(true) {
                return Err("already_owned".into());
            }
            tx.execute("UPDATE generation SET value=value+1", [])?;
            let epoch: i64 = tx.query_row("SELECT value FROM generation", [], |r| r.get(0))?;
            tx.execute(
                "INSERT INTO sessions(id,epoch,watermark,stopped,live) VALUES(?1,?2,-1,0,1)
                ON CONFLICT(id) DO UPDATE SET epoch=?2,stopped=0,live=1",
                params![id, epoch],
            )?;
            let mut page = read_page(&tx, id, 0)?;
            page["epoch"] = json!(epoch);
            page
        }
        "read" => {
            let (id, _, _) = binding(&tx, v)?;
            read_page(&tx, &id, number(v, "from")?)?
        }
        "flush" => {
            let (id, mut watermark, _) = binding(&tx, v)?;
            let events = v["events"].as_array().ok_or("missing events")?;
            if events.len() > BATCH_EVENTS {
                return Err("batch_limit".into());
            }
            for event in events {
                let seq = number(event, "seq")?;
                let encoded = serde_json::to_string(event)?;
                if encoded.len() > EVENT_BYTES {
                    return Err("event_limit".into());
                }
                if seq <= watermark {
                    let old: String = tx.query_row(
                        "SELECT payload FROM events WHERE session=?1 AND seq=?2",
                        params![id, seq],
                        |r| r.get(0),
                    )?;
                    if old != encoded {
                        return Err("sequence_conflict".into());
                    }
                    continue;
                }
                if seq != watermark + 1 {
                    return Err("sequence_gap".into());
                }
                tx.execute(
                    "INSERT INTO events(session,seq,payload) VALUES(?1,?2,?3)",
                    params![id, seq, encoded],
                )?;
                watermark = seq;
            }
            let bytes: i64 = tx.query_row("SELECT coalesce(sum(length(CAST(payload AS BLOB))),0) FROM events WHERE session=?1", [&id], |r| r.get(0))?;
            if bytes > SESSION_BYTES {
                return Err("storage_limit".into());
            }
            if let Some(receipt) = v.get("receipt") {
                let key = text(receipt, "key")?;
                let digest = text(receipt, "digest")?;
                let old: Option<(String, String)> = tx
                    .query_row(
                        "SELECT session,digest FROM receipts WHERE key=?1",
                        [key],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                if let Some(old) = old {
                    if old != (id.clone(), digest.to_owned()) {
                        return Err("receipt_conflict".into());
                    }
                } else {
                    tx.execute(
                        "INSERT INTO receipts(key,session,digest) VALUES(?1,?2,?3)",
                        params![key, id, digest],
                    )?;
                }
            }
            tx.execute(
                "UPDATE sessions SET watermark=?2 WHERE id=?1",
                params![id, watermark],
            )?;
            if v["fault"] == "flush_failure" {
                return Err("injected_flush_failure".into());
            }
            json!({"durableThrough":watermark,"receiptDurable":v.get("receipt").is_some()})
        }
        "claim" => {
            let (id, watermark, stopped) = binding(&tx, v)?;
            if stopped {
                return Err("cancelled".into());
            }
            if watermark < number(v, "throughSeq")? {
                return Err("flush_required".into());
            }
            let effect = text(v, "effect")?;
            let prior: Option<String> = tx
                .query_row(
                    "SELECT state FROM effects WHERE session=?1 AND id=?2",
                    params![id, effect],
                    |r| r.get(0),
                )
                .optional()?;
            if let Some(state) = prior {
                json!({"execute":false,"state":state})
            } else {
                tx.execute(
                    "INSERT INTO effects(session,id,state) VALUES(?1,?2,'claimed')",
                    params![id, effect],
                )?;
                json!({"execute":true,"state":"claimed"})
            }
        }
        "settle" => {
            let (id, _, _) = binding(&tx, v)?;
            let changed = tx.execute(
                "UPDATE effects SET state='done' WHERE session=?1 AND id=?2 AND state='claimed'",
                params![id, text(v, "effect")?],
            )?;
            if changed != 1 {
                return Err("effect_not_claimed".into());
            }
            json!({"state":"done"})
        }
        "stop" | "release" => {
            let (id, _, _) = binding(&tx, v)?;
            tx.execute(
                "UPDATE sessions SET stopped=1,live=?2 WHERE id=?1",
                params![id, v["op"] == "stop"],
            )?;
            tx.execute(
                "UPDATE effects SET state='uncertain' WHERE session=?1 AND state='claimed'",
                [&id],
            )?;
            json!({"stopped":true})
        }
        "receipt" => {
            let row: Option<String> = tx
                .query_row(
                    "SELECT session FROM receipts WHERE key=?1",
                    [text(v, "key")?],
                    |r| r.get(0),
                )
                .optional()?;
            json!({"session":row})
        }
        _ => return Err("unknown_operation".into()),
    };
    tx.commit()?;
    Ok(answer)
}

fn main() -> Result<()> {
    let path = std::env::args()
        .nth(1)
        .ok_or("isolated database path required")?;
    let lock = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(format!("{path}.owner"))?;
    fs2::FileExt::try_lock_exclusive(&lock).map_err(|_| "already_owned")?;
    let mut db = Connection::open(path)?;
    db.execute_batch("PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;
        CREATE TABLE IF NOT EXISTS generation(value INTEGER NOT NULL);
        INSERT INTO generation SELECT 0 WHERE NOT EXISTS(SELECT 1 FROM generation);
        CREATE TABLE IF NOT EXISTS sessions(id TEXT PRIMARY KEY,epoch INTEGER NOT NULL,watermark INTEGER NOT NULL,stopped INTEGER NOT NULL,live INTEGER NOT NULL);
        CREATE TABLE IF NOT EXISTS events(session TEXT NOT NULL,seq INTEGER NOT NULL,payload TEXT NOT NULL,PRIMARY KEY(session,seq));
        CREATE TABLE IF NOT EXISTS receipts(key TEXT PRIMARY KEY,session TEXT NOT NULL,digest TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS effects(session TEXT NOT NULL,id TEXT NOT NULL,state TEXT NOT NULL,PRIMARY KEY(session,id));
        UPDATE sessions SET live=0,stopped=1;
        UPDATE effects SET state='uncertain' WHERE state='claimed';")?;
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    loop {
        // Never allocate an unbounded line from an unresponsive/malformed peer.
        let mut bytes = Vec::new();
        loop {
            let available = input.fill_buf()?;
            if available.is_empty() {
                break;
            }
            let count = available
                .iter()
                .position(|b| *b == b'\n')
                .map_or(available.len(), |i| i + 1);
            if bytes.len() + count > FRAME_BYTES {
                return Err("frame_limit".into());
            }
            let ended = available[count - 1] == b'\n';
            bytes.extend_from_slice(&available[..count]);
            input.consume(count);
            if ended {
                break;
            }
        }
        if bytes.is_empty() {
            break;
        }
        let value: Value = serde_json::from_slice(&bytes)?;
        let result = dispatch(&mut db, &value);
        // A committed transaction whose reply was lost must be safe to query/retry.
        if value["fault"] == "lost_reply" && result.is_ok() {
            continue;
        }
        if value["fault"] == "crash_after_commit" && result.is_ok() {
            std::process::exit(86);
        }
        let reply = match result {
            Ok(result) => json!({"id":value["id"],"result":result}),
            Err(error) => json!({"id":value["id"],"error":error.to_string()}),
        };
        writeln!(output, "{reply}")?;
        output.flush()?;
    }
    Ok(())
}
