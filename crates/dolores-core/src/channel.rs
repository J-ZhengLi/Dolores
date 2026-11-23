//! Durable records owned by a native channel connector. Wire data still needs a
//! verified connector lease before it can be admitted to a conversation.
use crate::conversation::Audience;
use serde::{Deserialize, Serialize};

pub const VERSION: u32 = 1;
pub const MAX_PROVIDER_ID_BYTES: usize = 512;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Account {
    pub id: String,
    pub revision: u32,
    pub installation: String,
    pub installation_revision: u32,
    pub channel: String,
    pub bot_id: String,
    pub fingerprint: String,
    pub tenant: String,
    pub enabled: bool,
    pub allow_groups: bool,
}

impl Account {
    pub fn validate(&self) -> Result<(), String> {
        for field in [
            &self.id,
            &self.installation,
            &self.channel,
            &self.bot_id,
            &self.tenant,
        ] {
            crate::conversation::identifier(field)?;
        }
        if self.revision == 0 || self.installation_revision == 0 || !is_digest(&self.fingerprint) {
            return Err("Review the verified channel account and its current revision.".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ReplyRoute {
    pub message_id: String,
    pub conversation_id: String,
    pub actor_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub root_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Actor {
    pub kind: String,
    pub id: String,
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Conversation {
    pub kind: ConversationKind,
    pub id: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum ConversationKind {
    Dm,
    Group,
}

impl ConversationKind {
    pub fn audience(self) -> Audience {
        match self {
            Self::Dm => Audience::Private,
            Self::Group => Audience::Group,
        }
    }
}

/// The checked provider source plus limited display data. An Intake receipt
/// retains the original JSON alongside this projection.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Inbound {
    pub version: u32,
    pub channel: String,
    pub bot_id: String,
    pub fingerprint: String,
    pub event_id: String,
    pub message_id: String,
    pub actor: Actor,
    pub conversation: Conversation,
    pub mentioned_account: bool,
    pub at: String,
    pub text: String,
    pub reply: ReplyRoute,
}

pub fn is_digest(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn check_provider_id(value: &str) -> Result<(), String> {
    if value.is_empty()
        || value.len() > MAX_PROVIDER_ID_BYTES
        || value.chars().any(char::is_control)
    {
        return Err("Channel event has an invalid provider identifier.".into());
    }
    Ok(())
}

impl Inbound {
    pub fn validate(&self, account: &Account) -> Result<(), String> {
        if self.version != VERSION
            || !account.enabled
            || self.channel != account.channel
            || self.bot_id != account.bot_id
            || self.fingerprint != account.fingerprint
        {
            return Err("Channel event does not belong to the current verified account.".into());
        }
        if self.actor.kind != "user"
            || self.text.trim().is_empty()
            || self.text.len() > crate::MAX_INPUT_BYTES
            || chrono::DateTime::parse_from_rfc3339(&self.at).is_err()
        {
            return Err("Channel event needs eligible human text and a provider timestamp.".into());
        }
        if self.conversation.kind == ConversationKind::Group
            && (!account.allow_groups || !self.mentioned_account)
        {
            return Err("Group intake needs explicit enablement and an account mention.".into());
        }
        if self.reply.actor_id != self.actor.id
            || self.reply.message_id != self.message_id
            || self.reply.conversation_id != self.conversation.id
        {
            return Err("Channel event and reply route identify different sources.".into());
        }
        for id in [
            &self.actor.id,
            &self.event_id,
            &self.message_id,
            &self.conversation.id,
        ] {
            check_provider_id(id)?;
        }
        for id in [
            &self.reply.thread_id,
            &self.reply.root_id,
            &self.reply.parent_id,
        ]
        .into_iter()
        .flatten()
        {
            check_provider_id(id)?;
        }
        Ok(())
    }

    /// Stable message identity survives provider redelivery with a different
    /// event ID or display metadata. Changes to text or the route conflict.
    pub fn same_source(&self, other: &Self) -> bool {
        self.version == other.version
            && self.channel == other.channel
            && self.bot_id == other.bot_id
            && self.fingerprint == other.fingerprint
            && self.message_id == other.message_id
            && self.actor.id == other.actor.id
            && self.actor.kind == other.actor.kind
            && self.conversation == other.conversation
            && self.text == other.text
            && self.reply == other.reply
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum Destination {
    Reply {
        route: ReplyRoute,
    },
    Send {
        target_id: String,
        target_digest: String,
    },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Intent {
    pub id: String,
    pub account: String,
    pub account_revision: u32,
    pub destination: Destination,
    pub text: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(
    tag = "state",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub enum DeliveryOutcome {
    Accepted { message_id: Option<String> },
    Deferred { reason: String },
    Refused { reason: String },
    Cancelled { reason: String },
    Uncertain { reason: String },
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Attempt {
    pub sequence: u32,
    pub intent: Intent,
}

#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AcceptedInput {
    pub binding: String,
    pub message: String,
    pub duplicate: bool,
}

pub struct PendingInput {
    pub binding: String,
    pub revision: u32,
    pub session: String,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeliveryTarget {
    pub account: String,
    pub account_revision: u32,
    pub binding: String,
    pub binding_revision: u32,
    pub session: String,
    pub target_id: String,
    pub target_digest: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CompanionRoute {
    pub revision: u32,
    pub target: Option<DeliveryTarget>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScheduleRoute {
    pub revision: u32,
    pub target: Option<DeliveryTarget>,
}
