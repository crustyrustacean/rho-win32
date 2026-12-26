//! The agent stream, into the transcript. rho-egui had no state-level
//! tests for these arms (only the store's own), so these are written
//! from the rules in its code: deltas append to the live block, a
//! different block type finalizes what was live, tool calls pair by
//! name, approvals wait, and the turn's end settles everything.
use super::*;
use crate::app::block::ChatBlock;
use crate::app::rpc::{RequestKind, RhoEvent};

/// The one request these effects send, by kind.
fn sent_kind(effects: &Effects) -> Option<RequestKind> {
    effects.iter().find_map(|e| match e {
        Effect::Send(r) => Some(r.kind.clone()),
        _ => None,
    })
}

fn text_of(blocks: &[ChatBlock]) -> Vec<String> {
    blocks
        .iter()
        .map(|b| match b {
            ChatBlock::User(_) | ChatBlock::Steer(_) | ChatBlock::Info(_) => format!("{b:?}"),
            ChatBlock::Response { text, .. } => format!("Response({text})"),
            ChatBlock::ResponseStreaming(t) => format!("ResponseStreaming({t})"),
            ChatBlock::Reasoning { text, elapsed_secs } => {
                format!("Reasoning({text}, {elapsed_secs})")
            }
            ChatBlock::ReasoningStreaming { text } => format!("ReasoningStreaming({text})"),
            ChatBlock::ToolCall {
                name,
                status,
                output,
                ..
            } => format!("ToolCall({name}, {status:?}, {output:?})"),
            ChatBlock::Approval {
                tool, resolution, ..
            } => format!("Approval({tool}, {resolution:?})"),
        })
        .collect()
}

#[test]
fn message_deltas_accumulate_into_one_live_response() {
    let mut app = AppState::default();
    for d in ["Hel", "lo, ", "world"] {
        app.handle_event(RhoEvent::MessageDelta { delta: d.into() });
    }
    assert_eq!(
        text_of(app.transcript.blocks()),
        ["ResponseStreaming(Hello, world)"]
    );
}

#[test]
fn a_reasoning_delta_starts_a_reasoning_block_and_ends_the_live_response() {
    let mut app = AppState::default();
    app.handle_event(RhoEvent::MessageDelta {
        delta: "partial answer".into(),
    });
    app.handle_event(RhoEvent::ReasoningDelta {
        delta: "thinking".into(),
    });
    app.handle_event(RhoEvent::ReasoningDelta {
        delta: " more".into(),
    });
    assert_eq!(
        text_of(app.transcript.blocks()),
        [
            "Response(partial answer)",
            "ReasoningStreaming(thinking more)"
        ]
    );
}

#[test]
fn agent_start_marks_busy_and_agent_end_settles_everything() {
    let mut app = AppState::default();
    assert!(!app.busy);
    app.handle_event(RhoEvent::AgentStart);
    assert!(app.busy);
    app.handle_event(RhoEvent::ReasoningDelta {
        delta: "think".into(),
    });
    app.handle_event(RhoEvent::MessageDelta {
        delta: "stre".into(),
    });
    app.handle_event(RhoEvent::MessageDelta {
        delta: "amed".into(),
    });
    let effects = app.handle_event(RhoEvent::AgentEnd {
        reply: "streamed".into(),
        duration_ms: 3200,
    });
    assert!(!app.busy);
    assert_eq!(
        text_of(app.transcript.blocks()),
        ["Reasoning(think, 3.2s)", "Response(streamed)"],
        "the live response is finalized; the reply is NOT duplicated"
    );
    // The turn's end refetches the figures.
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::Send(r) if r.kind == RequestKind::GetSessionStats))
    );
}

#[test]
fn agent_end_pushes_the_reply_when_nothing_streamed() {
    let mut app = AppState::default();
    app.handle_event(RhoEvent::AgentStart);
    app.handle_event(RhoEvent::AgentEnd {
        reply: "only reply".into(),
        duration_ms: 10,
    });
    assert_eq!(text_of(app.transcript.blocks()), ["Response(only reply)"]);
}

#[test]
fn an_empty_reply_after_a_streamed_response_adds_nothing() {
    let mut app = AppState::default();
    app.handle_event(RhoEvent::MessageDelta { delta: "x".into() });
    app.handle_event(RhoEvent::AgentEnd {
        reply: String::new(),
        duration_ms: 10,
    });
    assert_eq!(text_of(app.transcript.blocks()), ["Response(x)"]);
}

#[test]
fn a_tool_call_ends_the_live_response_and_waits_as_pending() {
    let mut app = AppState::default();
    app.handle_event(RhoEvent::MessageDelta {
        delta: "let me look".into(),
    });
    app.handle_event(RhoEvent::ToolCall {
        name: "read_file".into(),
        arguments: "{}".into(),
    });
    assert_eq!(
        text_of(app.transcript.blocks()),
        [
            "Response(let me look)",
            "ToolCall(read_file, Pending, None)"
        ]
    );
}

#[test]
fn a_tool_result_lands_on_the_pending_call_with_its_status() {
    let mut app = AppState::default();
    app.handle_event(RhoEvent::ToolCall {
        name: "bash".into(),
        arguments: "{}".into(),
    });
    app.handle_event(RhoEvent::ToolResult {
        name: "bash".into(),
        is_error: true,
        output: "boom".into(),
    });
    app.handle_event(RhoEvent::ToolCall {
        name: "read".into(),
        arguments: "{}".into(),
    });
    app.handle_event(RhoEvent::ToolResult {
        name: "read".into(),
        is_error: false,
        output: String::new(),
    });
    assert_eq!(
        text_of(app.transcript.blocks()),
        [
            "ToolCall(bash, Error, Some(\"boom\"))",
            "ToolCall(read, Success, None)"
        ],
        "an empty output is None, not Some(\"\")"
    );
}

#[test]
fn a_denied_tool_is_marked_denied_with_the_gate_words() {
    let mut app = AppState::default();
    app.handle_event(RhoEvent::ToolCall {
        name: "bash".into(),
        arguments: "rm -rf".into(),
    });
    app.handle_event(RhoEvent::ToolDenied {
        name: "bash".into(),
    });
    assert_eq!(
        text_of(app.transcript.blocks()),
        ["ToolCall(bash, Denied, Some(\"denied by approval gate\"))"]
    );
}

#[test]
fn an_approval_request_waits_as_pending_and_is_resolved_by_index() {
    let mut app = AppState::default();
    app.handle_event(RhoEvent::ApprovalRequest {
        tool: "bash".into(),
        arguments: "ls".into(),
        risk: "high".into(),
    });
    assert_eq!(
        text_of(app.transcript.blocks()),
        ["Approval(bash, Pending)"]
    );

    let effects = app.resolve_approval(0, false, Some("use dir instead".into()));
    assert_eq!(
        text_of(app.transcript.blocks()),
        ["Approval(bash, Redirected(\"use dir instead\"))"]
    );
    assert_eq!(
        sent_kind(&effects),
        Some(RequestKind::ApprovalResponse {
            approved: false,
            message: Some("use dir instead".into())
        })
    );

    let effects = app.resolve_approval(0, true, None);
    assert_eq!(
        text_of(app.transcript.blocks()),
        ["Approval(bash, Approved)"]
    );
    assert_eq!(
        sent_kind(&effects),
        Some(RequestKind::ApprovalResponse {
            approved: true,
            message: None
        })
    );

    let effects = app.resolve_approval(0, false, Some("   ".into()));
    assert_eq!(
        text_of(app.transcript.blocks()),
        ["Approval(bash, Denied)"],
        "a blank redirect is a plain deny"
    );
    assert_eq!(
        sent_kind(&effects),
        Some(RequestKind::ApprovalResponse {
            approved: false,
            message: None
        })
    );
}

#[test]
fn an_agent_error_is_shown_and_ends_the_turn() {
    let mut app = AppState::default();
    app.handle_event(RhoEvent::AgentStart);
    app.handle_event(RhoEvent::AgentError {
        error: "boom".into(),
    });
    assert!(!app.busy);
    assert_eq!(text_of(app.transcript.blocks()), ["Info(\"⚠ boom\")"]);
}

#[test]
fn state_idle_ends_the_turn_if_it_was_busy() {
    let mut app = AppState::default();
    app.handle_event(RhoEvent::AgentStart);
    app.handle_event(RhoEvent::StateChange {
        state: "running".into(),
    });
    assert!(app.busy);
    assert_eq!(app.working_state, "running");
    app.handle_event(RhoEvent::StateChange {
        state: "idle".into(),
    });
    assert!(!app.busy);
}

#[test]
fn submitting_a_message_pushes_it_and_sends_a_prompt() {
    let mut app = AppState::default();
    let effects = app.submit_message("hello");
    assert_eq!(text_of(app.transcript.blocks()), ["User(\"hello\")"]);
    assert_eq!(
        sent_kind(&effects),
        Some(RequestKind::Prompt {
            message: "hello".into(),
            steer: false
        })
    );
}

#[test]
fn submitting_while_busy_steers() {
    let mut app = AppState::default();
    app.handle_event(RhoEvent::AgentStart);
    let effects = app.submit_message("also do X");
    assert_eq!(text_of(app.transcript.blocks()), ["Steer(\"also do X\")"]);
    assert_eq!(
        sent_kind(&effects),
        Some(RequestKind::Prompt {
            message: "also do X".into(),
            steer: true
        })
    );
    assert_eq!(app.steer_count, 1);
    assert_eq!(app.working_state, "steered");
}

#[test]
fn an_empty_submission_is_nothing() {
    let mut app = AppState::default();
    let effects = app.submit_message("   ");
    assert!(effects.is_empty());
    assert!(app.transcript.blocks().is_empty());
}
