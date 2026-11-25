use super::{storage_error, SqliteStore};
use dolores_core::{
    harness_task::TaskInputs,
    web_panel::{self, Artifact, Source},
};
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use serde_json::Value;
use sha2::{Digest, Sha256};

pub(super) fn migrate(connection: &Connection) -> Result<(), String> {
    connection
        .execute_batch(
            "BEGIN IMMEDIATE;
         CREATE TABLE IF NOT EXISTS web_artifact_state (
           message INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
           block INTEGER NOT NULL, digest TEXT NOT NULL, data TEXT NOT NULL,
           PRIMARY KEY(message, block, digest)
         );
         PRAGMA user_version=63;
         COMMIT;",
        )
        .map_err(storage_error)
}

fn saved(connection: &Connection, session: &str, message: i64) -> Result<Vec<Artifact>, String> {
    let text: String = connection
        .query_row(
            "SELECT content FROM messages WHERE session_id=?1 AND id=?2 AND role='assistant'",
            params![session, message],
            |row| row.get(0),
        )
        .optional()
        .map_err(storage_error)?
        .ok_or("The owning assistant reply is unavailable.")?;
    Ok(web_panel::artifacts(&text))
}

fn checked(connection: &Connection, source: &Source) -> Result<Artifact, String> {
    saved(connection, &source.session, source.message)?
        .into_iter()
        .find(|artifact| artifact.block == source.block && artifact.digest == source.digest)
        .ok_or("This GenUI artifact changed. Reopen it from its owning chat.".into())
}

impl SqliteStore {
    pub(super) fn read_web_artifacts(
        &self,
        session: &str,
        message: i64,
    ) -> Result<Vec<Artifact>, String> {
        saved(&*self.lock()?, session, message)
    }

    pub(super) fn read_web_artifact_state(&self, source: &Source) -> Result<Option<Value>, String> {
        let connection = self.lock()?;
        checked(&connection, source)?;
        let state: Option<String> = connection
            .query_row(
                "SELECT data FROM web_artifact_state WHERE message=?1 AND block=?2 AND digest=?3",
                params![source.message, source.block, source.digest],
                |row| row.get(0),
            )
            .optional()
            .map_err(storage_error)?;
        state
            .map(|value| serde_json::from_str(&value).map_err(storage_error))
            .transpose()
    }

    pub(super) fn put_web_artifact_state(
        &self,
        source: &Source,
        state: &Value,
    ) -> Result<(), String> {
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        let spec = checked(&tx, source)?;
        let data = web_panel::state_json(&spec, state)?;
        tx.execute(
            "INSERT INTO web_artifact_state VALUES(?1,?2,?3,?4)
             ON CONFLICT(message,block,digest) DO UPDATE SET data=excluded.data",
            params![source.message, source.block, source.digest, data],
        )
        .map_err(storage_error)?;
        tx.commit().map_err(storage_error)
    }

    pub(super) fn queue_web_action(
        &self,
        source: &Source,
        interaction: &str,
        name: &str,
        payload: &Value,
    ) -> Result<TaskInputs, String> {
        uuid::Uuid::parse_str(interaction).map_err(|_| "Invalid panel interaction ID.")?;
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        let channel: bool = tx
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM channel_routes WHERE session=?1)",
                [&source.session],
                |row| row.get(0),
            )
            .map_err(storage_error)?;
        if channel {
            return Err("Interactive GenUI turns require a desktop chat.".into());
        }
        let spec = checked(&tx, source)?;
        let text = web_panel::action_text(source, &spec, name, payload)?;
        let id = format!(
            "genui-{:x}",
            Sha256::digest(
                serde_json::to_vec(&(
                    &source.session,
                    source.message,
                    source.block,
                    &source.digest,
                    interaction,
                ))
                .map_err(storage_error)?
            )
        );
        let inputs = super::task_inputs::enqueue_web_action(&tx, &source.session, id, text)?;
        tx.commit().map_err(storage_error)?;
        Ok(inputs)
    }
}
