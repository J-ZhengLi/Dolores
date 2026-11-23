use super::{now, save_send_intent, storage_error, valid_target, DeliveryGuard, SqliteStore};
use dolores_core::{
    channel::{DeliveryTarget, ScheduleRoute},
    conversation::{Lease, SourceIdentity},
    scheduling::ScheduledOccurrence,
};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};

fn route(connection: &Connection, task: &str) -> Result<ScheduleRoute, String> {
    let value: Option<String> = connection
        .query_row(
            "SELECT data FROM channel_schedule_routes WHERE task=?1",
            [task],
            |r| r.get(0),
        )
        .optional()
        .map_err(storage_error)?;
    value
        .map(|value| serde_json::from_str(&value).map_err(storage_error))
        .transpose()
        .map(Option::unwrap_or_default)
}

impl SqliteStore {
    pub(crate) fn read_schedule_channel_route(&self, task: &str) -> Result<ScheduleRoute, String> {
        route(&*self.lock()?, task)
    }

    pub(crate) fn set_schedule_channel_route(
        &self,
        task: &str,
        task_revision: u32,
        expected: u32,
        target: Option<DeliveryTarget>,
    ) -> Result<ScheduleRoute, String> {
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        let current = route(&tx, task)?;
        let task_matches: bool = tx.query_row("SELECT EXISTS(SELECT 1 FROM scheduled_tasks WHERE id=?1 AND json_extract(data,'$.revision')=?2 AND json_extract(data,'$.deleted')=0)",
            params![task,task_revision], |r| r.get(0),
        ).map_err(storage_error)?;
        if !task_matches || current.revision != expected {
            return Err("Scheduled task or destination changed. Refresh before saving.".into());
        }
        if let Some(target) = &target {
            if !valid_target(&tx, target)? {
                return Err("The reviewed private channel destination is unavailable.".into());
            }
        }
        let value = ScheduleRoute {
            revision: expected
                .checked_add(1)
                .ok_or("Destination revision exhausted.")?,
            target,
        };
        tx.execute("INSERT INTO channel_schedule_routes VALUES(?1,?2) ON CONFLICT(task) DO UPDATE SET data=excluded.data",
            params![task, serde_json::to_string(&value).map_err(storage_error)?],
        ).map_err(storage_error)?;
        tx.commit().map_err(storage_error)?;
        Ok(value)
    }
}

pub(crate) fn pin_schedule_route(
    tx: &Transaction<'_>,
    occurrence: &ScheduledOccurrence,
) -> Result<(), String> {
    if occurrence.state != "claimed" {
        return Ok(());
    }
    let selection = route(tx, &occurrence.task)?;
    if selection.target.is_some() {
        tx.execute(
            "INSERT INTO channel_schedule_claims VALUES(?1,?2)",
            params![
                occurrence.id,
                serde_json::to_string(&selection).map_err(storage_error)?
            ],
        )
        .map_err(storage_error)?;
    }
    Ok(())
}

pub(crate) fn save_schedule_intent(
    tx: &Transaction<'_>,
    lease: &Lease,
    message: i64,
) -> Result<(), String> {
    let SourceIdentity::Schedule { schedule, .. } = &lease.execution.source else {
        return Ok(());
    };
    let data: Option<String> = tx
        .query_row(
            "SELECT data FROM channel_schedule_claims WHERE occurrence=?1",
            [&lease.input_key],
            |r| r.get(0),
        )
        .optional()
        .map_err(storage_error)?;
    let Some(data) = data else {
        return Ok(());
    };
    let selection: ScheduleRoute = serde_json::from_str(&data).map_err(storage_error)?;
    let Some(target) = &selection.target else {
        return Ok(());
    };
    let text: String = tx
        .query_row(
            "SELECT content FROM messages WHERE id=?1 AND session_id=?2",
            params![message, lease.execution.session],
            |r| r.get(0),
        )
        .map_err(storage_error)?;
    if text.trim().is_empty() {
        return Ok(());
    }
    let guard = DeliveryGuard::Scheduled {
        task: schedule.clone(),
        route: selection.clone(),
        expires: now().saturating_add(120_000),
    };
    save_send_intent(
        tx,
        target,
        &lease.execution.run,
        &lease.execution.session,
        message,
        &text,
        &guard,
    )
}

pub(super) fn delivery_current(
    connection: &Connection,
    task: &str,
    pinned: &ScheduleRoute,
    now_seconds: i64,
) -> Result<bool, String> {
    if route(connection, task)? != *pinned
        || !super::super::companionship::read(connection)?
            .policy
            .local(now_seconds)?
            .1
    {
        return Ok(false);
    }
    let Some(target) = &pinned.target else {
        return Ok(false);
    };
    let exists: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM scheduled_tasks t JOIN sessions s ON s.id=json_extract(t.data,'$.sourceSession')
          WHERE t.id=?1 AND json_extract(t.data,'$.deleted')=0 AND json_extract(t.data,'$.paused')=0)",
        [task], |r| r.get(0),
    ).map_err(storage_error)?;
    Ok(exists && valid_target(connection, target)?)
}
