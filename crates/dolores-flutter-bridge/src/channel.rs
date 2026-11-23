//! The text connector admits durable inputs through the ordinary native turn
//! port. SDK delivery is a separate operation owned by the listener.
use super::{conversation_ports, Engine};
use dolores_core::channel::{Account, Attempt, DeliveryOutcome, PendingInput};
use serde_json::{json, Value};
use std::time::{SystemTime, UNIX_EPOCH};
use tokio_util::sync::CancellationToken;

pub(super) struct Connector<'a> {
    engine: &'a Engine,
    account: Account,
    lifetime: CancellationToken,
}

impl<'a> Connector<'a> {
    pub(super) fn new(engine: &'a Engine, account: Account, lifetime: CancellationToken) -> Self {
        Self {
            engine,
            account,
            lifetime,
        }
    }

    pub(super) fn accept(&self, event: Value, call: &CancellationToken) -> Result<Value, String> {
        if self.lifetime.is_cancelled() || call.is_cancelled() {
            return Err("Channel listener stopped before accepting the message.".into());
        }
        if let Some(run) = event["text"]
            .as_str()
            .and_then(|text| text.strip_prefix("/stop "))
            .map(str::to_owned)
        {
            uuid::Uuid::parse_str(&run).map_err(|_| {
                "Use /stop with the native turn ID and reply to the original message."
            })?;
            let work = self.engine.store.accept_channel_stop(
                &self.account.id,
                self.account.revision,
                event,
                &run,
            )?;
            if let Some(work) = work {
                self.engine
                    .conversation_client(&work.binding, work.revision)?
                    .call(conversation_ports::Request::Cancel {
                        message: work.message,
                    })?;
            }
            return Ok(json!({"accepted":true}));
        }
        let input = self.engine.store.accept_channel_input(
            &self.account.id,
            self.account.revision,
            event,
        )?;
        Ok(json!({"accepted":true,"input":input}))
    }

    #[cfg(windows)]
    pub(super) fn matches_request(&self, payload: &Value) -> bool {
        payload["account"].as_str() == Some(self.account.id.as_str())
            && payload["revision"].as_u64() == Some(self.account.revision.into())
    }

    #[cfg(windows)]
    pub(super) fn service(
        &self,
        operation: &str,
        payload: &Value,
        cancel: &CancellationToken,
    ) -> Result<Value, String> {
        if !self.matches_request(payload)
            || cancel.is_cancelled()
            || self.lifetime.is_cancelled()
            || !self
                .engine
                .store
                .channel_accounts()?
                .contains(&self.account)
        {
            return Err("This channel service no longer owns the account revision.".into());
        }
        match operation {
            "native.channel.accept" => self.accept(payload["event"].clone(), cancel),
            "native.channel.canSend" => {
                let id = payload["id"]
                    .as_str()
                    .ok_or("Delivery attempt is missing.")?;
                let sequence = payload["sequence"]
                    .as_u64()
                    .and_then(|sequence| u32::try_from(sequence).ok())
                    .ok_or("Delivery attempt revision is missing.")?;
                Ok(json!(self.engine.store.channel_delivery_current(
                    &self.account.id,
                    self.account.revision,
                    id,
                    sequence,
                    now()
                )?))
            }
            "native.channel.credentials" => {
                if payload["ref"] != "DOLORES_FEISHU_APP_SECRET" {
                    return Err("Credential reference is outside this connector.".into());
                }
                let key = credential_key(&self.account.id);
                let value = self.engine.mcp_credentials.read(&key)?;
                match payload["operation"].as_str() {
                    Some("resolve") => {
                        Ok(value
                            .map_or(Value::Null, |value| json!({"value":value,"source":"store"})))
                    }
                    Some("describe") => Ok(json!({"configured":value.is_some(),"source":"store"})),
                    _ => Err("Change connector credentials in Dolores.".into()),
                }
            }
            "native.channel.gateway" => {
                match (payload["namespace"].as_str(), payload["method"].as_str()) {
                    (Some("sessions" | "workspaces"), Some("list")) => Ok(json!([])),
                    _ => Err(
                        "Standalone DSH session operations are unavailable on this connector."
                            .into(),
                    ),
                }
            }
            _ => Err("Unknown native channel service operation.".into()),
        }
    }

    pub(super) fn next_input(&self) -> Result<Option<PendingInput>, String> {
        if self.lifetime.is_cancelled() {
            return Ok(None);
        }
        let pending = self
            .engine
            .store
            .pending_channel_inputs(&self.account.id, self.account.revision)?;
        let active = self
            .engine
            .active
            .lock()
            .map_err(|_| "Conversation state unavailable.")?;
        Ok(pending
            .into_iter()
            .find(|input| !active.has_session(&input.session)))
    }

    pub(super) fn start(&self, input: &PendingInput) -> Result<Value, String> {
        if self.lifetime.is_cancelled() {
            return Err("Channel listener stopped before starting a turn.".into());
        }
        self.engine
            .conversation_client(&input.binding, input.revision)?
            .call(conversation_ports::Request::StartQueued {
                message: input.message.clone(),
            })
    }

    pub(super) fn poll(&self, input: &PendingInput) -> Result<Value, String> {
        self.engine
            .conversation_client(&input.binding, input.revision)?
            .call(conversation_ports::Request::Poll {
                message: input.message.clone(),
            })
    }

    #[cfg(windows)]
    pub(super) fn stop(&self, input: &PendingInput) {
        if let Ok(active) = self.engine.active.lock() {
            let receipt = self
                .engine
                .store
                .conversation_receipt(&format!("im:{}", input.binding), &input.message);
            if let (Ok(Some(receipt)), Some(id)) = (receipt, active.client_id(&input.session)) {
                if active.input_run(id) == Some(receipt.lease.execution.run.as_str()) {
                    active.cancel_session(&input.session);
                }
            }
        }
    }

    pub(super) fn claim_delivery(&self) -> Result<Option<Attempt>, String> {
        if self.lifetime.is_cancelled() {
            return Ok(None);
        }
        self.engine
            .store
            .claim_channel_delivery(&self.account.id, self.account.revision, now())
    }

    pub(super) fn settle_delivery(
        &self,
        attempt: &Attempt,
        outcome: &DeliveryOutcome,
    ) -> Result<bool, String> {
        self.engine
            .store
            .settle_channel_delivery(attempt, outcome, now())
    }

    #[cfg(windows)]
    pub(super) fn due_companion(
        &self,
    ) -> Result<Option<dolores_core::channel::CompanionRoute>, String> {
        let route = self.engine.store.channel_companion_route()?;
        if route.target.as_ref().is_none_or(|target| {
            target.account != self.account.id || target.account_revision != self.account.revision
        }) || !self.engine.store.companion_state()?.policy.enabled
        {
            return Ok(None);
        }
        Ok(Some(route))
    }

    #[cfg(windows)]
    pub(super) fn companion_tick(
        &self,
        route: dolores_core::channel::CompanionRoute,
    ) -> Result<(), String> {
        self.engine
            .companion_tick_channel(route, self.lifetime.clone())
    }
}

#[cfg(windows)]
fn credential_key(account: &str) -> String {
    format!("channel-{account}")
}

#[cfg(windows)]
pub(super) fn profile_path(
    engine: &Engine,
    account: &Account,
) -> Result<std::path::PathBuf, String> {
    if uuid::Uuid::parse_str(&account.id).is_err() {
        return Err("Connector profile identity is invalid.".into());
    }
    Ok(engine
        .plugin_profile()?
        .join("channel-hosts")
        .join(&account.id))
}

#[cfg(windows)]
fn fingerprint(domain: &str, app_id: &str, bot_open_id: &str) -> Result<String, String> {
    use serde::Serialize;
    use sha2::{Digest, Sha256};
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Identity<'a> {
        provider: &'static str,
        domain: &'a str,
        app_id: &'a str,
        bot_open_id: &'a str,
    }
    let bytes = serde_json::to_vec(&Identity {
        provider: "feishu",
        domain,
        app_id,
        bot_open_id,
    })
    .map_err(|_| "Could not encode Feishu/Lark account identity.")?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

#[cfg(windows)]
pub(super) fn validate_profile(home: &std::path::Path, account: &Account) -> Result<(), String> {
    use std::{fs, io::Read, os::windows::fs::MetadataExt};
    let root = home.join("integrations/dsh-feishu");
    let config = root.join("config.json");
    for path in [
        home.parent()
            .ok_or("Connector profile location is unavailable.")?,
        home,
        root.parent()
            .ok_or("Connector profile location is unavailable.")?,
        &root,
        &config,
    ] {
        let info =
            fs::symlink_metadata(path).map_err(|_| "The connector profile is unavailable.")?;
        if info.file_attributes() & 0x400 != 0 {
            return Err("The connector profile must use local, unredirected paths.".into());
        }
    }
    let mut bytes = Vec::new();
    fs::File::open(config)
        .map_err(|_| "The connector configuration is unavailable.")?
        .take(64 * 1024 + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Could not read the connector configuration.")?;
    if bytes.len() > 64 * 1024 {
        return Err("Connector configuration exceeds its limit.".into());
    }
    let doc: Value =
        serde_json::from_slice(&bytes).map_err(|_| "Connector configuration is invalid.")?;
    let bot = match doc["bots"].as_array().map(Vec::as_slice) {
        Some([bot]) if doc["version"] == 2 => bot,
        _ => return Err("The connector configuration must have one reviewed account.".into()),
    };
    let domain = bot["domain"]
        .as_str()
        .filter(|domain| matches!(*domain, "feishu" | "lark"));
    let actual = match (domain, bot["appId"].as_str(), bot["botOpenId"].as_str()) {
        (Some(domain), Some(app_id), Some(bot_id)) => fingerprint(domain, app_id, bot_id)?,
        _ => return Err("Connector profile is missing the reviewed account identity.".into()),
    };
    if bot["id"] != account.bot_id
        || bot["consumerMode"] != "external-consumer"
        || bot["secretRef"] != "DOLORES_FEISHU_APP_SECRET"
        || actual != account.fingerprint
    {
        return Err(
            "Connector profile changed. Review its account and exclusive intake mode.".into(),
        );
    }
    Ok(())
}

impl Engine {
    pub(super) fn channel_share_profile_memory(
        &self,
        id: &str,
        revision: u32,
        share: bool,
    ) -> Result<(), String> {
        use dolores_core::conversation::{Audience, MemoryKind};
        let mut binding = self
            .store
            .channel_binding(id)?
            .ok_or("Channel binding is unavailable.")?;
        if binding.revision != revision
            || !self.store.owns_channel_binding(&binding)?
            || binding.audience != Audience::Private
        {
            return Err(
                "Review the current verified private conversation before changing memory sharing."
                    .into(),
            );
        }
        let scope = if share { "local-profile" } else { id };
        if binding.memory_scope.id == scope {
            return Ok(());
        }
        binding.revision = revision
            .checked_add(1)
            .ok_or("Channel binding revision exhausted.")?;
        binding.memory_scope.kind = MemoryKind::Private;
        binding.memory_scope.id = scope.into();
        self.set_conversation_binding(&binding, Some(revision))
    }
}

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

#[cfg(windows)]
pub(super) mod settings;
#[cfg(test)]
mod tests;
