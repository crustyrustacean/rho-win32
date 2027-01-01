//! Import session: the app's half, from the menu command to the imported
//! copy selected in the session list. Every step is a pure handler with
//! owned data in and `Effect`s out; the floor's dialogs are simulated by
//! feeding back what they would report.

use super::*;
use crate::app::rpc::RequestKind;
use serde_json::{Value, json};

fn sent(effects: &Effects) -> Vec<&RequestKind> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::Send(r) => Some(&r.kind),
            _ => None,
        })
        .collect()
}

fn reply(app: &mut AppState, fixture: serde_json::Value) -> Effects {
    let id = *app.pending.keys().next().expect("something is pending");
    handle_line(
        app,
        &json!({"jsonrpc":"2.0","id":id,"result":fixture}).to_string(),
    )
}

fn picker(effects: &Effects) -> Picker {
    effects
        .iter()
        .find_map(|x| match x {
            Effect::ShowPicker(p) => Some(p.clone()),
            _ => None,
        })
        .expect("ShowPicker effect")
}

/// A rho that advertises import, as `getState` reports it.
/// A rho that advertises import, through the real path: `Ready` asks for
/// `getState` (and `listModels`); the state reply is routed to ITS id.
fn import_capable(app: &mut AppState) {
    let _ = app.handle_event(crate::app::rpc::RhoEvent::Ready);
    reply_to(
        app,
        RequestKind::GetState,
        json!({"model":"m","provider":"p","cwd":"C:/proj","messageCount":0,
               "features":{"sessionTransfer":true},"limits":{"maxImportBytes":16777216}}),
    );
}

/// Reply to the pending request of this kind, by its id - never the first
/// pending, which may be another request.
fn pending_id(app: &AppState, kind: &RequestKind) -> u64 {
    app.pending
        .iter()
        .find(|(_, k)| k.name() == kind.name())
        .map(|(id, _)| *id)
        .unwrap_or_else(|| panic!("no {kind:?} pending"))
}

fn reply_to(app: &mut AppState, kind: RequestKind, fixture: Value) -> Effects {
    let id = app
        .pending
        .iter()
        .find(|(_, k)| k.name() == kind.name())
        .map(|(id, _)| *id)
        .unwrap_or_else(|| panic!("no {kind:?} pending: {fixture}"));
    let line = json!({"jsonrpc":"2.0","id":id,"result":fixture}).to_string();
    crate::app::handle_line(app, &line)
}

#[test]
fn import_session_is_on_the_file_menu_beside_open() {
    let file: Vec<_> = MENUS
        .iter()
        .find(|m| m.name == "File")
        .expect("File menu")
        .items
        .iter()
        .collect();
    let labels: Vec<&str> = file
        .iter()
        .filter_map(|i| match i {
            MenuEntry::Item(MenuItem { label, .. }) => Some(*label),
            MenuEntry::Separator => None,
        })
        .collect();
    assert_eq!(
        labels,
        // Export sits after Import; both before Exit.
        vec![
            "New session",
            "Open session...",
            "Import session...",
            "Export session...",
            "Exit"
        ]
    );
    assert!(Command::ALL.contains(&Command::ImportSession));
}

#[test]
fn import_asks_for_a_file_and_nothing_else() {
    let mut app = AppState::default();
    import_capable(&mut app);
    let e = handle_command(&mut app, Command::ImportSession);
    assert!(sent(&e).is_empty(), "no request until a file is read");
    assert!(
        e.iter().any(|x| matches!(x, Effect::PickImportFile)),
        "the floor opens the file dialog: {e:?}"
    );
}

#[test]
fn import_is_refused_without_the_feature_and_says_why() {
    let mut app = AppState::default();
    handle_command(&mut app, Command::ChooseModel);
    reply(
        app_mut(&mut app),
        json!({"model":"m","provider":"p","cwd":"C:/proj"}),
    );
    let e = handle_command(&mut app, Command::ImportSession);
    assert!(
        !e.iter().any(|x| matches!(x, Effect::PickImportFile)),
        "no dialog"
    );
    let notice = e
        .iter()
        .find_map(|x| match x {
            Effect::Report(n) => Some(n),
            _ => None,
        })
        .expect("a notice");
    assert!(notice.message.contains("newer rho"), "{}", notice.message);
}

#[test]
fn a_chosen_file_is_confirmed_with_a_privacy_warning() {
    let mut app = AppState::default();
    import_capable(&mut app);
    let e = handle_import_file_chosen(&app, "C:/elsewhere/rho-feedface.jsonl".into(), 4096);
    assert!(
        sent(&e).is_empty(),
        "nothing is sent before the operator confirms"
    );
    assert_eq!(
        e.iter().count(),
        1,
        "one box, not a warning and then a question: {e:?}"
    );
    let (notice, path) = e
        .iter()
        .find_map(|x| match x {
            Effect::ConfirmImport { notice, path } => Some((notice.clone(), path.clone())),
            _ => None,
        })
        .expect("ConfirmImport effect");
    assert_eq!(path, "C:/elsewhere/rho-feedface.jsonl");
    for word in ["trusted", "prompts", "paths", "not be modified"] {
        assert!(
            notice.message.contains(word),
            "the warning names {word}: {}",
            notice.message
        );
    }
    assert_eq!(notice.question, Some(Question::YesNo));
}

#[test]
fn a_declined_import_does_nothing() {
    let mut app = AppState::default();
    import_capable(&mut app);
    handle_import_file_chosen(&app, "x.jsonl".into(), 10);
    let e = handle_import_confirmed(&app, "x.jsonl".into(), false);
    assert_eq!(e, Effects::none());
}

#[test]
fn a_confirmed_import_reads_the_file_then_sends_the_archive() {
    let mut app = AppState::default();
    import_capable(&mut app);
    let e = handle_import_confirmed(&app, "x.jsonl".into(), true);
    assert!(
        e.iter()
            .any(|x| matches!(x, Effect::ReadImportFile { path } if path == "x.jsonl")),
        "the floor reads the file: {e:?}"
    );
    assert!(sent(&e).is_empty(), "the read comes first");
    let e = handle_import_file_read(
        &mut app,
        "x.jsonl".into(),
        Ok("{\"type\":\"Header\"}\n".into()),
    );
    assert_eq!(
        sent(&e),
        vec![&RequestKind::ImportSession {
            jsonl: "{\"type\":\"Header\"}\n".into()
        }]
    );
}

#[test]
fn an_unreadable_file_is_reported_and_nothing_is_sent() {
    let mut app = AppState::default();
    import_capable(&mut app);
    handle_import_confirmed(&app, "x.jsonl".into(), true);
    let e = handle_import_file_read(&mut app, "x.jsonl".into(), Err("denied".into()));
    assert!(sent(&e).is_empty());
    let notice = e.iter().find_map(|x| match x {
        Effect::Report(n) => Some(n),
        _ => None,
    });
    assert!(
        notice.is_some_and(|n| n.message.contains("x.jsonl") && n.message.contains("denied")),
        "{e:?}"
    );
}

#[test]
fn a_file_past_the_advertised_limit_is_refused_here_before_sending() {
    let mut app = AppState::default();
    import_capable(&mut app);
    let e = handle_import_file_chosen(&app, "big.jsonl".into(), 16777217);
    assert!(sent(&e).is_empty());
    assert!(
        !e.iter().any(|x| matches!(x, Effect::ConfirmImport { .. })),
        "never asks"
    );
    let notice = e.iter().find_map(|x| match x {
        Effect::Report(n) => Some(n),
        _ => None,
    });
    assert!(
        notice.is_some_and(|n| n.message.contains("16777216")),
        "names the limit: {e:?}"
    );
}

#[test]
fn the_import_reply_lists_sessions_and_the_list_reply_selects_the_copy() {
    let mut app = AppState::default();
    import_capable(&mut app);
    handle_import_confirmed(&app, "x.jsonl".into(), true);
    handle_import_file_read(&mut app, "x.jsonl".into(), Ok("{}".into()));
    let e = reply_to(
        &mut app,
        RequestKind::ImportSession {
            jsonl: String::new(),
        },
        json!({"sessionId":"abcd1234","path":"C:/store/1_abcd1234.jsonl","entryCount":7}),
    );
    assert!(
        app.transcript.blocks().iter().any(|b| matches!(
            b,
            block::ChatBlock::Info(t) if t.contains("abcd1234") && t.contains("imported")
        )),
        "said in the transcript"
    );
    assert_eq!(
        sent(&e),
        vec![&RequestKind::ListSessions],
        "the list is refreshed"
    );
    assert_eq!(
        app.import_selection,
        Some("C:/store/1_abcd1234.jsonl".into()),
        "the copy is what the list will select"
    );

    let e = reply_to(
        &mut app,
        RequestKind::ListSessions,
        json!({"sessions":[
            {"path":"older.jsonl","mtimeSecs":1000,"entryCount":3,"sizeKb":1},
            {"path":"C:/store/1_abcd1234.jsonl","mtimeSecs":5000,"entryCount":7,"sizeKb":4},
            {"path":"newer.jsonl","mtimeSecs":9000,"entryCount":2,"sizeKb":1}
        ]}),
    );
    let p = picker(&e);
    assert_eq!(
        p.selected,
        Some(1),
        "the imported copy is the selected row, wherever it sorts: {:?}",
        p.items
    );
    assert_eq!(
        p.items[1].value, "C:/store/1_abcd1234.jsonl",
        "newest first: newer, the copy, older"
    );
    assert_eq!(app.import_selection, None, "consumed");
}

#[test]
fn a_refused_import_is_reported_with_rhos_reason_and_the_list_is_not_refreshed() {
    let mut app = AppState::default();
    import_capable(&mut app);
    handle_import_confirmed(&app, "x.jsonl".into(), true);
    handle_import_file_read(&mut app, "x.jsonl".into(), Ok("{}".into()));
    let id = pending_id(
        &app,
        &RequestKind::ImportSession {
            jsonl: String::new(),
        },
    );
    let e = handle_line(
        &mut app,
        &json!({"jsonrpc":"2.0","id":id,"error":{"code":-32602,"message":"invalid session archive: record 4 is not a session record"}}).to_string(),
    );
    assert!(sent(&e).is_empty(), "no list refresh");
    let notice = e.iter().find_map(|x| match x {
        Effect::Report(n) => Some(n),
        _ => None,
    });
    assert!(
        notice.is_some_and(|n| n.message.contains("record 4")),
        "{e:?}"
    );
    assert_eq!(app.import_selection, None);
}

#[test]
fn import_is_refused_while_a_turn_is_running() {
    let mut app = AppState::default();
    import_capable(&mut app);
    app.busy = true;
    let e = handle_command(&mut app, Command::ImportSession);
    assert!(!e.iter().any(|x| matches!(x, Effect::PickImportFile)));
    let notice = e.iter().find_map(|x| match x {
        Effect::Report(n) => Some(n),
        _ => None,
    });
    assert!(notice.is_some_and(|n| n.message.contains("turn")), "{e:?}");
}

fn app_mut(app: &mut AppState) -> &mut AppState {
    app
}
