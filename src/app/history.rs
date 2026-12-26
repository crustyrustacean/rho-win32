//! Build the operator transcript from stored messages, never model context.
//!
//! Ported from rho-egui's `chat/history.rs`: a `getHistory` reply becomes
//! transcript blocks, built off-screen so a malformed reply cannot leave
//! a half-restored turn. Every error is a `&'static str` the state
//! machine words into a Notice.
//!
//! Rules, each with a test:
//! - a reply for another branch (`expected` cursor set, and different) is
//!   refused outright;
//! - `pinned` / `compacted` resolutions become an Info line before the
//!   entry (not before tool results);
//! - a `user` entry with `origin: agentRecovery` is an Info block, not a
//!   User block, so identical text is told apart on resume;
//! - an assistant entry's `toolCalls` are pushed as `Recorded` calls and
//!   paired with their results BY ID, not by name - so two calls to one
//!   tool collapse into two neutral rows and each result lands on its own;
//! - a tool result with no known call is kept inspectable, labelled by id;
//! - any other role, or a missing field, is an error and nothing is loaded.
#![forbid(unsafe_code)]

use super::block::{ChatBlock, ToolStatus};
use serde_json::Value;
use std::collections::HashMap;

fn field<'a>(value: &'a Value, key: &str) -> Result<&'a str, &'static str> {
    value
        .get(key)
        .and_then(Value::as_str)
        .ok_or("invalid history entry")
}

/// A `getHistory` result -> the transcript's blocks.
///
/// `expected` is the branch the app believes it is on (from a
/// `switchBranch` reply); a reply for another branch is refused. Built
/// off-screen, so a malformed reply cannot leave a half-restored turn:
/// the caller swaps the whole transcript in on `Ok` only.
pub fn blocks(result: &Value, expected: Option<&str>) -> Result<Vec<ChatBlock>, &'static str> {
    let cursor = field(result, "cursorId")?;
    if expected.is_some_and(|id| id != cursor) {
        return Err("history belongs to a different branch");
    }
    let entries = result
        .get("entries")
        .and_then(Value::as_array)
        .ok_or("missing history entries")?;
    let mut blocks = Vec::with_capacity(entries.len());
    // Tool-call id -> the block that will receive its result.
    let mut calls = HashMap::new();
    for entry in entries {
        let text = field(entry, "content")?;
        let role = field(entry, "role")?;
        let marker = match field(entry, "resolution")? {
            "pinned" => Some("Pinned"),
            "compacted" => Some("Compacted · showing original"),
            _ => None,
        };
        // A resolution marker is a note about a conversation entry, not
        // about a tool result.
        if role != "tool"
            && let Some(label) = marker
        {
            blocks.push(ChatBlock::Info(label.into()));
        }
        match role {
            "user" if entry["origin"] == "agentRecovery" => {
                blocks.push(ChatBlock::Info(format!(
                    "Agent recovery
{text}"
                )));
            }
            "user" => blocks.push(ChatBlock::User(text.into())),
            "assistant" => {
                if !text.is_empty() {
                    blocks.push(ChatBlock::Response {
                        text: text.into(),
                        expanded: true,
                    });
                }
                let tools = entry
                    .get("toolCalls")
                    .and_then(Value::as_array)
                    .ok_or("missing tool calls")?;
                for call in tools {
                    calls.insert(field(call, "id")?, blocks.len());
                    blocks.push(ChatBlock::ToolCall {
                        name: field(call, "name")?.into(),
                        args: field(call, "arguments")?.into(),
                        status: ToolStatus::Recorded(None),
                        output: None,
                        expanded: false,
                    });
                }
            }
            "tool" => {
                let id = field(entry, "toolCallId")?;
                if let Some(index) = calls.remove(id)
                    && let ChatBlock::ToolCall { status, output, .. } = &mut blocks[index]
                {
                    *status = ToolStatus::Recorded(marker);
                    *output = Some(text.into());
                } else {
                    // Keep an unmatched result inspectable without guessing its tool.
                    blocks.push(ChatBlock::ToolCall {
                        name: format!("Tool result {id}"),
                        args: String::new(),
                        status: ToolStatus::Recorded(marker),
                        output: Some(text.into()),
                        expanded: false,
                    });
                }
            }
            _ => return Err("unexpected history role"),
        }
    }
    Ok(blocks)
}

#[cfg(test)]
// Tests unwrap and assert by name: that is what tests are for.
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A well-formed entry. An assistant entry always carries `toolCalls`
    /// on the wire (possibly empty) - a reply without it is malformed.
    fn entry(role: &str, content: &str) -> Value {
        let mut v = json!({"entryId":"x","role":role,"content":content,"resolution":"full"});
        if role == "assistant" {
            v["toolCalls"] = json!([]);
        }
        v
    }

    fn conv(blocks: &[ChatBlock]) -> Vec<String> {
        blocks
            .iter()
            .filter_map(|b| match b {
                ChatBlock::User(t) => Some(format!("user: {t}")),
                ChatBlock::Response { text, .. } => Some(format!("assistant: {text}")),
                _ => None,
            })
            .collect()
    }

    fn reply(cursor: &str, entries: Vec<Value>) -> Value {
        json!({"cursorId": cursor, "entries": entries})
    }

    #[test]
    fn a_turn_is_user_then_assistant_in_order() {
        let blocks = blocks(
            &reply(
                "a",
                vec![entry("user", "question"), entry("assistant", "answer")],
            ),
            None,
        )
        .unwrap();
        assert_eq!(conv(&blocks), ["user: question", "assistant: answer"]);
    }

    #[test]
    fn a_reply_for_another_branch_is_refused() {
        let err = blocks(&reply("b", vec![entry("user", "q")]), Some("a")).unwrap_err();
        assert_eq!(err, "history belongs to a different branch");
        // And the expected one, or no expectation, is accepted.
        assert!(blocks(&reply("a", vec![entry("user", "q")]), Some("a")).is_ok());
        assert!(blocks(&reply("a", vec![entry("user", "q")]), None).is_ok());
    }

    #[test]
    fn a_missing_cursor_or_entries_is_an_error() {
        assert_eq!(
            blocks(&json!({"entries":[]}), None).unwrap_err(),
            "invalid history entry"
        );
        assert_eq!(
            blocks(&json!({"cursorId":"a"}), None).unwrap_err(),
            "missing history entries"
        );
    }

    #[test]
    fn pinned_and_compacted_become_info_lines_before_the_entry() {
        let v = reply(
            "b",
            vec![
                json!({"entryId":"1","role":"user","content":"original","resolution":"compacted"}),
                json!({"entryId":"2","role":"assistant","content":"decision","toolCalls":[],"resolution":"pinned"}),
            ],
        );
        let blocks = blocks(&v, None).unwrap();
        assert!(matches!(&blocks[0], ChatBlock::Info(s) if s == "Compacted · showing original"));
        assert_eq!(conv(&blocks), ["user: original", "assistant: decision"]);
        assert!(matches!(&blocks[2], ChatBlock::Info(s) if s == "Pinned"));
    }

    #[test]
    fn same_name_tools_are_neutral_and_paired_by_id() {
        let v = reply(
            "a",
            vec![
                json!({"entryId":"1","role":"assistant","content":"","resolution":"full","toolCalls":[
                {"id":"a1","name":"echo_tool","arguments":"[1]"},
                {"id":"a2","name":"echo_tool","arguments":"[2]"}]}),
                json!({"entryId":"2","role":"tool","toolCallId":"a2","content":"second-output","resolution":"full"}),
                json!({"entryId":"3","role":"tool","toolCallId":"a1","content":"first-output","resolution":"full"}),
            ],
        );
        let blocks = blocks(&v, None).unwrap();
        let calls: Vec<_> = blocks
            .iter()
            .filter_map(|b| match b {
                ChatBlock::ToolCall {
                    args,
                    output,
                    status,
                    expanded,
                    ..
                } => Some((args.clone(), output.clone(), status.clone(), *expanded)),
                _ => None,
            })
            .collect();
        assert_eq!(
            calls.len(),
            2,
            "two calls to one tool are two rows, each with its own result"
        );
        assert_eq!(
            calls[0],
            (
                "[1]".into(),
                Some("first-output".into()),
                ToolStatus::Recorded(None),
                false
            )
        );
        assert_eq!(
            calls[1],
            (
                "[2]".into(),
                Some("second-output".into()),
                ToolStatus::Recorded(None),
                false
            )
        );
    }

    #[test]
    fn a_tool_result_with_no_call_is_kept_and_labelled_by_id() {
        let v = reply(
            "a",
            vec![
                json!({"entryId":"9","role":"tool","toolCallId":"orphan","content":"out","resolution":"full"}),
            ],
        );
        let blocks = blocks(&v, None).unwrap();
        assert!(
            matches!(&blocks[0], ChatBlock::ToolCall { name, status: ToolStatus::Recorded(None), output: Some(o), expanded: false, .. } if name == "Tool result orphan" && o == "out")
        );
    }

    #[test]
    fn a_recovery_entry_is_an_info_block_not_a_user_message() {
        let v = reply(
            "a",
            vec![
                entry("user", "same text"),
                json!({"entryId":"2","role":"user","origin":"agentRecovery","content":"same text","resolution":"full"}),
                entry("assistant", "recovered"),
            ],
        );
        let blocks = blocks(&v, None).unwrap();
        assert_eq!(conv(&blocks), ["user: same text", "assistant: recovered"]);
        assert!(matches!(&blocks[1], ChatBlock::Info(s) if s == "Agent recovery\nsame text"));
    }

    #[test]
    fn an_assistant_with_no_text_still_empties_its_tool_calls() {
        let v = reply(
            "a",
            vec![
                json!({"entryId":"1","role":"assistant","content":"","toolCalls":[],"resolution":"full"}),
            ],
        );
        assert_eq!(blocks(&v, None).unwrap(), vec![]);
    }

    #[test]
    fn an_unknown_role_or_a_missing_field_is_an_error_and_loads_nothing() {
        assert_eq!(
            blocks(&reply("a", vec![entry("system", "x")]), None).unwrap_err(),
            "unexpected history role"
        );
        assert_eq!(
            blocks(&reply("a", vec![json!({"role":"user"})]), None).unwrap_err(),
            "invalid history entry"
        );
        // An assistant entry without toolCalls is malformed, not "no calls".
        assert_eq!(
            blocks(
                &reply(
                    "a",
                    vec![json!({"role":"assistant","content":"x","resolution":"full"})]
                ),
                None
            )
            .unwrap_err(),
            "missing tool calls"
        );
    }
}
