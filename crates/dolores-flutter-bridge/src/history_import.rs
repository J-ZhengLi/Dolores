//! History import is read-only toward the source. Only the local archive store
//! accepts its data, so a source event cannot admit native work.
use super::Engine;
use dolores_core::{
    history_import::{Batch, Branch, BranchPreview, Format, Range, Search, MAX_ARCHIVE_BYTES},
    WorkspaceKind,
};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tokio_util::sync::CancellationToken;

mod codex;
mod codex_server;
mod dsh;
#[cfg(test)]
mod tests;

pub(super) struct CaptureJob {
    id: String,
    cancel: CancellationToken,
    outcome: Arc<Mutex<Option<Result<Batch, String>>>>,
}

impl CaptureJob {
    fn view(&self) -> Result<Value, String> {
        let outcome = self
            .outcome
            .lock()
            .map_err(|_| "The history capture state is unavailable.")?;
        Ok(match outcome.as_ref() {
            Some(Ok(batch)) => json!({"id":self.id,"state":"ready","batch":batch}),
            Some(Err(error)) => json!({
                "id":self.id,
                "state":if self.cancel.is_cancelled() {"paused"} else {"failed"},
                "error":error,
            }),
            None => {
                json!({"id":self.id,"state":if self.cancel.is_cancelled() {"pausing"} else {"running"}})
            }
        })
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub(super) enum Request {
    Stage {
        format: Format,
        path: String,
    },
    CodexThreads {
        port: u16,
        #[serde(default)]
        archived: bool,
        cursor: Option<String>,
    },
    StageCodexThread {
        port: u16,
        thread: String,
        #[serde(default)]
        restart: bool,
    },
    PollCapture {
        id: String,
    },
    PauseCapture {
        id: String,
    },
    Inspect {
        id: String,
    },
    Search {
        query: Search,
    },
    Publish {
        id: String,
    },
    Items {
        id: String,
        stream: String,
        after: Option<u32>,
    },
    Rollback {
        id: String,
    },
    Export {
        id: String,
        path: PathBuf,
    },
    PreviewBranch {
        range: Range,
    },
    CreateBranch {
        preview: BranchPreview,
        kind: WorkspaceKind,
        path: Option<PathBuf>,
        model: String,
    },
    BranchInfo {
        session: String,
    },
}

impl Engine {
    pub(super) fn history_import_call(&self, request: Request) -> Result<Value, String> {
        match request {
            Request::Stage { format, path } => {
                let bytes = source_bytes(Path::new(&path))?;
                let snapshot = match format {
                    Format::DshZip => dsh::parse(bytes)?,
                    Format::CodexJsonl => codex::offline(bytes)?,
                    Format::CodexAppServer => {
                        return Err(
                            "Choose an offline Codex rollout file or a DSH session ZIP.".into()
                        )
                    }
                };
                Ok(json!(self.store.stage_history_import(snapshot)?))
            }
            Request::CodexThreads {
                port,
                archived,
                cursor,
            } => codex_server::threads(port, archived, cursor),
            Request::StageCodexThread {
                port,
                thread,
                restart,
            } => self.start_history_capture(port, thread, restart),
            Request::PollCapture { id } => self.history_capture_view(&id, false),
            Request::PauseCapture { id } => self.history_capture_view(&id, true),
            Request::Inspect { id } => Ok(json!(self.store.history_import(&id)?)),
            Request::Search { query } => Ok(json!(self.store.search_history_imports(&query)?)),
            Request::Publish { id } => Ok(json!(self.store.publish_history_import(&id)?)),
            Request::Items { id, stream, after } => Ok(json!(self
                .store
                .history_import_items(&id, &stream, after)?)),
            Request::Rollback { id } => {
                self.store.rollback_history_import(&id)?;
                Ok(json!({"removed": true}))
            }
            Request::Export { id, path } => self.export_import_archive(&id, &path),
            Request::PreviewBranch { range } => {
                Ok(json!(self.store.preview_history_branch(&range)?))
            }
            Request::CreateBranch {
                preview,
                kind,
                path,
                model,
            } => self.create_import_continuation(preview, kind, path, model),
            Request::BranchInfo { session } => Ok(self
                .store
                .history_branch(&session)?
                .map(|branch| json!({"preview":branch.preview,"model":branch.model}))
                .unwrap_or(Value::Null)),
        }
    }

    fn start_history_capture(
        &self,
        port: u16,
        thread: String,
        restart: bool,
    ) -> Result<Value, String> {
        if port == 0 || !dolores_core::history_import::identifier(&thread) {
            return Err("Choose a thread from the selected local Codex source.".into());
        }
        let mut job = self
            .history_capture
            .lock()
            .map_err(|_| "The history capture state is unavailable.")?;
        if let Some(previous) = &*job {
            if previous
                .outcome
                .lock()
                .map_err(|_| "The history capture state is unavailable.")?
                .is_none()
            {
                return Err("A Codex history capture is already running. Pause it before choosing another thread.".into());
            }
        }
        let current = CaptureJob {
            id: uuid::Uuid::new_v4().to_string(),
            cancel: CancellationToken::new(),
            outcome: Arc::new(Mutex::new(None)),
        };
        let store = self.store.clone();
        let cancel = current.cancel.clone();
        let outcome = current.outcome.clone();
        self.runtime.spawn_blocking(move || {
            let result =
                codex_server::stage(store.as_ref(), port, &thread, restart, cancel.clone());
            let result = if result.is_err() && cancel.is_cancelled() {
                Err("Capture paused. Resume to continue from the last saved page.".into())
            } else {
                result
            };
            *outcome.lock().unwrap_or_else(|error| error.into_inner()) = Some(result);
        });
        let view = current.view()?;
        *job = Some(current);
        Ok(view)
    }

    fn history_capture_view(&self, id: &str, pause: bool) -> Result<Value, String> {
        let job = self
            .history_capture
            .lock()
            .map_err(|_| "The history capture state is unavailable.")?;
        let current = job
            .as_ref()
            .filter(|job| job.id == id)
            .ok_or("This capture is unavailable. Choose the source thread to resume it.")?;
        if pause {
            current.cancel.cancel();
        }
        current.view()
    }

    pub(super) fn pause_history_capture(&self) {
        if let Some(job) = self
            .history_capture
            .lock()
            .unwrap_or_else(|error| error.into_inner())
            .as_ref()
        {
            job.cancel.cancel();
        }
    }

    fn export_import_archive(&self, id: &str, path: &Path) -> Result<Value, String> {
        crate::export::save_atomic(path, "zip", |output| {
            let archive = self.store.export_history_import(id)?;
            let source = match archive.batch.format {
                Format::DshZip => "source/dsh-session.zip",
                Format::CodexJsonl => "source/codex-rollout.jsonl",
                Format::CodexAppServer => "source/codex-app-server.jsonl",
            };
            let manifest = serde_json::to_vec_pretty(&json!({
                "format":"dolores-history", "version":1, "batch":archive.batch,
                "source":source, "events": "events.jsonl",
            }))
            .map_err(|_| "Could not encode the history manifest.")?;
            let mut writer = zip::ZipWriter::new(output);
            let options = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            for (name, bytes) in [
                ("manifest.json", manifest.as_slice()),
                (source, archive.source.as_slice()),
                ("events.jsonl", archive.events_jsonl.as_slice()),
            ] {
                writer
                    .start_file(name, options)
                    .map_err(|_| "Could not write a history ZIP entry.")?;
                writer
                    .write_all(bytes)
                    .map_err(|_| "Could not write the history ZIP.")?;
            }
            writer
                .finish()
                .map_err(|_| "Could not finish the history ZIP.")?;
            Ok(json!({"path":path,"archiveBytes":archive.source.len()}))
        })
    }

    fn create_import_continuation(
        &self,
        preview: BranchPreview,
        kind: WorkspaceKind,
        path: Option<PathBuf>,
        model: String,
    ) -> Result<Value, String> {
        let preferences = self.store.preferences()?;
        if model.is_empty() || model != preferences.model {
            return Err(
                "Select the model in the Dolores composer, then review the continuation.".into(),
            );
        }
        let id = uuid::Uuid::new_v4().to_string();
        let (workspace, created) = self.prepare_working_folder(&id, kind, path)?;
        let link = Branch {
            preview,
            model,
            base_url: preferences.base_url,
        };
        let session = self
            .store
            .create_history_branch(&id, &workspace, &link)
            .inspect_err(|_| {
                if let Some(folder) = created {
                    let _ = std::fs::remove_dir(folder);
                }
            })?;
        Ok(json!({"session":session,"workspace":workspace,"import":link.preview.range}))
    }

    pub(super) fn verify_import_model(&self, session: &str) -> Result<(), String> {
        let Some(link) = self.store.history_branch(session)? else {
            return Ok(());
        };
        if !self
            .store
            .messages_page(session, None, false, 1)?
            .items
            .is_empty()
        {
            return Ok(());
        }
        let current = self.store.preferences()?;
        if current.model != link.model || current.base_url != link.base_url {
            return Err(format!(
                "Select {} on the original Dolores connection before the first continuation message. Your draft remains.",
                link.model
            ));
        }
        Ok(())
    }
}

fn source_bytes(path: &Path) -> Result<Vec<u8>, String> {
    if !path.is_absolute() || path.as_os_str().len() > 4096 {
        return Err("Choose a history file with an absolute path.".into());
    }
    let metadata = path
        .symlink_metadata()
        .map_err(|_| "Could not inspect the selected history file.")?;
    if !metadata.is_file() || metadata.len() == 0 || metadata.len() > MAX_ARCHIVE_BYTES as u64 {
        return Err("Choose a regular history file between 1 byte and 64 MiB.".into());
    }
    let mut file = File::open(path).map_err(|_| "Could not open the selected history file.")?;
    let mut bytes = Vec::with_capacity(metadata.len() as usize);
    (&mut file)
        .take(MAX_ARCHIVE_BYTES as u64 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Could not read the selected history file.")?;
    let after = file
        .metadata()
        .map_err(|_| "Could not verify the selected history file.")?;
    if bytes.len() as u64 != metadata.len()
        || after.len() != metadata.len()
        || after.modified().ok() != metadata.modified().ok()
    {
        return Err(
            "The history file changed while reading. Choose a stable export and retry.".into(),
        );
    }
    Ok(bytes)
}
