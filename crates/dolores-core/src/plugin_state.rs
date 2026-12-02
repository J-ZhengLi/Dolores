//! Opaque, installation-owned state for the DSH storage backend.
pub use crate::conversation::PluginScope as Owner;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Unit {
    pub name: String,
    pub version: u32,
    pub tables: Vec<String>,
    pub has_global: bool,
    #[serde(default)]
    pub compatible_versions: Vec<u32>,
}

#[derive(Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Operation {
    Load,
    InspectMigration,
    Migrate {
        from_version: u32,
        expected_digest: String,
        snapshot: Value,
    },
    Put {
        table: String,
        key: String,
        value: Value,
    },
    Delete {
        table: String,
        keys: Vec<String>,
    },
    SetGlobal {
        value: Value,
    },
}

#[derive(Debug, Serialize)]
pub struct Error {
    pub code: &'static str,
    pub message: String,
}

impl Error {
    pub fn new(code: &'static str, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
        }
    }
}
