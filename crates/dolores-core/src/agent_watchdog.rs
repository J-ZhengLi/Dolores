use super::{CommandOutcome, ToolCall, ToolRecord};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

const NO_PROGRESS_STREAK: usize = 6;
const RECENT_READS: usize = 128;

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Page<'a> {
    snapshot: &'a str,
    start_line: u64,
    line_count: u64,
}

/// Track unsuccessful attempts and unchanged project reads between useful actions.
/// Only failures can prevent a request before its result is known.
#[derive(Default)]
pub(crate) struct FailureWatchdog {
    failed: BTreeMap<String, usize>,
    reads: BTreeMap<[u8; 32], [u8; 32]>,
    consecutive: usize,
    unchanged_read: bool,
    pages: Vec<([u8; 32], std::ops::Range<u64>)>,
    covered_page: bool,
    covered_streak: usize,
}
impl FailureWatchdog {
    /// Changing the line range can keep the exact retry counter at zero.
    pub fn sliding_reads(&self) -> bool {
        self.covered_streak >= NO_PROGRESS_STREAK
    }

    /// The streak stays intact. A further unchanged result must pause.
    pub fn read_recovery_due(&self) -> bool {
        self.unchanged_read && self.consecutive == NO_PROGRESS_STREAK
    }

    pub fn read_notice(&self) -> Option<&'static str> {
        if self.covered_page && !self.unchanged_read {
            Some("\nEvery line in this page was already returned for the same file version. Use the evidence you have. If a check failed, make the smallest permitted fix and rerun that check. If you still need information, target the missing evidence.")
        } else if !self.unchanged_read {
            None
        } else if self.read_recovery_due() {
            Some("\nA repeated read returned unchanged evidence. Change course now. Use the evidence you already have to make the smallest permitted repair or check, or identify the precise blocker. Another unchanged result will pause the task. Respect denied requests.")
        } else {
            Some("\nA repeated read returned unchanged evidence. Avoid repeating searches. Apply what you learned to the user's next unmet requirement. For coding, address the first failing check, then rerun it if permitted.")
        }
    }

    // Different requests can cover the same lines. This is advisory only:
    // a focused reread before an edit is legitimate and must never cause a pause.
    fn observe_page(&mut self, receipt: &ToolRecord) -> bool {
        let Ok(page) = serde_json::from_str::<Page>(&receipt.content) else {
            return false;
        };
        let Some(end) = page.start_line.checked_add(page.line_count) else {
            return false;
        };
        if page.start_line == 0
            || page.line_count == 0
            || page.snapshot.len() != 64
            || !page.snapshot.bytes().all(|c| c.is_ascii_hexdigit())
        {
            return false;
        }
        let key: [u8; 32] = Sha256::new()
            .chain_update(page.snapshot)
            .chain_update(&receipt.target)
            .finalize()
            .into();
        let mut range = page.start_line..end;
        let mut covered = false;
        // Stored intervals of a given file version are disjoint and nonadjacent.
        self.pages.retain(|(id, seen)| {
            if *id != key || seen.end < range.start || seen.start > range.end {
                return true;
            }
            covered |= seen.start <= page.start_line && seen.end >= end;
            range.start = range.start.min(seen.start);
            range.end = range.end.max(seen.end);
            false
        });
        if self.pages.len() >= RECENT_READS {
            self.pages.remove(0);
        }
        self.pages.push((key, range));
        covered
    }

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
        self.unchanged_read = false;
        let previous_page = self.pages.last().map(|p| p.0);
        let previous_streak = std::mem::take(&mut self.covered_streak);
        self.covered_page = receipt.name == "read_text_file"
            && receipt.status == "read"
            && self.observe_page(receipt);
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
                return self.consecutive >= NO_PROGRESS_STREAK;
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
        self.unchanged_read = !failed && read && {
            let key = Sha256::digest(Self::key(call)).into();
            let result = Sha256::digest(&receipt.content).into();
            if self.reads.len() >= RECENT_READS && !self.reads.contains_key(&key) {
                self.reads.clear();
            }
            self.reads.insert(key, result) == Some(result)
        };
        if self.covered_page && !self.unchanged_read && receipt.query.is_some() {
            self.covered_streak = if previous_page == self.pages.last().map(|p| p.0) {
                previous_streak.saturating_add(1)
            } else {
                1
            };
        }
        if failed {
            self.consecutive += 1;
            *self.failed.entry(Self::key(call)).or_default() += 1;
        } else if self.unchanged_read {
            self.consecutive += 1;
        } else {
            if !read {
                self.reads.clear();
                self.pages.clear();
            }
            self.failed.clear();
            self.consecutive = 0;
        }
        self.consecutive >= NO_PROGRESS_STREAK
    }
}
