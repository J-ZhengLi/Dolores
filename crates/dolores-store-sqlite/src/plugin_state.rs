use crate::plugin_events;
use dolores_core::plugin_state::{Error, Operation, Owner, Unit};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

const UNIT_BYTES: usize = 128 * 1024;
const MAX_UNITS: u32 = 32;

#[derive(Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    tables: BTreeMap<String, BTreeMap<String, Value>>,
    global: Value,
}

pub(super) fn migrate(connection: &Connection) -> Result<(), String> {
    connection
        .execute_batch(
            "BEGIN IMMEDIATE;
         CREATE TABLE IF NOT EXISTS plugin_state (
             installation TEXT NOT NULL, name TEXT NOT NULL,
             version INTEGER NOT NULL CHECK(version BETWEEN 0 AND 4294967295),
             data TEXT NOT NULL CHECK(length(CAST(data AS BLOB))<=131072),
             PRIMARY KEY(installation,name)
         );
         PRAGMA user_version=60; COMMIT;",
        )
        .map_err(crate::storage_error)
}

fn storage_error(_: rusqlite::Error) -> Error {
    Error::new("unknown-state", "Native plugin storage could not confirm this operation. Close and reopen to inspect saved state.")
}

fn unit_name(name: &str) -> bool {
    (1..=64).contains(&name.len())
        && name.as_bytes()[0].is_ascii_lowercase()
        && name
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
}

pub(super) fn apply(
    connection: &mut Connection,
    owner: &Owner<'_>,
    unit: &Unit,
    operation: Operation,
) -> Result<Value, Error> {
    if !unit_name(&unit.name)
        || unit.tables.len() > 16
        || unit.tables.iter().any(|table| !unit_name(table))
        || unit.tables.iter().collect::<BTreeSet<_>>().len() != unit.tables.len()
        || unit.compatible_versions.len() > 16
        || unit
            .compatible_versions
            .iter()
            .any(|version| *version >= unit.version)
    {
        return Err(Error::new(
            "malformed-medium",
            "Invalid DSH storage unit declaration.",
        ));
    }
    let tx = connection
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .map_err(storage_error)?;
    plugin_events::authorize_scope(&tx, owner).map_err(|message| Error::new("closed", message))?;
    let existing: Option<(u32, String)> = tx
        .query_row(
            "SELECT version,data FROM plugin_state WHERE installation=?1 AND name=?2",
            params![owner.installation, unit.name],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(storage_error)?;
    let new_unit = existing.is_none();
    let mut snapshot = if let Some((version, data)) = existing {
        if version != unit.version && !unit.compatible_versions.contains(&version) {
            return Err(Error::new(
                "version-mismatch",
                format!("The DSH unit {} has saved version {version}.", unit.name),
            ));
        }
        serde_json::from_str::<Snapshot>(&data).map_err(|_| {
            Error::new(
                "malformed-medium",
                "The saved DSH unit could not be decoded.",
            )
        })?
    } else {
        Snapshot::default()
    };
    let changed = match operation {
        Operation::Load => {
            snapshot
                .tables
                .retain(|table, _| unit.tables.contains(table));
            for table in &unit.tables {
                snapshot.tables.entry(table.clone()).or_default();
            }
            if !unit.has_global {
                snapshot.global = Value::Null;
            }
            return serde_json::to_value(snapshot).map_err(|_| {
                Error::new("malformed-medium", "Could not encode the saved DSH unit.")
            });
        }
        Operation::Put { table, key, value } => {
            if !unit.tables.contains(&table) || key.len() > 512 {
                return Err(Error::new(
                    "malformed-medium",
                    "Unknown DSH table or record key exceeds 512 bytes.",
                ));
            }
            snapshot.tables.entry(table).or_default().insert(key, value);
            true
        }
        Operation::Delete { table, keys } => {
            if !unit.tables.contains(&table)
                || keys.len() > 128
                || keys.iter().any(|key| key.len() > 512)
            {
                return Err(Error::new(
                    "malformed-medium",
                    "Invalid DSH record deletion batch.",
                ));
            }
            let mut removed = false;
            if let Some(records) = snapshot.tables.get_mut(&table) {
                for key in keys {
                    removed |= records.remove(&key).is_some();
                }
            }
            removed
        }
        Operation::SetGlobal { value } => {
            if !unit.has_global {
                return Err(Error::new(
                    "malformed-medium",
                    "The DSH unit has no declared global value.",
                ));
            }
            snapshot.global = value;
            true
        }
    };
    if changed {
        if new_unit {
            let count: u32 = tx
                .query_row(
                    "SELECT count(*) FROM plugin_state WHERE installation=?1",
                    [owner.installation],
                    |row| row.get(0),
                )
                .map_err(storage_error)?;
            if count >= MAX_UNITS {
                return Err(Error::new(
                    "malformed-medium",
                    "This installation already has 32 saved DSH units.",
                ));
            }
        }
        let data = serde_json::to_string(&snapshot)
            .map_err(|_| Error::new("malformed-medium", "Could not encode the DSH unit."))?;
        if data.len() > UNIT_BYTES {
            return Err(Error::new(
                "malformed-medium",
                "Saved DSH unit would exceed 128 KiB.",
            ));
        }
        tx.execute(
            "INSERT INTO plugin_state(installation,name,version,data) VALUES(?1,?2,?3,?4)
             ON CONFLICT(installation,name) DO UPDATE SET version=excluded.version,data=excluded.data",
            params![owner.installation, unit.name, unit.version, data],
        ).map_err(storage_error)?;
    }
    tx.commit().map_err(storage_error)?;
    Ok(Value::Null)
}
