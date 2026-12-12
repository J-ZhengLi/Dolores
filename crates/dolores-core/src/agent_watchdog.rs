use super::{CommandOutcome, ToolCall, ToolRecord};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

/// Track unsuccessful attempts and unchanged project reads between useful actions.
/// Only failures can prevent a request before its result is known.
#[derive(Default)]
pub(crate) struct FailureWatchdog {
    failed: BTreeMap<String, usize>,
    reads: BTreeMap<[u8; 32], [u8; 32]>,
    consecutive: usize,
}
impl FailureWatchdog {
    fn key(call: &ToolCall) -> String {
        let arguments = serde_json::from_str::<serde_json::Value>(&call.arguments)
            .map(|v| v.to_string())
            .unwrap_or_else(|_| call.arguments.clone());
        format!("{}:{arguments}", call.name)
    }
    pub fn repeats_failure(&self, call: &ToolCall) -> bool {
        self.failed.get(&Self::key(call)).copied().unwrap_or(0) >= 2
    }
    pub fn record(&mut self, call: &ToolCall, receipt: &ToolRecord) -> bool {
        let session = receipt.name == "command_session" && receipt.status == "completed";
        if session {
            let value: serde_json::Value =
                serde_json::from_str(&receipt.content).unwrap_or_default();
            if value["sessions"].is_array()
                || matches!(
                    value["session"]["state"].as_str(),
                    Some("starting" | "running" | "stopping")
                )
            {
                // A poll or launch is not a successful check between failures.
                return false;
            }
        }
        let failed = !matches!(
            receipt.status.as_str(),
            "completed" | "read" | "created" | "edited"
        ) || (receipt.name.starts_with("mcp_tool_")
            && serde_json::from_str::<serde_json::Value>(&receipt.content)
                .is_ok_and(|v| v["isError"] == true))
            || ((receipt.name == "run_command" || session)
                && CommandOutcome::from_content(&receipt.content) != CommandOutcome::Succeeded);
        let read = matches!(
            receipt.name.as_str(),
            "read_text_file" | "list_folder" | "search_text"
        );
        let unchanged = !failed && read && {
            let key = Sha256::digest(Self::key(call)).into();
            let result = Sha256::digest(&receipt.content).into();
            if self.reads.len() >= 128 && !self.reads.contains_key(&key) {
                self.reads.clear();
            }
            self.reads.insert(key, result) == Some(result)
        };
        if failed {
            self.consecutive += 1;
            *self.failed.entry(Self::key(call)).or_default() += 1;
        } else if unchanged {
            self.consecutive += 1;
        } else {
            if !read {
                self.reads.clear();
            }
            self.failed.clear();
            self.consecutive = 0;
        }
        self.consecutive >= 6
    }
}
