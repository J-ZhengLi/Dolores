use crate::{storage_error, SqliteStore};
use dolores_core::conversation::{
    ChannelBinding, InputState, LearningState, Lease, PluginEventRef, PluginHistoryTurn,
    PluginJournal, Receipt, SourceIdentity, VERSION,
};
use dolores_core::RunSnapshot;
use rusqlite::{params, Connection, OptionalExtension, Transaction};
use sha2::{Digest, Sha256};

pub(crate) fn migrate(connection: &Connection) -> Result<(), String> {
    connection.execute_batch("BEGIN IMMEDIATE;
        CREATE TABLE IF NOT EXISTS conversation_owner(id INTEGER PRIMARY KEY CHECK(id=1),epoch INTEGER NOT NULL CHECK(typeof(epoch)='integer' AND epoch>0));
        CREATE TABLE IF NOT EXISTS channel_bindings(id TEXT PRIMARY KEY,session TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,revision INTEGER NOT NULL,data TEXT NOT NULL CHECK(length(CAST(data AS BLOB))<=8192));
        CREATE TABLE IF NOT EXISTS conversation_inputs(run TEXT PRIMARY KEY REFERENCES runs(id) ON DELETE CASCADE,session TEXT NOT NULL REFERENCES sessions(id) ON DELETE CASCADE,source_key TEXT NOT NULL,input_key TEXT NOT NULL,data TEXT NOT NULL CHECK(length(CAST(data AS BLOB))<=131072),UNIQUE(source_key,input_key));
        CREATE INDEX IF NOT EXISTS conversation_inputs_session ON conversation_inputs(session);
        PRAGMA user_version=53; COMMIT;").map_err(storage_error)
}

pub(crate) fn index_plugin_turn_inputs(connection: &Connection) -> Result<(), String> {
    connection
        .execute_batch(
            "BEGIN IMMEDIATE;
         CREATE TABLE IF NOT EXISTS plugin_turn_inputs(
             source_key TEXT NOT NULL, message TEXT NOT NULL,
             run TEXT NOT NULL REFERENCES conversation_inputs(run) ON DELETE CASCADE,
             PRIMARY KEY(source_key,message));
         CREATE INDEX IF NOT EXISTS plugin_turn_inputs_run ON plugin_turn_inputs(run);
         PRAGMA user_version=58; COMMIT;",
        )
        .map_err(storage_error)
}

fn check_unclaimed_plugin_input(
    connection: &Connection,
    lease: &Lease,
    installation: &str,
    message: &str,
) -> Result<(), String> {
    if plugin_input_claimed(
        connection,
        &lease.source_key,
        installation,
        &lease.execution.session,
        message,
    )? {
        return Err(
            "This DSH message ID already owns a native input. Inspect its saved run.".into(),
        );
    }
    Ok(())
}

pub(super) fn plugin_input_claimed(
    connection: &Connection,
    source: &str,
    installation: &str,
    session: &str,
    message: &str,
) -> Result<bool, String> {
    let id = plugin_input_id(installation, session, message)?;
    connection
        .prepare_cached(
            "SELECT EXISTS(SELECT 1 FROM conversation_inputs WHERE source_key=?1 AND input_key=?2)
             OR EXISTS(SELECT 1 FROM plugin_turn_inputs WHERE source_key=?1 AND message=?2)
             OR EXISTS(SELECT 1 FROM task_inputs WHERE id=?3)",
        )
        .map_err(storage_error)?
        .query_row(params![source, message, id], |row| row.get(0))
        .map_err(storage_error)
}

fn read(connection: &Connection, source: &str, input: &str) -> Result<Option<Receipt>, String> {
    let data: Option<String> = connection
        .query_row(
            "SELECT data FROM conversation_inputs WHERE source_key=?1 AND input_key=?2",
            params![source, input],
            |r| r.get(0),
        )
        .optional()
        .map_err(storage_error)?;
    data.map(|s| serde_json::from_str(&s).map_err(storage_error))
        .transpose()
}

fn receipt_by_run(connection: &Connection, run: &str) -> Result<Option<Receipt>, String> {
    let data: Option<String> = connection
        .query_row(
            "SELECT data FROM conversation_inputs WHERE run=?1",
            [run],
            |row| row.get(0),
        )
        .optional()
        .map_err(storage_error)?;
    data.map(|raw| serde_json::from_str(&raw).map_err(storage_error))
        .transpose()
}

pub(super) fn binding(connection: &Connection, id: &str) -> Result<Option<ChannelBinding>, String> {
    let data: Option<String> = connection
        .query_row("SELECT data FROM channel_bindings WHERE id=?1", [id], |r| {
            r.get(0)
        })
        .optional()
        .map_err(storage_error)?;
    data.map(|s| serde_json::from_str(&s).map_err(storage_error))
        .transpose()
}

pub(super) fn validate_origin(
    connection: &Connection,
    session: &str,
    origin: &dolores_core::conversation::InputOrigin,
) -> Result<(), String> {
    let current = binding(connection, &origin.binding)?.ok_or("Channel binding was removed.")?;
    if !current.enabled
        || current.revision != origin.revision
        || current.session != session
        || current.source(origin.message.clone()) != origin.source
    {
        return Err("Queued channel input belongs to a disabled or changed binding. Inspect and cancel it in Dolores.".into());
    }
    super::channel::check_source(connection, &origin.binding, &origin.message)
}

fn input_id(binding: &str, message: &str) -> String {
    // Length-delimited JSON prevents ambiguous concatenated remote identities.
    format!(
        "channel_{:x}",
        Sha256::digest(
            serde_json::to_vec(&(binding, message)).expect("string tuple serialization")
        )
    )
}

fn plugin_input_id(installation: &str, session: &str, message: &str) -> Result<String, String> {
    let identity = serde_json::to_vec(&(installation, session, message)).map_err(storage_error)?;
    Ok(format!("dsh_{:x}", Sha256::digest(identity)))
}

fn channel_input(
    connection: &Connection,
    current: &ChannelBinding,
    message: &str,
) -> Result<Option<dolores_core::harness_task::TaskInput>, String> {
    dolores_core::conversation::identifier(message)?;
    if binding(connection, &current.id)?.as_ref() != Some(current) || !current.enabled {
        return Err("Channel binding changed. Reconnect before submitting input.".into());
    }
    let data: Option<String> = connection
        .query_row(
            "SELECT data FROM task_inputs WHERE id=?1",
            [input_id(&current.id, message)],
            |r| r.get(0),
        )
        .optional()
        .map_err(storage_error)?;
    let input: Option<dolores_core::harness_task::TaskInput> = data
        .map(|s| serde_json::from_str(&s).map_err(storage_error))
        .transpose()?;
    if let Some(input) = &input {
        let origin = input
            .origin
            .as_ref()
            .ok_or("Channel input identity conflicts with another input.")?;
        validate_origin(connection, &current.session, origin)?;
        if origin.message != message {
            return Err("Channel input identity conflicts with another message.".into());
        }
    }
    Ok(input)
}

fn authority(connection: &Connection, lease: &Lease) -> Result<(), String> {
    lease.validate()?;
    let epoch: u64 = connection
        .query_row("SELECT epoch FROM conversation_owner WHERE id=1", [], |r| {
            r.get(0)
        })
        .map_err(storage_error)?;
    if epoch != lease.execution.epoch {
        return Err(
            "Conversation owner changed. Read its saved receipt; no work was replayed.".into(),
        );
    }
    if let SourceIdentity::Im {
        binding: id,
        remote_message,
        ..
    } = &lease.execution.source
    {
        let current = binding(connection, id)?.ok_or("Channel binding was removed.")?;
        if !current.enabled
            || Some(current.revision) != lease.binding_revision
            || current.session != lease.execution.session
            || current.source(remote_message.clone()) != lease.execution.source
            || current.memory_scope != lease.execution.memory_scope
        {
            return Err(
                "Channel binding changed or was disabled. Reconnect through the current binding."
                    .into(),
            );
        }
        super::channel::check_source(connection, id, remote_message)?;
    }
    if let SourceIdentity::Plugin {
        installation,
        revision,
    } = &lease.execution.source
    {
        let current = crate::plugin_bundles::record(connection, installation)?
            .ok_or("Plugin installation was removed.")?;
        if !current.enabled
            || current.revision != *revision
            || current.active().is_none()
            || current.ecosystem != dolores_core::plugin_bundles::Ecosystem::Dsh
        {
            return Err("Plugin installation changed or was disabled.".into());
        }
        if current.root != dolores_core::skill_packages::GLOBAL_ROOT {
            let root: Option<String> = connection
                .query_row(
                    "SELECT root FROM session_workspaces WHERE session_id=?1",
                    [&lease.execution.session],
                    |row| row.get::<_, Option<String>>(0),
                )
                .optional()
                .map_err(storage_error)?
                .flatten();
            if root.as_deref() != Some(current.root.as_str()) {
                return Err("Plugin installation is outside this native workspace.".into());
            }
        }
    }
    Ok(())
}

fn owned(connection: &Connection, lease: &Lease) -> Result<Receipt, String> {
    authority(connection, lease)?;
    let receipt = read(connection, &lease.source_key, &lease.input_key)?
        .ok_or("Accepted conversation input is unavailable.")?;
    if receipt.lease != *lease {
        return Err("Conversation input belongs to another execution.".into());
    }
    Ok(receipt)
}

pub(super) fn check_admitted(connection: &Connection, lease: &Lease) -> Result<(), String> {
    let receipt = owned(connection, lease)?;
    if !matches!(receipt.state, InputState::Admitted | InputState::Completed)
        || receipt.outcome.is_some()
    {
        return Err("This conversation is no longer admitted. No operation was dispatched.".into());
    }
    Ok(())
}

pub(super) fn check_plugin_steering_run(
    connection: &Connection,
    session: &str,
    run: &str,
    source: &SourceIdentity,
) -> Result<(), String> {
    let receipt =
        receipt_by_run(connection, run)?.ok_or("The plugin steering run is unavailable.")?;
    if &receipt.lease.execution.source != source
        || receipt.lease.execution.session != session
        || receipt.state != InputState::Admitted
    {
        return Err("The plugin steering run is no longer admitted.".into());
    }
    authority(connection, &receipt.lease)
}

fn plugin_journal<'a>(
    lease: &'a Lease,
    event: &'a PluginEventRef,
) -> Result<PluginJournal<'a>, String> {
    let execution = &lease.execution;
    let SourceIdentity::Plugin {
        installation,
        revision,
    } = &execution.source
    else {
        return Err("A plugin event requires plugin authority.".into());
    };
    Ok(PluginJournal {
        segment: &event.segment,
        session: &execution.session,
        installation,
        revision: *revision,
        epoch: execution.epoch,
    })
}

fn check_plugin_event(
    connection: &Connection,
    lease: &Lease,
    event: &PluginEventRef,
    message: &str,
    text: &str,
) -> Result<(), String> {
    crate::plugin_events::check_pending_input(
        connection,
        &plugin_journal(lease, event)?,
        event.sequence,
        message,
        text,
    )
}

fn write(tx: &Transaction<'_>, receipt: &Receipt) -> Result<(), String> {
    let changed = tx
        .execute(
            "UPDATE conversation_inputs SET data=?2 WHERE run=?1",
            params![
                receipt.lease.execution.run,
                serde_json::to_string(receipt).map_err(storage_error)?
            ],
        )
        .map_err(storage_error)?;
    if changed != 1 {
        return Err("Conversation receipt is unavailable.".into());
    }
    Ok(())
}

pub(super) fn revoke_plugin_inputs(
    tx: &Transaction<'_>,
    installation: &str,
    revision: u32,
) -> Result<(), String> {
    let prefix = format!("plugin:{installation}:");
    // The upper bound advances the final ASCII colon in the indexed namespace.
    let end = format!("plugin:{installation};");
    let predicate = "source_key >= ?1 AND source_key < ?2
        AND json_extract(data,'$.lease.execution.installationRevision') = ?3
        AND json_extract(data,'$.lease.execution.installation') = ?4
        AND json_extract(data,'$.outcome') IS NULL";
    let mut rows = tx
        .prepare(&format!(
            "SELECT session,run FROM conversation_inputs WHERE {predicate}"
        ))
        .map_err(storage_error)?;
    let owners = rows
        .query_map(params![prefix, end, revision, installation], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })
        .map_err(storage_error)?;
    for owner in owners {
        let (session, run) = owner.map_err(storage_error)?;
        crate::task_inputs::settle_plugin_steering(tx, &session, &run)?;
    }
    tx.execute(
        &format!("UPDATE conversation_inputs SET data = json_set(data,
             '$.state', CASE json_extract(data,'$.state')
                 WHEN 'accepted' THEN 'cancelled' WHEN 'admitted' THEN 'cancelled'
                 ELSE json_extract(data,'$.state') END,
             '$.learning', 'interrupted', '$.outcome', json(?5))
         WHERE {predicate}"),
        params![prefix, end, revision, installation, serde_json::json!({
            "cancelled": true,
            "error": "Plugin installation changed. Inspect the retained result in Dolores; no automatic replay."
        }).to_string()],
    ).map_err(storage_error)?;
    Ok(())
}

fn settle_steering(tx: &Transaction<'_>, lease: &Lease) -> Result<(), String> {
    let execution = &lease.execution;
    if matches!(execution.source, SourceIdentity::Plugin { .. }) {
        crate::task_inputs::settle_plugin_steering(tx, &execution.session, &execution.run)?;
    }
    Ok(())
}

pub(crate) fn check_completion(tx: &Transaction<'_>, lease: &Lease) -> Result<Receipt, String> {
    let receipt = owned(tx, lease)?;
    if receipt.state != InputState::Admitted || receipt.reply_message.is_some() {
        return Err("Conversation is not running or its reply was already saved. Read the existing receipt.".into());
    }
    Ok(receipt)
}

pub(crate) fn complete(
    tx: &Transaction<'_>,
    mut receipt: Receipt,
    message: i64,
    final_reply: bool,
) -> Result<(), String> {
    receipt.state = InputState::Completed;
    receipt.reply_message = Some(message);
    if final_reply {
        super::channel::save_reply_intent(tx, &receipt.lease, message)?;
        super::channel::save_schedule_intent(tx, &receipt.lease, message)?;
    }
    settle_steering(tx, &receipt.lease)?;
    write(tx, &receipt)
}

pub(super) fn queue_channel_in_transaction(
    tx: &Transaction<'_>,
    binding: &ChannelBinding,
    message: &str,
    text: &str,
) -> Result<dolores_core::harness_task::TaskInput, String> {
    let digest = format!("sha256:{:x}", Sha256::digest(text.as_bytes()));
    if let Some(input) = channel_input(tx, binding, message)? {
        if input
            .origin
            .as_ref()
            .is_none_or(|origin| origin.digest != digest)
        {
            return Err(
                "This message identity already has different input. Read the original receipt."
                    .into(),
            );
        }
        return Ok(input);
    }
    if read(tx, &format!("im:{}", binding.id), message)?.is_some() {
        return Err(
            "This message already owns a run. Read its receipt instead of queuing it again.".into(),
        );
    }
    let id = input_id(&binding.id, message);
    let state = crate::task_inputs::edit_in_transaction(
        tx,
        &binding.session,
        &dolores_core::harness_task::InputEdit::Enqueue {
            id: id.clone(),
            text: text.into(),
            mode: dolores_core::harness_task::InputMode::Queue,
        },
        false,
    )?;
    let mut input = state
        .entries
        .into_iter()
        .find(|input| input.id == id)
        .ok_or("Queued channel input unavailable.")?;
    input.origin = Some(dolores_core::conversation::InputOrigin {
        binding: binding.id.clone(),
        revision: binding.revision,
        message: message.into(),
        source: binding.source(message.into()),
        digest,
        plugin_event: None,
    });
    crate::task_inputs::save(tx, &binding.session, &input)?;
    Ok(input)
}

impl SqliteStore {
    pub(crate) fn enqueue_plugin_steering(
        &self,
        lease: &Lease,
        message: &str,
        text: &str,
        event: &PluginEventRef,
    ) -> Result<dolores_core::harness_task::TaskInput, String> {
        dolores_core::conversation::identifier(message)?;
        let SourceIdentity::Plugin {
            installation,
            revision,
        } = &lease.execution.source
        else {
            return Err("Steering needs a native plugin run.".into());
        };
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        let receipt = owned(&tx, lease)?;
        if !matches!(receipt.state, InputState::Accepted | InputState::Admitted) {
            return Err("The plugin steering run already ended.".into());
        }
        check_plugin_event(&tx, lease, event, message, text)?;
        let tools: usize = tx
            .query_row(
                "SELECT json_array_length(data,'$.tools') FROM runs WHERE id=?1",
                [&lease.execution.run],
                |row| row.get(0),
            )
            .map_err(storage_error)?;
        if tools == 0 {
            return Err("Active steering requires a native task run. Use a follow-up in this text-only conversation.".into());
        }
        let session = &lease.execution.session;
        let claimed: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM conversation_inputs WHERE source_key=?1 AND input_key=?2)
                 OR EXISTS(SELECT 1 FROM plugin_turn_inputs WHERE source_key=?1 AND message=?2)",
            params![lease.source_key, message],
            |row| row.get(0),
        ).map_err(storage_error)?;
        if claimed {
            return Err("This plugin message ID already owns a conversation turn.".into());
        }
        let id = plugin_input_id(installation, session, message)?;
        let origin = dolores_core::conversation::InputOrigin {
            binding: installation.clone(),
            revision: *revision,
            message: message.into(),
            source: lease.execution.source.clone(),
            digest: format!("sha256:{:x}", Sha256::digest(text.as_bytes())),
            plugin_event: Some(event.clone()),
        };
        let input = crate::task_inputs::enqueue_plugin_steering(
            &tx,
            session,
            &lease.execution.run,
            id,
            text,
            origin,
        )?;
        tx.commit().map_err(storage_error)?;
        Ok(input)
    }

    pub(crate) fn check_conversation_input(&self, lease: &Lease) -> Result<(), String> {
        check_admitted(&*self.lock()?, lease)
    }
    pub(crate) fn stop_conversation_input(&self, run: &str, epoch: u64) -> Result<(), String> {
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        if let Some(mut receipt) = receipt_by_run(&tx, run)? {
            let current: u64 = tx
                .query_row("SELECT epoch FROM conversation_owner WHERE id=1", [], |r| {
                    r.get(0)
                })
                .map_err(storage_error)?;
            if receipt.lease.execution.epoch != epoch || current != epoch {
                return Err("Conversation owner changed. The old cancellation cannot affect its replacement.".into());
            }
            if matches!(receipt.state, InputState::Accepted | InputState::Admitted) {
                receipt.state = InputState::Cancelled;
                settle_steering(&tx, &receipt.lease)?;
                write(&tx, &receipt)?;
            }
        }
        tx.commit().map_err(storage_error)
    }
    pub(crate) fn read_channel_input(
        &self,
        binding: &ChannelBinding,
        message: &str,
    ) -> Result<Option<dolores_core::harness_task::TaskInput>, String> {
        channel_input(&*self.lock()?, binding, message)
    }

    pub(crate) fn enqueue_channel_input(
        &self,
        binding: &ChannelBinding,
        message: &str,
        text: &str,
    ) -> Result<dolores_core::harness_task::TaskInput, String> {
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        let input = queue_channel_in_transaction(&tx, binding, message, text)?;
        tx.commit().map_err(storage_error)?;
        Ok(input)
    }
    pub(crate) fn recover_conversation_owner(&self) -> Result<u64, String> {
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        tx.execute("INSERT INTO conversation_owner VALUES(1,1) ON CONFLICT(id) DO UPDATE SET epoch=epoch+1",[]).map_err(storage_error)?;
        let epoch = tx
            .query_row("SELECT epoch FROM conversation_owner WHERE id=1", [], |r| {
                r.get(0)
            })
            .map_err(storage_error)?;
        let records = tx
            .prepare("SELECT data FROM conversation_inputs")
            .map_err(storage_error)?
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(storage_error)?
            .collect::<Result<Vec<_>, _>>()
            .map_err(storage_error)?;
        for record in records {
            let mut receipt: Receipt = serde_json::from_str(&record).map_err(storage_error)?;
            let mut changed = false;
            if matches!(receipt.state, InputState::Accepted | InputState::Admitted) {
                receipt.state = InputState::Interrupted;
                receipt.outcome = Some(
                    serde_json::json!({"error":"Execution interrupted. Inspect saved effects before submitting a new input; no automatic replay."}),
                );
                changed = true;
            }
            if matches!(
                receipt.learning,
                LearningState::Pending | LearningState::Claimed
            ) {
                receipt.learning = LearningState::Interrupted;
                changed = true;
            }
            if changed {
                write(&tx, &receipt)?;
            }
        }
        super::channel::recover_deliveries(&tx)?;
        tx.commit().map_err(storage_error)?;
        Ok(epoch)
    }

    pub(crate) fn read_channel_binding(&self, id: &str) -> Result<Option<ChannelBinding>, String> {
        binding(&*self.lock()?, id)
    }

    pub(crate) fn put_channel_binding(
        &self,
        value: &ChannelBinding,
        expected: Option<u32>,
    ) -> Result<(), String> {
        value.validate()?;
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        let old = binding(&tx, &value.id)?;
        if old.as_ref().map(|v| v.revision) != expected
            || value.revision
                != expected
                    .map_or(Some(0), |n| n.checked_add(1))
                    .ok_or("Channel binding revision exhausted.")?
        {
            return Err("Channel binding changed. Inspect its current revision.".into());
        }
        tx.execute("INSERT INTO channel_bindings VALUES(?1,?2,?3,?4) ON CONFLICT(id) DO UPDATE SET session=excluded.session,revision=excluded.revision,data=excluded.data",
            params![value.id,value.session,value.revision,serde_json::to_string(value).map_err(storage_error)?]).map_err(storage_error)?;
        if let Some(old) = old {
            // Revocation settles durable status even though the former execution
            // no longer has authority to finish its own receipt.
            super::channel::revoke_binding(&tx, &old.id, old.revision)?;
            if old.memory_scope != value.memory_scope || old.enabled != value.enabled {
                super::channel::reset_context(&tx, &old.id)?;
            }
            let records = tx
                .prepare("SELECT data FROM conversation_inputs WHERE source_key=?1")
                .map_err(storage_error)?
                .query_map([format!("im:{}", old.id)], |r| r.get::<_, String>(0))
                .map_err(storage_error)?
                .collect::<Result<Vec<_>, _>>()
                .map_err(storage_error)?;
            for record in records {
                let mut receipt: Receipt = serde_json::from_str(&record).map_err(storage_error)?;
                if receipt.lease.binding_revision != Some(old.revision) || receipt.outcome.is_some()
                {
                    continue;
                }
                if matches!(receipt.state, InputState::Accepted | InputState::Admitted) {
                    receipt.state = InputState::Cancelled;
                }
                receipt.learning = LearningState::Interrupted;
                receipt.outcome = Some(serde_json::json!({
                    "cancelled": true,
                    "error": "Channel binding changed. Inspect the retained result in Dolores; no automatic replay."
                }));
                write(&tx, &receipt)?;
            }
        }
        tx.commit().map_err(storage_error)
    }

    pub(crate) fn read_conversation_receipt(
        &self,
        source: &str,
        input: &str,
    ) -> Result<Option<Receipt>, String> {
        read(&*self.lock()?, source, input)
    }

    pub(crate) fn read_recent_plugin_conversation_inputs(
        &self,
        source: &str,
        revision: u32,
    ) -> Result<Vec<PluginHistoryTurn>, String> {
        let connection = self.lock()?;
        let mut statement = connection
            .prepare(
                "SELECT ci.data, json_extract(r.data,'$.input'), json_extract(r.data,'$.createdAt')
             FROM conversation_inputs ci JOIN runs r ON r.id=ci.run
             WHERE ci.source_key=?1
               AND json_extract(ci.data,'$.lease.execution.installationRevision')=?2
               AND json_extract(ci.data,'$.state') NOT IN ('accepted','admitted')
             ORDER BY r.rowid DESC LIMIT 16",
            )
            .map_err(storage_error)?;
        let rows = statement
            .query_map(params![source, revision], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get(2)?,
                ))
            })
            .map_err(storage_error)?;
        let mut steering = connection.prepare(
            "SELECT data FROM task_inputs WHERE session=?1 AND state='applied'
             AND json_extract(data,'$.run')=?2 AND json_extract(data,'$.origin.source.kind')='plugin'
             ORDER BY position",
        ).map_err(storage_error)?;
        let mut admitted_context = connection
            .prepare(
                "SELECT json_extract(data,'$.data') FROM run_events WHERE run_id=?1
             AND json_extract(data,'$.kind')='dshContextAdmitted' ORDER BY sequence",
            )
            .map_err(storage_error)?;
        let mut history = Vec::new();
        let mut history_bytes = 0;
        const HISTORY_BYTES: usize = 512 * 1024;
        for row in rows {
            let (data, text, created_at) = row.map_err(storage_error)?;
            let receipt: Receipt = serde_json::from_str(&data).map_err(storage_error)?;
            let lease = &receipt.lease;
            let original = |event: &PluginEventRef, message: &str, text: &str| {
                crate::plugin_events::accepted_input(
                    &connection,
                    &plugin_journal(lease, event)?,
                    event.sequence,
                    message,
                    text,
                )
            };
            let mut messages = if !lease.plugin_inputs.is_empty() {
                lease
                    .plugin_inputs
                    .iter()
                    .map(|input| original(&input.event, &input.message, &input.text))
                    .collect::<Result<Vec<_>, _>>()?
            } else if let Some(event) = &lease.plugin_event {
                vec![original(event, &lease.input_key, &text)?]
            } else {
                vec![
                    serde_json::json!({"id":lease.input_key,"role":"user","source":{"kind":"user"},
                    "content":[{"type":"text","text":text}]}),
                ]
            };
            let mut bytes =
                serde_json::to_vec(&messages).map_err(storage_error)?.len() + text.len();
            let mut context_times = std::collections::BTreeMap::new();
            let mut requests = vec![];
            let mut applied_messages = std::collections::VecDeque::new();
            let mut applied = steering
                .query(params![lease.execution.session, lease.execution.run])
                .map_err(storage_error)?;
            while let Some(row) = applied.next().map_err(storage_error)? {
                let data: String = row.get(0).map_err(storage_error)?;
                let input: dolores_core::harness_task::TaskInput =
                    serde_json::from_str(&data).map_err(storage_error)?;
                let origin = input
                    .origin
                    .ok_or("Applied DSH steering has no receipt origin.")?;
                if origin.source != lease.execution.source {
                    return Err(
                        "Applied DSH steering belongs to another installation revision.".into(),
                    );
                }
                let proof = origin
                    .plugin_event
                    .ok_or("Applied DSH steering has no inbox event.")?;
                let message = original(&proof, &origin.message, &input.text)?;
                bytes += serde_json::to_vec(&message).map_err(storage_error)?.len() + 1;
                if bytes + history_bytes > HISTORY_BYTES {
                    break;
                }
                applied_messages.push_back((origin.message, message));
            }
            let mut admissions = admitted_context
                .query([&lease.execution.run])
                .map_err(storage_error)?;
            let mut last_number = 0;
            while let Some(row) = admissions.next().map_err(storage_error)? {
                if bytes + history_bytes > HISTORY_BYTES {
                    break;
                }
                let data: String = row.get(0).map_err(storage_error)?;
                let admission: dolores_core::conversation::AdmittedPluginContext =
                    serde_json::from_str(&data).map_err(storage_error)?;
                if admission.number <= last_number {
                    return Err("DSH context admissions are out of request order.".into());
                }
                last_number = admission.number;
                for id in admission.steering {
                    let Some((message, original)) = applied_messages.pop_front() else {
                        return Err(
                            "A DSH context admission has no applied steering receipt.".into()
                        );
                    };
                    if message != id {
                        return Err(
                            "A DSH context admission does not match the steering receipt order."
                                .into(),
                        );
                    }
                    messages.push(original);
                }
                if let Some(request) = admission.request {
                    bytes += serde_json::to_vec(&request).map_err(storage_error)?.len() + 64;
                    if bytes + history_bytes > HISTORY_BYTES {
                        break;
                    }
                    requests.push(dolores_core::conversation::PluginHistoryRequest {
                        position: messages.len(),
                        time: admission.time,
                        request,
                    });
                }
                for message in admission.messages {
                    let id = message["id"]
                        .as_str()
                        .ok_or("DSH context history has no identity.")?;
                    bytes +=
                        serde_json::to_vec(&message).map_err(storage_error)?.len() + id.len() + 30;
                    if bytes + history_bytes > HISTORY_BYTES {
                        break;
                    }
                    if context_times
                        .insert(id.to_owned(), admission.time)
                        .is_some()
                    {
                        return Err("A DSH context message has more than one admission.".into());
                    }
                    messages.push(message);
                }
            }
            messages.extend(applied_messages.into_iter().map(|(_, message)| message));
            history_bytes += bytes;
            if history_bytes > HISTORY_BYTES {
                if history.is_empty() {
                    return Err("The most recent DSH turn exceeds the resume payload. Original input and steering remain in Dolores history.".into());
                }
                break;
            }
            history.push(PluginHistoryTurn {
                receipt,
                text,
                created_at,
                messages,
                context_times,
                requests,
            });
        }
        Ok(history)
    }

    pub(crate) fn insert_conversation_run(
        &self,
        run: &RunSnapshot,
        lease: &Lease,
    ) -> Result<(), String> {
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        authority(&tx, lease)?;
        if run.thread != lease.execution.session
            || run.id != lease.execution.run
            || run.parent_run != lease.execution.parent_run
            || format!("sha256:{:x}", Sha256::digest(run.input.as_bytes())) != lease.payload_digest
        {
            return Err("Conversation input does not match its native execution binding.".into());
        }
        if read(&tx, &lease.source_key, &lease.input_key)?.is_some() {
            return Err(
                "This input already has a durable receipt. Read it instead of starting again."
                    .into(),
            );
        }
        if let SourceIdentity::Plugin { installation, .. } = &lease.execution.source {
            let event = lease
                .plugin_event
                .as_ref()
                .ok_or("A DSH turn needs a durable inbox event.")?;
            if lease.plugin_inputs.is_empty() {
                check_plugin_event(&tx, lease, event, &lease.input_key, &run.input)?;
                check_unclaimed_plugin_input(&tx, lease, installation, &lease.input_key)?;
            } else {
                if dolores_core::conversation::plugin_turn_text(&lease.plugin_inputs)? != run.input
                {
                    return Err("Native input differs from the ordered DSH inbox claim.".into());
                }
                for member in &lease.plugin_inputs {
                    check_plugin_event(&tx, lease, &member.event, &member.message, &member.text)?;
                    check_unclaimed_plugin_input(&tx, lease, installation, &member.message)?;
                }
            }
        }
        crate::runs::insert(&tx, run)?;
        let receipt = Receipt {
            version: VERSION,
            lease: lease.clone(),
            state: InputState::Accepted,
            reply_message: None,
            learning: LearningState::Pending,
            outcome: None,
        };
        tx.execute(
            "INSERT INTO conversation_inputs VALUES(?1,?2,?3,?4,?5)",
            params![
                run.id,
                run.thread,
                lease.source_key,
                lease.input_key,
                serde_json::to_string(&receipt).map_err(storage_error)?
            ],
        )
        .map_err(storage_error)?;
        for member in lease
            .plugin_inputs
            .iter()
            .filter(|member| member.message != lease.input_key)
        {
            tx.execute(
                "INSERT INTO plugin_turn_inputs VALUES(?1,?2,?3)",
                params![lease.source_key, member.message, run.id],
            )
            .map_err(storage_error)?;
        }
        tx.commit().map_err(storage_error)
    }

    pub(crate) fn admit_conversation_input(&self, lease: &Lease) -> Result<(), String> {
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        let mut receipt = owned(&tx, lease)?;
        if receipt.state != InputState::Accepted {
            return Err("Conversation input was already admitted or stopped.".into());
        }
        receipt.state = InputState::Admitted;
        write(&tx, &receipt)?;
        tx.commit().map_err(storage_error)
    }

    pub(crate) fn claim_conversation_learning_once(&self, lease: &Lease) -> Result<bool, String> {
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        let mut receipt = owned(&tx, lease)?;
        if receipt.state != InputState::Completed || receipt.learning != LearningState::Pending {
            return Ok(false);
        }
        receipt.learning = LearningState::Claimed;
        write(&tx, &receipt)?;
        tx.commit().map_err(storage_error)?;
        Ok(true)
    }

    pub(crate) fn finish_conversation_input(
        &self,
        lease: &Lease,
        outcome: &serde_json::Value,
    ) -> Result<(), String> {
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        let mut receipt = owned(&tx, lease)?;
        if receipt.outcome.is_some() {
            return Err("Conversation outcome was already settled. Read the saved receipt.".into());
        }
        if !matches!(receipt.state, InputState::Completed | InputState::Cancelled) {
            receipt.state = if outcome["cancelled"] == true {
                InputState::Cancelled
            } else {
                InputState::Failed
            };
        }
        receipt.learning = if receipt.learning == LearningState::Claimed {
            LearningState::Finished
        } else {
            LearningState::Interrupted
        };
        let mut outcome = outcome.clone();
        if let Some(object) = outcome.as_object_mut() {
            object.remove("answer");
            object.remove("unsavedAnswer");
        }
        receipt.outcome = Some(outcome);
        settle_steering(&tx, lease)?;
        write(&tx, &receipt)?;
        tx.commit().map_err(storage_error)
    }
}
