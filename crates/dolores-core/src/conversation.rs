//! Versioned native conversation records. Deserialization never authenticates a sender.
use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 1;
pub const PLUGIN_EVENT_BYTES: usize = 64 * 1024;
pub const PLUGIN_EVENT_BATCH: usize = 128;
pub const PLUGIN_TURN_INPUTS: usize = 16;

/// A native-issued segment within one installation's disposable projection.
pub struct PluginJournal<'a> {
    pub segment: &'a str,
    pub session: &'a str,
    pub installation: &'a str,
    pub revision: u32,
    pub epoch: u64,
}

/// Native authority for an installation-owned mount or admitted turn.
pub struct PluginScope<'a> {
    pub session: &'a str,
    pub installation: &'a str,
    pub revision: u32,
    pub epoch: u64,
    pub run: Option<&'a Lease>,
}

impl<'a> PluginJournal<'a> {
    pub fn reader(&self) -> PluginScope<'a> {
        PluginScope {
            session: self.session,
            installation: self.installation,
            revision: self.revision,
            epoch: self.epoch,
            run: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PluginEventRef {
    pub segment: String,
    pub sequence: u32,
}

/// One member of an initial DSH inbox claim, in provider input order.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PluginTurnInput {
    pub message: String,
    pub text: String,
    pub event: PluginEventRef,
}

pub fn plugin_turn_text(inputs: &[PluginTurnInput]) -> Result<String, String> {
    if inputs.is_empty() || inputs.len() > PLUGIN_TURN_INPUTS {
        return Err(
            "A DSH turn can claim 1–16 inbox messages. Edit pending input before retrying.".into(),
        );
    }
    let mut ids = std::collections::HashSet::new();
    let mut bytes = (inputs.len() - 1) * 2;
    let segment = &inputs[0].event.segment;
    for input in inputs {
        identifier(&input.message)?;
        if input.event.segment != *segment
            || !ids.insert(&input.message)
            || input.text.trim().is_empty()
        {
            return Err(
                "A DSH turn needs distinct nonempty inbox messages from one journal.".into(),
            );
        }
        bytes = bytes.saturating_add(input.text.len());
        if bytes > crate::MAX_INPUT_BYTES {
            return Err(
                "Pending DSH inputs exceed 16 KiB together. Edit the inbox before retrying.".into(),
            );
        }
    }
    Ok(inputs
        .iter()
        .map(|input| input.text.as_str())
        .collect::<Vec<_>>()
        .join("\n\n"))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginEventPage {
    pub events: Vec<serde_json::Value>,
    pub before: Option<PluginEventRef>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", deny_unknown_fields)]
pub struct PluginInbox {
    pub next_step: Vec<serde_json::Value>,
    pub next_turn: Vec<serde_json::Value>,
}

pub struct PluginHistoryTurn {
    pub receipt: Receipt,
    pub text: String,
    pub created_at: i64,
    pub messages: Vec<serde_json::Value>,
    pub context_times: std::collections::BTreeMap<String, u64>,
    pub requests: Vec<PluginHistoryRequest>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PluginHistoryRequest {
    pub position: usize,
    pub time: u64,
    pub request: PluginRequestProjection,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PluginRequestProjection {
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context_window: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tools: Vec<serde_json::Value>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub starts_series: bool,
}

/// Context admitted to a provider attempt by the native owner. These records
/// rebuild the installation's DSH projection outside native chat history.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AdmittedPluginContext {
    pub number: usize,
    pub time: u64,
    pub steering: Vec<String>,
    pub messages: Vec<serde_json::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<PluginRequestProjection>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum SourceIdentity {
    Desktop {
        profile: String,
    },
    Schedule {
        schedule: String,
        revision: u32,
    },
    Plugin {
        installation: String,
        revision: u32,
    },
    Im {
        binding: String,
        account: String,
        tenant: String,
        conversation: String,
        principal: String,
        audience: Audience,
        #[serde(rename = "remoteMessage")]
        remote_message: String,
    },
    Import {
        batch: String,
        harness: String,
        #[serde(rename = "sourceSession")]
        source_session: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Audience {
    Private,
    Group,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MemoryScope {
    pub kind: MemoryKind,
    pub id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum MemoryKind {
    Private,
    Group,
    Workspace,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ExecutionBinding {
    #[serde(rename = "schema")]
    pub version: u32,
    pub source: SourceIdentity,
    pub session: String,
    pub run: String,
    pub parent_run: Option<String>,
    pub installation: Option<String>,
    pub installation_revision: Option<u32>,
    pub epoch: u64,
    pub permission_revision: u32,
    pub accounting_owner: String,
    pub memory_scope: MemoryScope,
}

/// Created by the native host only after principal verification. Not a wire grant.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ChannelBinding {
    pub version: u32,
    pub id: String,
    pub revision: u32,
    pub account: String,
    pub tenant: String,
    pub conversation: String,
    pub principal: String,
    pub audience: Audience,
    pub session: String,
    pub memory_scope: MemoryScope,
    pub enabled: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Lease {
    pub execution: ExecutionBinding,
    /// Native namespace: desktop/profile, schedule/task or im/binding.
    pub source_key: String,
    pub input_key: String,
    pub payload_digest: String,
    pub binding_revision: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_event: Option<PluginEventRef>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plugin_inputs: Vec<PluginTurnInput>,
}

/// Provenance attached atomically to the existing native input queue.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct InputOrigin {
    pub binding: String,
    pub revision: u32,
    pub message: String,
    pub source: SourceIdentity,
    pub digest: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin_event: Option<PluginEventRef>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum InputState {
    Accepted,
    Admitted,
    Completed,
    Cancelled,
    Failed,
    Interrupted,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LearningState {
    Pending,
    Claimed,
    Finished,
    Interrupted,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Receipt {
    pub version: u32,
    pub lease: Lease,
    pub state: InputState,
    pub reply_message: Option<i64>,
    pub learning: LearningState,
    /// Final status/warnings; reply text lives in the ordinary message record.
    pub outcome: Option<serde_json::Value>,
}

pub fn identifier(value: &str) -> Result<(), String> {
    if value.is_empty() || value.len() > 256 || value.chars().any(char::is_control) {
        Err("Conversation identity is empty, too long or contains control characters.".into())
    } else {
        Ok(())
    }
}

impl ChannelBinding {
    pub fn validate(&self) -> Result<(), String> {
        if self.version != VERSION {
            return Err("Unsupported channel binding version.".into());
        }
        for value in [
            &self.id,
            &self.account,
            &self.tenant,
            &self.conversation,
            &self.principal,
            &self.session,
            &self.memory_scope.id,
        ] {
            identifier(value)?;
        }
        if self.audience == Audience::Group && self.memory_scope.kind != MemoryKind::Group {
            return Err("Group conversations require their own memory scope.".into());
        }
        Ok(())
    }

    pub fn source(&self, remote_message: String) -> SourceIdentity {
        SourceIdentity::Im {
            binding: self.id.clone(),
            account: self.account.clone(),
            tenant: self.tenant.clone(),
            conversation: self.conversation.clone(),
            principal: self.principal.clone(),
            audience: self.audience,
            remote_message,
        }
    }
}

impl Lease {
    pub fn validate(&self) -> Result<(), String> {
        let b = &self.execution;
        if b.version != VERSION
            || b.epoch == 0
            || b.epoch > 9_007_199_254_740_991
            || b.run.len() != 36
            || b.installation.is_some() != b.installation_revision.is_some()
            || self.payload_digest.len() != 71
            || !self.payload_digest.starts_with("sha256:")
            || !self.payload_digest[7..]
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        {
            return Err("Invalid conversation execution binding.".into());
        }
        for value in [
            &b.session,
            &b.accounting_owner,
            &b.memory_scope.id,
            &self.input_key,
        ] {
            identifier(value)?;
        }
        let source_key = match &b.source {
            SourceIdentity::Desktop { profile } => format!("desktop:{profile}"),
            SourceIdentity::Schedule { schedule, .. } => format!("schedule:{schedule}"),
            SourceIdentity::Im { binding, .. } => format!("im:{binding}"),
            SourceIdentity::Plugin { installation, .. } => {
                format!("plugin:{installation}:{}", b.session)
            }
            _ => String::new(),
        };
        if self.source_key != source_key {
            return Err("Conversation source namespace does not match its identity.".into());
        }
        if !self.plugin_inputs.is_empty() {
            if !matches!(b.source, SourceIdentity::Plugin { .. })
                || self.plugin_inputs.len() < 2
                || !self.plugin_inputs.iter().any(|input| {
                    input.message == self.input_key
                        && Some(&input.event) == self.plugin_event.as_ref()
                })
            {
                return Err("Grouped DSH input does not match the primary inbox receipt.".into());
            }
            plugin_turn_text(&self.plugin_inputs)?;
        }
        match &b.source {
            SourceIdentity::Desktop { profile } => identifier(profile)?,
            SourceIdentity::Schedule { schedule, .. } => identifier(schedule)?,
            SourceIdentity::Im {
                binding,
                account,
                tenant,
                conversation,
                principal,
                audience,
                remote_message,
            } => {
                for value in [
                    binding,
                    account,
                    tenant,
                    conversation,
                    principal,
                    remote_message,
                ] {
                    identifier(value)?;
                }
                if self.binding_revision.is_none()
                    || remote_message != &self.input_key
                    || (*audience == Audience::Group && b.memory_scope.kind != MemoryKind::Group)
                {
                    return Err(
                        "Channel input needs its current native binding and memory scope.".into(),
                    );
                }
            }
            SourceIdentity::Plugin {
                installation,
                revision,
            } => {
                identifier(installation)?;
                if b.installation.as_ref() != Some(installation)
                    || b.installation_revision != Some(*revision)
                    || *revision == 0
                    || self.binding_revision.is_some()
                    || b.accounting_owner != format!("plugin:{installation}")
                {
                    return Err(
                        "Plugin input needs its current native installation authority.".into(),
                    );
                }
            }
            SourceIdentity::Import { .. } => {
                return Err("Imported history cannot submit authenticated input.".into());
            }
        }
        Ok(())
    }
}
