use super::{credential_key, fingerprint, profile_path, validate_profile, Account, Engine};
use crate::Command;
use dolores_core::{channel::DeliveryTarget, conversation::Audience, plugin_bundles::Ecosystem};
use serde::Deserialize;
use serde_json::{json, Value};
use std::{fs, io::Write, os::windows::fs::MetadataExt};

#[derive(Deserialize)]
#[serde(
    tag = "action",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum Request {
    List,
    Create {
        installation: String,
        revision: u32,
        config: Feishu,
    },
    SetEnabled {
        account: String,
        revision: u32,
        enabled: bool,
    },
    Unlink {
        account: String,
        revision: u32,
    },
    ReplaceSecret {
        account: String,
        revision: u32,
        secret: String,
    },
    ShareMemory {
        binding: String,
        revision: u32,
        enabled: bool,
    },
    Conversation {
        session: String,
    },
    Stop {
        session: String,
        run: String,
    },
    Answer {
        session: String,
        run: String,
        call: String,
        answers: Vec<String>,
    },
    CompanionDestination {
        session: Option<String>,
        binding_revision: Option<u32>,
        revision: u32,
    },
    ScheduledDestinations {
        task: String,
    },
    ScheduledDestination {
        task: String,
        task_revision: u32,
        session: Option<String>,
        binding_revision: Option<u32>,
        revision: u32,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Feishu {
    domain: String,
    app_id: String,
    bot_open_id: String,
    owner_open_id: String,
    secret: String,
    #[serde(default)]
    allow_groups: bool,
}

impl Engine {
    pub(crate) fn channel_settings(&self, request: Request) -> Result<Value, String> {
        match request {
            Request::List => {
                let accounts = self.store.channel_accounts()?;
                let items: Vec<_> = accounts
                    .into_iter()
                    .map(|account| {
                        let listener = self.dsh_service_status(&account.installation);
                    let has_credential = self.mcp_credentials.read(&credential_key(&account.id)).ok().flatten().is_some();
                    json!({"account":account,"listener":listener,"hasCredential":has_credential})
                    })
                    .collect();
                Ok(json!({"items":items}))
            }
            Request::Create {
                installation,
                revision,
                config,
            } => self.create_channel(&installation, revision, config),
            Request::SetEnabled {
                account,
                revision,
                enabled,
            } => {
                let _management = self
                    .plugin_management
                    .lock()
                    .map_err(|_| "Plugin management unavailable.")?;
                let mut record = self
                    .store
                    .channel_accounts()?
                    .into_iter()
                    .find(|value| value.id == account && value.revision == revision)
                    .ok_or("Channel connector changed. Refresh Channel settings.")?;
                if enabled != record.enabled {
                    record.enabled = enabled;
                    record.revision = revision
                        .checked_add(1)
                        .ok_or("Channel connector revision exhausted.")?;
                    if enabled {
                        validate_profile(&profile_path(self, &record)?, &record)?;
                        if self
                            .mcp_credentials
                            .read(&credential_key(&record.id))?
                            .is_none()
                        {
                            return Err("The connector credential is unavailable.".into());
                        }
                    }
                    self.store.save_channel_account(&record, Some(revision))?;
                    if !enabled {
                        self.stop_stale_dsh_services(&record.installation)?;
                    }
                }
                Ok(json!(record))
            }
            Request::Unlink { account, revision } => {
                let _management = self
                    .plugin_management
                    .lock()
                    .map_err(|_| "Plugin management unavailable.")?;
                let mut record = self.reviewed_account(&account, revision)?;
                if record.enabled {
                    record.enabled = false;
                    record.revision = revision
                        .checked_add(1)
                        .ok_or("Channel account revision exhausted.")?;
                    self.store.save_channel_account(&record, Some(revision))?;
                }
                self.store
                    .clear_channel_memory_links(&account, record.revision)?;
                let stopped = self.stop_stale_dsh_services(&record.installation);
                self.mcp_credentials
                    .delete(&credential_key(&account))
                    .map_err(|_| {
                        "The connector is disabled. Try unlinking again to remove its app secret."
                    })?;
                stopped?;
                Ok(json!(record))
            }
            Request::ReplaceSecret {
                account,
                revision,
                secret,
            } => {
                let _management = self
                    .plugin_management
                    .lock()
                    .map_err(|_| "Plugin management unavailable.")?;
                let record = self.reviewed_account(&account, revision)?;
                if record.enabled || !valid_secret(&secret) {
                    return Err(
                        "Disable the connector and enter a valid replacement app secret.".into(),
                    );
                }
                self.mcp_credentials
                    .write(&credential_key(&account), &secret)?;
                Ok(json!({"saved":true}))
            }
            Request::ShareMemory {
                binding,
                revision,
                enabled,
            } => {
                self.channel_share_profile_memory(&binding, revision, enabled)?;
                Ok(json!(self.store.channel_binding(&binding)?))
            }
            Request::Conversation { session } => self.channel_conversation(&session),
            Request::Stop { session, run } => {
                let id = self.channel_run_id(&session, &run)?;
                self.call(Command::Cancel { id })
            }
            Request::Answer {
                session,
                run,
                call,
                answers,
            } => {
                let id = self.channel_run_id(&session, &run)?;
                self.call(Command::AnswerQuestion {
                    id,
                    call_id: call,
                    answers,
                })
            }
            Request::CompanionDestination {
                session,
                binding_revision,
                revision,
            } => {
                let target = session
                    .as_deref()
                    .map(|session| self.checked_target(session, binding_revision))
                    .transpose()?;
                let route = self.store.set_channel_companion_route(target, revision)?;
                self.companion.stop();
                Ok(json!(route))
            }
            Request::ScheduledDestinations { task } => {
                Ok(json!({"route":self.store.scheduled_channel_route(&task)?,
                "items":self.store.private_channel_destinations()?}))
            }
            Request::ScheduledDestination {
                task,
                task_revision,
                session,
                binding_revision,
                revision,
            } => {
                let target = session
                    .as_deref()
                    .map(|session| self.checked_target(session, binding_revision))
                    .transpose()?;
                Ok(json!(self.store.save_scheduled_channel_route(
                    &task,
                    task_revision,
                    revision,
                    target
                )?))
            }
        }
    }

    fn reviewed_account(&self, id: &str, revision: u32) -> Result<Account, String> {
        self.store
            .channel_accounts()?
            .into_iter()
            .find(|value| value.id == id && value.revision == revision)
            .ok_or_else(|| "Channel connector changed. Refresh Channel settings.".into())
    }

    fn checked_target(
        &self,
        session: &str,
        binding_revision: Option<u32>,
    ) -> Result<DeliveryTarget, String> {
        let view = self
            .store
            .channel_session_details(session)?
            .ok_or("Choose a verified private channel conversation.")?;
        let binding: dolores_core::conversation::ChannelBinding =
            serde_json::from_value(view["binding"].clone())
                .map_err(|_| "Channel binding is unavailable.")?;
        let account: Account = serde_json::from_value(view["account"].clone())
            .map_err(|_| "Channel account is unavailable.")?;
        if binding.audience != Audience::Private
            || Some(binding.revision) != binding_revision
            || !self.store.owns_channel_binding(&binding)?
        {
            return Err("Review the current verified private conversation before selecting its destination.".into());
        }
        let target_id = format!("dolores-{}", binding.id);
        let reply = self.register_channel_target(&account, &target_id, &binding.principal)?;
        let digest = reply["digest"]
            .as_str()
            .filter(|digest| dolores_core::channel::is_digest(digest))
            .ok_or("The channel did not verify this destination.")?;
        if reply["id"] != target_id {
            return Err("The channel destination changed. Refresh and review it.".into());
        }
        Ok(DeliveryTarget {
            account: account.id,
            account_revision: account.revision,
            binding: binding.id,
            binding_revision: binding.revision,
            session: binding.session,
            target_id,
            target_digest: digest.into(),
        })
    }

    fn channel_conversation(&self, session: &str) -> Result<Value, String> {
        let Some(mut view) = self.store.channel_session_details(session)? else {
            return Ok(Value::Null);
        };
        view["companionRoute"] = json!(self.store.channel_companion_route()?);
        let active = self
            .active
            .lock()
            .map_err(|_| "Conversation state unavailable.")?;
        if let Some(id) = active.client_id(session) {
            if let Some(run) = active.input_run(id) {
                view["run"] = json!(run);
            }
            if let Some(run) = active.get(id) {
                let approvals = run
                    .approvals
                    .lock()
                    .map_err(|_| "Conversation decision unavailable.")?;
                if let Some(pending) = approvals.as_ref() {
                    if let crate::approval::PendingReply::Question { questions, .. } =
                        &pending.reply
                    {
                        view["question"] =
                            json!({"call":pending.call_id,"questions":questions.questions});
                    }
                }
            }
        }
        Ok(view)
    }

    fn channel_run_id(&self, session: &str, run: &str) -> Result<u64, String> {
        if !self.store.is_channel_session(session)? {
            return Err("This is not a channel conversation.".into());
        }
        let active = self
            .active
            .lock()
            .map_err(|_| "Conversation state unavailable.")?;
        active
            .client_id(session)
            .filter(|id| active.input_run(*id) == Some(run))
            .ok_or_else(|| "The channel turn changed. Refresh its conversation details.".into())
    }

    fn create_channel(
        &self,
        installation: &str,
        revision: u32,
        config: Feishu,
    ) -> Result<Value, String> {
        let _management = self
            .plugin_management
            .lock()
            .map_err(|_| "Plugin management unavailable.")?;
        let plugin = self
            .store
            .plugin_installation(installation)?
            .filter(|plugin| {
                plugin.revision == revision
                    && plugin.enabled
                    && plugin.ecosystem == Ecosystem::Dsh
                    && plugin.root == dolores_core::skill_packages::GLOBAL_ROOT
                    && plugin.namespace == "@xmanrui/dsh-im"
                    && plugin
                        .active()
                        .is_some_and(|version| version.snapshot.manifest.version == "5.7.0")
            })
            .ok_or("Enable the reviewed global dsh-im 5.7.0 installation first.")?;
        if self
            .store
            .channel_accounts()?
            .iter()
            .any(|account| account.installation == plugin.id)
        {
            return Err("This installation already has a connector.".into());
        }
        if !matches!(config.domain.as_str(), "feishu" | "lark")
            || ![&config.app_id, &config.bot_open_id, &config.owner_open_id]
                .iter()
                .all(|field| {
                    !field.is_empty()
                        && field.len() <= 128
                        && field
                            .bytes()
                            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
                })
            || config.bot_open_id == config.owner_open_id
            || !valid_secret(&config.secret)
        {
            return Err(
                "Enter the app identity, app secret, and distinct bot and owner Open IDs.".into(),
            );
        }
        let fingerprint = fingerprint(&config.domain, &config.app_id, &config.bot_open_id)?;
        let id = uuid::Uuid::new_v4().to_string();
        let account = Account {
            id: id.clone(),
            revision: 1,
            installation: plugin.id,
            installation_revision: revision,
            channel: "feishu".into(),
            bot_id: id,
            tenant: fingerprint.clone(),
            fingerprint,
            enabled: true,
            allow_groups: config.allow_groups,
        };
        let home = profile_path(self, &account)?;
        let connectors = home
            .parent()
            .ok_or("Connector profile location is unavailable.")?;
        fs::create_dir_all(connectors).map_err(|_| "Could not create the connector directory.")?;
        if fs::symlink_metadata(connectors)
            .map_err(|_| "Could not inspect the connector directory.")?
            .file_attributes()
            & 0x400
            != 0
        {
            return Err("Connector storage must use an unredirected local directory.".into());
        }
        fs::create_dir(&home).map_err(|_| "Could not create the isolated connector profile.")?;
        let folder = home.join("integrations/dsh-feishu");
        fs::create_dir_all(&folder)
            .map_err(|_| "Could not create the isolated Feishu/Lark profile.")?;
        let path = folder.join("config.json");
        let doc = json!({"version":2,"bots":[{"id":account.bot_id,"appId":config.app_id,
            "botOpenId":config.bot_open_id,"ownerOpenIds":[config.owner_open_id],"domain":config.domain,
            "consumerMode":"external-consumer","secretRef":"DOLORES_FEISHU_APP_SECRET"}]});
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .map_err(|_| "Could not create the exclusive intake configuration.")?;
        file.write_all(
            &serde_json::to_vec(&doc)
                .map_err(|_| "Could not encode the connector configuration.")?,
        )
        .and_then(|()| file.sync_all())
        .map_err(|_| "Could not save the exclusive intake configuration.")?;
        drop(file);
        validate_profile(&home, &account)?;
        let key = credential_key(&account.id);
        self.mcp_credentials.write(&key, &config.secret)?;
        if let Err(error) = self.store.save_channel_account(&account, None) {
            let _ = self.mcp_credentials.delete(&key);
            return Err(error);
        }
        Ok(json!(account))
    }
}

fn valid_secret(secret: &str) -> bool {
    !secret.is_empty()
        && secret.len() <= 4096
        && secret.trim() == secret
        && !secret.chars().any(char::is_control)
}
