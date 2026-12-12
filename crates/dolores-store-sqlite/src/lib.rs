use dolores_core::{
    ConnectionPreferences, Message, ModelContexts, PluginDescriptor, RememberedConnection,
    RequestSettings, Role, Session, SessionStore, TurnMetadata, HISTORY_LIMIT,
};
use rusqlite::{params, Connection, OptionalExtension};
mod automatic_memory;
#[cfg(test)]
mod change_tests;
mod changes;
mod command_sessions;
mod comparison;
mod composer_skills;
mod desktop_preferences;
mod experimental;
mod export_evidence;
mod feedback;
mod generation_profiles;
#[cfg(test)]
mod goal_tests;
mod goals;
mod history;
mod instructions;
mod mcp;
mod memory;
mod model_details;
mod planning;
mod plugin_events;
mod plugin_state;
mod scheduling;
mod side_conversations;
mod skill_packages;
mod skills;
mod summaries;
mod workspace;
mod worktrees;
use std::{
    path::Path,
    sync::{Mutex, MutexGuard},
    time::{SystemTime, UNIX_EPOCH},
};

pub const SCHEMA_VERSION: i64 = 64;
pub struct SqliteStore {
    connection: Mutex<Connection>,
}
mod adaptation;
mod attachments;
mod attention;
#[cfg(test)]
mod attention_tests;
mod channel;
mod companionship;
mod conversation;
#[cfg(test)]
mod conversation_tests;
mod drafts;
mod experience;
#[cfg(test)]
mod export_evidence_tests;
mod history_evidence;
mod history_import;
mod history_search;
#[cfg(test)]
mod history_search_tests;
mod knowledge;
mod lifecycle_hooks;
#[cfg(test)]
mod message_timestamp_tests;
mod mods;
mod plugin_bundles;
mod prompt_branches;
mod review_findings;
#[cfg(test)]
mod run_segment_tests;
mod run_segments;
mod runs;
mod settings;
mod task_history;
mod task_inputs;
mod threads;
mod web;
mod web_panel;
fn storage_error(_: impl std::fmt::Display) -> String {
    "Could not read or save local conversation data.".into()
}
fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

mod harness_repair;
mod repair_evaluation;

impl SqliteStore {
    pub fn open(path: &Path) -> Result<Self, String> {
        let connection = Connection::open(path).map_err(storage_error)?;
        connection
            .busy_timeout(std::time::Duration::from_secs(5))
            .map_err(storage_error)?;
        connection.execute_batch("PRAGMA foreign_keys = ON; PRAGMA journal_mode = WAL; PRAGMA synchronous = FULL;
            CREATE TABLE IF NOT EXISTS sessions (id TEXT PRIMARY KEY, title TEXT NOT NULL, updated_at INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS messages (id INTEGER PRIMARY KEY, session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE, role TEXT NOT NULL, content TEXT NOT NULL);
            CREATE INDEX IF NOT EXISTS messages_session ON messages(session_id, id);
            CREATE TABLE IF NOT EXISTS turn_metadata (message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE, data TEXT NOT NULL);
            CREATE INDEX IF NOT EXISTS sessions_order ON sessions(updated_at DESC, id ASC);
            CREATE TABLE IF NOT EXISTS preferences (id INTEGER PRIMARY KEY CHECK(id=1), base_url TEXT NOT NULL, model TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS remembered_connection (id INTEGER PRIMARY KEY CHECK(id=1), data TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS model_choices (id INTEGER PRIMARY KEY CHECK(id=1), base_url TEXT NOT NULL, models TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS model_contexts (id INTEGER PRIMARY KEY CHECK(id=1), base_url TEXT NOT NULL, data TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS workspace_instructions (root TEXT PRIMARY KEY, data TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS project_skills (root TEXT NOT NULL, name TEXT NOT NULL, data TEXT NOT NULL, PRIMARY KEY(root,name));
            CREATE TABLE IF NOT EXISTS mcp_connections (root TEXT PRIMARY KEY, data TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS memory_preferences (id TEXT PRIMARY KEY, root TEXT NOT NULL, data TEXT NOT NULL);
            CREATE INDEX IF NOT EXISTS memory_scope ON memory_preferences(root,id);
            CREATE TABLE IF NOT EXISTS session_summaries (session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE, data TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS automatic_memory_policy (id INTEGER PRIMARY KEY CHECK(id=1), data TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS automatic_memory_attempts (session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE, message_id INTEGER NOT NULL, data TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS request_settings (id INTEGER PRIMARY KEY CHECK(id=1), data TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS session_workspaces (session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE, kind TEXT NOT NULL, root TEXT);
            CREATE TABLE IF NOT EXISTS projects (root TEXT PRIMARY KEY, name TEXT NOT NULL, updated_at INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS file_changes (id INTEGER PRIMARY KEY, root TEXT NOT NULL, session_id TEXT NOT NULL, target TEXT NOT NULL, created_at INTEGER NOT NULL, status TEXT NOT NULL CHECK(status IN ('pending','applied','notApplied','reverted')), reverts INTEGER REFERENCES file_changes(id), before_text TEXT NOT NULL, after_text TEXT NOT NULL);
            CREATE INDEX IF NOT EXISTS file_changes_folder ON file_changes(root, id DESC);
            CREATE TABLE IF NOT EXISTS experimental_preferences (id INTEGER PRIMARY KEY CHECK(id=1), data TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS workspace_editor_state (root TEXT PRIMARY KEY, data TEXT NOT NULL);
            PRAGMA synchronous = FULL;").map_err(storage_error)?;
        let version: i64 = connection
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .map_err(storage_error)?;
        if version < 8 {
            for column in ["before_exists", "after_exists"] {
                let exists: bool = connection.query_row("SELECT EXISTS(SELECT 1 FROM pragma_table_info('file_changes') WHERE name=?1)", [column], |row| row.get(0)).map_err(storage_error)?;
                if !exists {
                    connection.execute_batch(&format!("ALTER TABLE file_changes ADD COLUMN {column} INTEGER NOT NULL DEFAULT 1 CHECK({column} IN (0,1));")).map_err(storage_error)?;
                }
            }
            connection
                .pragma_update(None, "user_version", 8)
                .map_err(storage_error)?;
        }
        if version < 9 {
            connection
                .pragma_update(None, "user_version", 9)
                .map_err(storage_error)?;
        }
        if version < 10 {
            connection
                .pragma_update(None, "user_version", 10)
                .map_err(storage_error)?;
        }
        if version < 11 {
            connection
                .pragma_update(None, "user_version", 11)
                .map_err(storage_error)?;
        }
        if version < 15 {
            connection
                .pragma_update(None, "user_version", 15)
                .map_err(storage_error)?;
        }
        if version < 16 {
            connection.execute_batch("BEGIN IMMEDIATE;
                CREATE TABLE mcp_connections_v16 (root TEXT NOT NULL, id TEXT NOT NULL, data TEXT NOT NULL, PRIMARY KEY(root,id));
                INSERT INTO mcp_connections_v16(root,id,data) SELECT root,'legacy',data FROM mcp_connections;
                DROP TABLE mcp_connections;
                ALTER TABLE mcp_connections_v16 RENAME TO mcp_connections;
                PRAGMA user_version=16;
                COMMIT;").map_err(storage_error)?;
        }
        if version < 17 {
            connection.execute_batch("BEGIN IMMEDIATE;
                CREATE TABLE model_request_settings (base_url TEXT NOT NULL, model TEXT NOT NULL, data TEXT NOT NULL, PRIMARY KEY(base_url,model));
                PRAGMA user_version=17; COMMIT;").map_err(storage_error)?;
        }
        if version < 18 {
            connection.execute_batch("BEGIN IMMEDIATE;
                CREATE TABLE task_feedback (message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE, data TEXT NOT NULL);
                PRAGMA user_version=18; COMMIT;").map_err(storage_error)?;
        }
        if version < 19 {
            connection.execute_batch("BEGIN IMMEDIATE;
                CREATE TABLE context_comparisons (id INTEGER PRIMARY KEY AUTOINCREMENT, session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE, data TEXT NOT NULL);
                CREATE INDEX comparisons_session ON context_comparisons(session_id,id);
                PRAGMA user_version=19; COMMIT;").map_err(storage_error)?;
        }
        if version < 20 {
            connection.execute_batch("BEGIN IMMEDIATE;
                CREATE TABLE IF NOT EXISTS runs(id TEXT PRIMARY KEY, thread TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE, data TEXT NOT NULL);
                CREATE INDEX IF NOT EXISTS runs_thread ON runs(thread);
                CREATE TABLE IF NOT EXISTS run_events(run_id TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE, sequence INTEGER NOT NULL, data TEXT NOT NULL, PRIMARY KEY(run_id,sequence));
                PRAGMA user_version=20; COMMIT;").map_err(storage_error)?;
        }
        if version < 21 {
            connection.execute_batch("BEGIN IMMEDIATE; CREATE TABLE IF NOT EXISTS scoped_settings(scope TEXT NOT NULL,scope_key TEXT NOT NULL,revision INTEGER NOT NULL,data TEXT NOT NULL,PRIMARY KEY(scope,scope_key));
            CREATE TRIGGER IF NOT EXISTS delete_thread_settings AFTER DELETE ON sessions BEGIN DELETE FROM scoped_settings WHERE scope='thread' AND scope_key=OLD.id; END;
            PRAGMA user_version=21; COMMIT;").map_err(storage_error)?;
        }
        if version < 22 {
            connection.execute_batch("BEGIN IMMEDIATE; CREATE TABLE IF NOT EXISTS session_drafts(session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,text TEXT NOT NULL); PRAGMA user_version=22; COMMIT;").map_err(storage_error)?;
        }
        if version < 23 {
            connection.execute_batch("BEGIN IMMEDIATE; CREATE TABLE IF NOT EXISTS thread_context(session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,auto_compact INTEGER NOT NULL DEFAULT 0,origin TEXT); PRAGMA user_version=23; COMMIT;").map_err(storage_error)?;
        }
        if version < 24 {
            connection.execute_batch("BEGIN IMMEDIATE;
            CREATE TABLE IF NOT EXISTS attachment_assets(digest TEXT PRIMARY KEY,data BLOB NOT NULL);
            CREATE TABLE IF NOT EXISTS draft_attachments(session_id TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,data TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS message_parts(message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,data TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS model_images(base_url TEXT PRIMARY KEY,data TEXT NOT NULL);
            PRAGMA user_version=24;COMMIT;").map_err(storage_error)?;
        }
        if version < 25 {
            connection.execute_batch("BEGIN IMMEDIATE;
            CREATE TABLE IF NOT EXISTS message_timestamps(message_id INTEGER PRIMARY KEY REFERENCES messages(id) ON DELETE CASCADE,saved_at INTEGER NOT NULL);
            PRAGMA user_version=25;COMMIT;").map_err(storage_error)?;
        }
        if version < 26 {
            connection.execute_batch("BEGIN IMMEDIATE;
            CREATE TABLE IF NOT EXISTS web_configuration(id INTEGER PRIMARY KEY CHECK(id=1),data TEXT NOT NULL);
            PRAGMA user_version=26;COMMIT;").map_err(storage_error)?;
        }
        if version < 27 {
            connection.execute_batch("BEGIN IMMEDIATE;
            CREATE TABLE IF NOT EXISTS appearance(id INTEGER PRIMARY KEY CHECK(id=1),theme TEXT NOT NULL CHECK(theme IN ('system','light','dark')));
            PRAGMA user_version=27;COMMIT;").map_err(storage_error)?;
        }
        if version < 28 {
            connection.execute_batch("BEGIN IMMEDIATE; CREATE TABLE IF NOT EXISTS project_knowledge(root TEXT PRIMARY KEY,data TEXT NOT NULL); PRAGMA user_version=28; COMMIT;").map_err(storage_error)?;
        }
        if version < 29 {
            connection.execute_batch("BEGIN IMMEDIATE; CREATE TABLE IF NOT EXISTS experience_trials(id TEXT PRIMARY KEY,session TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,created_at INTEGER NOT NULL,data TEXT NOT NULL); CREATE INDEX IF NOT EXISTS experience_session ON experience_trials(session,created_at); PRAGMA user_version=29; COMMIT;").map_err(storage_error)?;
        }
        if version < 30 {
            connection.execute_batch("BEGIN IMMEDIATE; CREATE TABLE IF NOT EXISTS project_adaptation(root TEXT PRIMARY KEY,data TEXT NOT NULL); PRAGMA user_version=30; COMMIT;").map_err(storage_error)?;
        }
        if version < 31 {
            connection.execute_batch("BEGIN IMMEDIATE; CREATE TABLE IF NOT EXISTS project_mods(root TEXT PRIMARY KEY,data TEXT NOT NULL); PRAGMA user_version=31; COMMIT;").map_err(storage_error)?;
        }
        if version < 32 {
            connection.execute_batch("BEGIN IMMEDIATE; CREATE TABLE IF NOT EXISTS harness_repairs(id TEXT PRIMARY KEY,session TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,data TEXT NOT NULL); CREATE INDEX IF NOT EXISTS harness_repairs_session ON harness_repairs(session); PRAGMA user_version=32; COMMIT;").map_err(storage_error)?;
        }
        if version < 33 {
            connection.execute_batch("BEGIN IMMEDIATE; CREATE TABLE IF NOT EXISTS repair_evaluations(id TEXT PRIMARY KEY,session TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,repair TEXT NOT NULL REFERENCES harness_repairs(id) ON DELETE CASCADE,data TEXT NOT NULL); CREATE INDEX IF NOT EXISTS repair_evaluations_scope ON repair_evaluations(session,repair); PRAGMA user_version=33; COMMIT;").map_err(storage_error)?;
        }
        if version < 34 {
            connection.execute_batch("BEGIN IMMEDIATE;
                CREATE TABLE IF NOT EXISTS memory_source_index(id TEXT PRIMARY KEY REFERENCES memory_preferences(id) ON DELETE CASCADE, session TEXT NOT NULL, message_id INTEGER NOT NULL, quote TEXT NOT NULL);
                INSERT OR REPLACE INTO memory_source_index SELECT id,json_extract(data,'$.origin.session'),json_extract(data,'$.origin.messageId'),json_extract(data,'$.origin.quote') FROM memory_preferences WHERE json_type(data,'$.origin')='object';
                CREATE INDEX IF NOT EXISTS memory_source_lookup ON memory_source_index(session,message_id);
                CREATE TRIGGER IF NOT EXISTS memory_source_insert AFTER INSERT ON memory_preferences WHEN json_type(NEW.data,'$.origin')='object' BEGIN INSERT OR REPLACE INTO memory_source_index VALUES(NEW.id,json_extract(NEW.data,'$.origin.session'),json_extract(NEW.data,'$.origin.messageId'),json_extract(NEW.data,'$.origin.quote')); END;
                CREATE TRIGGER IF NOT EXISTS memory_source_update AFTER UPDATE ON memory_preferences BEGIN DELETE FROM memory_source_index WHERE id=NEW.id; INSERT INTO memory_source_index SELECT NEW.id,json_extract(NEW.data,'$.origin.session'),json_extract(NEW.data,'$.origin.messageId'),json_extract(NEW.data,'$.origin.quote') WHERE json_type(NEW.data,'$.origin')='object'; END;
                PRAGMA user_version=34; COMMIT;").map_err(storage_error)?;
        }
        if version < 35 {
            connection.execute_batch("BEGIN IMMEDIATE;
                CREATE TABLE IF NOT EXISTS memory_versions(id TEXT NOT NULL REFERENCES memory_preferences(id) ON DELETE CASCADE, revision INTEGER NOT NULL, data TEXT NOT NULL, PRIMARY KEY(id,revision));
                CREATE TABLE IF NOT EXISTS memory_forget_watermarks(root TEXT NOT NULL, session TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE, message_id INTEGER NOT NULL, PRIMARY KEY(root,session));
                CREATE TRIGGER IF NOT EXISTS memory_version_update AFTER UPDATE ON memory_preferences WHEN OLD.data!=NEW.data BEGIN INSERT OR REPLACE INTO memory_versions VALUES(OLD.id,json_extract(OLD.data,'$.revision'),OLD.data); DELETE FROM memory_versions WHERE id=OLD.id AND revision NOT IN (SELECT revision FROM memory_versions WHERE id=OLD.id ORDER BY revision DESC LIMIT 4); END;
                PRAGMA user_version=35; COMMIT;").map_err(storage_error)?;
        }
        if version < 36 {
            connection.execute_batch("BEGIN IMMEDIATE; CREATE TABLE IF NOT EXISTS scheduled_tasks(id TEXT PRIMARY KEY,source_key TEXT NOT NULL UNIQUE,data TEXT NOT NULL); CREATE TABLE IF NOT EXISTS scheduled_occurrences(id TEXT PRIMARY KEY,task TEXT NOT NULL,due INTEGER NOT NULL,data TEXT NOT NULL); CREATE INDEX IF NOT EXISTS scheduled_occurrence_task ON scheduled_occurrences(task,due DESC); PRAGMA user_version=36; COMMIT;").map_err(storage_error)?;
        }
        if version < 37 {
            connection.execute_batch("BEGIN IMMEDIATE; CREATE TABLE IF NOT EXISTS companion_state(id INTEGER PRIMARY KEY CHECK(id=1),data TEXT NOT NULL); PRAGMA user_version=37; COMMIT;").map_err(storage_error)?;
        }
        if version < 38 {
            connection.execute_batch("BEGIN IMMEDIATE; CREATE TABLE IF NOT EXISTS scheduler_background(id INTEGER PRIMARY KEY CHECK(id=1),revision INTEGER NOT NULL,enabled INTEGER NOT NULL CHECK(enabled IN(0,1))); PRAGMA user_version=38; COMMIT;").map_err(storage_error)?;
        }
        if version < 39 {
            connection.execute_batch("BEGIN IMMEDIATE;
                CREATE TABLE IF NOT EXISTS task_input_state(session TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,revision INTEGER NOT NULL,suspended INTEGER NOT NULL,recovery INTEGER NOT NULL);
                CREATE TABLE IF NOT EXISTS task_inputs(id TEXT PRIMARY KEY,session TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,position INTEGER NOT NULL,state TEXT NOT NULL,data TEXT NOT NULL);
                CREATE INDEX IF NOT EXISTS task_inputs_pending ON task_inputs(session,state,position);
                PRAGMA user_version=39; COMMIT;").map_err(storage_error)?;
        }
        if version < 40 {
            connection.execute_batch("BEGIN IMMEDIATE; CREATE TABLE IF NOT EXISTS composer_skills(session TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,data TEXT NOT NULL);PRAGMA user_version=40;COMMIT;").map_err(storage_error)?;
        }
        if version < 41 {
            connection.execute_batch("BEGIN IMMEDIATE; CREATE TABLE IF NOT EXISTS goals(session TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,data TEXT NOT NULL); CREATE TABLE IF NOT EXISTS goal_history(session TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,id TEXT NOT NULL,data TEXT NOT NULL,PRIMARY KEY(session,id));PRAGMA user_version=41;COMMIT;").map_err(storage_error)?;
        }
        if version < 42 {
            connection.execute_batch("BEGIN IMMEDIATE; CREATE TABLE IF NOT EXISTS planning(session TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,data TEXT NOT NULL); CREATE TABLE IF NOT EXISTS plan_versions(session TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,revision INTEGER NOT NULL,data TEXT NOT NULL,PRIMARY KEY(session,revision)); PRAGMA user_version=42; COMMIT;").map_err(storage_error)?;
        }
        if version < 43 {
            connection.execute_batch("BEGIN IMMEDIATE;
                CREATE TABLE IF NOT EXISTS command_sessions(run TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,id TEXT NOT NULL,revision INTEGER NOT NULL CHECK(revision>=0),data TEXT NOT NULL CHECK(length(data)<=8192),output BLOB NOT NULL CHECK(length(output)<=262144),PRIMARY KEY(run,id));
                CREATE INDEX IF NOT EXISTS command_sessions_owner ON command_sessions(run);
                PRAGMA user_version=43;COMMIT;").map_err(storage_error)?;
        }
        if version < 44 {
            // No cascading chat FK: deleting a conversation cannot discard checkout ownership
            // or the only durable pointer to an interrupted archive/restore.
            connection.execute_batch("BEGIN IMMEDIATE;
                CREATE TABLE IF NOT EXISTS managed_worktrees(id TEXT PRIMARY KEY,session TEXT NOT NULL UNIQUE,root TEXT NOT NULL UNIQUE COLLATE NOCASE,revision INTEGER NOT NULL CHECK(revision>=0),state TEXT NOT NULL CHECK(state IN ('creating','ready','archiving','archived','restoring','recovery')),data TEXT NOT NULL CHECK(length(data)<=32768));
                CREATE INDEX IF NOT EXISTS managed_worktrees_state ON managed_worktrees(state);
                PRAGMA user_version=44;COMMIT;").map_err(storage_error)?;
        }
        if version < 45 {
            connection.execute_batch("BEGIN IMMEDIATE;
                CREATE TABLE IF NOT EXISTS review_findings(id TEXT PRIMARY KEY,session TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,revision INTEGER NOT NULL CHECK(revision>=0),data TEXT NOT NULL CHECK(length(data)<=32768));
                CREATE INDEX IF NOT EXISTS review_findings_chat ON review_findings(session);
                CREATE TABLE IF NOT EXISTS review_submissions(id TEXT PRIMARY KEY,session TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,selection TEXT NOT NULL CHECK(length(selection)<=4096),mode TEXT NOT NULL);
                PRAGMA user_version=45;COMMIT;").map_err(storage_error)?;
        }
        if version < 46 {
            connection.execute_batch("BEGIN IMMEDIATE;
                CREATE TABLE IF NOT EXISTS prompt_branches(session TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,data TEXT NOT NULL CHECK(length(CAST(data AS BLOB))<=2097152));
                CREATE TABLE IF NOT EXISTS prompt_branch_attachments(session TEXT NOT NULL REFERENCES prompt_branches(session) ON DELETE CASCADE,digest TEXT NOT NULL,reference TEXT NOT NULL CHECK(length(CAST(reference AS BLOB))<=1024),PRIMARY KEY(session,digest));
                PRAGMA user_version=46;COMMIT;").map_err(storage_error)?;
        }
        if version < 47 {
            history_search::migrate(&connection)?;
        }
        if version < 48 {
            attention::migrate(&connection)?;
        }
        if version < 49 {
            connection.execute_batch("BEGIN IMMEDIATE; CREATE TABLE IF NOT EXISTS skill_packages(root TEXT NOT NULL,name TEXT NOT NULL,id TEXT NOT NULL,data TEXT NOT NULL CHECK(length(CAST(data AS BLOB))<=524288),PRIMARY KEY(root,name,id)); CREATE INDEX IF NOT EXISTS skill_package_identity ON skill_packages(id); PRAGMA user_version=49; COMMIT;").map_err(storage_error)?;
        }
        if version < 50 {
            connection.execute_batch("BEGIN IMMEDIATE; CREATE TABLE IF NOT EXISTS lifecycle_hooks(root TEXT PRIMARY KEY,data TEXT NOT NULL CHECK(length(CAST(data AS BLOB))<=32768)); PRAGMA user_version=50; COMMIT;").map_err(storage_error)?;
        }
        if version < 51 {
            connection
                .execute_batch(include_str!("notification_schema.sql"))
                .map_err(storage_error)?;
        }
        if version < 52 {
            connection.execute_batch("BEGIN IMMEDIATE;
                CREATE TABLE IF NOT EXISTS run_segments(run_id TEXT NOT NULL REFERENCES runs(id) ON DELETE CASCADE,ordinal INTEGER NOT NULL,through_sequence INTEGER NOT NULL,checkpoint TEXT NOT NULL CHECK(length(CAST(checkpoint AS BLOB))<=131072),PRIMARY KEY(run_id,ordinal));
                PRAGMA user_version=52; COMMIT;").map_err(storage_error)?;
        }
        if version < 53 {
            conversation::migrate(&connection)?;
        }
        if version < 54 {
            plugin_bundles::migrate(&connection)?;
        }
        if version < 55 {
            plugin_events::migrate(&connection)?;
        }
        if version < 56 {
            plugin_events::index_history(&connection)?;
        }
        if version < 57 {
            plugin_events::partition_journals(&connection)?;
        }
        if version < 58 {
            conversation::index_plugin_turn_inputs(&connection)?;
        }
        if version < 59 {
            plugin_events::index_inbox(&connection)?;
        }
        if version < 60 {
            plugin_state::migrate(&connection)?;
        }
        if version < 61 {
            history_import::migrate(&connection)?;
        }
        if version < 62 {
            channel::migrate(&connection)?;
        }
        if version < 63 {
            web_panel::migrate(&connection)?;
        }
        if version < 64 {
            plugin_state::retain_versions(&connection)?;
        }
        Ok(Self {
            connection: Mutex::new(connection),
        })
    }
    fn lock(&self) -> Result<MutexGuard<'_, Connection>, String> {
        self.connection.lock().map_err(storage_error)
    }
}

impl SessionStore for SqliteStore {
    fn web_artifacts(
        &self,
        session: &str,
        message: i64,
    ) -> Result<Vec<dolores_core::web_panel::Artifact>, String> {
        self.read_web_artifacts(session, message)
    }
    fn web_artifact_state(
        &self,
        source: &dolores_core::web_panel::Source,
    ) -> Result<Option<serde_json::Value>, String> {
        self.read_web_artifact_state(source)
    }
    fn save_web_artifact_state(
        &self,
        source: &dolores_core::web_panel::Source,
        state: &serde_json::Value,
    ) -> Result<(), String> {
        self.put_web_artifact_state(source, state)
    }
    fn enqueue_web_action(
        &self,
        source: &dolores_core::web_panel::Source,
        interaction: &str,
        name: &str,
        payload: &serde_json::Value,
    ) -> Result<dolores_core::harness_task::TaskInputs, String> {
        self.queue_web_action(source, interaction, name, payload)
    }
    fn stage_history_import(
        &self,
        snapshot: dolores_core::history_import::Snapshot,
    ) -> Result<dolores_core::history_import::Batch, String> {
        history_import::stage(self, snapshot)
    }
    fn history_import(
        &self,
        id: &str,
    ) -> Result<Option<dolores_core::history_import::Batch>, String> {
        history_import::get(self, id)
    }
    fn search_history_imports(
        &self,
        query: &dolores_core::history_import::Search,
    ) -> Result<dolores_core::history_import::SearchPage, String> {
        history_import::search(self, query)
    }
    fn publish_history_import(
        &self,
        id: &str,
    ) -> Result<dolores_core::history_import::Batch, String> {
        history_import::publish(self, id)
    }
    fn history_import_items(
        &self,
        id: &str,
        stream: &str,
        after: Option<u32>,
    ) -> Result<dolores_core::history_import::Page, String> {
        history_import::page(self, id, stream, after)
    }
    fn rollback_history_import(&self, id: &str) -> Result<(), String> {
        history_import::rollback(self, id)
    }
    fn export_history_import(
        &self,
        id: &str,
    ) -> Result<dolores_core::history_import::ExportArchive, String> {
        history_import::export(self, id)
    }
    fn history_import_checkpoint(&self, port: u16, thread: &str) -> Result<Vec<Vec<u8>>, String> {
        history_import::checkpoint(self, port, thread)
    }
    fn append_history_import_checkpoint(
        &self,
        port: u16,
        thread: &str,
        position: usize,
        frame: &[u8],
    ) -> Result<(), String> {
        history_import::checkpoint_append(self, port, thread, position, frame)
    }
    fn discard_history_import_checkpoint(&self, port: u16, thread: &str) -> Result<(), String> {
        history_import::checkpoint_discard(self, port, thread)
    }
    fn preview_history_branch(
        &self,
        range: &dolores_core::history_import::Range,
    ) -> Result<dolores_core::history_import::BranchPreview, String> {
        history_import::preview(self, range)
    }
    fn create_history_branch(
        &self,
        id: &str,
        workspace: &dolores_core::SessionWorkspace,
        branch: &dolores_core::history_import::Branch,
    ) -> Result<Session, String> {
        history_import::create_branch(self, id, workspace, branch)
    }
    fn history_branch(
        &self,
        id: &str,
    ) -> Result<Option<dolores_core::history_import::Branch>, String> {
        history_import::branch(self, id)
    }

    fn plugin_installation(
        &self,
        id: &str,
    ) -> Result<Option<dolores_core::plugin_bundles::Installation>, String> {
        self.read_plugin_installation(id)
    }

    fn plugin_installations(
        &self,
        root: &str,
    ) -> Result<Vec<dolores_core::plugin_bundles::Installation>, String> {
        self.read_plugin_installations(root)
    }
    fn save_plugin_installation(
        &self,
        value: &dolores_core::plugin_bundles::Installation,
        expected: Option<u32>,
    ) -> Result<(), String> {
        self.put_plugin_installation(value, expected)
    }
    fn remove_plugin_installation(&self, id: &str, expected: u32) -> Result<(), String> {
        self.forget_plugin_installation(id, expected)
    }
    fn pin_plugin_bundles(
        &self,
        owner: &str,
        roots: &[String],
    ) -> Result<Vec<dolores_core::plugin_bundles::Binding>, String> {
        self.claim_plugin_bundles(owner, roots)
    }
    fn release_plugin_bundles(&self, owner: &str) -> Result<(), String> {
        self.finish_plugin_bundles(owner)
    }
    fn recover_plugin_bundle_pins(&self) -> Result<(), String> {
        self.clear_plugin_bundle_pins()
    }
    fn unused_plugin_bundles(
        &self,
        digests: &[String],
        archive: bool,
    ) -> Result<Vec<String>, String> {
        self.unused_plugin_resources(digests, archive)
    }
    fn plugin_bundle_referenced(&self, digest: &str, archive: bool) -> Result<bool, String> {
        self.plugin_referenced(digest, archive)
    }
    fn recover_conversations(&self) -> Result<u64, String> {
        self.recover_conversation_owner()
    }
    fn channel_binding(
        &self,
        id: &str,
    ) -> Result<Option<dolores_core::conversation::ChannelBinding>, String> {
        self.read_channel_binding(id)
    }
    fn channel_input(
        &self,
        binding: &dolores_core::conversation::ChannelBinding,
        message: &str,
    ) -> Result<Option<dolores_core::harness_task::TaskInput>, String> {
        self.read_channel_input(binding, message)
    }
    fn queue_channel_input(
        &self,
        binding: &dolores_core::conversation::ChannelBinding,
        message: &str,
        text: &str,
    ) -> Result<dolores_core::harness_task::TaskInput, String> {
        self.enqueue_channel_input(binding, message, text)
    }
    fn save_channel_binding(
        &self,
        value: &dolores_core::conversation::ChannelBinding,
        expected: Option<u32>,
    ) -> Result<(), String> {
        self.put_channel_binding(value, expected)
    }
    fn conversation_receipt(
        &self,
        source: &str,
        input: &str,
    ) -> Result<Option<dolores_core::conversation::Receipt>, String> {
        self.read_conversation_receipt(source, input)
    }
    fn recent_plugin_conversation_inputs(
        &self,
        source: &str,
        revision: u32,
    ) -> Result<Vec<dolores_core::conversation::PluginHistoryTurn>, String> {
        self.read_recent_plugin_conversation_inputs(source, revision)
    }
    fn flush_plugin_events(
        &self,
        journal: &dolores_core::conversation::PluginJournal<'_>,
        base: u32,
        events: &[serde_json::Value],
    ) -> Result<u32, String> {
        plugin_events::flush(&mut *self.lock()?, journal, base, events)
    }
    fn read_plugin_journals(
        &self,
        reader: &dolores_core::conversation::PluginScope<'_>,
        before: Option<&dolores_core::conversation::PluginEventRef>,
        records_only: bool,
    ) -> Result<dolores_core::conversation::PluginEventPage, String> {
        plugin_events::read(&*self.lock()?, reader, before, records_only)
    }
    fn plugin_state(
        &self,
        owner: &dolores_core::plugin_state::Owner<'_>,
        unit: &dolores_core::plugin_state::Unit,
        operation: dolores_core::plugin_state::Operation,
    ) -> Result<serde_json::Value, dolores_core::plugin_state::Error> {
        let mut connection = self
            .lock()
            .map_err(|message| dolores_core::plugin_state::Error::new("unknown-state", message))?;
        plugin_state::apply(&mut connection, owner, unit, operation)
    }
    fn read_plugin_inbox(
        &self,
        journal: &dolores_core::conversation::PluginJournal<'_>,
    ) -> Result<dolores_core::conversation::PluginInbox, String> {
        plugin_events::read_inbox(&*self.lock()?, journal)
    }
    fn check_plugin_event(
        &self,
        journal: &dolores_core::conversation::PluginJournal<'_>,
        seq: u32,
        message: &str,
        text: &str,
    ) -> Result<(), String> {
        plugin_events::check_input(&*self.lock()?, journal, seq, message, text)
    }
    fn begin_conversation_run(
        &self,
        run: &dolores_core::RunSnapshot,
        lease: &dolores_core::conversation::Lease,
    ) -> Result<(), String> {
        self.insert_conversation_run(run, lease)
    }
    fn admit_conversation(&self, lease: &dolores_core::conversation::Lease) -> Result<(), String> {
        self.admit_conversation_input(lease)
    }
    fn check_conversation(&self, lease: &dolores_core::conversation::Lease) -> Result<(), String> {
        self.check_conversation_input(lease)
    }
    fn queue_plugin_steering(
        &self,
        lease: &dolores_core::conversation::Lease,
        message: &str,
        text: &str,
        event: &dolores_core::conversation::PluginEventRef,
    ) -> Result<dolores_core::harness_task::TaskInput, String> {
        self.enqueue_plugin_steering(lease, message, text, event)
    }
    fn stop_conversation(&self, run: &str, epoch: u64) -> Result<(), String> {
        self.stop_conversation_input(run, epoch)
    }
    fn claim_conversation_learning(
        &self,
        lease: &dolores_core::conversation::Lease,
    ) -> Result<bool, String> {
        self.claim_conversation_learning_once(lease)
    }
    fn finish_conversation(
        &self,
        lease: &dolores_core::conversation::Lease,
        outcome: &serde_json::Value,
    ) -> Result<(), String> {
        self.finish_conversation_input(lease, outcome)
    }
    fn commit_conversation_turn(
        &self,
        lease: &dolores_core::conversation::Lease,
        user: &str,
        assistant: &str,
        metadata: &TurnMetadata,
        expected: Option<i64>,
        consume_draft: bool,
    ) -> Result<(), String> {
        self.save_turn(
            &lease.execution.session,
            (user, assistant),
            Some(metadata),
            expected,
            consume_draft,
            Some(lease),
        )
    }
    fn lifecycle_hooks(
        &self,
        root: &str,
    ) -> Result<dolores_core::lifecycle_hooks::Configuration, String> {
        lifecycle_hooks::read(&*self.lock()?, root)
    }
    fn save_lifecycle_hooks(
        &self,
        root: &str,
        value: &dolores_core::lifecycle_hooks::Configuration,
    ) -> Result<dolores_core::lifecycle_hooks::Configuration, String> {
        lifecycle_hooks::save(&mut *self.lock()?, root, value)
    }
    fn attention(
        &self,
        request: &dolores_core::attention::Request,
    ) -> Result<serde_json::Value, String> {
        attention::call(self, request)
    }
    fn recover_attention(&self) -> Result<(), String> {
        attention::recover(self)
    }
    fn search_history(
        &self,
        query: &dolores_core::history_search::Query,
    ) -> Result<dolores_core::history_search::Page, String> {
        history_search::search(self, query)
    }
    fn history_organization(
        &self,
        session: &str,
    ) -> Result<dolores_core::history_search::Organization, String> {
        history_search::read(self, session)
    }
    fn organize_history(
        &self,
        session: &str,
        edit: &dolores_core::history_search::Organization,
    ) -> Result<dolores_core::history_search::Organization, String> {
        history_search::edit(self, session, edit)
    }
    fn rebuild_history_search(&self) -> Result<(), String> {
        history_search::rebuild(self)
    }
    fn prompt_branch_target(
        &self,
        parent: &str,
        child: &str,
        revision: u32,
    ) -> Result<dolores_core::worktrees::ManagedWorktree, String> {
        prompt_branches::inspect_target(self, parent, child, revision)
    }
    fn preview_prompt_branch(
        &self,
        s: &str,
        message: i64,
    ) -> Result<dolores_core::prompt_branches::Preview, String> {
        prompt_branches::preview(self, s, message)
    }
    fn prompt_branch(
        &self,
        s: &str,
    ) -> Result<Option<dolores_core::prompt_branches::Info>, String> {
        prompt_branches::read(self, s)
    }
    fn create_prompt_branch(
        &self,
        parent: &str,
        request: &dolores_core::prompt_branches::Create,
    ) -> Result<dolores_core::prompt_branches::Created, String> {
        prompt_branches::create(self, parent, request)
    }
    fn prompt_branch_archive(
        &self,
        s: &str,
        offset: usize,
    ) -> Result<dolores_core::prompt_branches::ArchivePage, String> {
        prompt_branches::archive(self, s, offset)
    }
    fn side_quote(
        &self,
        s: &str,
        message: i64,
        text: &str,
    ) -> Result<dolores_core::side_conversations::Quote, String> {
        side_conversations::preview(self, s, message, text)
    }
    fn side_conversation(
        &self,
        s: &str,
    ) -> Result<Option<dolores_core::side_conversations::Info>, String> {
        side_conversations::read(self, s)
    }
    fn create_side_conversation(
        &self,
        parent: &str,
        request: &dolores_core::side_conversations::Create,
    ) -> Result<dolores_core::side_conversations::Created, String> {
        side_conversations::create(self, parent, request)
    }
    fn return_side_conclusion(
        &self,
        child: &str,
        request: &dolores_core::side_conversations::Return,
    ) -> Result<dolores_core::side_conversations::Info, String> {
        side_conversations::bring_back(self, child, request)
    }
    fn review_finding(
        &self,
        session: &str,
        id: &str,
    ) -> Result<Option<dolores_core::review_findings::Finding>, String> {
        review_findings::read_one(self, session, id)
    }
    fn review_submission(
        &self,
        session: &str,
        id: &str,
    ) -> Result<Option<dolores_core::review_findings::Submission>, String> {
        review_findings::read_submission(self, session, id)
    }
    fn review_findings(
        &self,
        session: &str,
        cursor: Option<i64>,
    ) -> Result<dolores_core::review_findings::Page, String> {
        review_findings::page(self, session, cursor)
    }
    fn edit_review_finding(
        &self,
        session: &str,
        edit: &dolores_core::review_findings::Edit,
    ) -> Result<(), String> {
        review_findings::edit(self, session, edit)
    }
    fn submit_review_findings(
        &self,
        session: &str,
        submission: &dolores_core::review_findings::Submission,
    ) -> Result<dolores_core::harness_task::TaskInputs, String> {
        review_findings::submit(self, session, submission)
    }
    fn create_worktree(
        &self,
        record: &dolores_core::worktrees::ManagedWorktree,
    ) -> Result<Session, String> {
        worktrees::create(self, record)
    }
    fn worktree(
        &self,
        session: &str,
    ) -> Result<Option<dolores_core::worktrees::ManagedWorktree>, String> {
        worktrees::get(self, session)
    }
    fn worktrees(
        &self,
        cursor: Option<i64>,
    ) -> Result<dolores_core::worktrees::WorktreePage, String> {
        worktrees::list(self, cursor)
    }
    fn worktree_for_root(
        &self,
        root: &str,
    ) -> Result<Option<dolores_core::worktrees::ManagedWorktree>, String> {
        worktrees::for_root(self, root)
    }
    fn save_worktree(
        &self,
        record: &dolores_core::worktrees::ManagedWorktree,
    ) -> Result<(), String> {
        worktrees::save(self, record)
    }
    fn recover_worktrees(&self) -> Result<(), String> {
        worktrees::recover(self)
    }
    fn save_command_session(
        &self,
        r: &dolores_core::command_sessions::SessionRecord,
    ) -> Result<(), String> {
        command_sessions::save(self, r)
    }
    fn command_sessions(
        &self,
        s: &str,
        r: Option<&str>,
        c: Option<i64>,
    ) -> Result<dolores_core::command_sessions::ReceiptPage, String> {
        command_sessions::list(self, s, r, c)
    }
    fn command_session_output(
        &self,
        s: &str,
        r: &str,
        id: &str,
        offset: usize,
    ) -> Result<dolores_core::command_sessions::OutputPage, String> {
        command_sessions::output(self, s, r, id, offset)
    }
    fn recover_command_sessions(&self) -> Result<(), String> {
        command_sessions::recover(self)
    }
    fn planning(&self, s: &str) -> Result<dolores_core::planning::PlanningState, String> {
        planning::read(&*self.lock()?, s)
    }
    fn save_planning(
        &self,
        s: &str,
        r: u32,
        v: &dolores_core::planning::PlanningState,
    ) -> Result<dolores_core::planning::PlanningState, String> {
        self.planning_save(s, r, v)
    }

    fn goal(&self, s: &str) -> Result<Option<dolores_core::goal::Goal>, String> {
        goals::read(&*self.lock()?, s)
    }
    fn edit_goal(
        &self,
        s: &str,
        e: &dolores_core::goal::GoalEdit,
        b: dolores_core::TaskBudget,
    ) -> Result<dolores_core::goal::Goal, String> {
        self.goal_edit(s, e, b)
    }
    fn claim_goal(
        &self,
        s: &str,
        id: &str,
        r: u32,
        run: &str,
    ) -> Result<dolores_core::goal::Goal, String> {
        self.goal_claim(s, id, r, run)
    }
    fn charge_goal(
        &self,
        s: &str,
        id: &str,
        run: &str,
        c: dolores_core::goal::GoalCharge,
    ) -> Result<bool, String> {
        self.goal_charge(s, id, run, c)
    }
    fn progress_goal(
        &self,
        s: &str,
        id: &str,
        run: &str,
        p: &dolores_core::goal::GoalProgress,
    ) -> Result<dolores_core::goal::Goal, String> {
        self.goal_progress(s, id, run, p)
    }
    fn finish_goal(
        &self,
        s: &str,
        id: &str,
        run: &str,
        n: bool,
        p: bool,
    ) -> Result<dolores_core::goal::Goal, String> {
        self.goal_finish(s, id, run, n, p)
    }
    fn recover_goals(&self) -> Result<(), String> {
        self.goals_recover()
    }
    fn composer_skills(&self, s: &str) -> Result<Vec<dolores_core::SkillSelection>, String> {
        composer_skills::read(&*self.lock()?, s)
    }
    fn save_composer_skills(
        &self,
        s: &str,
        selections: &[dolores_core::SkillSelection],
    ) -> Result<(), String> {
        composer_skills::save(&mut *self.lock()?, s, selections)
    }
    fn task_inputs(&self, s: &str) -> Result<dolores_core::harness_task::TaskInputs, String> {
        task_inputs::read(&*self.lock()?, s)
    }
    fn edit_task_inputs(
        &self,
        s: &str,
        e: &dolores_core::harness_task::InputEdit,
    ) -> Result<dolores_core::harness_task::TaskInputs, String> {
        task_inputs::edit(&mut *self.lock()?, s, e)
    }
    fn claim_task_input(
        &self,
        s: &str,
        id: &str,
        revision: u32,
        run: &str,
    ) -> Result<dolores_core::harness_task::TaskInput, String> {
        task_inputs::claim(&mut *self.lock()?, s, id, revision, run)
    }
    fn finish_task_input(
        &self,
        s: &str,
        id: &str,
        state: dolores_core::harness_task::InputState,
    ) -> Result<(), String> {
        task_inputs::finish(&mut *self.lock()?, s, id, state)
    }
    fn suspend_task_inputs(&self, s: &str) -> Result<(), String> {
        task_inputs::suspend(&mut *self.lock()?, s)
    }
    fn recover_task_inputs(&self) -> Result<(), String> {
        task_inputs::recover(&mut *self.lock()?)
    }
    fn close_preferences(
        &self,
    ) -> Result<dolores_core::desktop_preferences::ClosePreferences, String> {
        self.read_close_preferences()
    }
    fn save_close_preferences(
        &self,
        value: &dolores_core::desktop_preferences::ClosePreferences,
    ) -> Result<dolores_core::desktop_preferences::ClosePreferences, String> {
        self.write_close_preferences(value)
    }
    fn background_policy(&self) -> Result<dolores_core::scheduling::BackgroundPolicy, String> {
        scheduling::background(&*self.lock()?)
    }
    fn set_background_policy(
        &self,
        enabled: bool,
        revision: u32,
    ) -> Result<dolores_core::scheduling::BackgroundPolicy, String> {
        scheduling::save_background(&mut *self.lock()?, enabled, revision)
    }
    #[allow(clippy::too_many_arguments)]
    fn finish_companion(
        &self,
        id: &str,
        body: Option<&str>,
        note: Option<&str>,
        usage: Option<dolores_core::TokenUsage>,
        now: i64,
        present: bool,
        busy: bool,
    ) -> Result<Option<String>, String> {
        self.companion_finish(id, body, note, usage, now, present, busy)
    }
    fn recover_companion(&self) -> Result<(), String> {
        self.companion_recover()
    }
    fn companion_state(&self) -> Result<dolores_core::companionship::CompanionState, String> {
        self.companion_read()
    }
    fn save_companion_state(
        &self,
        s: &dolores_core::companionship::CompanionState,
        r: u64,
    ) -> Result<dolores_core::companionship::CompanionState, String> {
        self.companion_save(s, r)
    }
    fn claim_companion(
        &self,
        n: i64,
        p: bool,
        b: bool,
        j: u32,
        c: dolores_core::companionship::CompanionCandidate,
    ) -> Result<Option<dolores_core::companionship::CompanionCandidate>, String> {
        self.companion_claim(n, p, b, j, c)
    }
    fn scheduled_tasks(&self) -> Result<Vec<dolores_core::scheduling::ScheduledTask>, String> {
        scheduling::list(&*self.lock()?)
    }
    fn save_scheduled_task(
        &self,
        t: &dolores_core::scheduling::ScheduledTask,
        expected: Option<u32>,
    ) -> Result<dolores_core::scheduling::ScheduledTask, String> {
        scheduling::save(&mut *self.lock()?, t, expected)
    }
    fn scheduled_occurrences(
        &self,
        id: &str,
    ) -> Result<Vec<dolores_core::scheduling::ScheduledOccurrence>, String> {
        scheduling::history(&*self.lock()?, id)
    }
    fn claim_scheduled_occurrence(
        &self,
        id: &str,
        revision: u32,
        now: i64,
        manual: bool,
    ) -> Result<Option<dolores_core::scheduling::ScheduledOccurrence>, String> {
        scheduling::claim(&mut *self.lock()?, id, revision, now, manual)
    }
    fn update_scheduled_occurrence(
        &self,
        o: &dolores_core::scheduling::ScheduledOccurrence,
        state: &str,
    ) -> Result<(), String> {
        scheduling::update(&mut *self.lock()?, o, state)
    }
    fn recover_scheduled_occurrences(&self) -> Result<(), String> {
        scheduling::recover(&mut *self.lock()?)
    }
    fn skip_scheduled_occurrence(&self, id: &str, revision: u32) -> Result<(), String> {
        scheduling::skip(&mut *self.lock()?, id, revision)
    }
    fn pending_scheduled_occurrences(
        &self,
        id: &str,
    ) -> Result<Vec<dolores_core::scheduling::ScheduledOccurrence>, String> {
        scheduling::pending(&*self.lock()?, id)
    }
    fn scheduled_occurrence_summaries(&self, id: &str) -> Result<Vec<serde_json::Value>, String> {
        scheduling::summaries(&*self.lock()?, id)
    }
    fn scheduled_for_run(
        &self,
        session: &str,
        id: u64,
    ) -> Result<Option<dolores_core::scheduling::ScheduledOccurrence>, String> {
        scheduling::for_run(&*self.lock()?, session, id)
    }
    fn repair_evaluations(
        &self,
        session: &str,
        repair: &str,
    ) -> Result<Vec<dolores_core::RepairEvaluation>, String> {
        self.evaluation_list(session, repair)
    }
    fn save_repair_evaluation(&self, value: &dolores_core::RepairEvaluation) -> Result<(), String> {
        self.evaluation_save(value)
    }
    fn repair_ids(&self, session: &str) -> Result<Vec<String>, String> {
        self.repair_list(session)
    }
    fn repair_workspace(
        &self,
        session: &str,
        id: &str,
    ) -> Result<dolores_core::RepairWorkspace, String> {
        self.read_repair(session, id)
    }
    fn save_repair_workspace(
        &self,
        state: &dolores_core::RepairWorkspace,
        revision: Option<u32>,
    ) -> Result<dolores_core::RepairWorkspace, String> {
        self.write_repair(state, revision)
    }
    fn mod_state(&self, root: &str) -> Result<dolores_core::ModState, String> {
        self.read_mods(root)
    }
    fn save_mod_state(
        &self,
        root: &str,
        revision: u32,
        s: &dolores_core::ModState,
    ) -> Result<dolores_core::ModState, String> {
        self.write_mods(root, revision, s)
    }
    fn recover_mod_activations(&self) -> Result<(), String> {
        self.recover_mods()
    }
    fn interrupt_adaptations(&self) -> Result<(), String> {
        self.interrupt_learning()
    }
    fn restore_adaptation(
        &self,
        root: &str,
        revision: u32,
        event: &str,
        confirmed: bool,
    ) -> Result<dolores_core::AdaptationState, String> {
        self.restore_learning(root, revision, event, confirmed)
    }
    fn adaptation(&self, root: &str) -> Result<dolores_core::AdaptationState, String> {
        self.read_adaptation(root)
    }
    fn save_adaptation(
        &self,
        root: &str,
        revision: u32,
        s: &dolores_core::AdaptationState,
    ) -> Result<dolores_core::AdaptationState, String> {
        self.write_adaptation(root, revision, s)
    }
    fn activate_adaptation(
        &self,
        root: &str,
        revision: u32,
        id: &str,
    ) -> Result<dolores_core::AdaptationState, String> {
        self.activate_learning(root, revision, id)
    }
    fn experience_trials(
        &self,
        session: &str,
    ) -> Result<Vec<dolores_core::ExperienceTrial>, String> {
        self.trials(session)
    }
    fn create_experience_trial(
        &self,
        run: &dolores_core::ExperienceTrial,
    ) -> Result<dolores_core::ExperienceTrial, String> {
        self.write_trial(run, true)
    }
    fn save_experience_trial(
        &self,
        run: &dolores_core::ExperienceTrial,
    ) -> Result<dolores_core::ExperienceTrial, String> {
        self.write_trial(run, false)
    }
    fn knowledge(&self, root: &str) -> Result<dolores_core::KnowledgeState, String> {
        self.read_knowledge(root)
    }
    fn save_knowledge(
        &self,
        root: &str,
        revision: u32,
        state: &dolores_core::KnowledgeState,
    ) -> Result<dolores_core::KnowledgeState, String> {
        self.write_knowledge(root, revision, state)
    }
    fn experimental_preferences(&self) -> Result<dolores_core::ExperimentalPreferences, String> {
        experimental::read(&*self.lock()?)
    }
    fn editor_state(&self, root: &str) -> Result<serde_json::Value, String> {
        let c = self.lock()?;
        let raw: Option<String> = c
            .query_row(
                "SELECT data FROM workspace_editor_state WHERE root=?1",
                [root],
                |r| r.get(0),
            )
            .optional()
            .map_err(storage_error)?;
        match raw {
            None => Ok(serde_json::Value::Null),
            Some(raw) if raw.len() <= 8 * 1024 * 1024 => {
                serde_json::from_str(&raw).map_err(storage_error)
            }
            _ => Err("Editor recovery exceeds its size limit.".into()),
        }
    }
    fn save_editor_state(&self, root: &str, value: &serde_json::Value) -> Result<(), String> {
        let raw = serde_json::to_string(value).map_err(storage_error)?;
        if root.len() > 4096 || raw.len() > 8 * 1024 * 1024 {
            return Err("Editor recovery exceeds its size limit.".into());
        }
        self.lock()?.execute("INSERT INTO workspace_editor_state(root,data) VALUES(?1,?2) ON CONFLICT(root) DO UPDATE SET data=excluded.data",params![root,raw]).map_err(storage_error)?;
        Ok(())
    }
    fn save_experimental_preferences(
        &self,
        value: &dolores_core::ExperimentalPreferences,
    ) -> Result<dolores_core::ExperimentalPreferences, String> {
        experimental::save(&mut *self.lock()?, value)
    }
    fn appearance(&self) -> Result<dolores_core::Appearance, String> {
        let theme: Option<String> = self
            .lock()?
            .query_row("SELECT theme FROM appearance WHERE id=1", [], |row| {
                row.get(0)
            })
            .optional()
            .map_err(storage_error)?;
        match theme.as_deref() {
            None | Some("system") => Ok(dolores_core::Appearance::System),
            Some("light") => Ok(dolores_core::Appearance::Light),
            Some("dark") => Ok(dolores_core::Appearance::Dark),
            _ => Err("Saved theme is invalid. Choose a theme in Settings.".into()),
        }
    }
    fn save_appearance(&self, theme: dolores_core::Appearance) -> Result<(), String> {
        let theme = match theme {
            dolores_core::Appearance::System => "system",
            dolores_core::Appearance::Light => "light",
            dolores_core::Appearance::Dark => "dark",
        };
        self.lock()?.execute("INSERT INTO appearance(id,theme) VALUES(1,?1) ON CONFLICT(id) DO UPDATE SET theme=excluded.theme", [theme]).map_err(storage_error)?;
        Ok(())
    }
    fn web_configuration(&self) -> Result<dolores_core::WebConfiguration, String> {
        self.read_web_configuration()
    }
    fn save_web_configuration(
        &self,
        revision: u32,
        configuration: &dolores_core::WebConfiguration,
    ) -> Result<dolores_core::WebConfiguration, String> {
        self.write_web_configuration(revision, configuration)
    }
    fn draft_attachments(&self, id: &str) -> Result<Vec<dolores_core::AttachmentRef>, String> {
        let c = self.lock()?;
        attachments::draft(&c, id)
    }
    fn add_attachment(&self, id: &str, data: &dolores_core::AttachmentData) -> Result<(), String> {
        self.save_attachment(id, data)
    }
    fn remove_attachment(&self, id: &str, digest: &str) -> Result<(), String> {
        self.drop_attachment(id, digest)
    }
    fn attachment_data(
        &self,
        id: &str,
        digest: &str,
    ) -> Result<dolores_core::AttachmentData, String> {
        self.read_attachment(id, digest)
    }
    fn cleanup_attachments(&self) -> Result<usize, String> {
        let c = self.lock()?;
        attachments::cleanup(&c)
    }
    fn image_models(&self, base: &str) -> Result<Vec<String>, String> {
        let c = self.lock()?;
        attachments::image_models(&c, base)
    }
    fn save_image_models(&self, base: &str, models: &[String]) -> Result<(), String> {
        let c = self.lock()?;
        attachments::save_image_models(&c, base, models)
    }

    fn fork_session(&self, source: &str, through: i64, id: &str) -> Result<Session, String> {
        self.fork_thread(source, through, id)
    }
    fn auto_compact(&self, id: &str) -> Result<bool, String> {
        self.read_auto_compact(id)
    }
    fn set_auto_compact(&self, id: &str, enabled: bool) -> Result<(), String> {
        self.write_auto_compact(id, enabled)
    }

    fn saved_draft(&self, id: &str) -> Result<String, String> {
        self.read_draft(id)
    }
    fn save_draft(&self, id: &str, text: &str) -> Result<(), String> {
        self.write_draft(id, text)
    }
    fn clear_draft_if(&self, id: &str, text: &str) -> Result<(), String> {
        self.lock()?
            .execute(
                "DELETE FROM session_drafts WHERE session_id=?1 AND text=?2",
                params![id, text],
            )
            .map_err(storage_error)?;
        Ok(())
    }
    fn scoped_settings(
        &self,
        scope: dolores_core::SettingsScope,
        key: &str,
    ) -> Result<dolores_core::ScopedSettings, String> {
        self.read_scoped_settings(scope, key)
    }
    fn save_scoped_settings(
        &self,
        scope: dolores_core::SettingsScope,
        key: &str,
        revision: u32,
        patch: &dolores_core::SettingsPatch,
    ) -> Result<dolores_core::ScopedSettings, String> {
        self.write_scoped_settings(scope, key, revision, patch)
    }

    fn begin_run(&self, run: &dolores_core::RunSnapshot) -> Result<(), String> {
        self.insert_run(run)
    }
    fn append_run_event(
        &self,
        id: &str,
        expected: u32,
        state: Option<dolores_core::RunState>,
        kind: &str,
        data: &serde_json::Value,
    ) -> Result<u32, String> {
        self.append_event(id, expected, state, kind, data)
    }
    fn runs(&self, thread: &str) -> Result<Vec<dolores_core::RunSnapshot>, String> {
        self.read_runs(thread)
    }
    fn run_events(&self, thread: &str, id: &str) -> Result<Vec<dolores_core::RunEvent>, String> {
        self.read_run_events(thread, id)
    }
    fn run_progress(
        &self,
        session: &str,
        id: &str,
        ordinal: u32,
    ) -> Result<serde_json::Value, String> {
        task_history::progress(self, session, id, ordinal)
    }
    fn read_task_history(
        &self,
        session: &str,
        id: &str,
        call: Option<&str>,
        after: u32,
        offset: usize,
    ) -> Result<serde_json::Value, String> {
        task_history::receipts(self, session, id, call, after, offset)
    }
    fn run_events_page(
        &self,
        thread: &str,
        id: &str,
        after: u32,
    ) -> Result<dolores_core::RunEventPage, String> {
        self.read_run_events_page(thread, id, after)
    }
    fn seal_run_segment(
        &self,
        id: &str,
        expected: u32,
        records: &[serde_json::Value],
        checkpoint: &serde_json::Value,
    ) -> Result<(u32, dolores_core::RunSegment), String> {
        self.write_run_segment(id, expected, records, checkpoint)
    }
    fn interrupt_runs(&self) -> Result<(), String> {
        self.mark_interrupted()
    }
    fn create_comparison(
        &self,
        run: &dolores_core::ContextComparison,
    ) -> Result<dolores_core::ContextComparison, String> {
        self.insert_comparison(run)
    }
    fn update_comparison(
        &self,
        run: &dolores_core::ContextComparison,
    ) -> Result<dolores_core::ContextComparison, String> {
        self.advance_comparison(run)
    }
    fn comparisons_page(
        &self,
        session: &str,
        cursor: Option<i64>,
    ) -> Result<dolores_core::HistoryPage<dolores_core::ComparisonSummary>, String> {
        self.read_comparisons(session, cursor)
    }
    fn comparison(
        &self,
        session: &str,
        id: i64,
    ) -> Result<dolores_core::ContextComparison, String> {
        self.read_comparison(session, id)
    }
    fn delete_comparison(&self, session: &str, id: i64, revision: u32) -> Result<(), String> {
        self.remove_comparison(session, id, revision)
    }
    fn save_task_feedback(
        &self,
        session: &str,
        draft: &dolores_core::FeedbackDraft,
    ) -> Result<dolores_core::TaskFeedback, String> {
        self.write_task_feedback(session, draft)
    }
    fn mcp_connection(&self, root: &str) -> Result<Option<dolores_core::McpConnection>, String> {
        self.read_mcp(root)
    }
    fn mcp_connections(&self, root: &str) -> Result<Vec<dolores_core::McpConnection>, String> {
        self.read_mcps(root)
    }
    fn mutate_mcp_connection_by_id(
        &self,
        root: &str,
        id: &str,
        revision: u32,
        forget: bool,
    ) -> Result<(), String> {
        self.change_mcp(root, id, revision, forget)
    }
    fn save_mcp_connection(
        &self,
        root: &str,
        connection: &dolores_core::McpConnection,
        expected: Option<u32>,
    ) -> Result<dolores_core::McpConnection, String> {
        self.write_mcp(root, connection, expected)
    }
    fn mutate_mcp_connection(&self, root: &str, revision: u32, forget: bool) -> Result<(), String> {
        self.change_mcp(root, "legacy", revision, forget)
    }
    fn promote_skill(
        &self,
        promotion: &dolores_core::SkillPromotion,
    ) -> Result<dolores_core::ProjectSkill, String> {
        self.promote_reviewed_skill(promotion)
    }
    fn global_skills(&self) -> Result<Vec<dolores_core::ProjectSkill>, String> {
        self.read_skills(skills::GLOBAL_ROOT)
    }
    fn installed_skill_packages(
        &self,
        root: &str,
    ) -> Result<Vec<dolores_core::skill_packages::Installed>, String> {
        self.package_list(root)
    }
    fn retain_skill_package(
        &self,
        root: &str,
        record: &dolores_core::skill_packages::Installed,
    ) -> Result<(), String> {
        self.package_retain(root, record)
    }
    fn forget_skill_package(&self, root: &str, id: &str) -> Result<(), String> {
        self.package_forget(root, id)
    }
    fn forget_skill_package_version(
        &self,
        root: &str,
        name: &str,
        revision: u32,
        version: u32,
        id: &str,
    ) -> Result<dolores_core::ProjectSkill, String> {
        self.package_forget_version(root, name, revision, version, id)
    }
    fn skill_package_referenced(&self, id: &str) -> Result<bool, String> {
        self.package_referenced(id)
    }
    fn activate_skill_package(
        &self,
        root: &str,
        document: &dolores_core::SkillDocument,
        package: &dolores_core::skill_packages::Snapshot,
        revision: Option<u32>,
        rollback: Option<u32>,
    ) -> Result<dolores_core::ProjectSkill, String> {
        self.package_activate(root, document, package, revision, rollback)
    }
    fn activate_global_skill(
        &self,
        document: &dolores_core::SkillDocument,
        revision: Option<u32>,
        rollback: Option<u32>,
    ) -> Result<dolores_core::ProjectSkill, String> {
        self.activate_skill(skills::GLOBAL_ROOT, document, revision, rollback)
    }
    fn disable_global_skill(&self, name: &str, revision: u32) -> Result<(), String> {
        self.mutate_skill(skills::GLOBAL_ROOT, name, revision, false)
    }
    fn forget_global_skill(&self, name: &str, revision: u32) -> Result<(), String> {
        self.mutate_skill(skills::GLOBAL_ROOT, name, revision, true)
    }
    fn project_skills(&self, root: &str) -> Result<Vec<dolores_core::ProjectSkill>, String> {
        if !std::path::Path::new(root).is_absolute() {
            return Err("Project skills need an absolute working folder.".into());
        }
        self.read_skills(root)
    }
    fn activate_project_skill(
        &self,
        root: &str,
        document: &dolores_core::SkillDocument,
        revision: Option<u32>,
        rollback: Option<u32>,
    ) -> Result<dolores_core::ProjectSkill, String> {
        if !std::path::Path::new(root).is_absolute() {
            return Err("Project skills need an absolute working folder.".into());
        }
        self.activate_skill(root, document, revision, rollback)
    }
    fn disable_project_skill(&self, root: &str, name: &str, revision: u32) -> Result<(), String> {
        if !std::path::Path::new(root).is_absolute() {
            return Err("Project skills need an absolute working folder.".into());
        }
        self.mutate_skill(root, name, revision, false)
    }
    fn forget_project_skill(&self, root: &str, name: &str, revision: u32) -> Result<(), String> {
        if !std::path::Path::new(root).is_absolute() {
            return Err("Project skills need an absolute working folder.".into());
        }
        self.mutate_skill(root, name, revision, true)
    }
    fn automatic_memory_policy(&self) -> Result<dolores_core::AutomaticMemoryPolicy, String> {
        self.auto_policy()
    }
    fn recover_automatic_memory(&self) -> Result<(), String> {
        self.lock()?.execute("UPDATE automatic_memory_attempts SET data=json_set(data,'$.status','interrupted','$.note','Memory was interrupted by restart. Reply and earlier memories remain; finish a new interaction to continue. No request is replayed.') WHERE json_extract(data,'$.status')='updating'", []).map_err(storage_error)?;
        Ok(())
    }
    fn memory_versions(&self, id: &str) -> Result<Vec<dolores_core::MemoryPreference>, String> {
        let conn = self.lock()?;
        let mut query = conn
            .prepare("SELECT data FROM memory_versions WHERE id=?1 ORDER BY revision DESC LIMIT 4")
            .map_err(storage_error)?;
        let rows = query
            .query_map([id], |r| r.get::<_, String>(0))
            .map_err(storage_error)?;
        rows.map(|r| memory::decode(r.map_err(storage_error)?))
            .collect()
    }
    fn memory_source_images(
        &self,
        session: &str,
        message_id: i64,
    ) -> Result<Vec<dolores_core::AttachmentRef>, String> {
        let conn = self.lock()?;
        let exists:bool=conn.query_row("SELECT EXISTS(SELECT 1 FROM messages m WHERE m.session_id=?1 AND m.id=?2 AND m.role='user' AND EXISTS(SELECT 1 FROM messages a WHERE a.session_id=m.session_id AND a.id=m.id+1 AND a.role='assistant'))",rusqlite::params![session,message_id],|r|r.get(0)).map_err(storage_error)?;
        if !exists {
            return Ok(Vec::new());
        }
        Ok(attachments::parts(&conn, message_id)?
            .into_iter()
            .filter(|p| p.is_image())
            .collect())
    }
    fn set_automatic_memory_policy(
        &self,
        enabled: bool,
        revision: u32,
    ) -> Result<dolores_core::AutomaticMemoryPolicy, String> {
        self.write_auto_policy(enabled, revision)
    }
    fn automatic_memory_attempt(
        &self,
        session: &str,
    ) -> Result<Option<dolores_core::AutomaticMemoryAttempt>, String> {
        self.auto_attempt(session)
    }
    fn claim_automatic_memory(
        &self,
        session: &str,
        source: &dolores_core::MemoryMessage,
        revision: u32,
    ) -> Result<bool, String> {
        self.claim_auto(session, source, revision)
    }
    fn finish_automatic_memory(
        &self,
        update: &dolores_core::AutomaticMemoryUpdate,
        cancel: &tokio_util::sync::CancellationToken,
    ) -> Result<dolores_core::AutomaticMemoryAttempt, String> {
        self.finish_auto(update, cancel)
    }
    fn session_summary(
        &self,
        session: &str,
    ) -> Result<Option<dolores_core::SessionSummary>, String> {
        self.read_summary(session)
    }
    fn review_summary_batch(&self, session: &str) -> Result<dolores_core::SummaryBatch, String> {
        self.summary_batch(session)
    }
    fn save_session_summary(
        &self,
        session: &str,
        batch: &dolores_core::SummaryBatch,
        text: &str,
        model: &str,
    ) -> Result<dolores_core::SessionSummary, String> {
        self.write_summary(session, batch, text, model)
    }
    fn correct_session_summary(
        &self,
        session: &str,
        revision: u32,
        text: &str,
    ) -> Result<dolores_core::SessionSummary, String> {
        self.correct_summary(session, revision, text)
    }
    fn delete_session_summary(&self, session: &str, revision: u32) -> Result<(), String> {
        self.remove_summary(session, revision)
    }
    fn summary_context_history(
        &self,
        session: &str,
    ) -> Result<dolores_core::SummaryHistory, String> {
        self.summary_history(session)
    }
    fn summary_context_history_bytes(
        &self,
        session: &str,
        bytes: usize,
    ) -> Result<dolores_core::SummaryHistory, String> {
        self.summary_history_bytes(session, bytes)
    }
    fn memory_source_messages(
        &self,
        session: &str,
    ) -> Result<dolores_core::HistoryPage<dolores_core::MemoryMessage>, String> {
        self.read_memory_sources(session)
    }
    fn memory_source_message(
        &self,
        session: &str,
        id: i64,
    ) -> Result<Option<dolores_core::MemoryMessage>, String> {
        self.read_memory_source(session, id)
    }
    fn memory_preferences(
        &self,
        root: Option<&str>,
    ) -> Result<Vec<dolores_core::MemoryPreference>, String> {
        self.read_memory(root)
    }
    fn session_memory_preferences(
        &self,
        session: Option<&str>,
    ) -> Result<Vec<dolores_core::MemoryPreference>, String> {
        self.read_session_memory(session)
    }
    fn owns_channel_binding(
        &self,
        binding: &dolores_core::conversation::ChannelBinding,
    ) -> Result<bool, String> {
        self.has_current_channel_route(binding)
    }
    fn channel_memory_isolated(&self, session: &str) -> Result<bool, String> {
        Ok(channel::memory_space(&*self.lock()?, session)?
            .is_some_and(|(key, _)| channel::is_isolated_memory(&key)))
    }
    fn save_channel_memory(
        &self,
        session: &str,
        draft: &dolores_core::MemoryDraft,
        sources: Option<&[dolores_core::MemoryMessage]>,
    ) -> Result<dolores_core::MemoryPreference, String> {
        self.write_memory_with_sources(None, Some(session), draft, sources)
    }
    fn delete_channel_memory(&self, session: &str, id: &str, revision: u32) -> Result<(), String> {
        self.remove_memory_in_scope(None, Some(session), id, revision)
    }
    fn is_channel_session(&self, session: &str) -> Result<bool, String> {
        Ok(channel::memory_space(&*self.lock()?, session)?.is_some())
    }
    fn channel_session_details(&self, session: &str) -> Result<Option<serde_json::Value>, String> {
        self.read_channel_session_details(session)
    }
    fn channel_companion_route(&self) -> Result<dolores_core::channel::CompanionRoute, String> {
        self.read_channel_companion_route()
    }
    fn set_channel_companion_route(
        &self,
        target: Option<dolores_core::channel::DeliveryTarget>,
        revision: u32,
    ) -> Result<dolores_core::channel::CompanionRoute, String> {
        self.save_channel_companion_route(target, revision)
    }
    fn private_channel_destinations(
        &self,
    ) -> Result<Vec<dolores_core::conversation::ChannelBinding>, String> {
        self.read_private_channel_destinations()
    }
    fn scheduled_channel_route(
        &self,
        task: &str,
    ) -> Result<dolores_core::channel::ScheduleRoute, String> {
        self.read_schedule_channel_route(task)
    }
    fn save_scheduled_channel_route(
        &self,
        task: &str,
        task_revision: u32,
        revision: u32,
        target: Option<dolores_core::channel::DeliveryTarget>,
    ) -> Result<dolores_core::channel::ScheduleRoute, String> {
        self.set_schedule_channel_route(task, task_revision, revision, target)
    }
    fn channel_accounts(&self) -> Result<Vec<dolores_core::channel::Account>, String> {
        SqliteStore::channel_accounts(self)
    }
    fn save_channel_account(
        &self,
        account: &dolores_core::channel::Account,
        expected: Option<u32>,
    ) -> Result<(), String> {
        SqliteStore::save_channel_account(self, account, expected)
    }
    fn clear_channel_memory_links(&self, account: &str, revision: u32) -> Result<(), String> {
        self.unlink_channel_memory(account, revision)
    }
    fn accept_channel_input(
        &self,
        account: &str,
        revision: u32,
        event: serde_json::Value,
    ) -> Result<dolores_core::channel::AcceptedInput, String> {
        SqliteStore::accept_channel_input(self, account, revision, event)
    }
    fn accept_channel_stop(
        &self,
        account: &str,
        revision: u32,
        event: serde_json::Value,
        run: &str,
    ) -> Result<Option<dolores_core::channel::PendingInput>, String> {
        self.save_channel_stop(account, revision, event, run)
    }
    fn pending_channel_inputs(
        &self,
        account: &str,
        revision: u32,
    ) -> Result<Vec<dolores_core::channel::PendingInput>, String> {
        SqliteStore::pending_channel_inputs(self, account, revision)
    }
    fn claim_channel_delivery(
        &self,
        account: &str,
        revision: u32,
        after: i64,
    ) -> Result<Option<dolores_core::channel::Attempt>, String> {
        SqliteStore::claim_channel_delivery(self, account, revision, after)
    }
    fn channel_delivery_current(
        &self,
        account: &str,
        revision: u32,
        id: &str,
        sequence: u32,
        at: i64,
    ) -> Result<bool, String> {
        self.check_channel_delivery(account, revision, id, sequence, at)
    }
    fn settle_channel_delivery(
        &self,
        attempt: &dolores_core::channel::Attempt,
        outcome: &dolores_core::channel::DeliveryOutcome,
        at: i64,
    ) -> Result<bool, String> {
        SqliteStore::settle_channel_delivery(self, attempt, outcome, at)
    }
    fn save_memory_preference(
        &self,
        root: Option<&str>,
        draft: &dolores_core::MemoryDraft,
    ) -> Result<dolores_core::MemoryPreference, String> {
        self.write_memory(root, draft)
    }
    fn save_suggested_memory_preference(
        &self,
        root: Option<&str>,
        draft: &dolores_core::MemoryDraft,
        sources: &[dolores_core::MemoryMessage],
    ) -> Result<dolores_core::MemoryPreference, String> {
        self.write_suggested_memory(root, draft, sources)
    }
    fn delete_memory_preference(
        &self,
        root: Option<&str>,
        id: &str,
        revision: u32,
    ) -> Result<(), String> {
        self.remove_memory(root, id, revision)
    }
    fn workspace_instructions(
        &self,
        root: &str,
    ) -> Result<Option<dolores_core::WorkspaceInstructions>, String> {
        self.read_instructions(root)
    }
    fn save_workspace_instructions(
        &self,
        root: &str,
        value: Option<&dolores_core::WorkspaceInstructions>,
    ) -> Result<(), String> {
        self.save_instructions(root, value)
    }
    fn begin_change(&self, draft: &dolores_core::ChangeDraft) -> Result<i64, String> {
        self.insert_change(draft)
    }
    fn finish_change(&self, id: i64, applied: bool) -> Result<(), String> {
        self.complete_change(id, applied)
    }
    fn changes_page(
        &self,
        root: &str,
        cursor: Option<i64>,
    ) -> Result<dolores_core::HistoryPage<dolores_core::FileChange>, String> {
        self.read_changes(root, cursor)
    }
    fn change_snapshot(&self, id: i64) -> Result<dolores_core::ChangeSnapshot, String> {
        self.read_change(id)
    }
    fn workspace(&self, id: &str) -> Result<dolores_core::SessionWorkspace, String> {
        self.read_workspace(id)
    }
    fn projects(&self) -> Result<Vec<dolores_core::Project>, String> {
        self.read_projects()
    }
    fn create_workspace_session(
        &self,
        id: &str,
        workspace: &dolores_core::SessionWorkspace,
    ) -> Result<Session, String> {
        self.save_workspace_session(id, workspace)
    }
    fn open_empty_workspace_session(
        &self,
        id: &str,
        workspace: &dolores_core::SessionWorkspace,
        excluded: &[String],
    ) -> Result<Session, String> {
        self.save_workspace_session_reusing(id, workspace, Some(excluded))
    }
    fn request_settings(&self) -> Result<RequestSettings, String> {
        let data: Option<String> = self
            .lock()?
            .query_row("SELECT data FROM request_settings WHERE id=1", [], |row| {
                row.get(0)
            })
            .optional()
            .map_err(storage_error)?;
        let settings = data
            .map(|data| serde_json::from_str::<RequestSettings>(&data))
            .transpose()
            .map_err(|_| {
                "Saved request settings could not be read. Reset them in Request settings."
                    .to_string()
            })?
            .unwrap_or_default();
        settings.validate()?;
        Ok(settings)
    }
    fn model_request_settings(
        &self,
        base_url: &str,
    ) -> Result<std::collections::BTreeMap<String, RequestSettings>, String> {
        self.read_generation_profiles(base_url)
    }
    fn save_model_request_settings(
        &self,
        preferences: &ConnectionPreferences,
        settings: Option<&RequestSettings>,
    ) -> Result<(), String> {
        self.write_generation_profile(preferences, settings)
    }
    fn save_request_settings(&self, settings: &RequestSettings) -> Result<(), String> {
        settings.validate()?;
        let data = serde_json::to_string(settings).map_err(storage_error)?;
        self.lock()?.execute("INSERT INTO request_settings(id,data) VALUES(1,?1) ON CONFLICT(id) DO UPDATE SET data=excluded.data", [data]).map_err(storage_error)?;
        Ok(())
    }
    fn sessions_page(
        &self,
        cursor: Option<dolores_core::SessionCursor>,
        newer: bool,
        limit: usize,
    ) -> Result<dolores_core::HistoryPage<Session>, String> {
        self.read_sessions_page(cursor, newer, limit)
    }
    fn messages_page(
        &self,
        id: &str,
        cursor: Option<i64>,
        newer: bool,
        limit: usize,
    ) -> Result<dolores_core::HistoryPage<dolores_core::StoredMessage>, String> {
        self.read_messages_page(id, cursor, newer, limit)
    }
    fn export_conversation(
        &self,
        id: &str,
        format: dolores_core::ExportFormat,
        output: &mut dyn std::io::Write,
    ) -> Result<u64, String> {
        self.write_export(id, format, output)
    }
    fn descriptor(&self) -> PluginDescriptor {
        PluginDescriptor {
            id: "dolores.store.sqlite",
            kind: "storage",
            api_version: 1,
        }
    }
    fn list(&self) -> Result<Vec<Session>, String> {
        let connection = self.lock()?;
        let mut statement = connection
            .prepare(
                "SELECT id,title,updated_at FROM sessions ORDER BY updated_at DESC,id LIMIT 100",
            )
            .map_err(storage_error)?;
        let rows = statement
            .query_map([], |row| {
                Ok(Session {
                    id: row.get(0)?,
                    title: row.get(1)?,
                    updated_at: row.get(2)?,
                })
            })
            .map_err(storage_error)?;
        rows.collect::<Result<Vec<_>, _>>().map_err(storage_error)
    }
    fn create(&self, id: &str) -> Result<Session, String> {
        let session = Session {
            id: id.into(),
            title: "New conversation".into(),
            updated_at: now(),
        };
        self.lock()?
            .execute(
                "INSERT INTO sessions(id,title,updated_at) VALUES(?1,?2,?3)",
                params![session.id, session.title, session.updated_at],
            )
            .map_err(storage_error)?;
        Ok(session)
    }
    fn messages(&self, id: &str) -> Result<Vec<Message>, String> {
        self.context_history(id).map(|(messages, _)| messages)
    }
    fn context_history(&self, id: &str) -> Result<(Vec<Message>, Option<u64>), String> {
        let connection = self.lock()?;
        let snapshot = connection.unchecked_transaction().map_err(storage_error)?;
        let exists: bool = snapshot
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sessions WHERE id=?1)",
                [id],
                |row| row.get(0),
            )
            .map_err(storage_error)?;
        if !exists {
            return Err("Conversation no longer exists.".into());
        }
        let count: u64 = snapshot
            .query_row(
                "SELECT COUNT(*) FROM messages WHERE session_id=?1",
                [id],
                |row| row.get(0),
            )
            .map_err(storage_error)?;
        if !count.is_multiple_of(2) {
            return Err("Stored conversation has an incomplete turn.".into());
        }
        let mut statement = snapshot.prepare("SELECT role,content,id FROM (SELECT id,role,content FROM messages WHERE session_id=?1 ORDER BY id DESC LIMIT ?2) ORDER BY id ASC").map_err(storage_error)?;
        let rows = statement
            .query_map(params![id, HISTORY_LIMIT as i64], |row| {
                let role: String = row.get(0)?;
                let role = match role.as_str() {
                    "user" => Role::User,
                    "assistant" => Role::Assistant,
                    _ => return Err(rusqlite::Error::InvalidQuery),
                };
                Ok(Message {
                    parts: attachments::parts(&snapshot, row.get(2)?).map_err(|e| {
                        rusqlite::Error::ToSqlConversionFailure(Box::new(std::io::Error::other(e)))
                    })?,
                    role,
                    content: row.get(1)?,
                })
            })
            .map_err(storage_error)?;
        Ok((
            rows.collect::<Result<Vec<_>, _>>().map_err(storage_error)?,
            Some(count / 2),
        ))
    }
    fn delete(&self, id: &str) -> Result<(), String> {
        self.lock()?
            .execute("DELETE FROM sessions WHERE id=?1", [id])
            .map_err(storage_error)?;
        Ok(())
    }
    fn commit_turn(&self, id: &str, user: &str, assistant: &str) -> Result<(), String> {
        self.save_turn(id, (user, assistant), None, None, true, None)
    }
    fn commit_turn_metadata(
        &self,
        id: &str,
        user: &str,
        assistant: &str,
        metadata: &TurnMetadata,
    ) -> Result<(), String> {
        self.save_turn(id, (user, assistant), Some(metadata), None, true, None)
    }
    fn commit_turn_preserving_draft(
        &self,
        id: &str,
        user: &str,
        assistant: &str,
        metadata: &TurnMetadata,
    ) -> Result<(), String> {
        self.save_turn(id, (user, assistant), Some(metadata), None, false, None)
    }
    fn commit_continuation(
        &self,
        id: &str,
        expected: i64,
        user: &str,
        assistant: &str,
        metadata: &TurnMetadata,
    ) -> Result<(), String> {
        self.save_turn(
            id,
            (user, assistant),
            Some(metadata),
            Some(expected),
            true,
            None,
        )
    }
    fn preferences(&self) -> Result<ConnectionPreferences, String> {
        self.read_preferences()
    }

    fn save_preferences(&self, preferences: &ConnectionPreferences) -> Result<(), String> {
        self.lock()?.execute("INSERT INTO preferences(id,base_url,model) VALUES(1,?1,?2) ON CONFLICT(id) DO UPDATE SET base_url=excluded.base_url,model=excluded.model", params![preferences.base_url,preferences.model]).map_err(storage_error)?;
        Ok(())
    }
    fn remembered_connection(&self) -> Result<Option<RememberedConnection>, String> {
        let data: Option<String> = self
            .lock()?
            .query_row(
                "SELECT data FROM remembered_connection WHERE id=1",
                [],
                |row| row.get(0),
            )
            .optional()
            .map_err(storage_error)?;
        data.map(|data| serde_json::from_str(&data).map_err(storage_error))
            .transpose()
    }
    fn save_connection(
        &self,
        preferences: &ConnectionPreferences,
        remembered: Option<&RememberedConnection>,
    ) -> Result<(), String> {
        self.save_connection_models(
            preferences,
            remembered,
            std::slice::from_ref(&preferences.model),
        )
    }
    fn model_choices(&self, base_url: &str) -> Result<Vec<String>, String> {
        let data: Option<String> = self
            .lock()?
            .query_row(
                "SELECT models FROM model_choices WHERE id=1 AND base_url=?1",
                [base_url],
                |row| row.get(0),
            )
            .optional()
            .map_err(storage_error)?;
        data.map(|data| serde_json::from_str(&data).map_err(storage_error))
            .transpose()
            .map(|models| models.unwrap_or_default())
    }
    fn save_connection_models(
        &self,
        preferences: &ConnectionPreferences,
        remembered: Option<&RememberedConnection>,
        models: &[String],
    ) -> Result<(), String> {
        self.save_model_configuration(preferences, remembered, models, None)
    }
    fn model_contexts(&self, base_url: &str) -> Result<ModelContexts, String> {
        let data: Option<String> = self
            .lock()?
            .query_row(
                "SELECT data FROM model_contexts WHERE id=1 AND base_url=?1",
                [base_url],
                |row| row.get(0),
            )
            .optional()
            .map_err(storage_error)?;
        data.map(|data| serde_json::from_str(&data).map_err(storage_error))
            .transpose()
            .map(|contexts| contexts.unwrap_or_default())
    }
    fn model_details(
        &self,
        preferences: &ConnectionPreferences,
    ) -> Result<dolores_core::ModelDetails, String> {
        let c = self.lock()?;
        model_details::read(&c, preferences)
    }
    fn save_model_details(
        &self,
        preferences: &ConnectionPreferences,
        expected: &dolores_core::ModelDetails,
        details: &dolores_core::ModelDetails,
    ) -> Result<(), String> {
        self.write_model_details(preferences, expected, details)
    }
    fn save_connection_model_contexts(
        &self,
        preferences: &ConnectionPreferences,
        remembered: Option<&RememberedConnection>,
        models: &[String],
        contexts: &ModelContexts,
    ) -> Result<(), String> {
        dolores_core::validate_model_contexts(contexts, models)?;
        self.save_model_configuration(preferences, remembered, models, Some(contexts))
    }
}

impl SqliteStore {
    fn save_model_configuration(
        &self,
        preferences: &ConnectionPreferences,
        remembered: Option<&RememberedConnection>,
        models: &[String],
        contexts: Option<&ModelContexts>,
    ) -> Result<(), String> {
        let mut connection = self.lock()?;
        let transaction = connection.transaction().map_err(storage_error)?;
        let contexts = match contexts {
            Some(contexts) => contexts.clone(),
            None => {
                let data: Option<String> = transaction
                    .query_row(
                        "SELECT data FROM model_contexts WHERE id=1 AND base_url=?1",
                        [&preferences.base_url],
                        |row| row.get(0),
                    )
                    .optional()
                    .map_err(storage_error)?;
                let mut contexts: ModelContexts = data
                    .map(|data| serde_json::from_str(&data).map_err(storage_error))
                    .transpose()?
                    .unwrap_or_default();
                contexts.retain(|id, _| models.contains(id));
                contexts
            }
        };
        let data = serde_json::to_string(&contexts).map_err(storage_error)?;
        let mut images = attachments::image_models(&transaction, &preferences.base_url)?;
        images.retain(|id| models.contains(id));
        attachments::save_image_models(&transaction, &preferences.base_url, &images)?;
        // Disabled models lose their overrides in the same configuration transaction.
        let mut statement = transaction
            .prepare("SELECT model FROM model_request_settings WHERE base_url=?1")
            .map_err(storage_error)?;
        let saved = statement
            .query_map([&preferences.base_url], |r| r.get::<_, String>(0))
            .map_err(storage_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(storage_error)?;
        drop(statement);
        for model in saved.into_iter().filter(|model| !models.contains(model)) {
            transaction
                .execute(
                    "DELETE FROM model_request_settings WHERE base_url=?1 AND model=?2",
                    params![preferences.base_url, model],
                )
                .map_err(storage_error)?;
        }
        transaction.execute("INSERT INTO model_contexts(id,base_url,data) VALUES(1,?1,?2) ON CONFLICT(id) DO UPDATE SET base_url=excluded.base_url,data=excluded.data", params![preferences.base_url, data]).map_err(storage_error)?;
        transaction.execute("INSERT INTO preferences(id,base_url,model) VALUES(1,?1,?2) ON CONFLICT(id) DO UPDATE SET base_url=excluded.base_url,model=excluded.model", params![preferences.base_url, preferences.model]).map_err(storage_error)?;
        let data = serde_json::to_string(models).map_err(storage_error)?;
        transaction.execute("INSERT INTO model_choices(id,base_url,models) VALUES(1,?1,?2) ON CONFLICT(id) DO UPDATE SET base_url=excluded.base_url,models=excluded.models", params![preferences.base_url, data]).map_err(storage_error)?;
        match remembered {
            Some(record) => {
                let data = serde_json::to_string(record).map_err(storage_error)?;
                transaction.execute("INSERT INTO remembered_connection(id,data) VALUES(1,?1) ON CONFLICT(id) DO UPDATE SET data=excluded.data", [data]).map_err(storage_error)?;
            }
            None => {
                transaction
                    .execute("DELETE FROM remembered_connection WHERE id=1", [])
                    .map_err(storage_error)?;
            }
        }
        transaction.commit().map_err(storage_error)
    }
}

impl SqliteStore {
    fn save_turn(
        &self,
        id: &str,
        turn: (&str, &str),
        metadata: Option<&TurnMetadata>,
        expected: Option<i64>,
        consume_draft: bool,
        lease: Option<&dolores_core::conversation::Lease>,
    ) -> Result<(), String> {
        let (user, assistant) = turn;
        let mut connection = self.lock()?;
        let transaction = connection.transaction().map_err(storage_error)?;
        let completion = lease
            .map(|lease| conversation::check_completion(&transaction, lease))
            .transpose()?;
        if let Some(expected) = expected {
            let latest: Option<i64> = transaction
                .query_row(
                    "SELECT MAX(id) FROM messages WHERE session_id=?1",
                    [id],
                    |r| r.get(0),
                )
                .map_err(storage_error)?;
            if latest != Some(expected) {
                return Err("The chat changed during continuation. Saved tool effects remain; review the latest chat before continuing.".into());
            }
        }
        transaction.execute("INSERT INTO messages(session_id,role,content) VALUES(?1,'user',?2),(?1,'assistant',?3)", params![id,user,assistant]).map_err(storage_error)?;
        let assistant_id = transaction.last_insert_rowid();
        if let Some(receipt) = completion {
            conversation::complete(
                &transaction,
                receipt,
                assistant_id,
                metadata.is_none_or(|item| item.paused.is_none()),
            )?;
        }
        if consume_draft {
            attachments::commit_draft(&transaction, id, assistant_id - 1)?;
        }
        if let Some(metadata) = metadata {
            let data = serde_json::to_string(metadata).map_err(storage_error)?;
            transaction
                .execute(
                    "INSERT INTO turn_metadata(message_id,data) VALUES(?1,?2)",
                    params![assistant_id, data],
                )
                .map_err(storage_error)?;
        }
        // Both timestamps are local save times, not guessed send/receive times.
        let saved_at = now();
        transaction
            .execute(
                "INSERT INTO message_timestamps(message_id,saved_at) VALUES(?1,?3),(?2,?3)",
                params![assistant_id - 1, assistant_id, saved_at],
            )
            .map_err(storage_error)?;
        let title: String = user
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(48)
            .collect();
        transaction.execute("UPDATE sessions SET title=CASE WHEN (SELECT COUNT(*) FROM messages WHERE session_id=?1)=2 THEN ?2 ELSE title END,updated_at=?3 WHERE id=?1", params![id,title,now()]).map_err(storage_error)?;
        transaction.commit().map_err(storage_error)
    }
    fn read_preferences(&self) -> Result<ConnectionPreferences, String> {
        self.lock()?
            .query_row(
                "SELECT base_url,model FROM preferences WHERE id=1",
                [],
                |row| {
                    Ok(ConnectionPreferences {
                        base_url: row.get(0)?,
                        model: row.get(1)?,
                    })
                },
            )
            .optional()
            .map_err(storage_error)
            .map(|p| p.unwrap_or_default())
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn desktop_handoff_does_not_share_or_consume_an_unrelated_draft() {
        use dolores_core::{AttachmentData, AttachmentRef, ContextSummary, TurnMetadata};
        use sha2::{Digest, Sha256};
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("handoff.db");
        let store = super::SqliteStore::open(&path).unwrap();
        store.create("chat").unwrap();
        store.save_draft("chat", "Unrelated draft").unwrap();
        let data = b"Unrelated attachment".to_vec();
        let asset = AttachmentData {
            reference: AttachmentRef {
                digest: format!("{:x}", Sha256::digest(&data)),
                name: "pending.txt".into(),
                mime: "text/plain".into(),
                bytes: data.len(),
            },
            data,
        };
        store.add_attachment("chat", &asset).unwrap();
        let metadata = TurnMetadata {
            model: "fixture".into(),
            usage: None,
            context: ContextSummary::from_messages(&[], Some(0)),
            request_settings: None,
            agent: None,
            paused: None,
        };
        store
            .commit_turn_preserving_draft("chat", "Original goal", "Observed result", &metadata)
            .unwrap();
        assert!(store
            .messages("chat")
            .unwrap()
            .iter()
            .all(|m| m.parts.is_empty()));
        drop(store);
        let store = super::SqliteStore::open(&path).unwrap();
        assert_eq!(store.saved_draft("chat").unwrap(), "Unrelated draft");
        assert_eq!(
            store.draft_attachments("chat").unwrap(),
            vec![asset.reference]
        );
        store.lock().unwrap().execute_batch("CREATE TRIGGER reject_message BEFORE INSERT ON messages BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
        assert!(store
            .commit_turn_preserving_draft("chat", "Original goal", "Another result", &metadata)
            .is_err());
        assert_eq!(store.messages("chat").unwrap().len(), 2);
        assert_eq!(store.draft_attachments("chat").unwrap().len(), 1);
    }
    use super::*;
    #[test]
    fn paused_continuation_is_atomic_persistent_and_refuses_reused_source() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("paused.db");
        let store = SqliteStore::open(&file).unwrap();
        store.create("work").unwrap();
        let metadata = TurnMetadata {
            model: "fixture".into(),
            usage: None,
            context: dolores_core::ContextSummary::from_messages(&[], None),
            request_settings: None,
            agent: None,
            paused: Some(dolores_core::PausedTask {
                segments: 1,
                reason: dolores_core::PauseReason::OutputLimit,
                task: "Keep 世界".into(),
                steering: vec!["Only update the first file.".into()],
                receipts: vec![],
            }),
        };
        store
            .commit_turn_metadata("work", "Keep 世界", "Saved partial 世界", &metadata)
            .unwrap();
        let source = store
            .messages_page("work", None, false, 2)
            .unwrap()
            .items
            .last()
            .unwrap()
            .id;
        drop(store);
        let store = SqliteStore::open(&file).unwrap();
        assert_eq!(
            store
                .messages_page("work", None, false, 2)
                .unwrap()
                .items
                .last()
                .unwrap()
                .metadata
                .as_ref()
                .unwrap()
                .paused,
            metadata.paused
        );
        store.lock().unwrap().execute_batch("CREATE TRIGGER reject_continue BEFORE INSERT ON messages BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
        assert!(store
            .commit_continuation("work", source, "Continue", "still partial", &metadata)
            .is_err());
        assert_eq!(store.messages("work").unwrap().len(), 2);
        store
            .lock()
            .unwrap()
            .execute_batch("DROP TRIGGER reject_continue;")
            .unwrap();
        store
            .commit_continuation("work", source, "Continue", "still partial", &metadata)
            .unwrap();
        assert!(store
            .commit_continuation("work", source, "Continue", "duplicate", &metadata)
            .is_err());
        assert_eq!(store.messages("work").unwrap().len(), 4);
    }
    #[test]
    fn request_settings_are_nonsecret_persistent_and_failed_writes_leave_previous_settings() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.db");
        let store = SqliteStore::open(&path).unwrap();
        assert_eq!(
            store.request_settings().unwrap(),
            RequestSettings::default()
        );
        store.create("preserved").unwrap();
        store
            .commit_turn("preserved", "question", "answer")
            .unwrap();
        let settings = RequestSettings {
            max_output_tokens: Some(4096),
            timeout_seconds: 300,
            reasoning: Default::default(),
        };
        store.save_request_settings(&settings).unwrap();
        assert!(store
            .save_request_settings(&RequestSettings {
                max_output_tokens: Some(0),
                timeout_seconds: 300,
                reasoning: Default::default()
            })
            .is_err());
        store.lock().unwrap().execute_batch("CREATE TRIGGER reject_settings BEFORE UPDATE ON request_settings BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
        assert!(store
            .save_request_settings(&RequestSettings::default())
            .is_err());
        assert_eq!(store.request_settings().unwrap(), settings);
        drop(store);
        let store = SqliteStore::open(&path).unwrap();
        assert_eq!(store.request_settings().unwrap(), settings);
        assert_eq!(store.messages("preserved").unwrap().len(), 2);
        // Old reply metadata decodes without pretending a historical setting.
        let old = r#"{"model":"old","usage":null,"context":{"includedTurns":0,"savedTurns":0,"omittedTurns":0,"textBytes":200,"maxTextBytes":131072,"maxTurns":40}}"#;
        let metadata: TurnMetadata = serde_json::from_str(old).unwrap();
        assert!(metadata.request_settings.is_none());
    }
    #[test]
    fn usage_and_context_survive_restart_export_and_atomic_failure() {
        use dolores_core::{ContextSummary, ExportFormat, TokenUsage};
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("usage.db");
        let store = SqliteStore::open(&path).unwrap();
        store.create("session").unwrap();
        store.commit_turn("session", "legacy", "no usage").unwrap();
        let metadata = TurnMetadata {
            paused: None,
            model: "fixture".into(),
            request_settings: None,
            agent: None,
            usage: Some(TokenUsage {
                input_tokens: Some(0),
                output_tokens: Some(4),
                total_tokens: None,
                ..TokenUsage::default()
            }),
            context: ContextSummary::from_messages(
                &dolores_core::prepare_context(store.messages("session").unwrap(), "next").unwrap(),
                Some(1),
            ),
        };
        store.lock().unwrap().execute_batch("CREATE TRIGGER reject_usage BEFORE INSERT ON turn_metadata BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
        assert!(store
            .commit_turn_metadata("session", "next", "reply", &metadata)
            .is_err());
        assert_eq!(store.messages("session").unwrap().len(), 2);
        store
            .lock()
            .unwrap()
            .execute_batch("DROP TRIGGER reject_usage;")
            .unwrap();
        store
            .commit_turn_metadata("session", "next", "reply", &metadata)
            .unwrap();
        drop(store);
        let store = SqliteStore::open(&path).unwrap();
        let page = store.messages_page("session", None, false, 80).unwrap();
        assert!(page.items[1].metadata.is_none());
        assert_eq!(page.items[3].metadata.as_ref(), Some(&metadata));
        let mut output = Vec::new();
        store
            .export_conversation("session", ExportFormat::Json, &mut output)
            .unwrap();
        let json: serde_json::Value = serde_json::from_slice(&output).unwrap();
        assert!(json["messages"][1].get("metadata").is_none());
        assert_eq!(json["messages"][3]["metadata"]["usage"]["inputTokens"], 0);
        assert!(json["messages"][3]["metadata"]["usage"]["totalTokens"].is_null());
        let mut markdown = Vec::new();
        store
            .export_conversation("session", ExportFormat::Markdown, &mut markdown)
            .unwrap();
        let markdown = String::from_utf8(markdown).unwrap();
        assert!(
            markdown.contains("Request usage and context:")
                && markdown.contains("\"inputTokens\":0")
        );
        store.delete("session").unwrap();
        let count: i64 = store
            .lock()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM turn_metadata", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 0);
    }
    #[test]
    fn version_three_history_migrates_without_rewriting_legacy_turns() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("legacy.db");
        let old = Connection::open(&path).unwrap();
        old.execute_batch("CREATE TABLE sessions(id TEXT PRIMARY KEY,title TEXT NOT NULL,updated_at INTEGER NOT NULL); CREATE TABLE messages(id INTEGER PRIMARY KEY,session_id TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,role TEXT NOT NULL,content TEXT NOT NULL); INSERT INTO sessions VALUES('legacy','Original title',1); INSERT INTO messages VALUES(1,'legacy','user','Original question'),(2,'legacy','assistant','Original answer'); PRAGMA user_version=3;").unwrap();
        drop(old);
        let store = SqliteStore::open(&path).unwrap();
        let page = store.messages_page("legacy", None, false, 80).unwrap();
        assert_eq!(page.items.len(), 2);
        assert_eq!(page.items[1].id, 2);
        assert_eq!(page.items[1].content, "Original answer");
        assert!(page.items[1].metadata.is_none());
        let version: i64 = store
            .lock()
            .unwrap()
            .query_row("PRAGMA user_version", [], |row| row.get(0))
            .unwrap();
        assert_eq!(version, SCHEMA_VERSION);
        assert_eq!(store.list().unwrap()[0].title, "Original title");
    }
    #[test]
    fn context_snapshot_counts_all_saved_turns_without_loading_all_history() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        store.create("long").unwrap();
        for i in 0..63 {
            store
                .commit_turn("long", &format!("u{i}"), "reply")
                .unwrap();
        }
        let (history, count) = store.context_history("long").unwrap();
        assert_eq!(history.len(), 80);
        assert_eq!(count, Some(63));
        assert_eq!(history[0].content, "u23");
    }
    #[test]
    fn appearance_survives_restart_and_failed_save_without_changing_chat() {
        use dolores_core::Appearance;
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("appearance.db");
        let store = SqliteStore::open(&path).unwrap();
        assert_eq!(store.appearance().unwrap(), Appearance::System);
        store.create("chat").unwrap();
        store
            .commit_turn("chat", "Original question", "Original reply")
            .unwrap();
        let history = store.messages("chat").unwrap();
        let preferences = store.preferences().unwrap();
        store.save_appearance(Appearance::Dark).unwrap();
        store.lock().unwrap().execute_batch("CREATE TRIGGER reject_theme BEFORE UPDATE ON appearance BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
        assert!(store.save_appearance(Appearance::Light).is_err());
        assert_eq!(store.appearance().unwrap(), Appearance::Dark);
        drop(store);
        let store = SqliteStore::open(&path).unwrap();
        assert_eq!(store.appearance().unwrap(), Appearance::Dark);
        assert_eq!(store.preferences().unwrap(), preferences);
        assert_eq!(store.messages("chat").unwrap().len(), history.len());
        assert_eq!(
            store.messages("chat").unwrap()[0].content,
            history[0].content
        );
        store
            .lock()
            .unwrap()
            .execute_batch("DROP TRIGGER reject_theme;")
            .unwrap();
        store.save_appearance(Appearance::System).unwrap();
        assert_eq!(store.appearance().unwrap(), Appearance::System);
    }
    #[test]
    fn connection_metadata_and_preferences_commit_together_and_migrate_legacy_database() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("legacy.db");
        let legacy = Connection::open(&path).unwrap();
        legacy.execute_batch("CREATE TABLE preferences(id INTEGER PRIMARY KEY CHECK(id=1),base_url TEXT NOT NULL,model TEXT NOT NULL); INSERT INTO preferences VALUES(1,'http://localhost:1234/v1','old'); PRAGMA user_version=1;").unwrap();
        drop(legacy);
        let store = SqliteStore::open(&path).unwrap();
        assert_eq!(store.preferences().unwrap().model, "old");
        assert!(store.remembered_connection().unwrap().is_none());
        let preferences = ConnectionPreferences {
            base_url: "https://example.com/v1".into(),
            model: "new".into(),
        };
        let saved = RememberedConnection {
            preferences: preferences.clone(),
            credential_id: None,
        };
        store.lock().unwrap().execute_batch("CREATE TRIGGER reject_remember BEFORE INSERT ON remembered_connection BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
        assert!(store.save_connection(&preferences, Some(&saved)).is_err());
        assert_eq!(store.preferences().unwrap().model, "old");
        store
            .lock()
            .unwrap()
            .execute_batch("DROP TRIGGER reject_remember;")
            .unwrap();
        store.save_connection(&preferences, Some(&saved)).unwrap();
        drop(store);
        let reopened = SqliteStore::open(&path).unwrap();
        assert_eq!(reopened.preferences().unwrap(), preferences);
        assert_eq!(
            reopened
                .remembered_connection()
                .unwrap()
                .unwrap()
                .preferences,
            preferences
        );
    }
    #[test]
    fn turn_is_atomic_and_survives_restart_and_delete_cascades() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("chat.db");
        {
            let store = SqliteStore::open(&path).unwrap();
            store.create("session").unwrap();
            store
                .commit_turn("session", "a question", "an answer")
                .unwrap();
            assert!(store.commit_turn("missing", "orphan", "reply").is_err());
            store
                .save_preferences(&ConnectionPreferences {
                    base_url: "http://localhost:1234/v1".into(),
                    model: "test".into(),
                })
                .unwrap();
        }
        let store = SqliteStore::open(&path).unwrap();
        assert_eq!(store.list().unwrap()[0].title, "a question");
        assert_eq!(store.messages("session").unwrap().len(), 2);
        assert_eq!(store.preferences().unwrap().model, "test");
        store.delete("session").unwrap();
        assert!(store.messages("session").is_err());
        let count: i64 = store
            .lock()
            .unwrap()
            .query_row("SELECT COUNT(*) FROM messages", [], |row| row.get(0))
            .unwrap();
        assert_eq!(count, 0);
    }
    #[test]
    fn history_keeps_newest_complete_turns() {
        let store = SqliteStore::open(Path::new(":memory:")).unwrap();
        store.create("s").unwrap();
        for i in 0..50 {
            store.commit_turn("s", &i.to_string(), "reply").unwrap();
        }
        let messages = store.messages("s").unwrap();
        assert_eq!(messages.len(), HISTORY_LIMIT);
        assert_eq!(messages[0].content, "10");
        assert_eq!(messages.last().unwrap().role, Role::Assistant);
    }
}
