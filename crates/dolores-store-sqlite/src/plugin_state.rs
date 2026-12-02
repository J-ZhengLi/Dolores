use crate::plugin_events;
use dolores_core::plugin_state::{Error, Operation, Owner, Unit};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

const UNIT_BYTES: usize = 128 * 1024;
const MAX_UNITS: u32 = 32;
const ARCHIVED_VERSIONS: u32 = 8;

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

pub(super) fn retain_versions(connection: &Connection) -> Result<(), String> {
    connection
        .execute_batch(
            "BEGIN IMMEDIATE;
         CREATE TABLE IF NOT EXISTS plugin_state_versions (
             installation TEXT NOT NULL, name TEXT NOT NULL,
             version INTEGER NOT NULL CHECK(version BETWEEN 0 AND 4294967295),
             data TEXT NOT NULL CHECK(length(CAST(data AS BLOB))<=131072),
             PRIMARY KEY(installation,name,version)
         );
         PRAGMA user_version=64; COMMIT;",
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

fn digest(data: &str) -> String {
    format!("sha256:{:x}", Sha256::digest(data))
}

fn encode(snapshot: &Snapshot) -> Result<String, Error> {
    let data = serde_json::to_string(snapshot)
        .map_err(|_| Error::new("malformed-medium", "Could not encode the DSH unit."))?;
    if data.len() > UNIT_BYTES {
        return Err(Error::new(
            "malformed-medium",
            "Saved DSH unit would exceed 128 KiB.",
        ));
    }
    Ok(data)
}

fn archive(
    connection: &Connection,
    installation: &str,
    unit: &str,
    version: u32,
    data: &str,
) -> Result<(), Error> {
    let count: u32 = connection
        .query_row(
            "SELECT count(*) FROM plugin_state_versions WHERE installation=?1 AND name=?2",
            params![installation, unit],
            |row| row.get(0),
        )
        .map_err(storage_error)?;
    if count >= ARCHIVED_VERSIONS {
        return Err(Error::new(
            "version-mismatch",
            "This DSH unit already retains eight prior formats.",
        ));
    }
    connection
        .execute(
            "INSERT INTO plugin_state_versions(installation,name,version,data) VALUES(?1,?2,?3,?4)",
            params![installation, unit, version, data],
        )
        .map_err(storage_error)?;
    Ok(())
}

fn decode(data: &str) -> Result<Snapshot, Error> {
    serde_json::from_str(data).map_err(|_| {
        Error::new(
            "malformed-medium",
            "The saved DSH unit could not be decoded.",
        )
    })
}

fn replace(
    connection: &Connection,
    installation: &str,
    unit: &Unit,
    source: &(u32, String),
    expected_digest: &str,
    snapshot: Value,
) -> Result<Value, Error> {
    if source.0 >= unit.version || digest(&source.1) != expected_digest {
        return Err(Error::new(
            "version-mismatch",
            "DSH storage changed since migration inspection.",
        ));
    }
    let snapshot: Snapshot = serde_json::from_value(snapshot)
        .map_err(|_| Error::new("malformed-medium", "Invalid replacement DSH unit."))?;
    if snapshot.tables.len() != unit.tables.len()
        || snapshot.tables.iter().any(|(name, records)| {
            !unit.tables.contains(name) || records.keys().any(|key| key.len() > 512)
        })
        || !unit.has_global && !snapshot.global.is_null()
    {
        return Err(Error::new(
            "malformed-medium",
            "Replacement DSH state does not match the target unit declaration.",
        ));
    }
    let data = encode(&snapshot)?;
    archive(connection, installation, &unit.name, source.0, &source.1)?;
    connection
        .execute(
            "UPDATE plugin_state SET version=?3,data=?4 WHERE installation=?1 AND name=?2",
            params![installation, unit.name, unit.version, data],
        )
        .map_err(storage_error)?;
    Ok(json!({"version":unit.version,"digest":digest(&data)}))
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
            .collect::<BTreeSet<_>>()
            .len()
            != unit.compatible_versions.len()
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
    match operation {
        Operation::InspectMigration => {
            return match existing {
                Some((version, data)) if version <= unit.version => {
                    Ok(json!({"version":version,"digest":digest(&data),"snapshot":decode(&data)?}))
                }
                Some(_) => Err(Error::new(
                    "version-mismatch",
                    "A newer DSH unit format is already saved.",
                )),
                None => Ok(Value::Null),
            }
        }
        Operation::Migrate {
            from_version,
            expected_digest,
            snapshot,
        } => {
            let source = existing
                .as_ref()
                .filter(|(version, _)| *version == from_version)
                .ok_or_else(|| {
                    Error::new(
                        "version-mismatch",
                        "DSH storage changed since migration inspection.",
                    )
                })?;
            let result = replace(
                &tx,
                owner.installation,
                unit,
                source,
                &expected_digest,
                snapshot,
            )?;
            tx.commit().map_err(storage_error)?;
            return Ok(result);
        }
        _ => {}
    }
    let rolled_back = existing
        .as_ref()
        .is_some_and(|(version, _)| *version > unit.version);
    let mut snapshot = match &existing {
        None => Snapshot::default(),
        Some(_) if rolled_back => {
            let prior: String = tx.query_row(
                "SELECT data FROM plugin_state_versions WHERE installation=?1 AND name=?2 AND version=?3",
                params![owner.installation, unit.name, unit.version], |row| row.get(0),
            ).optional().map_err(storage_error)?.ok_or_else(|| Error::new(
                "version-mismatch", "This DSH unit has no retained state for the requested older format.",
            ))?;
            decode(&prior)?
        }
        Some((version, data))
            if *version == unit.version || unit.compatible_versions.contains(version) =>
        {
            decode(data)?
        }
        Some((version, _)) => {
            return Err(Error::new(
                "version-mismatch",
                format!("The DSH unit {} has saved version {version}.", unit.name),
            ))
        }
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
        Operation::InspectMigration | Operation::Migrate { .. } => unreachable!(),
    };
    if changed {
        if existing.is_none() {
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
        let data = encode(&snapshot)?;
        if rolled_back {
            tx.execute(
                "UPDATE plugin_state_versions SET data=?4 WHERE installation=?1 AND name=?2 AND version=?3",
                params![owner.installation, unit.name, unit.version, data],
            ).map_err(storage_error)?;
        } else {
            if let Some((version, previous)) = existing
                .as_ref()
                .filter(|(version, _)| *version < unit.version)
            {
                archive(&tx, owner.installation, &unit.name, *version, previous)?;
            }
            tx.execute(
                "INSERT INTO plugin_state(installation,name,version,data) VALUES(?1,?2,?3,?4)
                 ON CONFLICT(installation,name) DO UPDATE SET version=excluded.version,data=excluded.data",
                params![owner.installation, unit.name, unit.version, data],
            ).map_err(storage_error)?;
        }
    }
    tx.commit().map_err(storage_error)?;
    Ok(Value::Null)
}
