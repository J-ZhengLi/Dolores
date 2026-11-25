use super::Engine;
use dolores_core::{
    plugin_bundles::Installation,
    skill_packages::GLOBAL_ROOT,
    web_panel::{Source, GENUI_VERSION},
    SettingsScope,
};
use serde::Deserialize;
use serde_json::{json, Value};

const IM_PACKAGE: &str = "@xmanrui/dsh-im";
const IM_VERSION: &str = "5.7.0";
const IM_ARCHIVE: &str = "8f643189c1251df6688111db746acb9946f753069c66f86f1e1bc04eb3024061";

pub(crate) fn has_slot(plugin: &Installation) -> bool {
    plugin.root == GLOBAL_ROOT
        && plugin.enabled
        && plugin.namespace == IM_PACKAGE
        && plugin.active().is_some_and(|active| {
            active.snapshot.manifest.version == IM_VERSION
                && active.source.archive_digest.as_deref() == Some(IM_ARCHIVE)
        })
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum Request {
    ListArtifacts {
        message: i64,
    },
    OpenArtifact {
        source: Source,
    },
    OpenSlot {
        installation: String,
        revision: u32,
    },
    State {
        token: String,
        sequence: u32,
        state: Value,
    },
    Submit {
        token: String,
        interaction: String,
        name: String,
        payload: Value,
    },
    Rpc {
        token: String,
        payload: Rpc,
    },
    Close {
        token: String,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Rpc {
    route: String,
    endpoint: String,
    args: RpcArgs,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RpcArgs {
    method: String,
    payload: Value,
}

enum Content {
    Artifact { source: Source, sequence: u32 },
    Slot { installation: String, revision: u32 },
}

pub(crate) struct Mount {
    token: String,
    session: String,
    root: Option<String>,
    permission_revision: u32,
    content: Content,
}

impl Engine {
    fn checked_slot(&self, installation: &str, revision: u32) -> Result<Installation, String> {
        let plugin = self.plugin_selected(GLOBAL_ROOT, installation, revision)?;
        if !has_slot(&plugin) {
            return Err("This installation does not have a supported web panel.".into());
        }
        Ok(plugin)
    }

    fn panel_rpc(&self, installation: &str, call: Rpc) -> Result<Value, String> {
        let unavailable = || {
            json!({"ok":false,"error":{"code":"unavailable",
                "message":"Use Dolores Settings to manage the supported text connector."}})
        };
        if call.route != "/api" || !call.args.payload.as_object().is_some_and(|v| v.is_empty()) {
            return Ok(unavailable());
        }
        match (call.endpoint.as_str(), call.args.method.as_str()) {
            ("dsh-im/feishu", "connection.status") => {
                let account = self
                    .store
                    .channel_accounts()?
                    .into_iter()
                    .find(|account| account.installation == installation);
                let revision = account.as_ref().map_or(0, |item| item.revision);
                let listener = self.dsh_service_status(installation);
                let bots: Vec<_> = account
                    .into_iter()
                    .map(|account| {
                        let connected = account.enabled && listener["state"] == "running";
                        let state = if connected { "connected" } else { "offline" };
                        let domain = account.channel.as_str();
                        let name = if domain == "lark" { "Lark" } else { "Feishu" };
                        json!({
                            "botId":account.id,"state":state,"connected":connected,
                            "configured":true,"bot":{"name":name,"domain":domain},
                            "health":{"summary":if connected { "Dolores listener is running." }
                                                  else { "Dolores listener is stopped." }},
                        })
                    })
                    .collect();
                Ok(json!({"ok":true,"value":{"schemaVersion":2,"revision":revision,"bots":bots}}))
            }
            _ => Ok(unavailable()),
        }
    }

    pub(crate) fn web_panel_call(&self, session: &str, request: Request) -> Result<Value, String> {
        let mut mount = self
            .web_panel
            .lock()
            .map_err(|_| "Plugin panel is unavailable.")?;
        let install = |content, reply: Value| -> Result<(Mount, Value), String> {
            if self.dsh_runtime.is_none() {
                return Err("This Windows bundle does not include the plugin web runtime.".into());
            }
            let token = uuid::Uuid::new_v4().to_string();
            let root = self.store.workspace(session)?.root;
            let permission_revision = self
                .store
                .scoped_settings(SettingsScope::Thread, session)?
                .revision;
            Ok((
                Mount {
                    token: token.clone(),
                    session: session.into(),
                    root,
                    permission_revision,
                    content,
                },
                json!({"token":token,"content":reply}),
            ))
        };
        let request = match request {
            Request::ListArtifacts { message } => {
                return Ok(json!(self.store.web_artifacts(session, message)?));
            }
            Request::OpenArtifact { source } => {
                if source.session != session {
                    return Err("The artifact belongs to another chat.".into());
                }
                let state = self.store.web_artifact_state(&source)?;
                let artifact = self
                    .store
                    .web_artifacts(session, source.message)?
                    .into_iter()
                    .find(|artifact| {
                        artifact.block == source.block && artifact.digest == source.digest
                    })
                    .ok_or("The saved artifact changed.")?;
                let interactive = !self.store.is_channel_session(session)?;
                let reply = json!({
                    "kind":"artifact","version":GENUI_VERSION,"spec":artifact.spec,
                    "artifact":format!("{}:{}:{}", source.message, source.block, source.digest),
                    "state":state,"interactive":interactive,
                });
                let (value, reply) = install(
                    Content::Artifact {
                        source,
                        sequence: 0,
                    },
                    reply,
                )?;
                *mount = Some(value);
                return Ok(reply);
            }
            Request::OpenSlot {
                installation,
                revision,
            } => {
                self.checked_slot(&installation, revision)?;
                let reply = json!({
                    "kind":"slot","version":IM_VERSION,"client":IM_PACKAGE,"clientAsset":"dsh-im",
                    "slot":"settings.section","contribution":"xmanrui-dsh-im",
                    "props":{"preferredSectionId":"feishu"},
                    "readOnly":true,
                    "notice":"Feishu and Lark status. Manage the connector in Dolores Settings.",
                });
                let (value, reply) = install(
                    Content::Slot {
                        installation,
                        revision,
                    },
                    reply,
                )?;
                *mount = Some(value);
                return Ok(reply);
            }
            Request::Close { token } => {
                if mount
                    .as_ref()
                    .is_some_and(|active| active.token == token && active.session == session)
                {
                    *mount = None;
                }
                return Ok(Value::Null);
            }
            request => request,
        };
        let token = match &request {
            Request::State { token, .. }
            | Request::Submit { token, .. }
            | Request::Rpc { token, .. } => token,
            _ => unreachable!(),
        };
        let active = mount
            .as_mut()
            .filter(|active| active.token == *token && active.session == session)
            .ok_or("This plugin panel has closed or belongs to another chat.")?;
        if self
            .native_leaving
            .load(std::sync::atomic::Ordering::SeqCst)
            || self.store.workspace(session)?.root != active.root
            || self
                .store
                .scoped_settings(SettingsScope::Thread, session)?
                .revision
                != active.permission_revision
        {
            return Err("The chat or its permissions changed. Reopen the plugin panel.".into());
        }
        match (&mut active.content, request) {
            (
                Content::Artifact { source, sequence },
                Request::State {
                    sequence: incoming,
                    state,
                    ..
                },
            ) => {
                if incoming > *sequence {
                    self.store.save_web_artifact_state(source, &state)?;
                    *sequence = incoming;
                }
                Ok(Value::Null)
            }
            (
                Content::Artifact { source, .. },
                Request::Submit {
                    interaction,
                    name,
                    payload,
                    ..
                },
            ) => Ok(json!(self.store.enqueue_web_action(
                source,
                &interaction,
                &name,
                &payload
            )?)),
            (
                Content::Slot {
                    installation,
                    revision,
                },
                Request::Rpc { payload, .. },
            ) => {
                self.checked_slot(installation, *revision)?;
                self.panel_rpc(installation, payload)
            }
            _ => Err("This action is unavailable for the open plugin panel.".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use dolores_core::SessionStore;
    use dolores_store_sqlite::SqliteStore;
    use std::{path::Path, sync::Arc};

    #[test]
    fn web_panel_action_routes_once_and_restores_the_exact_artifact() {
        let directory = tempfile::tempdir().unwrap();
        let database = directory.path().join("profile.db");
        let store = Arc::new(SqliteStore::open(&database).unwrap());
        store.create("owning").unwrap();
        store.create("other").unwrap();
        store
            .commit_turn(
                "owning",
                "Show me options",
                "```dsh-ui\n{\"items\":[{\"type\":\"button\",\"action\":\"pick\"}]}\n```",
            )
            .unwrap();
        store.save_draft("owning", "Unrelated draft").unwrap();
        let message = store
            .messages_page("owning", None, false, 2)
            .unwrap()
            .items
            .last()
            .unwrap()
            .id;
        let spec = store
            .web_artifacts("owning", message)
            .unwrap()
            .pop()
            .unwrap();
        let source = Source {
            session: "owning".into(),
            message,
            block: spec.block,
            digest: spec.digest,
        };
        let mut engine = Engine::new(
            store.clone(),
            Arc::new(crate::connection::testing::MemoryCredentials::default()),
        )
        .unwrap();
        engine.dsh_runtime = Some(Path::new("fixture").into());
        let open = || {
            engine
                .web_panel_call(
                    "owning",
                    Request::OpenArtifact {
                        source: source.clone(),
                    },
                )
                .unwrap()
        };
        let token = open()["token"].as_str().unwrap().to_owned();
        let interaction = uuid::Uuid::new_v4().to_string();
        let submit = |token: &str, name: &str, text: &str| Request::Submit {
            token: token.into(),
            interaction: interaction.clone(),
            name: name.into(),
            payload: json!({"text":text}),
        };
        assert!(engine
            .web_panel_call("other", submit(&token, "pick", "other"))
            .is_err());
        assert!(engine
            .web_panel_call("owning", submit(&token, "unknown", "wrong"))
            .is_err());
        for _ in 0..2 {
            engine
                .web_panel_call("owning", submit(&token, "pick", "one"))
                .unwrap();
        }
        assert!(engine
            .web_panel_call("owning", submit(&token, "pick", "changed"))
            .is_err());
        assert_eq!(store.task_inputs("owning").unwrap().entries.len(), 1);
        assert!(store.task_inputs("other").unwrap().entries.is_empty());
        assert_eq!(store.saved_draft("owning").unwrap(), "Unrelated draft");
        let state = json!({"fields":{"title":"Keep"}});
        for (sequence, value) in [(2, state.clone()), (1, json!({}))] {
            engine
                .web_panel_call(
                    "owning",
                    Request::State {
                        token: token.clone(),
                        sequence,
                        state: value,
                    },
                )
                .unwrap();
        }
        let next = open();
        assert_eq!(next["content"]["state"], state);
        assert!(engine
            .web_panel_call("owning", submit(&token, "pick", "one"))
            .is_err());
        let next_token = next["token"].as_str().unwrap().to_owned();
        let record = store
            .scoped_settings(SettingsScope::Thread, "owning")
            .unwrap();
        let mut patch = record.patch;
        patch.permissions = Some(Default::default());
        store
            .save_scoped_settings(SettingsScope::Thread, "owning", record.revision, &patch)
            .unwrap();
        assert!(engine
            .web_panel_call("owning", submit(&next_token, "pick", "one"))
            .unwrap_err()
            .contains("permissions changed"));
        engine
            .web_panel_call(
                "owning",
                Request::Close {
                    token: next_token.clone(),
                },
            )
            .unwrap();
        assert!(engine
            .web_panel_call("owning", submit(&next_token, "pick", "one"))
            .is_err());
        drop(engine);
        drop(store);
        let reopened = SqliteStore::open(&database).unwrap();
        assert_eq!(reopened.web_artifact_state(&source).unwrap(), Some(state));
        assert_eq!(reopened.task_inputs("owning").unwrap().entries.len(), 1);
    }
}
