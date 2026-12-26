//! rho-egui's `app/history_tests.rs`, the state-level half: the order of a
//! restored conversation, the generation guard, and the error messages. The
//! visible-text half (resolution indicators, collapsed tool calls, the
//! mismatch warning) lands with the chat rendering, which does not exist yet.

use super::Effects;
use crate::app::AppState;
use crate::app::block::ChatBlock;
use crate::app::rpc::{RequestKind, RhoEvent};
use serde_json::{Value, json};

const RESUME: RequestKind = RequestKind::ResumeSession {
    path: String::new(),
};
const SWITCH: RequestKind = RequestKind::SwitchBranch {
    cursor_id: String::new(),
};

/// An app whose transcript holds a turn from the previous branch.
fn previous_turn() -> AppState {
    let mut app = AppState::default();
    app.transcript
        .push(ChatBlock::User("previous branch".into()));
    app
}

/// Deliver a reply to the app's outstanding `getHistory`, the way a real one
/// arrives: through the parser, which turns an `error` object into
/// `RequestError` (and a -32601 into the compatibility warning).
fn reply(app: &mut AppState, fixture: Value) -> Effects {
    let kind = RequestKind::GetHistory {
        generation: app.history_generation,
        cursor: None,
    };
    deliver(app, kind, fixture)
}

/// Route a reply through the parser as if rho had sent it for request `1`.
fn deliver(app: &mut AppState, kind: RequestKind, fixture: Value) -> Effects {
    let mut line = fixture;
    line["id"] = json!(1);
    let mut pending = crate::app::rpc::Pending::default();
    pending.insert(1, kind);
    match crate::app::rpc::parse_line(&line.to_string(), &mut pending) {
        Some(RhoEvent::Response { kind, result }) => app.handle_response(kind, result),
        Some(RhoEvent::RequestError { kind, error }) => {
            app.handle_event(RhoEvent::RequestError { kind, error })
        }
        _ => panic!("fixture did not parse as a reply: {line}"),
    }
}

fn resume(app: &mut AppState) -> Effects {
    app.handle_response(
        RESUME,
        json!({"path":"a.jsonl", "cwd":".", "model":"mock", "entryCount":2}),
    )
}

/// The conversation, as "user: …"/"assistant: …" lines, in order.
fn conversation(app: &AppState) -> Vec<String> {
    app.transcript
        .blocks()
        .iter()
        .filter_map(|block| match block {
            ChatBlock::User(text) => Some(format!("user: {text}")),
            ChatBlock::Response { text, .. } => Some(format!("assistant: {text}")),
            _ => None,
        })
        .collect()
}

fn infos(app: &AppState) -> Vec<String> {
    app.transcript
        .blocks()
        .iter()
        .filter_map(|b| match b {
            ChatBlock::Info(s) => Some(s.clone()),
            _ => None,
        })
        .collect()
}

#[test]
fn resume_then_switch_replaces_conversation_in_order() {
    let mut app = previous_turn();
    resume(&mut app);
    reply(
        &mut app,
        json!({"result":{"cursorId":"a", "entries":[
            {"entryId":"1","role":"user","content":"question","resolution":"full"},
            {"entryId":"2","role":"assistant","content":"answer","toolCalls":[],"resolution":"full"}
        ]}}),
    );
    assert_eq!(conversation(&app), ["user: question", "assistant: answer"]);
    app.handle_response(SWITCH, json!({"cursorId":"b"}));
    reply(
        &mut app,
        json!({"result":{"cursorId":"b", "entries":[
            {"entryId":"1","role":"user","content":"question","resolution":"full"},
            {"entryId":"3","role":"assistant","content":"alternative","toolCalls":[],"resolution":"full"}
        ]}}),
    );
    assert_eq!(
        conversation(&app),
        ["user: question", "assistant: alternative"]
    );
}

#[test]
fn empty_history_removes_old_turn() {
    let mut app = previous_turn();
    resume(&mut app);
    reply(&mut app, json!({"result":{"cursorId":"a","entries":[]}}));
    eprintln!(
        "PROBE transcript={:?} direct={:?}",
        app.transcript.blocks(),
        crate::app::history::blocks(&json!({"cursorId":"a","entries":[]}), None)
    );
    assert!(conversation(&app).is_empty());
}

#[test]
fn failed_resume_or_switch_keeps_old_turn() {
    let mut app = previous_turn();
    for kind in [RESUME, SWITCH] {
        app.handle_event(RhoEvent::RequestError {
            kind,
            error: "write failed".into(),
        });
        assert_eq!(conversation(&app), ["user: previous branch"]);
    }
}

#[test]
fn failed_fetch_after_switch_warns_without_replaying_context() {
    let mut app = previous_turn();
    app.handle_response(SWITCH, json!({"cursorId":"b"}));
    reply(
        &mut app,
        json!({"error":{"code":-32603,"message":"read failed"}}),
    );
    assert!(conversation(&app).is_empty());
    assert!(
        infos(&app)
            .iter()
            .any(|t| t.to_lowercase().contains("history") && t.contains("read failed")),
        "{:?}",
        infos(&app)
    );
}

#[test]
fn older_engine_gives_actionable_compatibility_warning() {
    let mut app = previous_turn();
    resume(&mut app);
    reply(
        &mut app,
        json!({"error":{"code":-32601,"message":"Method not found: getHistory"}}),
    );
    assert!(
        infos(&app).iter().any(|t| t.contains("getHistory")
            && ["upgrade", "update", "unsupported", "does not support"]
                .iter()
                .any(|word| t.to_lowercase().contains(word))),
        "{:?}",
        infos(&app)
    );
    assert!(conversation(&app).is_empty());
}

#[test]
fn delayed_reply_cannot_reintroduce_a_previous_branch() {
    let mut app = previous_turn();
    resume(&mut app);
    let stale_generation = app.history_generation;
    app.handle_response(SWITCH, json!({"cursorId":"b"}));
    reply(&mut app, json!({"result":{"cursorId":"b","entries":[]}}));
    // The reply to the resume's fetch, arriving now, is for an older
    // generation and must be dropped.
    app.handle_response(
        RequestKind::GetHistory {
            generation: stale_generation,
            cursor: None,
        },
        json!({"result":{"cursorId":"a", "entries":[
            {"entryId":"1","role":"user","content":"stale","resolution":"full"}
        ]}}),
    );
    assert!(
        conversation(&app).is_empty(),
        "stale history came back: {:?}",
        conversation(&app)
    );
}

#[test]
fn history_precedes_new_live_turn_and_clears_old_redirect_drafts() {
    let mut app = previous_turn();
    app.redirect_texts.insert(0, "previous draft".into());
    resume(&mut app);
    assert!(app.redirect_texts.is_empty());
    app.transcript.push(ChatBlock::User("new turn".into()));
    reply(
        &mut app,
        json!({"result":{"cursorId":"a", "entries":[
            {"entryId":"1","role":"user","content":"restored","resolution":"full"}
        ]}}),
    );
    assert_eq!(conversation(&app), ["user: restored", "user: new turn"]);
}

#[test]
fn recovery_origin_distinguishes_identical_text_on_resume() {
    let mut app = previous_turn();
    resume(&mut app);
    reply(
        &mut app,
        json!({"result":{"cursorId":"a", "entries":[
            {"entryId":"1","role":"user","content":"Your previous response was empty. Please provide a tool call or text response and try again.","resolution":"full"},
            {"entryId":"2","role":"user","origin":"agentRecovery","content":"Your previous response was empty. Please provide a tool call or text response and try again.","resolution":"full"},
            {"entryId":"3","role":"assistant","content":"recovered","toolCalls":[],"resolution":"full"}
        ]}}),
    );
    assert_eq!(
        conversation(&app),
        [
            "user: Your previous response was empty. Please provide a tool call or text response and try again.",
            "assistant: recovered"
        ]
    );
    let blocks = app.transcript.blocks();
    assert!(
        blocks.windows(3).any(|w| matches!(w,
            [ChatBlock::User(_), ChatBlock::Info(note), ChatBlock::Response { .. }]
            if note.contains("Agent recovery"))),
        "{blocks:?}"
    );
}

#[test]
fn a_redirect_draft_follows_its_approval_when_history_is_prepended() {
    let mut app = previous_turn();
    app.handle_response(SWITCH, json!({"cursorId":"b"}));
    // A live turn with a pending approval at transcript index 0, and a
    // redirect message the user has already typed into it.
    app.handle_event(RhoEvent::ApprovalRequest {
        tool: "edit_file".into(),
        arguments: "src/lib.rs".into(),
        risk: "high".into(),
    });
    let approval_at = app
        .transcript
        .blocks()
        .iter()
        .position(|b| matches!(b, ChatBlock::Approval { .. }))
        .expect("the pending approval");
    app.redirect_texts.insert(approval_at, "use tabs".into());
    reply(
        &mut app,
        json!({"result":{"cursorId":"b","entries":[
            {"entryId":"1","role":"user","content":"restored","resolution":"full"}
        ]}}),
    );
    let shifted = approval_at + 1;
    assert!(
        matches!(app.transcript.blocks()[shifted], ChatBlock::Approval { .. }),
        "the approval moved down by the restored entries"
    );
    assert_eq!(
        app.redirect_texts.get(&shifted).map(String::as_str),
        Some("use tabs"),
        "{:?}",
        app.redirect_texts
    );
    assert!(
        !app.redirect_texts.contains_key(&approval_at),
        "draft still keyed where the approval WAS: {:?}",
        app.redirect_texts
    );
}
