//! Foreign history is an immutable archive with a disposable display projection.
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

pub const MAX_ARCHIVE_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_RECORDS: usize = 50_000;
pub const MAX_RECORD_BYTES: usize = 256 * 1024;
pub const MAX_MANIFEST_BYTES: usize = 512 * 1024;
pub const PAGE_ITEMS: usize = 32;
pub const PAGE_BYTES: usize = 512 * 1024;
pub const MAX_PROJECTION_BYTES: usize = 64 * 1024 * 1024;
pub const VERSION: u32 = 1;

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Format {
    DshZip,
    CodexJsonl,
    CodexAppServer,
}

impl Format {
    pub fn id(self) -> &'static str {
        match self {
            Self::DshZip => "dsh-zip",
            Self::CodexJsonl => "codex-jsonl",
            Self::CodexAppServer => "codex-app-server",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ItemRef {
    pub stream: String,
    pub item: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Stream {
    pub id: String,
    pub parent: Option<ItemRef>,
    pub kind: String,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Role {
    User,
    Assistant,
    Tool,
    System,
    Context,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Record {
    pub source: ItemRef,
    pub kind: String,
    pub time_ms: Option<i64>,
    pub role: Option<Role>,
    pub text: Option<String>,
    pub links: Vec<ItemRef>,
    pub payload: serde_json::Value,
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Availability {
    Present,
    Missing,
    Corrupt,
    Unsupported,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Resource {
    pub id: String,
    pub entry: Option<String>,
    pub availability: Availability,
}

/// Source readers produce this from the exact bytes retained by the store.
/// An unknown source format can be retained with a diagnostic and no projection.
pub struct Snapshot {
    pub format: Format,
    pub source_version: String,
    pub importer_version: String,
    pub source_session: String,
    pub title: String,
    pub archive: Vec<u8>,
    pub streams: Vec<Stream>,
    pub records: Vec<Record>,
    pub resources: Vec<Resource>,
    pub warnings: Vec<String>,
    pub unsupported: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Batch {
    pub version: u32,
    pub id: String,
    pub format: Format,
    pub source_version: String,
    pub importer_version: String,
    pub source_session: String,
    pub title: String,
    pub digest: String,
    pub archive_bytes: usize,
    pub streams: Vec<Stream>,
    pub record_count: usize,
    pub resources: Vec<Resource>,
    pub warnings: Vec<String>,
    pub unsupported: Option<String>,
    pub published: bool,
}

pub fn identifier(value: &str) -> bool {
    !value.is_empty() && value.len() <= 256 && !value.chars().any(char::is_control)
}

pub fn rfc3339_millis(value: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(value)
        .ok()
        .map(|date| date.timestamp_millis())
}

/// Keep entry names in their original archive namespace. They are never
/// resolved against the host filesystem.
pub fn archive_entry(value: &str) -> bool {
    value.len() <= 2048
        && !value.contains('\\')
        && !value
            .split('/')
            .next()
            .is_some_and(|root| root.contains(':'))
        && !value.chars().any(char::is_control)
        && value
            .split('/')
            .all(|part| !matches!(part, "" | "." | "..") && !part.ends_with([' ', '.']))
}

impl Snapshot {
    pub fn validate(&self) -> Result<(), String> {
        if self.archive.is_empty() || self.archive.len() > MAX_ARCHIVE_BYTES {
            return Err("Choose a history archive between 1 byte and 64 MiB.".into());
        }
        if !identifier(&self.source_session)
            || !identifier(&self.source_version)
            || !identifier(&self.importer_version)
            || self.title.len() > 1024
            || self.streams.len() > 256
            || self.records.len() > MAX_RECORDS
            || self.resources.len() > 4096
            || self.warnings.len() > 32
            || self.warnings.iter().any(|warning| warning.len() > 1024)
            || self.unsupported.as_ref().is_some_and(|info| {
                info.is_empty() || info.len() > 1024 || !self.records.is_empty()
            })
        {
            return Err("History snapshot metadata is outside the import limits.".into());
        }
        let mut streams = HashSet::new();
        let valid_ref = |item: &ItemRef| identifier(&item.stream) && identifier(&item.item);
        for stream in &self.streams {
            if !identifier(&stream.id)
                || !identifier(&stream.kind)
                || !streams.insert(stream.id.as_str())
                || stream
                    .parent
                    .as_ref()
                    .is_some_and(|parent| !valid_ref(parent))
            {
                return Err("History snapshot has an invalid or repeated stream.".into());
            }
        }
        if self.unsupported.is_none() && !streams.contains(self.source_session.as_str()) {
            return Err("History snapshot is missing its primary stream.".into());
        }
        let mut records = HashSet::new();
        for record in &self.records {
            if !valid_ref(&record.source)
                || !streams.contains(record.source.stream.as_str())
                || !records.insert(&record.source)
                || !identifier(&record.kind)
                || record
                    .text
                    .as_ref()
                    .is_some_and(|text| text.len() > 64 * 1024)
                || record.links.len() > 64
                || record.links.iter().any(|link| !valid_ref(link))
            {
                return Err("History snapshot has an invalid or repeated item.".into());
            }
        }
        let mut resources = HashSet::new();
        for resource in &self.resources {
            if !identifier(&resource.id)
                || !resources.insert(&resource.id)
                || resource
                    .entry
                    .as_ref()
                    .is_some_and(|path| !archive_entry(path))
                || (resource.availability == Availability::Present && resource.entry.is_none())
            {
                return Err("History snapshot has an invalid or repeated resource.".into());
            }
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Item {
    pub position: u32,
    pub record: Record,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Page {
    pub items: Vec<Item>,
    pub next_after: Option<u32>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Search {
    #[serde(default)]
    pub text: String,
    pub before: Option<i64>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ArchiveSummary {
    pub id: String,
    pub title: String,
    pub format: Format,
    pub published: bool,
    pub record_count: usize,
    pub unsupported: Option<String>,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchPage {
    pub items: Vec<ArchiveSummary>,
    pub next_before: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Range {
    pub batch: String,
    pub stream: String,
    pub from: u32,
    pub through: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BranchPreview {
    pub range: Range,
    pub source_digest: String,
    pub included: u32,
    pub omitted_evidence: u32,
    pub omitted_for_size: u32,
    pub draft: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Branch {
    pub preview: BranchPreview,
    pub model: String,
    pub base_url: String,
}

pub struct ExportArchive {
    pub batch: Batch,
    pub source: Vec<u8>,
    pub events_jsonl: Vec<u8>,
}
