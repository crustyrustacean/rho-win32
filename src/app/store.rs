//! The transcript: what the chat shows, as a plain value.
//!
//! rho-egui kept its blocks in a process-wide `static RwLock<Vec<_>>`
//! and serialized every test on a lock to keep them from interleaving.
//! Here the transcript is a field of `AppState` - a plain struct with
//! methods - so no global, no lock, and tests run in parallel for free.
//!
//! A block is one row of the chat. The streaming variants
//! (`ResponseStreaming`, `ReasoningStreaming`) are the live ones; the
//! `finalize_*` methods turn them into the completed form in place.
#![forbid(unsafe_code)]

use super::block::{ApprovalResolution, ChatBlock, ToolStatus};

/// The transcript: the chat's blocks, in order. A plain value that
/// lives on `AppState`; every method is the port of one rho-egui store
/// function, with the global swapped for `self`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Transcript {
    blocks: Vec<ChatBlock>,
    /// A reasoning block finalized by the ANSWER starting, before rho
    /// reported the turn's duration: it gets its time at agent/end.
    untimed_reasoning: Option<usize>,
    /// Counts changes. `layout::blocks` memoises on it: the rows are
    /// re-parsed when this moves, and only then ([PAIN] #62).
    generation: u64,
}

impl Transcript {
    /// Every mutator calls this first, so the row cache can never
    /// serve rows from a transcript that has since changed.
    fn touch(&mut self) {
        self.generation += 1;
    }

    /// How many times the transcript has changed. Equal across two
    /// reads means nothing changed between them - the memo's key.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Append a block.
    pub fn push(&mut self, block: ChatBlock) {
        self.touch();
        self.blocks.push(block);
    }

    /// Put restored history in front of the live turn.
    pub fn prepend_history(&mut self, history: Vec<ChatBlock>) {
        self.touch();
        let live = std::mem::take(&mut self.blocks);
        let offset = history.len();
        self.blocks = history;
        self.blocks.extend(live);
        // The live indices moved by the length of what was prepended.
        if let Some(i) = &mut self.untimed_reasoning {
            *i += offset;
        }
    }

    /// Flip the expanded flag of a response or tool-call block. Other
    /// blocks, and out-of-range indices, are left alone.
    pub fn toggle_expand(&mut self, index: usize) {
        self.touch();
        if let Some(block) = self.blocks.get_mut(index)
            && let ChatBlock::Response { expanded, .. } | ChatBlock::ToolCall { expanded, .. } =
                block
        {
            *expanded = !*expanded;
        }
    }

    /// The blocks, for layout and tests.
    pub fn blocks(&self) -> &[ChatBlock] {
        &self.blocks
    }

    /// Mark the tool call matching `name` as finished.
    ///
    /// The wire protocol identifies a tool call by name only - there is
    /// no call id - so when the same tool is invoked more than once
    /// concurrently a result can't be matched to its call with certainty.
    /// Searching newest-first and preferring a still-`Pending` block
    /// keeps the common case exact, and makes the failure mode "two calls
    /// share one result" rather than "one call is left spinning forever".
    pub fn finalize_tool_call(&mut self, name: &str, status: ToolStatus, output: Option<String>) {
        self.touch();
        // First pass: the most recent call to this tool that is still pending.
        let target = self.blocks.iter().rposition(|b| matches!(b, ChatBlock::ToolCall { name: n, status: ToolStatus::Pending, .. } if n == name))
            .or_else(|| self.blocks.iter().rposition(|b| matches!(b, ChatBlock::ToolCall { name: n, status: s, .. } if n == name && !matches!(s, ToolStatus::Recorded(_)))));
        if let Some(i) = target
            && let ChatBlock::ToolCall { args, .. } = &self.blocks[i]
        {
            let args = args.clone();
            self.blocks[i] = ChatBlock::ToolCall {
                name: name.to_owned(),
                args,
                status,
                output,
                expanded: false,
            };
        }
    }

    pub fn push_pending_tool_call(&mut self, name: &str, args: &str) {
        self.touch();
        self.blocks.push(ChatBlock::ToolCall {
            name: name.to_owned(),
            args: args.to_owned(),
            status: ToolStatus::Pending,
            output: None,
            expanded: false,
        });
    }

    /// A response delta continues the live response, or starts one. A
    /// live REASONING block ends here (with no time: rho reports the
    /// turn's duration only at agent/end) - rho-egui left it streaming
    /// forever in the reasoning-then-answer case.
    pub fn append_streaming_response(&mut self, delta: &str) {
        self.touch();
        if matches!(
            self.blocks.last(),
            Some(ChatBlock::ReasoningStreaming { .. })
        ) {
            self.finalize_reasoning(String::new());
        }
        match self.blocks.last_mut() {
            Some(ChatBlock::ResponseStreaming(text)) => text.push_str(delta),
            _ => self
                .blocks
                .push(ChatBlock::ResponseStreaming(delta.to_owned())),
        }
    }

    /// The live response becomes a completed one, in place. Expanded by
    /// default: a finalized response is what the user is waiting to read.
    pub fn finalize_streaming_response(&mut self) {
        self.touch();
        // Take the last block out; if it was the live response, put the
        // completed one back in its place; otherwise put it straight
        // back, untouched. One owned match, no second lookup, nothing to
        // unwrap (the house lint forbids both). Order is preserved - it
        // is the last block, pushed back last.
        if let Some(last) = self.blocks.pop() {
            let done = match last {
                ChatBlock::ResponseStreaming(text) => ChatBlock::Response {
                    text,
                    expanded: true,
                },
                other => other,
            };
            self.blocks.push(done);
        }
    }

    /// A reasoning delta continues the live reasoning block, or starts one.
    pub fn append_streaming_reasoning(&mut self, delta: &str) {
        self.touch();
        match self.blocks.last_mut() {
            Some(ChatBlock::ReasoningStreaming { text }) => text.push_str(delta),
            _ => self.blocks.push(ChatBlock::ReasoningStreaming {
                text: delta.to_owned(),
            }),
        }
    }

    /// The live reasoning block becomes a completed one, with its time.
    /// The same owned pop/match/push as `finalize_streaming_response`.
    pub fn finalize_reasoning(&mut self, elapsed_secs: String) {
        self.touch();
        if let Some(last) = self.blocks.pop() {
            let done = match last {
                ChatBlock::ReasoningStreaming { text } => {
                    if elapsed_secs.is_empty() {
                        self.untimed_reasoning = Some(self.blocks.len());
                    } else {
                        self.untimed_reasoning = None;
                    }
                    ChatBlock::Reasoning { text, elapsed_secs }
                }
                other => other,
            };
            self.blocks.push(done);
        }
    }

    /// agent/end: give the turn's duration to a reasoning block that was
    /// finalized before the duration was known.
    pub fn stamp_untimed_reasoning(&mut self, elapsed_secs: String) {
        self.touch();
        if let Some(i) = self.untimed_reasoning.take()
            && let Some(ChatBlock::Reasoning {
                elapsed_secs: e, ..
            }) = self.blocks.get_mut(i)
        {
            *e = elapsed_secs;
        }
    }

    /// `agent/end`'s reply, if the stream did not already produce one.
    pub fn push_final_response_if_missing(&mut self, reply: String) {
        self.touch();
        if reply.is_empty() {
            return;
        }
        if !matches!(self.blocks.last(), Some(ChatBlock::Response { .. })) {
            self.blocks.push(ChatBlock::Response {
                text: reply,
                expanded: true,
            });
        }
    }

    pub fn push_approval(&mut self, tool: &str, arguments: &str, risk: &str) {
        self.touch();
        self.blocks.push(ChatBlock::Approval {
            tool: tool.to_owned(),
            arguments: arguments.to_owned(),
            risk: risk.to_owned(),
            resolution: ApprovalResolution::Pending,
        });
    }

    pub fn resolve_approval(&mut self, index: usize, resolution: ApprovalResolution) {
        self.touch();
        if let Some(ChatBlock::Approval { resolution: r, .. }) = self.blocks.get_mut(index) {
            *r = resolution;
        }
    }
}

#[cfg(test)]
// Tests unwrap and expect: that is what tests are for.
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;
    use crate::app::block::{ApprovalResolution, ChatBlock, ToolStatus};

    #[test]
    fn prepend_history_puts_restored_blocks_above_the_live_turn() {
        let mut t = Transcript::default();
        t.push(ChatBlock::User("new turn".into()));
        t.prepend_history(vec![
            ChatBlock::User("restored".into()),
            ChatBlock::Response {
                text: "answer".into(),
                expanded: false,
            },
        ]);
        let texts: Vec<&str> = t
            .blocks()
            .iter()
            .map(|b| match b {
                ChatBlock::User(u) => u.as_str(),
                ChatBlock::Response { text, .. } => text.as_str(),
                _ => "",
            })
            .collect();
        assert_eq!(texts, ["restored", "answer", "new turn"]);
    }

    #[test]
    fn toggle_expand_flips_response_and_tool_call_and_ignores_the_rest() {
        let mut t = Transcript::default();
        t.push(ChatBlock::Info("not expandable".into()));
        t.push(ChatBlock::Response {
            text: "a".into(),
            expanded: false,
        });
        t.push(ChatBlock::ToolCall {
            name: "t".into(),
            args: String::new(),
            status: ToolStatus::Success,
            output: None,
            expanded: false,
        });
        t.toggle_expand(0);
        t.toggle_expand(1);
        t.toggle_expand(2);
        t.toggle_expand(9);
        assert!(matches!(t.blocks()[0], ChatBlock::Info(_)));
        assert!(matches!(
            t.blocks()[1],
            ChatBlock::Response { expanded: true, .. }
        ));
        assert!(matches!(
            t.blocks()[2],
            ChatBlock::ToolCall { expanded: true, .. }
        ));
    }

    fn tool_names(t: &Transcript) -> Vec<(String, String)> {
        t.blocks()
            .iter()
            .filter_map(|b| match b {
                ChatBlock::ToolCall { name, status, .. } => {
                    Some((name.clone(), format!("{status:?}")))
                }
                _ => None,
            })
            .collect()
    }

    #[test]
    fn finalize_prefers_pending_over_completed() {
        let mut t = Transcript::default();
        t.push_pending_tool_call("read", "{\"a\":1}");
        t.finalize_tool_call("read", ToolStatus::Success, Some("one".into()));
        t.push_pending_tool_call("read", "{\"b\":2}");
        t.finalize_tool_call("read", ToolStatus::Error, Some("two".into()));
        let names = tool_names(&t);
        assert_eq!(names.len(), 2);
        assert_eq!(names[0].1, "Success", "first call keeps its own result");
        assert_eq!(names[1].1, "Error", "second call receives the new result");
    }

    /// The case the "prefer pending" first pass exists for: two calls to
    /// one tool are in flight, the NEWER one finishes first, and then the
    /// OLDER one's result arrives. Newest-first alone would re-finish the
    /// newer call and leave the older one spinning forever.
    #[test]
    fn a_result_for_an_old_call_lands_on_it_when_the_newer_one_already_finished() {
        let mut t = Transcript::default();
        t.push_pending_tool_call("read", "{\"old\"}");
        t.push_pending_tool_call("read", "{\"new\"}");
        // The newer call's result comes first.
        t.finalize_tool_call("read", ToolStatus::Success, Some("new".into()));
        // Then the older call's result.
        t.finalize_tool_call("read", ToolStatus::Error, Some("old".into()));
        let statuses: Vec<_> = t
            .blocks()
            .iter()
            .map(|b| match b {
                ChatBlock::ToolCall { status, output, .. } => format!("{status:?}:{output:?}"),
                _ => String::new(),
            })
            .collect();
        assert_eq!(
            statuses,
            vec!["Error:Some(\"old\")", "Success:Some(\"new\")"]
        );
    }

    #[test]
    fn finalize_preserves_args_of_matched_block() {
        let mut t = Transcript::default();
        t.push_pending_tool_call("grep", "{\"pattern\":\"x\"}");
        t.finalize_tool_call("grep", ToolStatus::Success, None);
        match t.blocks().first().unwrap() {
            ChatBlock::ToolCall { args, output, .. } => {
                assert_eq!(args, "{\"pattern\":\"x\"}");
                assert!(output.is_none());
            }
            other => panic!("expected ToolCall, got {other:?}"),
        }
    }

    #[test]
    fn finalize_unknown_tool_is_a_noop() {
        let mut t = Transcript::default();
        t.push_pending_tool_call("read", "{}");
        t.finalize_tool_call("never_called", ToolStatus::Success, Some("x".into()));
        assert_eq!(tool_names(&t), vec![("read".into(), "Pending".into())]);
    }

    #[test]
    fn streaming_response_finalizes_once() {
        let mut t = Transcript::default();
        t.append_streaming_response("hel");
        t.append_streaming_response("lo");
        assert!(matches!(t.blocks().last(), Some(ChatBlock::ResponseStreaming(s)) if s == "hello"));
        t.finalize_streaming_response();
        assert!(
            matches!(t.blocks().last(), Some(ChatBlock::Response { text, expanded: true }) if text == "hello")
        );
    }

    /// A reasoning block the answer cut short gets the turn's time
    /// when agent/end reports it.
    #[test]
    fn an_untimed_reasoning_block_is_stamped_at_agent_end() {
        let mut t = Transcript::default();
        t.append_streaming_reasoning("think");
        t.append_streaming_response("answer");
        assert!(
            matches!(&t.blocks()[0], ChatBlock::Reasoning { elapsed_secs, .. } if elapsed_secs.is_empty())
        );
        t.stamp_untimed_reasoning("3.2s".into());
        assert!(
            matches!(&t.blocks()[0], ChatBlock::Reasoning { elapsed_secs, .. } if elapsed_secs == "3.2s"),
            "{:?}",
            t.blocks()
        );
        // Stamped once: a second call does nothing.
        t.stamp_untimed_reasoning("9.9s".into());
        assert!(
            matches!(&t.blocks()[0], ChatBlock::Reasoning { elapsed_secs, .. } if elapsed_secs == "3.2s")
        );
    }

    #[test]
    fn approval_resolution_by_index() {
        let mut t = Transcript::default();
        t.push_approval("shell", "ls", "high");
        t.push_approval("read", "x", "low");
        t.resolve_approval(1, ApprovalResolution::Denied);
        let r: Vec<_> = t
            .blocks()
            .iter()
            .filter_map(|b| match b {
                ChatBlock::Approval { resolution, .. } => Some(format!("{resolution:?}")),
                _ => None,
            })
            .collect();
        assert_eq!(r, vec!["Pending", "Denied"]);
    }
}
