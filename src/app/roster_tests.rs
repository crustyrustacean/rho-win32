//! Branch roster: generations guard against delayed replies, a session
//! replacement voids the roster, and failures preserve what was there.
//!
//! Ported from rho-egui's `app/roster_tests.rs`. The egui-pixel
//! `click_rename` tests are replaced by what the handler calls
//! (`branch_action`); the modal-dependent ones that need the full modal
//! set are marked and land with the modals.
use super::*;
use crate::app::agent::{BranchAction, BranchEntry, ModalId};
use crate::app::block::ChatBlock;
use crate::app::rpc::{RequestKind, RhoEvent};
use serde_json::json;

fn resume() -> RequestKind {
    RequestKind::ResumeSession {
        path: "other.jsonl".into(),
    }
}
fn switch() -> RequestKind {
    RequestKind::SwitchBranch {
        cursor_id: String::new(),
    }
}

fn previous_session() -> AppState {
    AppState {
        branches: vec![BranchEntry {
            cursor_id: "old".into(),
            label: "Previous".into(),
            active: true,
            is_named: true,
        }],
        branch_selected: Some("old".into()),
        branch_name_input: "unfinished rename".into(),
        ..AppState::default()
    }
}

fn roster_reply(app: &mut AppState, generation: u64) {
    app.handle_response(
        RequestKind::ListBranches {
            generation,
            open_manager: false,
        },
        json!({"branches":[
            {"cursorId":"first","leaf":"1","name":null,"active":false},
            {"cursorId":"second","leaf":"2","name":"Restored","active":true}
        ]}),
    );
}

/// Deliver a roster through the real parser, routed by a pending id, as
/// the floor would: this is what makes the generation guard real.
fn deliver_roster(app: &mut AppState) {
    let id = 100;
    let generation = app.roster_generation;
    app.pending.insert(
        id,
        RequestKind::ListBranches {
            generation,
            open_manager: false,
        },
    );
    let line = json!({"jsonrpc":"2.0","id":100,"result":{"branches":[
        {"cursorId":"first","leaf":"1","name":null,"active":false},
        {"cursorId":"second","leaf":"2","name":"Restored","active":true}
    ]}})
    .to_string();
    let event = crate::app::rpc::parse_line(&line, &mut app.pending).unwrap();
    app.handle_event(event);
    let branches = app.branches.clone();
    assert_eq!(branches.len(), 2);
    assert_eq!(branches[0].cursor_id, "first");
    assert!(!branches[0].active);
    let active = app.active_branch().unwrap();
    assert_eq!(active.cursor_id, "second");
    assert!(active.is_named);
    assert_eq!(active.label, "Restored");
}

#[test]
fn resume_fetches_active_branch_without_opening_manager() {
    let mut app = previous_session();
    app.handle_response(
        resume(),
        json!({"path":"other.jsonl","model":"mock","cwd":".","entryCount":2}),
    );
    let generation = app.roster_generation;
    roster_reply(&mut app, generation);
    assert_eq!(app.open_modal, ModalId::None);
    assert_eq!(app.branch_selected, None);
    assert!(app.branch_name_input.is_empty());
}

#[test]
fn resume_invalidates_old_label_before_refresh_arrives() {
    let mut app = previous_session();
    app.handle_response(
        resume(),
        json!({"path":"other.jsonl","model":"mock","cwd":".","entryCount":2}),
    );
    assert!(
        app.active_branch().is_none(),
        "previous branch still visible during resume"
    );
    assert!(app.branches.is_empty());
}

#[test]
fn new_session_discards_roster_selection_and_rename_draft() {
    let mut app = previous_session();
    app.handle_response(
        RequestKind::NewSession,
        json!({"sessionId":"new","path":"new.jsonl"}),
    );
    assert!(app.branches.is_empty());
    assert_eq!(app.branch_selected, None);
    assert!(app.branch_name_input.is_empty());
}

#[test]
fn failed_operations_preserve_previous_roster() {
    let mut app = previous_session();
    for kind in [resume(), RequestKind::NewSession, switch()] {
        app.handle_event(RhoEvent::RequestError {
            kind,
            error: "not saved".into(),
        });
        assert_eq!(app.branches.len(), 1);
        let active = app.active_branch().unwrap();
        assert_eq!(active.cursor_id, "old");
        assert_eq!(active.label, "Previous");
    }
}

#[test]
fn background_refresh_after_switch_does_not_replace_another_modal() {
    let mut app = previous_session();
    app.handle_response(switch(), json!({"cursorId":"second"}));
    app.open_modal = ModalId::Stats;
    let generation = app.roster_generation;
    roster_reply(&mut app, generation);
    assert_eq!(app.open_modal, ModalId::Stats);
}

#[test]
fn explicit_branch_request_opens_manager() {
    let mut app = previous_session();
    let effects = app.request_roster(true);
    let generation = app.roster_generation;
    assert!(effects.iter().any(|e| matches!(e, Effect::Send(r) if r.kind == (RequestKind::ListBranches { generation, open_manager: true }))));
    let e = app.handle_response(
        RequestKind::ListBranches {
            generation,
            open_manager: true,
        },
        json!({"branches":[
            {"cursorId":"first","name":null,"active":false},
            {"cursorId":"second","name":"Restored","active":true}
        ]}),
    );
    assert!(
        e.iter()
            .any(|x| matches!(x, Effect::ShowBranchesDialog(d) if d.branches.len() == 2)),
        "explicit request opens native Branches dialog: {e:?}"
    );
    assert_eq!(app.branch_selected.as_deref(), Some("second"));
    assert_eq!(app.branch_name_input, "Restored");
}

#[test]
fn rename_after_switch_survives_reordered_refresh() {
    let mut app = previous_session();
    let _ = app.request_roster(true);
    let generation = app.roster_generation;
    app.handle_response(
        RequestKind::ListBranches {
            generation,
            open_manager: true,
        },
        json!({"branches":[
            {"cursorId":"first","name":null,"active":false},
            {"cursorId":"second","name":"Restored","active":true}
        ]}),
    );
    app.handle_response(switch(), json!({"cursorId":"first"}));
    assert_eq!(app.branch_selected.as_deref(), Some("first"));
    assert!(app.branch_name_input.is_empty());
    app.branch_name_input = " Draft ".into();
    // A background refresh that REORDERS the rows must not eat the draft.
    app.handle_response(
        RequestKind::ListBranches {
            generation: app.roster_generation,
            open_manager: false,
        },
        json!({"branches":[
            {"cursorId":"second","name":"Restored","active":false},
            {"cursorId":"first","name":null,"active":true}
        ]}),
    );
    assert_eq!(app.branch_name_input, " Draft ");
    let action = app.branch_action_rename().unwrap();
    assert_eq!(action, BranchAction::Name("first".into(), "Draft".into()));
    let effects = app.handle_branch_action(action);
    assert!(effects.iter().any(|e| matches!(e, Effect::Send(r) if r.kind == RequestKind::NameBranch { cursor_id: "first".into(), name: "Draft".into() })));
}

#[test]
fn delayed_manager_reply_cannot_overwrite_resumed_session() {
    let mut app = previous_session();
    let _ = app.request_roster(true);
    let stale_generation = app.roster_generation;
    app.handle_response(
        resume(),
        json!({"path":"other.jsonl","model":"mock","cwd":".","entryCount":2}),
    );
    deliver_roster(&mut app);
    // The late reply, for the generation BEFORE the resume - carrying the
    // OLD session's roster, which must not come back.
    app.handle_response(
        RequestKind::ListBranches {
            generation: stale_generation,
            open_manager: true,
        },
        json!({"branches":[{"cursorId":"old","name":"Previous","active":true}]}),
    );
    assert_eq!(
        app.active_branch().unwrap().cursor_id,
        "second",
        "a stale roster must not overwrite the resumed session"
    );
    assert_eq!(app.open_modal, ModalId::None);
}

#[test]
fn fork_and_rename_refresh_without_reopening_closed_manager() {
    let mut app = previous_session();
    for kind in [
        RequestKind::Fork,
        RequestKind::NameBranch {
            cursor_id: "second".into(),
            name: "x".into(),
        },
    ] {
        let effects = app.handle_response(kind, json!({"cursorId":"second","name":"Restored"}));
        assert!(effects.iter().any(|e| matches!(e, Effect::Send(r) if matches!(r.kind, RequestKind::ListBranches { open_manager: false, .. }))), "a fork or rename refreshes the roster in the background");
        assert_eq!(app.open_modal, ModalId::None);
    }
}

#[test]
fn switch_clears_the_transcript_and_requests_history_for_the_new_branch() {
    let mut app = previous_session();
    app.transcript.push(ChatBlock::User("old branch".into()));
    let effects = app.handle_response(switch(), json!({"cursorId":"second"}));
    let blocks: Vec<_> = app.transcript.blocks().to_vec();
    assert!(
        blocks
            .iter()
            .any(|b| matches!(b, ChatBlock::Info(s) if s.contains("switched to branch second"))),
        "{blocks:?}"
    );
    assert!(
        !blocks.iter().any(|b| matches!(b, ChatBlock::User(_))),
        "{blocks:?}"
    );
    // The switch reply confirms the active cursor: the OLD active row is
    // no longer marked (the roster that follows brings the new rows).
    assert!(
        app.active_branch().is_none(),
        "the old branch must not stay active: {:?}",
        app.branches
    );
    assert!(effects.iter().any(|e| matches!(e, Effect::Send(r) if r.kind == (RequestKind::GetHistory { generation: app.history_generation, cursor: Some("second".into()) }))));
    assert!(effects.iter().any(|e| matches!(e, Effect::Send(r) if matches!(r.kind, RequestKind::ListBranches { open_manager: false, .. }))));
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::Send(r) if r.kind == RequestKind::GetSessionStats))
    );
}
