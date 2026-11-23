use super::{conversation, now, storage_error, workspace, SqliteStore};
use dolores_core::{
    channel::{
        AcceptedInput, Account, Attempt, CompanionRoute, DeliveryOutcome, DeliveryTarget,
        Destination, Inbound, Intent, PendingInput,
    },
    conversation::{Audience, ChannelBinding, Lease, MemoryKind, MemoryScope, SourceIdentity},
    Session, SessionWorkspace,
};
use rusqlite::{params, Connection, OptionalExtension, Transaction, TransactionBehavior};
use serde_json::Value;
use sha2::{Digest, Sha256};
mod scheduled;
pub(super) use scheduled::{pin_schedule_route, save_schedule_intent};

const MAX_EVENT_BYTES: usize = 64 * 1024;
const MAX_CONNECTORS: u32 = 16;
const MAX_PENDING_DELIVERIES: u32 = 128;
const MAX_ATTEMPTS: u32 = 4;

pub(super) fn migrate(connection: &Connection) -> Result<(), String> {
    connection.execute_batch(
        "BEGIN IMMEDIATE;
         CREATE TABLE IF NOT EXISTS channel_connectors (
           id TEXT PRIMARY KEY, channel TEXT NOT NULL, fingerprint TEXT NOT NULL,
           revision INTEGER NOT NULL, data TEXT NOT NULL, UNIQUE(channel,fingerprint)
         );
         CREATE TABLE IF NOT EXISTS channel_routes (
           binding TEXT PRIMARY KEY, account TEXT NOT NULL REFERENCES channel_connectors(id),
           fingerprint TEXT NOT NULL, session TEXT NOT NULL UNIQUE, isolated_scope TEXT NOT NULL,
           context_after INTEGER NOT NULL DEFAULT 0
         );
         CREATE TABLE IF NOT EXISTS channel_intake (
           account TEXT NOT NULL REFERENCES channel_connectors(id), fingerprint TEXT NOT NULL,
           account_revision INTEGER NOT NULL,
           event TEXT NOT NULL, provider_message TEXT NOT NULL, data TEXT NOT NULL,
           binding TEXT NOT NULL REFERENCES channel_routes(binding), input TEXT NOT NULL,
           PRIMARY KEY(account,fingerprint,provider_message), UNIQUE(account,fingerprint,event),
           UNIQUE(binding,input)
         );
         CREATE INDEX IF NOT EXISTS channel_intake_work ON channel_intake(account,account_revision);
         CREATE TABLE IF NOT EXISTS channel_controls (
           account TEXT NOT NULL REFERENCES channel_connectors(id), fingerprint TEXT NOT NULL,
           message TEXT NOT NULL, event TEXT NOT NULL, run TEXT NOT NULL, data TEXT NOT NULL,
           PRIMARY KEY(account,fingerprint,message), UNIQUE(account,fingerprint,event)
         );
         CREATE TABLE IF NOT EXISTS channel_deliveries (
           id TEXT PRIMARY KEY, account TEXT NOT NULL REFERENCES channel_connectors(id),
           account_revision INTEGER NOT NULL, session TEXT, binding TEXT, binding_revision INTEGER,
           reply_message INTEGER, intent TEXT, state TEXT NOT NULL, sequence INTEGER NOT NULL DEFAULT 0,
           ready_at INTEGER NOT NULL, outcome TEXT, guard TEXT
         );
         CREATE INDEX IF NOT EXISTS channel_delivery_ready ON channel_deliveries(account,state,ready_at,id);
         CREATE INDEX IF NOT EXISTS channel_delivery_binding ON channel_deliveries(binding,binding_revision,state);
         CREATE TABLE IF NOT EXISTS channel_memory_claims (
           session TEXT PRIMARY KEY REFERENCES sessions(id) ON DELETE CASCADE,
           message INTEGER NOT NULL, memory_key TEXT NOT NULL, binding_revision INTEGER NOT NULL
         );
         CREATE TABLE IF NOT EXISTS channel_companion_route (
           id INTEGER PRIMARY KEY CHECK(id=1), data TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS channel_schedule_routes (
           task TEXT PRIMARY KEY REFERENCES scheduled_tasks(id) ON DELETE CASCADE, data TEXT NOT NULL
         );
         CREATE TABLE IF NOT EXISTS channel_schedule_claims (
           occurrence TEXT PRIMARY KEY REFERENCES scheduled_occurrences(id) ON DELETE CASCADE, data TEXT NOT NULL
         );
         PRAGMA user_version=62; COMMIT;",
    ).map_err(storage_error)
}

fn read_account(connection: &Connection, id: &str) -> Result<Option<Account>, String> {
    connection
        .query_row(
            "SELECT data FROM channel_connectors WHERE id=?1",
            [id],
            |r| r.get::<_, String>(0),
        )
        .optional()
        .map_err(storage_error)?
        .map(|data| serde_json::from_str(&data).map_err(storage_error))
        .transpose()
}

fn require_account(connection: &Connection, id: &str, revision: u32) -> Result<Account, String> {
    read_account(connection, id)?
        .filter(|account| account.enabled && account.revision == revision)
        .ok_or_else(|| "Channel account changed or was disabled.".into())
}

pub(super) fn memory_space(
    connection: &Connection,
    session: &str,
) -> Result<Option<(String, u32)>, String> {
    connection
        .query_row(
            "SELECT CASE WHEN b.id IS NOT NULL AND json_extract(b.data,'$.enabled')=1
                          AND json_extract(a.data,'$.enabled')=1
                          AND json_extract(b.data,'$.audience')='private'
                          AND json_extract(b.data,'$.memoryScope.kind')='private'
                          AND json_extract(b.data,'$.memoryScope.id')='local-profile'
                     THEN '' ELSE '@channel:' || r.isolated_scope END, COALESCE(b.revision,0)
         FROM channel_routes r LEFT JOIN channel_bindings b ON b.id=r.binding
         JOIN channel_connectors a ON a.id=r.account WHERE r.session=?1",
            [session],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()
        .map_err(storage_error)
}

pub(super) fn is_isolated_memory(key: &str) -> bool {
    key.starts_with("@channel:")
}

fn hash(parts: &[&str]) -> String {
    let mut hasher = Sha256::new();
    for part in parts {
        hasher.update((part.len() as u64).to_be_bytes());
        hasher.update(part.as_bytes());
    }
    format!("{:x}", hasher.finalize())
}

fn binding_for(
    tx: &Transaction<'_>,
    account: &Account,
    event: &Inbound,
) -> Result<ChannelBinding, String> {
    let audience = event.conversation.kind.audience();
    let kind = match audience {
        Audience::Private => "private",
        Audience::Group => "group",
    };
    let id = hash(&[
        &account.id,
        &account.fingerprint,
        &account.tenant,
        kind,
        &event.conversation.id,
        &event.actor.id,
    ]);
    if let Some(binding) = conversation::binding(tx, &id)? {
        if !binding.enabled {
            return Err(
                "This channel principal was unlinked. Review the connection in Dolores.".into(),
            );
        }
        return Ok(binding);
    }
    let session = Session {
        id: uuid::Uuid::new_v4().to_string(),
        title: match audience {
            Audience::Private => "Channel conversation",
            Audience::Group => "Channel group",
        }
        .into(),
        updated_at: now(),
    };
    workspace::insert_session(tx, &session, &SessionWorkspace::default())?;
    let binding = ChannelBinding {
        version: dolores_core::conversation::VERSION,
        id: id.clone(),
        revision: 0,
        account: account.id.clone(),
        tenant: account.tenant.clone(),
        conversation: event.conversation.id.clone(),
        principal: event.actor.id.clone(),
        audience,
        session: session.id,
        enabled: true,
        memory_scope: MemoryScope {
            kind: match audience {
                Audience::Private => MemoryKind::Private,
                Audience::Group => MemoryKind::Group,
            },
            id,
        },
    };
    binding.validate()?;
    tx.execute(
        "INSERT INTO channel_bindings VALUES(?1,?2,?3,?4)",
        params![
            binding.id,
            binding.session,
            binding.revision,
            serde_json::to_string(&binding).map_err(storage_error)?,
        ],
    )
    .map_err(storage_error)?;
    tx.execute(
        "INSERT INTO channel_routes(binding,account,fingerprint,session,isolated_scope) VALUES(?1,?2,?3,?4,?5)
         ON CONFLICT(binding) DO UPDATE SET session=excluded.session,context_after=0",
        params![
            binding.id,
            account.id,
            account.fingerprint,
            binding.session,
            binding.memory_scope.id,
        ],
    )
    .map_err(storage_error)?;
    Ok(binding)
}

pub(super) fn companion_route(connection: &Connection) -> Result<CompanionRoute, String> {
    let data: Option<String> = connection
        .query_row(
            "SELECT data FROM channel_companion_route WHERE id=1",
            [],
            |r| r.get(0),
        )
        .optional()
        .map_err(storage_error)?;
    data.map(|data| serde_json::from_str(&data).map_err(storage_error))
        .transpose()
        .map(Option::unwrap_or_default)
}

fn valid_target(connection: &Connection, target: &DeliveryTarget) -> Result<bool, String> {
    dolores_core::conversation::identifier(&target.target_id)?;
    if !dolores_core::channel::is_digest(&target.target_digest) {
        return Ok(false);
    }
    connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM channel_routes r JOIN channel_connectors a ON a.id=r.account
                             JOIN channel_bindings b ON b.id=r.binding
                        WHERE r.binding=?1 AND r.session=?2 AND b.revision=?3 AND a.id=?4 AND a.revision=?5
                          AND a.fingerprint=r.fingerprint AND json_extract(a.data,'$.enabled')=1
                          AND json_extract(b.data,'$.enabled')=1 AND json_extract(b.data,'$.audience')='private')",
        params![target.binding,target.session,target.binding_revision,target.account,target.account_revision], |r| r.get(0),
    ).map_err(storage_error)
}

pub(super) fn companion_route_current(
    connection: &Connection,
    route: Option<&CompanionRoute>,
) -> Result<bool, String> {
    let current = companion_route(connection)?;
    match route {
        Some(route) if route == &current => route
            .target
            .as_ref()
            .map(|target| valid_target(connection, target))
            .transpose()
            .map(|current| current == Some(true)),
        Some(_) => Ok(false),
        None => Ok(current.target.is_none()),
    }
}

pub(super) fn save_companion_intent(
    tx: &Transaction<'_>,
    candidate: &dolores_core::companionship::CompanionCandidate,
    session: &str,
    reply: i64,
    text: &str,
) -> Result<(), String> {
    let Some(target) = candidate
        .channel
        .as_ref()
        .and_then(|route| route.target.as_ref())
    else {
        return Ok(());
    };
    save_send_intent(
        tx,
        target,
        &candidate.id,
        session,
        reply,
        text,
        &DeliveryGuard::Companion {
            candidate: candidate.clone(),
        },
    )
}

#[derive(serde::Serialize, serde::Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum DeliveryGuard {
    Companion {
        candidate: dolores_core::companionship::CompanionCandidate,
    },
    Scheduled {
        task: String,
        route: dolores_core::channel::ScheduleRoute,
        expires: i64,
    },
}

fn guard_current(connection: &Connection, guard: Option<&str>, at: i64) -> Result<bool, String> {
    let Some(guard) = guard else {
        return Ok(true);
    };
    match serde_json::from_str(guard).map_err(storage_error)? {
        DeliveryGuard::Companion { candidate } => {
            super::companionship::delivery_current(connection, &candidate, at / 1000)
        }
        DeliveryGuard::Scheduled {
            task,
            route,
            expires,
        } => Ok(at < expires && scheduled::delivery_current(connection, &task, &route, at / 1000)?),
    }
}

fn save_send_intent(
    tx: &Transaction<'_>,
    target: &DeliveryTarget,
    id: &str,
    session: &str,
    message: i64,
    text: &str,
    guard: &DeliveryGuard,
) -> Result<(), String> {
    let intent = Intent {
        id: id.into(),
        account: target.account.clone(),
        account_revision: target.account_revision,
        destination: Destination::Send {
            target_id: target.target_id.clone(),
            target_digest: target.target_digest.clone(),
        },
        text: reply_excerpt(text.into()),
    };
    let pending: u32 = tx.query_row("SELECT count(*) FROM channel_deliveries WHERE account=?1 AND state IN ('pending','sending')",
        [&intent.account], |r| r.get(0),
    ).map_err(storage_error)?;
    let (state, outcome) = if pending >= MAX_PENDING_DELIVERIES {
        ("refused", Some("outbox-full"))
    } else {
        ("pending", None)
    };
    tx.execute("INSERT INTO channel_deliveries(id,account,account_revision,session,reply_message,intent,state,ready_at,guard,outcome)
                VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)", params![intent.id,intent.account,intent.account_revision,session,
                message,serde_json::to_string(&intent).map_err(storage_error)?,state,now(),serde_json::to_string(guard).map_err(storage_error)?,outcome])
        .map_err(storage_error)?;
    Ok(())
}

impl SqliteStore {
    pub(super) fn read_channel_companion_route(&self) -> Result<CompanionRoute, String> {
        companion_route(&*self.lock()?)
    }

    pub(super) fn save_channel_companion_route(
        &self,
        target: Option<DeliveryTarget>,
        expected: u32,
    ) -> Result<CompanionRoute, String> {
        let mut c = self.lock()?;
        let tx = c
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        let current = companion_route(&tx)?;
        if current.revision != expected {
            return Err("Companionship destination changed. Refresh its settings.".into());
        }
        if let Some(target) = &target {
            if !valid_target(&tx, target)? {
                return Err("Review the current checked private destination.".into());
            }
        }
        let next = CompanionRoute {
            revision: expected
                .checked_add(1)
                .ok_or("Destination revision exhausted.")?,
            target,
        };
        tx.execute("INSERT INTO channel_companion_route VALUES(1,?1) ON CONFLICT(id) DO UPDATE SET data=excluded.data",
            [serde_json::to_string(&next).map_err(storage_error)?]).map_err(storage_error)?;
        tx.commit().map_err(storage_error)?;
        Ok(next)
    }
    pub(super) fn has_current_channel_route(
        &self,
        binding: &ChannelBinding,
    ) -> Result<bool, String> {
        self.lock()?.query_row(
            "SELECT EXISTS(SELECT 1 FROM channel_routes r JOIN channel_connectors a ON a.id=r.account
                           JOIN channel_bindings b ON b.id=r.binding
                           WHERE r.binding=?1 AND r.session=?2 AND r.account=?3 AND b.revision=?4
                             AND a.fingerprint=r.fingerprint AND json_extract(a.data,'$.enabled')=1
                             AND json_extract(b.data,'$.enabled')=1)",
            params![binding.id,binding.session,binding.account,binding.revision], |row| row.get(0),
        ).map_err(storage_error)
    }

    pub(super) fn read_channel_session_details(
        &self,
        session: &str,
    ) -> Result<Option<Value>, String> {
        let connection = self.lock()?;
        let binding: Option<String> = connection.query_row(
            "SELECT b.data FROM channel_routes r JOIN channel_bindings b ON b.id=r.binding WHERE r.session=?1",
            [session], |row| row.get(0),
        ).optional().map_err(storage_error)?;
        let Some(binding) = binding else {
            return Ok(None);
        };
        let binding: ChannelBinding = serde_json::from_str(&binding).map_err(storage_error)?;
        let account = read_account(&connection, &binding.account)?
            .ok_or("Channel account is unavailable.")?;
        let mut query = connection
            .prepare(
                "SELECT id,state,sequence,outcome,reply_message FROM channel_deliveries
             WHERE session=?1 OR json_extract(guard,'$.candidate.channel.target.session')=?1
                     OR json_extract(guard,'$.route.target.session')=?1 ORDER BY rowid DESC LIMIT 12",
            )
            .map_err(storage_error)?;
        let deliveries = query.query_map([session], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, u32>(2)?,
                row.get::<_, Option<String>>(3)?, row.get::<_, Option<i64>>(4)?))
        }).map_err(storage_error)?.map(|row| {
            let (id, state, sequence, outcome, message) = row.map_err(storage_error)?;
            let outcome = outcome.map(|outcome| serde_json::from_str::<Value>(&outcome).unwrap_or(Value::String(outcome)));
            Ok(serde_json::json!({"id":id,"state":state,"attempts":sequence,"outcome":outcome,"message":message}))
        }).collect::<Result<Vec<_>, String>>()?;
        Ok(Some(
            serde_json::json!({"binding":binding,"account":account,"deliveries":deliveries}),
        ))
    }

    pub fn channel_accounts(&self) -> Result<Vec<Account>, String> {
        let connection = self.lock()?;
        let mut statement = connection
            .prepare("SELECT data FROM channel_connectors ORDER BY id LIMIT 16")
            .map_err(storage_error)?;
        let rows = statement
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(storage_error)?;
        rows.map(|data| serde_json::from_str(&data.map_err(storage_error)?).map_err(storage_error))
            .collect()
    }

    pub(super) fn unlink_channel_memory(&self, account: &str, revision: u32) -> Result<(), String> {
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        let record = read_account(&tx, account)?
            .filter(|a| !a.enabled && a.revision == revision)
            .ok_or("Disable and review the connector before unlinking it.")?;
        let ids: Vec<String> = {
            let mut query = tx
                .prepare(
                    "SELECT b.id FROM channel_bindings b JOIN channel_routes r ON r.binding=b.id
              WHERE r.account=?1 AND json_extract(b.data,'$.memoryScope.id')='local-profile'",
                )
                .map_err(storage_error)?;
            let rows = query
                .query_map([&record.id], |r| r.get(0))
                .map_err(storage_error)?;
            rows.collect::<Result<_, _>>().map_err(storage_error)?
        };
        for id in ids {
            tx.execute(
                "UPDATE channel_bindings SET revision=revision+1,
                   data=json_set(data,'$.revision',revision+1,'$.memoryScope.id',id) WHERE id=?1",
                [&id],
            )
            .map_err(storage_error)?;
            reset_context(&tx, &id)?;
        }
        tx.commit().map_err(storage_error)
    }

    pub(super) fn save_channel_stop(
        &self,
        account: &str,
        revision: u32,
        original: Value,
        run: &str,
    ) -> Result<Option<PendingInput>, String> {
        let payload = serde_json::to_string(&original).map_err(storage_error)?;
        if payload.len() > MAX_EVENT_BYTES {
            return Err("Channel Stop exceeds the evidence limit.".into());
        }
        let event: Inbound = serde_json::from_value(original)
            .map_err(|_| "Channel Stop uses an unsupported schema.")?;
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        let account = require_account(&tx, account, revision)?;
        event.validate(&account)?;
        let parent = event
            .reply
            .parent_id
            .as_deref()
            .ok_or("Reply to the original private input when requesting Stop.")?;
        if event.conversation.kind.audience() != Audience::Private
            || event.text != format!("/stop {run}")
        {
            return Err("Stop needs the acting private principal and exact native run ID.".into());
        }
        let previous: Option<String> = tx.query_row("SELECT data FROM channel_controls WHERE account=?1 AND fingerprint=?2 AND message=?3",
            params![account.id,account.fingerprint,event.message_id], |row| row.get(0),
        ).optional().map_err(storage_error)?;
        if let Some(previous) = previous {
            let prior: Inbound = serde_json::from_str(&previous).map_err(storage_error)?;
            if !event.same_source(&prior) {
                return Err("Stop message conflicts with its original receipt.".into());
            }
            return Ok(None);
        }
        let work: Option<PendingInput> = tx.query_row(
            "SELECT b.id,b.revision,b.session,i.input FROM channel_intake i JOIN channel_bindings b ON b.id=i.binding
             JOIN conversation_inputs c ON c.source_key='im:'||b.id AND c.input_key=i.input AND c.run=?4
             WHERE i.account=?1 AND i.account_revision=?2 AND i.provider_message=?3
               AND json_extract(i.data,'$.actor.id')=?5 AND json_extract(i.data,'$.conversation.id')=?6
               AND json_extract(i.data,'$.conversation.kind')='dm' AND json_extract(b.data,'$.enabled')=1
               AND json_extract(c.data,'$.lease.bindingRevision')=b.revision
               AND json_extract(c.data,'$.state') IN ('accepted','admitted')",
            params![account.id,account.revision,parent,run,event.actor.id,event.conversation.id], |r| Ok(PendingInput {
                binding:r.get(0)?, revision:r.get(1)?, session:r.get(2)?, message:r.get(3)?,
            }),
        ).optional().map_err(storage_error)?;
        let work =
            work.ok_or("The Stop request belongs to a different principal or an earlier run.")?;
        tx.execute(
            "INSERT INTO channel_controls VALUES(?1,?2,?3,?4,?5,?6)",
            params![
                account.id,
                account.fingerprint,
                event.message_id,
                event.event_id,
                run,
                payload
            ],
        )
        .map_err(storage_error)?;
        tx.commit().map_err(storage_error)?;
        Ok(Some(work))
    }

    pub(super) fn read_private_channel_destinations(&self) -> Result<Vec<ChannelBinding>, String> {
        let connection = self.lock()?;
        let mut query = connection.prepare("SELECT b.data FROM channel_routes r JOIN channel_connectors a ON a.id=r.account
            JOIN channel_bindings b ON b.id=r.binding JOIN sessions s ON s.id=r.session
            WHERE a.fingerprint=r.fingerprint AND json_extract(a.data,'$.enabled')=1 AND json_extract(b.data,'$.enabled')=1
              AND json_extract(b.data,'$.audience')='private' ORDER BY s.updated_at DESC,r.binding LIMIT 128").map_err(storage_error)?;
        let rows = query
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(storage_error)?;
        rows.map(|data| serde_json::from_str(&data.map_err(storage_error)?).map_err(storage_error))
            .collect()
    }

    pub fn pending_channel_inputs(
        &self,
        account: &str,
        revision: u32,
    ) -> Result<Vec<PendingInput>, String> {
        let connection = self.lock()?;
        require_account(&connection, account, revision)?;
        let mut statement = connection.prepare(
            "SELECT r.binding,b.revision,r.session,i.input FROM channel_intake i
             JOIN channel_routes r ON r.binding=i.binding JOIN channel_bindings b ON b.id=i.binding
             JOIN task_inputs t ON t.id=(SELECT q.id FROM task_inputs q WHERE q.session=r.session
                 AND q.state='pending' ORDER BY (json_extract(q.data,'$.mode')!='steer'),q.position LIMIT 1)
               AND json_extract(t.data,'$.origin.binding')=i.binding AND json_extract(t.data,'$.origin.message')=i.input
             LEFT JOIN task_input_state ts ON ts.session=r.session
             WHERE i.account=?1 AND i.account_revision=?2 AND COALESCE(ts.suspended,0)=0 AND COALESCE(ts.recovery,0)=0
               AND json_extract(b.data,'$.enabled')=1 AND json_extract(t.data,'$.origin.revision')=b.revision
               AND NOT EXISTS(SELECT 1 FROM conversation_inputs c WHERE c.source_key='im:'||r.binding AND c.input_key=i.input)
             ORDER BY i.rowid LIMIT 16",
        ).map_err(storage_error)?;
        let rows = statement
            .query_map(params![account, revision], |r| {
                Ok(PendingInput {
                    binding: r.get(0)?,
                    revision: r.get(1)?,
                    session: r.get(2)?,
                    message: r.get(3)?,
                })
            })
            .map_err(storage_error)?;
        rows.collect::<Result<_, _>>().map_err(storage_error)
    }

    pub fn save_channel_account(
        &self,
        account: &Account,
        expected: Option<u32>,
    ) -> Result<(), String> {
        account.validate()?;
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        let old = read_account(&tx, &account.id)?;
        if old.as_ref().map(|old| old.revision) != expected
            || account.revision
                != expected
                    .unwrap_or(0)
                    .checked_add(1)
                    .ok_or("Channel account revision exhausted.")?
        {
            return Err("Channel account changed. Review the saved revision.".into());
        }
        if let Some(old) = &old {
            if old.channel != account.channel
                || old.fingerprint != account.fingerprint
                || old.tenant != account.tenant
                || old.bot_id != account.bot_id
                || old.installation != account.installation
            {
                return Err("A different verified account needs a separate connector.".into());
            }
        } else {
            let count: u32 = tx
                .query_row("SELECT count(*) FROM channel_connectors", [], |r| r.get(0))
                .map_err(storage_error)?;
            if count >= MAX_CONNECTORS {
                return Err("The profile's channel connector limit has been reached.".into());
            }
        }
        tx.execute(
            "INSERT INTO channel_connectors VALUES(?1,?2,?3,?4,?5)
                    ON CONFLICT(id) DO UPDATE SET revision=excluded.revision,data=excluded.data",
            params![
                account.id,
                account.channel,
                account.fingerprint,
                account.revision,
                serde_json::to_string(account).map_err(storage_error)?,
            ],
        )
        .map_err(storage_error)?;
        if let Some(old) = old {
            stop_deliveries(&tx, &old.id, old.revision)?;
            tx.execute(
                "UPDATE conversation_inputs SET data=json_set(data,'$.state','cancelled','$.learning','interrupted',
                    '$.outcome',json_object('cancelled',json('true'),'error','Channel account changed. Inspect native results before sending again.'))
                 WHERE json_extract(data,'$.state') IN ('accepted','admitted') AND EXISTS(
                    SELECT 1 FROM channel_intake i WHERE i.account=?1 AND i.account_revision=?2
                      AND conversation_inputs.source_key='im:'||i.binding AND conversation_inputs.input_key=i.input)",
                params![old.id,old.revision],
            ).map_err(storage_error)?;
            revoke_queued(
                &tx,
                "r.account=?1 AND i.account_revision=?2",
                &old.id,
                old.revision,
            )?;
        }
        tx.commit().map_err(storage_error)
    }

    pub fn accept_channel_input(
        &self,
        account: &str,
        revision: u32,
        original: Value,
    ) -> Result<AcceptedInput, String> {
        let payload = serde_json::to_string(&original).map_err(storage_error)?;
        if payload.len() > MAX_EVENT_BYTES {
            return Err("Channel event exceeds the native evidence limit.".into());
        }
        let event: Inbound = serde_json::from_value(original)
            .map_err(|_| "Channel event uses an unsupported schema.")?;
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        let account = require_account(&tx, account, revision)?;
        event.validate(&account)?;
        let stored: Option<(String, String, String)> = tx.query_row(
            "SELECT binding,input,data FROM channel_intake WHERE account=?1 AND fingerprint=?2 AND provider_message=?3",
            params![account.id, account.fingerprint, event.message_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        ).optional().map_err(storage_error)?;
        if let Some((binding, message, original)) = stored {
            let prior: Inbound = serde_json::from_str(&original).map_err(storage_error)?;
            if !event.same_source(&prior) {
                return Err(
                    "Channel message identity already owns different source content.".into(),
                );
            }
            return Ok(AcceptedInput {
                binding,
                message,
                duplicate: true,
            });
        }
        let pending: u32 = tx
            .query_row(
                "SELECT count(*) FROM task_inputs t JOIN channel_routes r ON r.session=t.session
             WHERE r.account=?1 AND t.state IN ('pending','delivering')",
                [&account.id],
                |r| r.get(0),
            )
            .map_err(storage_error)?;
        if pending >= MAX_PENDING_DELIVERIES {
            return Err(
                "Channel intake is full. Review its pending conversations before retrying.".into(),
            );
        }
        let binding = binding_for(&tx, &account, &event)?;
        let message = hash(&[&event.message_id]);
        conversation::queue_channel_in_transaction(&tx, &binding, &message, &event.text)?;
        tx.execute(
            "INSERT INTO channel_intake VALUES(?1,?2,?3,?4,?5,?6,?7,?8)",
            params![
                account.id,
                account.fingerprint,
                account.revision,
                event.event_id,
                event.message_id,
                payload,
                binding.id,
                message,
            ],
        )
        .map_err(storage_error)?;
        tx.commit().map_err(storage_error)?;
        Ok(AcceptedInput {
            binding: binding.id,
            message,
            duplicate: false,
        })
    }
}

pub(super) fn check_source(
    connection: &Connection,
    binding: &str,
    message: &str,
) -> Result<(), String> {
    let is_current: bool = connection
        .query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM channel_routes WHERE binding=?1)
            OR EXISTS(SELECT 1 FROM channel_intake i JOIN channel_connectors a ON a.id=i.account
                      WHERE i.binding=?1 AND i.input=?2 AND a.revision=i.account_revision
                        AND a.fingerprint=i.fingerprint AND json_extract(a.data,'$.enabled')=1)",
            params![binding, message],
            |r| r.get(0),
        )
        .map_err(storage_error)?;
    if !is_current {
        return Err("Channel input belongs to a disabled or earlier account revision.".into());
    }
    Ok(())
}

pub(super) fn revoke_binding(
    tx: &Transaction<'_>,
    binding: &str,
    revision: u32,
) -> Result<(), String> {
    revoke_queued(
        tx,
        "r.binding=?1 AND json_extract(t.data,'$.origin.revision')=?2",
        binding,
        revision,
    )
}

pub(super) fn reset_context(tx: &Transaction<'_>, binding: &str) -> Result<(), String> {
    tx.execute("UPDATE channel_routes SET context_after=COALESCE((SELECT MAX(id) FROM messages WHERE session_id=channel_routes.session),0)
                WHERE binding=?1", [binding]).map_err(storage_error)?;
    Ok(())
}

pub(super) fn context_after(connection: &Connection, session: &str) -> Result<Option<i64>, String> {
    connection
        .query_row(
            "SELECT context_after FROM channel_routes WHERE session=?1",
            [session],
            |row| row.get(0),
        )
        .optional()
        .map_err(storage_error)
}

fn revoke_queued(
    tx: &Transaction<'_>,
    filter: &str,
    identity: &str,
    revision: u32,
) -> Result<(), String> {
    use dolores_core::harness_task::{InputEdit, TaskInput};
    let mut query = tx.prepare(&format!(
        "SELECT r.session,t.data FROM task_inputs t JOIN channel_routes r ON r.session=t.session
         JOIN channel_intake i ON i.binding=r.binding AND i.input=json_extract(t.data,'$.origin.message')
         WHERE t.state='pending' AND {filter}")) .map_err(storage_error)?;
    let rows = query
        .query_map(params![identity, revision], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })
        .map_err(storage_error)?
        .collect::<Result<Vec<_>, _>>()
        .map_err(storage_error)?;
    for (session, data) in rows {
        let input: TaskInput = serde_json::from_str(&data).map_err(storage_error)?;
        super::task_inputs::edit_in_transaction(
            tx,
            &session,
            &InputEdit::Cancel {
                id: input.id,
                revision: input.revision,
            },
            false,
        )?;
    }
    Ok(())
}

fn stop_deliveries(tx: &Transaction<'_>, account: &str, revision: u32) -> Result<(), String> {
    tx.execute("UPDATE channel_deliveries
                SET state=CASE WHEN state='sending' THEN 'uncertain' ELSE 'cancelled' END,
                    outcome=CASE WHEN state='sending' THEN 'connector-changed-during-send' ELSE 'connector-changed' END
                WHERE account=?1 AND account_revision=?2 AND state IN ('pending','sending')",
        params![account, revision],
    ).map_err(storage_error)?;
    Ok(())
}

pub(super) fn recover_deliveries(tx: &Transaction<'_>) -> Result<(), String> {
    tx.execute("UPDATE channel_deliveries SET state='uncertain',outcome='interrupted-send' WHERE state='sending'", [])
        .map_err(storage_error)?;
    tx.execute("UPDATE channel_deliveries SET state='cancelled',outcome='initiative-interrupted' WHERE state='pending' AND guard IS NOT NULL", [])
        .map_err(storage_error)?;
    Ok(())
}

pub(super) fn save_reply_intent(
    tx: &Transaction<'_>,
    lease: &Lease,
    reply: i64,
) -> Result<(), String> {
    let SourceIdentity::Im { binding, .. } = &lease.execution.source else {
        return Ok(());
    };
    let stored: Option<(String, String, u32)> = tx.query_row(
        "SELECT i.data,i.account,a.revision FROM channel_intake i JOIN channel_connectors a ON a.id=i.account
         WHERE i.binding=?1 AND i.input=?2 AND a.fingerprint=i.fingerprint
             AND a.revision=i.account_revision AND json_extract(a.data,'$.enabled')=1",
        params![binding, lease.input_key], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?)),
    ).optional().map_err(storage_error)?;
    let Some((data, account, revision)) = stored else {
        return Ok(());
    };
    let inbound: Inbound = serde_json::from_str(&data).map_err(storage_error)?;
    let text: String = tx
        .query_row(
            "SELECT content FROM messages WHERE id=?1 AND session_id=?2",
            params![reply, lease.execution.session],
            |row| row.get(0),
        )
        .map_err(storage_error)?;
    if text.trim().is_empty() {
        return Ok(());
    }
    let text = reply_excerpt(text);
    let intent = Intent {
        id: lease.execution.run.clone(),
        account,
        account_revision: revision,
        destination: Destination::Reply {
            route: inbound.reply,
        },
        text,
    };
    let pending: u32 = tx.query_row("SELECT count(*) FROM channel_deliveries WHERE account=?1 AND state IN ('pending','sending')",
        [&intent.account], |r| r.get(0),
    ).map_err(storage_error)?;
    let state = if pending < MAX_PENDING_DELIVERIES {
        "pending"
    } else {
        "refused"
    };
    let outcome = (state == "refused").then_some("outbox-full");
    tx.execute("INSERT INTO channel_deliveries(id,account,account_revision,session,binding,binding_revision,reply_message,intent,state,ready_at,outcome)
                VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)", params![intent.id, intent.account, intent.account_revision,
        lease.execution.session, binding, lease.binding_revision, reply, serde_json::to_string(&intent).map_err(storage_error)?,
        state, now(), outcome,
    ]).map_err(storage_error)?;
    Ok(())
}

fn reply_excerpt(text: String) -> String {
    const MAX_UNITS: usize = 4000;
    const SUFFIX: &str = "\n\nFull reply in Dolores.";
    if text.encode_utf16().count() <= MAX_UNITS {
        return text;
    }
    let mut units = 0;
    let prefix: String = text
        .chars()
        .take_while(|character| {
            units += character.len_utf16();
            units <= MAX_UNITS - SUFFIX.len()
        })
        .collect();
    format!("{}{SUFFIX}", prefix.trim_end())
}

impl SqliteStore {
    pub fn claim_channel_delivery(
        &self,
        account: &str,
        revision: u32,
        at: i64,
    ) -> Result<Option<Attempt>, String> {
        let mut connection = self.lock()?;
        let tx = connection
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .map_err(storage_error)?;
        require_account(&tx, account, revision)?;
        tx.execute("UPDATE channel_deliveries AS d SET state='cancelled',outcome='reply-source-changed'
                    WHERE d.account=?1 AND d.state='pending' AND (
                      (d.binding IS NOT NULL AND NOT EXISTS(SELECT 1 FROM channel_bindings b WHERE b.id=d.binding AND b.revision=d.binding_revision
                                 AND b.session=d.session AND json_extract(b.data,'$.enabled')=1))
                      OR NOT EXISTS(SELECT 1 FROM messages m WHERE m.id=d.reply_message AND m.session_id=d.session))", [account],
        ).map_err(storage_error)?;
        let next: Option<(String, u32, String, Option<String>)> = tx.query_row(
            "SELECT id,sequence,intent,guard FROM channel_deliveries WHERE account=?1 AND account_revision=?2 AND state='pending'
             AND ready_at<=?3 ORDER BY ready_at,id LIMIT 1", params![account, revision, at], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        ).optional().map_err(storage_error)?;
        let Some((id, previous, data, guard)) = next else {
            tx.commit().map_err(storage_error)?;
            return Ok(None);
        };
        if !guard_current(&tx, guard.as_deref(), at)? {
            tx.execute("UPDATE channel_deliveries SET state='cancelled',outcome='initiative-changed' WHERE id=?1", [&id]).map_err(storage_error)?;
            tx.commit().map_err(storage_error)?;
            return Ok(None);
        }
        let attempt = Attempt {
            sequence: previous + 1,
            intent: serde_json::from_str(&data).map_err(storage_error)?,
        };
        tx.execute(
            "UPDATE channel_deliveries SET state='sending',sequence=?1 WHERE id=?2",
            params![attempt.sequence, id],
        )
        .map_err(storage_error)?;
        tx.commit().map_err(storage_error)?;
        Ok(Some(attempt))
    }

    pub(super) fn check_channel_delivery(
        &self,
        account: &str,
        revision: u32,
        id: &str,
        sequence: u32,
        at: i64,
    ) -> Result<bool, String> {
        let connection = self.lock()?;
        require_account(&connection, account, revision)?;
        let guard: Option<Option<String>> = connection.query_row(
            "SELECT guard FROM channel_deliveries d WHERE id=?1 AND account=?2 AND account_revision=?3 AND sequence=?4 AND state='sending'
               AND EXISTS(SELECT 1 FROM messages WHERE id=d.reply_message AND session_id=d.session)
               AND (binding IS NULL OR EXISTS(SELECT 1 FROM channel_bindings WHERE id=d.binding AND revision=d.binding_revision
                     AND session=d.session AND json_extract(data,'$.enabled')=1))",
            params![id,account,revision,sequence], |row| row.get(0),
        ).optional().map_err(storage_error)?;
        guard
            .map(|guard| guard_current(&connection, guard.as_deref(), at))
            .transpose()
            .map(Option::unwrap_or_default)
    }

    pub fn settle_channel_delivery(
        &self,
        attempt: &Attempt,
        outcome: &DeliveryOutcome,
        at: i64,
    ) -> Result<bool, String> {
        let (state, ready) = match outcome {
            DeliveryOutcome::Accepted { .. } => ("accepted", at),
            DeliveryOutcome::Deferred { .. } if attempt.sequence < MAX_ATTEMPTS => (
                "pending",
                at.saturating_add(5_000 * 4_i64.pow(attempt.sequence.saturating_sub(1))),
            ),
            DeliveryOutcome::Deferred { .. } | DeliveryOutcome::Refused { .. } => ("refused", at),
            DeliveryOutcome::Cancelled { .. } => ("cancelled", at),
            DeliveryOutcome::Uncertain { .. } => ("uncertain", at),
        };
        let connection = self.lock()?;
        let changed = connection.execute("UPDATE channel_deliveries SET state=?1,ready_at=?2,outcome=?3
                        WHERE id=?4 AND account=?5 AND account_revision=?6 AND sequence=?7 AND state='sending'", params![
            state, ready, serde_json::to_string(outcome).map_err(storage_error)?, attempt.intent.id,
            attempt.intent.account, attempt.intent.account_revision, attempt.sequence,
        ]).map_err(storage_error)?;
        Ok(changed == 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dolores_core::{ContextSummary, SessionStore, TurnMetadata};
    use serde_json::json;

    fn connector() -> Account {
        Account {
            id: "fixture-account".into(),
            revision: 1,
            installation: "fixture-installation".into(),
            installation_revision: 1,
            channel: "feishu".into(),
            bot_id: "fixture-bot".into(),
            fingerprint: "a".repeat(64),
            tenant: "fixture-tenant".into(),
            enabled: true,
            allow_groups: true,
        }
    }

    fn event(account: &Account, id: &str, kind: &str, actor: &str) -> Value {
        json!({"version": 1, "channel": account.channel, "botId": account.bot_id,
            "fingerprint": account.fingerprint, "eventId": format!("event-{id}"),
            "messageId": id, "actor": {"kind": "user", "id": actor},
            "conversation": {"kind": kind, "id": "fixture-chat"}, "mentionedAccount": true,
            "at": "2026-11-24T00:00:00Z", "text": "hello",
            "reply": {"messageId": id, "conversationId": "fixture-chat", "actorId": actor,
                "parentId": "quoted-message", "threadId": "fixture-topic"}})
    }

    fn accept(
        store: &SqliteStore,
        account: &Account,
        event: Value,
    ) -> Result<AcceptedInput, String> {
        store.accept_channel_input(&account.id, account.revision, event)
    }

    #[test]
    fn channel_intake_is_atomic_and_isolates_principal_audience_and_account() {
        let (_dir, store, _, _) = crate::conversation_tests::fixture();
        let mut account = connector();
        store.save_channel_account(&account, None).unwrap();
        let original = event(&account, "message-2", "dm", "user");
        store.lock().unwrap().execute_batch("CREATE TRIGGER fail_intake BEFORE INSERT ON channel_intake BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
        assert!(accept(&store, &account, original.clone()).is_err());
        assert!(
            store
                .lock()
                .unwrap()
                .query_row("SELECT count(*) FROM channel_routes", [], |r| r
                    .get::<_, u32>(0))
                .unwrap()
                == 0
        );
        store
            .lock()
            .unwrap()
            .execute_batch("DROP TRIGGER fail_intake")
            .unwrap();

        let first = accept(&store, &account, original.clone()).unwrap();
        let older = accept(&store, &account, event(&account, "message-1", "dm", "user")).unwrap();
        assert_eq!(first.binding, older.binding);
        let mut replay = original;
        replay["eventId"] = json!("redelivery");
        assert!(accept(&store, &account, replay.clone()).unwrap().duplicate);
        replay["text"] = json!("changed content");
        assert!(accept(&store, &account, replay).is_err());

        let group = accept(
            &store,
            &account,
            event(&account, "message-3", "group", "user"),
        )
        .unwrap();
        let other = accept(
            &store,
            &account,
            event(&account, "message-4", "dm", "other-user"),
        )
        .unwrap();
        let private = store.channel_binding(&first.binding).unwrap().unwrap();
        for isolated in [group, other] {
            let binding = store.channel_binding(&isolated.binding).unwrap().unwrap();
            assert_ne!(binding.session, private.session);
            assert_ne!(binding.memory_scope, private.memory_scope);
        }
        let queued = store.task_inputs(&private.session).unwrap();
        assert_eq!(queued.entries.len(), 2);
        assert_eq!(
            queued.entries[0].origin.as_ref().unwrap().message,
            first.message
        );
        assert_eq!(
            queued.entries[1].origin.as_ref().unwrap().message,
            older.message
        );

        account.id = "another-account".into();
        account.fingerprint = "b".repeat(64);
        store.save_channel_account(&account, None).unwrap();
        let cross = accept(&store, &account, event(&account, "message-2", "dm", "user")).unwrap();
        assert_ne!(cross.binding, first.binding);
    }

    #[test]
    fn channel_reply_intent_commits_with_result_and_recovers_uncertain_delivery() {
        let (_dir, store, mut lease, mut run) = crate::conversation_tests::fixture();
        let mut account = connector();
        store.save_channel_account(&account, None).unwrap();
        let original = event(&account, "message", "dm", "user");
        let intake = accept(&store, &account, original.clone()).unwrap();
        let binding = store.channel_binding(&intake.binding).unwrap().unwrap();
        run.thread = binding.session.clone();
        lease.execution.session = binding.session.clone();
        lease.execution.source = binding.source(intake.message.clone());
        lease.execution.memory_scope = binding.memory_scope.clone();
        lease.binding_revision = Some(binding.revision);
        lease.source_key = format!("im:{}", binding.id);
        lease.input_key = intake.message;
        let metadata = TurnMetadata {
            model: "fixture".into(),
            usage: None,
            context: ContextSummary::from_messages(&[], Some(0)),
            request_settings: None,
            agent: None,
            paused: None,
        };
        store.begin_conversation_run(&run, &lease).unwrap();
        store.admit_conversation(&lease).unwrap();
        store.lock().unwrap().execute_batch("CREATE TRIGGER fail_outbox BEFORE INSERT ON channel_deliveries BEGIN SELECT RAISE(ABORT,'fixture'); END;").unwrap();
        assert!(store
            .commit_conversation_turn(&lease, "hello", "saved reply", &metadata, None, false)
            .is_err());
        assert!(store.messages(&binding.session).unwrap().is_empty());
        store
            .lock()
            .unwrap()
            .execute_batch("DROP TRIGGER fail_outbox")
            .unwrap();
        store
            .commit_conversation_turn(&lease, "hello", "saved reply", &metadata, None, false)
            .unwrap();
        assert!(store.claim_conversation_learning(&lease).unwrap());
        assert!(!store.claim_conversation_learning(&lease).unwrap());
        assert!(
            accept(&store, &account, original.clone())
                .unwrap()
                .duplicate
        );

        let time = now() + 1;
        let first = store
            .claim_channel_delivery(&account.id, 1, time)
            .unwrap()
            .unwrap();
        assert_eq!(first.sequence, 1);
        assert_eq!(first.intent.text, "saved reply");
        assert_eq!(
            serde_json::to_value(&first.intent.destination).unwrap()["route"],
            original["reply"]
        );
        let deferred = DeliveryOutcome::Deferred {
            reason: "channel-unavailable".into(),
        };
        assert!(store
            .settle_channel_delivery(&first, &deferred, time)
            .unwrap());
        assert!(store
            .claim_channel_delivery(&account.id, 1, time)
            .unwrap()
            .is_none());
        let second = store
            .claim_channel_delivery(&account.id, 1, time + 5000)
            .unwrap()
            .unwrap();
        assert_eq!(second.sequence, 2);
        assert_eq!(second.intent, first.intent);
        assert!(!store
            .settle_channel_delivery(&first, &deferred, time)
            .unwrap());
        store.recover_conversations().unwrap();
        assert!(!store
            .settle_channel_delivery(&second, &deferred, time)
            .unwrap());
        assert!(store
            .claim_channel_delivery(&account.id, 1, time + 90_000)
            .unwrap()
            .is_none());
        let state: String = store
            .lock()
            .unwrap()
            .query_row(
                "SELECT state FROM channel_deliveries WHERE id=?1",
                [&second.intent.id],
                |r| r.get(0),
            )
            .unwrap();
        assert_eq!(state, "uncertain");

        account.enabled = false;
        account.revision = 2;
        store.save_channel_account(&account, Some(1)).unwrap();
        assert!(accept(&store, &account, original).is_err());
        assert!(store.claim_channel_delivery(&account.id, 1, time).is_err());
        assert_eq!(store.messages(&binding.session).unwrap().len(), 2);
    }

    #[test]
    fn initiative_delivery_rechecks_destination_policy_source_and_restart() {
        use dolores_core::companionship::{CompanionCandidate, CompanionSource, EXPIRY};
        use dolores_core::{MemoryDraft, MemoryOrigin};
        let time = 1_700_000_000;
        for changed in [
            "none", "mute", "snooze", "forget", "target", "expiry", "restart",
        ] {
            let (_dir, store, _, _) = crate::conversation_tests::fixture();
            let account = connector();
            store.save_channel_account(&account, None).unwrap();
            let input = accept(
                &store,
                &account,
                event(&account, "initiative", "dm", "user"),
            )
            .unwrap();
            let binding = store.channel_binding(&input.binding).unwrap().unwrap();
            let target = DeliveryTarget {
                account: account.id.clone(),
                account_revision: 1,
                binding: binding.id.clone(),
                binding_revision: binding.revision,
                session: binding.session.clone(),
                target_id: "checked-target".into(),
                target_digest: "1".repeat(64),
            };
            let route = store
                .set_channel_companion_route(Some(target.clone()), 0)
                .unwrap();
            let mut state = store.companion_state().unwrap();
            state.policy.enabled = true;
            state.policy.model = "fixture".into();
            state.policy.start = 0;
            state.policy.end = 1439;
            state.next_opportunity = Some(time);
            store.save_companion_state(&state, state.revision).unwrap();
            let p = store.automatic_memory_policy().unwrap();
            store.set_automatic_memory_policy(true, p.revision).unwrap();
            let text = "I prefer short written examples.";
            store
                .commit_turn(&binding.session, text, "Saved fixture answer")
                .unwrap();
            let source = store
                .memory_source_messages(&binding.session)
                .unwrap()
                .items
                .remove(0);
            let memory = store
                .save_channel_memory(
                    &binding.session,
                    &MemoryDraft {
                        id: "fixture-memory".into(),
                        revision: None,
                        title: "Preference: examples".into(),
                        text: text.into(),
                        enabled: true,
                        origin: Some(MemoryOrigin {
                            session: binding.session.clone(),
                            message_id: source.message_id,
                            quote: text.into(),
                            model: "fixture".into(),
                            reviewed_at: time,
                        }),
                    },
                    Some(std::slice::from_ref(&source)),
                )
                .unwrap();
            let candidate = CompanionCandidate {
                id: "initiative-fixture".into(),
                policy_revision: state.policy.revision,
                created: time,
                expires: time + EXPIRY,
                workspace: Default::default(),
                kind: "memory".into(),
                body: text.into(),
                citation: None,
                channel: Some(route.clone()),
                source: Some(CompanionSource {
                    root: Some(format!("@channel:{}", binding.id)),
                    memory: memory.id.clone(),
                    signature: serde_json::to_string(&memory).unwrap(),
                    session: binding.session.clone(),
                    message_id: source.message_id,
                    quote: text.into(),
                    kind: "memory".into(),
                }),
            };
            assert!(store
                .claim_companion(time, true, false, 0, candidate.clone())
                .unwrap()
                .is_some());
            assert!(store
                .finish_companion(
                    &candidate.id,
                    Some("Would a short example help today?"),
                    None,
                    None,
                    time + 1,
                    true,
                    false
                )
                .unwrap()
                .is_some());
            store
                .lock()
                .unwrap()
                .execute("UPDATE channel_deliveries SET ready_at=?1", [time * 1000])
                .unwrap();
            match changed {
                "mute" | "snooze" => {
                    let mut state = store.companion_state().unwrap();
                    if changed == "mute" {
                        state.policy.enabled = false;
                    } else {
                        state.snooze_until = time + 60;
                    }
                    store.save_companion_state(&state, state.revision).unwrap();
                }
                "forget" => store
                    .delete_channel_memory(&binding.session, &memory.id, memory.revision)
                    .unwrap(),
                "target" => {
                    store
                        .set_channel_companion_route(None, route.revision)
                        .unwrap();
                }
                "restart" => {
                    store.recover_conversations().unwrap();
                }
                _ => {}
            }
            let at = if changed == "expiry" {
                candidate.expires * 1000
            } else {
                (time + 2) * 1000
            };
            let send = store.claim_channel_delivery(&account.id, 1, at).unwrap();
            if changed == "none" {
                let attempt = send.unwrap();
                assert_eq!(
                    attempt.intent.destination,
                    Destination::Send {
                        target_id: target.target_id,
                        target_digest: target.target_digest
                    }
                );
                assert!(store
                    .settle_channel_delivery(
                        &attempt,
                        &DeliveryOutcome::Accepted { message_id: None },
                        at
                    )
                    .unwrap());
            } else {
                assert!(send.is_none(), "{changed}");
                let state: String = store
                    .lock()
                    .unwrap()
                    .query_row(
                        "SELECT state FROM channel_deliveries WHERE id=?1",
                        [&candidate.id],
                        |r| r.get(0),
                    )
                    .unwrap();
                assert_eq!(state, "cancelled", "{changed}");
            }
        }
    }

    #[test]
    fn scheduled_result_uses_pinned_destination_and_rechecks_quiet_hours() {
        use dolores_core::scheduling::{ScheduleRule, ScheduledTask};
        let time = 1_700_000_000;
        for changed in ["none", "target", "quiet"] {
            let (_dir, store, mut lease, run) = crate::conversation_tests::fixture();
            let account = connector();
            store.save_channel_account(&account, None).unwrap();
            let input = accept(
                &store,
                &account,
                event(&account, "target", "dm", "private-user"),
            )
            .unwrap();
            let binding = store.channel_binding(&input.binding).unwrap().unwrap();
            let task = ScheduledTask {
                id: "fixture-schedule".into(),
                revision: 1,
                source_session: run.thread.clone(),
                source_key: "fixture-source".into(),
                title: "Report".into(),
                prompt: run.input.clone(),
                workspace: Default::default(),
                rule: ScheduleRule {
                    kind: "daily".into(),
                    time: "22:13".into(),
                    date: None,
                    weekdays: vec![],
                    zone: "UTC".into(),
                },
                next_due: Some(time),
                paused: false,
                deleted: false,
                preferences: Default::default(),
                skill: None,
                hooks: None,
                effective: dolores_core::inspect_settings(Default::default(), "fixture", None, &[])
                    .unwrap(),
            };
            store.save_scheduled_task(&task, None).unwrap();
            let target = DeliveryTarget {
                account: account.id.clone(),
                account_revision: 1,
                binding: binding.id,
                binding_revision: binding.revision,
                session: binding.session,
                target_id: "checked-target".into(),
                target_digest: "a".repeat(64),
            };
            let route = store
                .save_scheduled_channel_route(&task.id, 1, 0, Some(target))
                .unwrap();
            let occurrence = store
                .claim_scheduled_occurrence(&task.id, 1, time, false)
                .unwrap()
                .unwrap();
            assert_eq!(occurrence.state, "claimed");
            let mut state = store.companion_state().unwrap();
            state.policy.start = 0;
            state.policy.end = if changed == "quiet" { 720 } else { 1439 };
            store.save_companion_state(&state, state.revision).unwrap();
            lease.execution.source = SourceIdentity::Schedule {
                schedule: task.id.clone(),
                revision: 1,
            };
            lease.source_key = format!("schedule:{}", task.id);
            lease.input_key = occurrence.id;
            let metadata = TurnMetadata {
                model: "fixture".into(),
                usage: None,
                context: ContextSummary::from_messages(&[], Some(0)),
                request_settings: None,
                agent: None,
                paused: None,
            };
            store.begin_conversation_run(&run, &lease).unwrap();
            store.admit_conversation(&lease).unwrap();
            store
                .commit_conversation_turn(
                    &lease,
                    "hello",
                    "Saved scheduled result",
                    &metadata,
                    None,
                    false,
                )
                .unwrap();
            store
                .lock()
                .unwrap()
                .execute("UPDATE channel_deliveries SET ready_at=?1", [time * 1000])
                .unwrap();
            if changed == "target" {
                store
                    .save_scheduled_channel_route(&task.id, 2, route.revision, None)
                    .unwrap();
            }
            let delivery = store
                .claim_channel_delivery(&account.id, 1, time * 1000)
                .unwrap();
            if changed == "none" {
                let delivery = delivery.unwrap();
                assert_eq!(delivery.intent.text, "Saved scheduled result");
                assert!(store
                    .channel_delivery_current(&account.id, 1, &delivery.intent.id, 1, time * 1000)
                    .unwrap());
            } else {
                assert!(delivery.is_none(), "{changed}");
            }
            assert_eq!(store.messages(&run.thread).unwrap().len(), 2);
        }
    }
}
