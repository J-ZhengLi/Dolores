use crate::{storage_error, SqliteStore};
use dolores_core::conversation::{
    ChannelBinding, InputState, LearningState, Lease, Receipt, SourceIdentity, VERSION,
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

fn binding(connection: &Connection, id: &str) -> Result<Option<ChannelBinding>, String> {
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
    Ok(())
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
) -> Result<(), String> {
    receipt.state = InputState::Completed;
    receipt.reply_message = Some(message);
    write(tx, &receipt)
}

impl SqliteStore {
    pub(crate) fn check_conversation_input(&self, lease: &Lease) -> Result<(), String> {
        let receipt = owned(&*self.lock()?, lease)?;
        if !matches!(receipt.state, InputState::Admitted | InputState::Completed)
            || receipt.outcome.is_some()
        {
            return Err(
                "This conversation is no longer admitted. No operation was dispatched.".into(),
            );
        }
        Ok(())
    }
    pub(crate) fn stop_conversation_input(&self, run: &str, epoch: u64) -> Result<(), String> {
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        let data: Option<String> = tx
            .query_row(
                "SELECT data FROM conversation_inputs WHERE run=?1",
                [run],
                |r| r.get(0),
            )
            .optional()
            .map_err(storage_error)?;
        if let Some(data) = data {
            let mut receipt: Receipt = serde_json::from_str(&data).map_err(storage_error)?;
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
        let digest = format!("sha256:{:x}", Sha256::digest(text.as_bytes()));
        if let Some(input) = channel_input(&tx, binding, message)? {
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
        if read(&tx, &format!("im:{}", binding.id), message)?.is_some() {
            return Err(
                "This message already owns a run. Read its receipt instead of queuing it again."
                    .into(),
            );
        }
        let id = input_id(&binding.id, message);
        let state = crate::task_inputs::edit_in_transaction(
            &tx,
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
        });
        crate::task_inputs::save(&tx, &binding.session, &input)?;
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
        write(&tx, &receipt)?;
        tx.commit().map_err(storage_error)
    }
}
