//! Versioned native conversation records. Deserialization never authenticates a sender.
use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 1;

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
            _ => String::new(),
        };
        if self.source_key != source_key {
            return Err("Conversation source namespace does not match its identity.".into());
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
            SourceIdentity::Plugin { .. } | SourceIdentity::Import { .. } => {
                return Err(
                    "Plugin output and imported history cannot submit authenticated human input."
                        .into(),
                );
            }
        }
        Ok(())
    }
}
