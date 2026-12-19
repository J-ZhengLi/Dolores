use crate::{AgentSummary, CommandOutcome, ToolRecord};
use serde::{Deserialize, Serialize};

const MAX_ITEMS: usize = 24;

/// Display and recovery hints only. Full receipts remain authoritative.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkSummary {
    items: Vec<Item>,
    omitted: bool,
    pub unresolved: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Item {
    name: String,
    target: String,
    status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    session: Option<String>,
}

impl AgentSummary {
    pub fn record_tool(&mut self, record: ToolRecord, step: usize) {
        self.work.observe(&record);
        self.tools.push(record);
        self.tool_steps.push(step);
    }
}

fn label(text: &str) -> String {
    let mut chars = text.chars().filter(|c| !c.is_control());
    let mut value: String = chars.by_ref().take(160).collect();
    if chars.next().is_some() {
        value.push('…');
    }
    value
}

impl WorkSummary {
    /// Only a suggestion. A launch ends the edit streak, not proof that tests passed.
    pub(crate) fn edits_without_command(&self) -> bool {
        self.items
            .iter()
            .rev()
            .take_while(|item| {
                !matches!(item.name.as_str(), "run_command" | "command_session")
                    || matches!(
                        item.status.as_str(),
                        "denied" | "blocked" | "superseded" | "error"
                    )
            })
            .filter(|item| matches!(item.status.as_str(), "created" | "edited"))
            .nth(2)
            .is_some()
    }

    pub(crate) fn changed_file_labels(&self) -> Vec<&str> {
        self.items
            .iter()
            .filter(|item| matches!(item.status.as_str(), "created" | "edited"))
            .map(|item| item.target.as_str())
            .collect()
    }

    pub fn is_empty(&self) -> bool {
        self.items.is_empty() && !self.omitted && !self.unresolved
    }

    pub fn prepend(&mut self, previous: &Self, receipts: &[ToolRecord]) {
        let mut prior = previous.clone();
        if prior.is_empty() {
            for record in receipts {
                prior.observe(record);
            }
        }
        prior.items.append(&mut self.items);
        self.items = prior.items;
        self.omitted |= prior.omitted;
        self.trim();
    }

    fn trim(&mut self) {
        if self.items.len() > MAX_ITEMS {
            self.omitted = true;
            self.items.drain(..self.items.len() - MAX_ITEMS);
        }
    }

    fn observe(&mut self, record: &ToolRecord) {
        let mut status = record.status.as_str();
        let mut session = None;
        let name = record.name.as_str();
        let issue = matches!(status, "denied" | "blocked" | "superseded" | "error");
        let target = match name {
            "create_text_file" | "edit_text_file" => record.target.as_str(),
            "run_command" | "command_session" => {
                if !issue {
                    status = CommandOutcome::from_content(&record.content).status();
                    if name == "command_session" {
                        let value: serde_json::Value =
                            serde_json::from_str(&record.content).unwrap_or_default();
                        if let Some(id) = value["session"]["id"].as_str() {
                            // A later poll must never move a launch past a newer edit.
                            if let Some(item) = self
                                .items
                                .iter_mut()
                                .find(|i| i.session.as_deref() == Some(id))
                            {
                                item.status = status.into();
                                return;
                            }
                            session = Some(label(id));
                        }
                    }
                }
                match &record.command {
                    Some(command) => &command.program,
                    None if issue => "",
                    None => return,
                }
            }
            _ if issue => "",
            _ => return,
        };
        self.items.push(Item {
            name: label(name),
            target: label(target),
            status: label(status),
            session,
        });
        self.trim();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn edit() -> ToolRecord {
        serde_json::from_value(json!({
            "callId":"edit", "name":"edit_text_file", "target":"main.rs",
            "status":"edited", "content":"private source"
        }))
        .unwrap()
    }

    #[test]
    fn cleanup_updates_the_original_launch_without_copying_args_or_output() {
        let mut work = WorkSummary::default();
        let mut start: ToolRecord = serde_json::from_value(json!({
            "callId":"start", "name":"command_session", "target":"session",
            "status":"running", "command":{"program":"node","args":["private argument"]},
            "content":json!({"session":{"id":"a","state":"running"}}).to_string()
        }))
        .unwrap();
        work.observe(&start);
        work.observe(&edit());
        start.command = None;
        start.content = json!({"session":{"id":"a","state":"completed","exitCode":0,
            "truncated":false,"cleanupComplete":true}})
        .to_string();
        work.observe(&start);
        assert_eq!(work.items.len(), 2);
        assert_eq!(work.items[0].status, "completed");
        assert_eq!(work.items[1].status, "edited");
        let saved = serde_json::to_string(&work).unwrap();
        assert!(!saved.contains("private"));
        assert_eq!(serde_json::from_str::<WorkSummary>(&saved).unwrap(), work);
    }

    #[test]
    fn continuing_from_older_receipts_keeps_only_recent_actions() {
        let mut work = WorkSummary::default();
        let mut latest = edit();
        latest.target = "new".into();
        work.observe(&latest);
        work.prepend(&WorkSummary::default(), &vec![edit(); MAX_ITEMS]);
        assert_eq!(work.items.len(), MAX_ITEMS);
        assert!(work.omitted);
        assert_eq!(work.items.last().unwrap().target, "new");
    }

    #[test]
    fn command_denials_are_not_launches_and_session_polls_preserve_edit_order() {
        let mut work = WorkSummary::default();
        let mut command: ToolRecord = serde_json::from_value(json!({
            "callId":"cmd", "name":"run_command", "target":"node",
            "status":"denied", "command":{"program":"node","args":[]},
            "content":json!({"reason":"completed","exitCode":0,"truncated":false}).to_string()
        }))
        .unwrap();
        work.prepend(&WorkSummary::default(), &[edit(), edit()]);
        work.observe(&command);
        assert!(!work.edits_without_command());
        work.observe(&edit());
        let mut next = WorkSummary::default();
        next.prepend(&work, &[]);
        assert!(next.edits_without_command());
        command.status = "completed".into();
        next.observe(&command);
        assert!(!next.edits_without_command());
        command.name = "command_session".into();
        command.content = json!({"session":{"id":"test","state":"running"}}).to_string();
        next.observe(&command);
        for _ in 0..3 {
            next.observe(&edit());
        }
        command.command = None;
        command.content = json!({"session":{"id":"test","state":"completed","cleanupComplete":true,"exitCode":0,"truncated":false}}).to_string();
        next.observe(&command);
        assert!(next.edits_without_command());
    }
}
