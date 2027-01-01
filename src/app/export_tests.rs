//! Export session: the app's half, from the menu command to the archive
//! written where the operator chose. Every step is a pure handler with
//! owned data in and `Effect`s out; the floor's Save dialog and the file
//! write are simulated by feeding back what they would report.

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

fn notice(effects: &Effects) -> Option<&Notice> {
    effects.iter().find_map(|x| match x {
        Effect::Report(n) => Some(n),
        _ => None,
    })
}

fn reply_to(app: &mut AppState, kind: &RequestKind, fixture: Value) -> Effects {
    let id = app
        .pending
        .iter()
        .find(|(_, k)| k.name() == kind.name())
        .map(|(id, _)| *id)
        .unwrap_or_else(|| panic!("no {kind:?} pending: {fixture}"));
    let line = json!({"jsonrpc":"2.0","id":id,"result":fixture}).to_string();
    crate::app::handle_line(app, &line)
}

fn error_to(app: &mut AppState, kind: &RequestKind, message: &str) -> Effects {
    let id = app
        .pending
        .iter()
        .find(|(_, k)| k.name() == kind.name())
        .map(|(id, _)| *id)
        .unwrap_or_else(|| panic!("no {kind:?} pending"));
    let line =
        json!({"jsonrpc":"2.0","id":id,"error":{"code":-32602,"message":message}}).to_string();
    crate::app::handle_line(app, &line)
}

/// Connected to a rho that advertises both halves of session transfer.
fn connected(app: &mut AppState) {
    let _ = app.handle_event(crate::app::rpc::RhoEvent::Ready);
    reply_to(
        app,
        &RequestKind::GetState,
        json!({"model":"m","provider":"p","cwd":"C:/proj","messageCount":0,
               "features":{"sessionTransfer":true,"sessionExport":true},
               "limits":{"maxImportBytes":16777216,"maxExportBytes":16777216}}),
    );
}

#[test]
fn export_session_is_on_the_file_menu_beside_import() {
    let file: Vec<_> = MENUS
        .iter()
        .find(|m| m.name == "File")
        .expect("File menu")
        .items
        .iter()
        .collect();
    let labels: Vec<&str> = file
        .iter()
        .filter_map(|e| match e {
            MenuEntry::Item(MenuItem { label, .. }) => Some(*label),
            MenuEntry::Separator => None,
        })
        .collect();
    assert_eq!(
        labels,
        vec![
            "New session",
            "Open session...",
            "Import session...",
            "Export session...",
            "Exit"
        ]
    );
    assert!(Command::ALL.contains(&Command::ExportSession));
}

#[test]
fn export_asks_where_to_save_and_sends_nothing_yet() {
    let mut app = AppState::default();
    connected(&mut app);
    let e = handle_command(&mut app, Command::ExportSession);
    assert!(
        sent(&e).is_empty(),
        "nothing is sent before the operator picks a path: {e:?}"
    );
    let suggested = e
        .iter()
        .find_map(|x| match x {
            Effect::PickExportFile { suggested } => Some(suggested.clone()),
            _ => None,
        })
        .expect("the floor opens the Save dialog");
    assert!(
        suggested.starts_with("rho-") && suggested.ends_with(".jsonl"),
        "the handoff's suggested name: {suggested}"
    );
}

#[test]
fn export_is_refused_while_a_turn_is_running() {
    let mut app = AppState::default();
    connected(&mut app);
    app.busy = true;
    let e = handle_command(&mut app, Command::ExportSession);
    assert!(sent(&e).is_empty());
    assert!(
        e.iter()
            .all(|x| !matches!(x, Effect::PickExportFile { .. })),
        "no dialog: {e:?}"
    );
    let n = notice(&e).expect("a box");
    assert!(n.message.contains("turn is running"), "{}", n.message);
}

#[test]
fn export_is_refused_without_the_feature_and_says_why() {
    let mut app = AppState::default();
    let _ = app.handle_event(crate::app::rpc::RhoEvent::Ready);
    // sessionTransfer only: an import-capable rho that cannot export.
    reply_to(
        &mut app,
        &RequestKind::GetState,
        json!({"model":"m","provider":"p","cwd":"C:/proj","messageCount":0,
               "features":{"sessionTransfer":true},"limits":{"maxImportBytes":16777216}}),
    );
    let e = handle_command(&mut app, Command::ExportSession);
    assert!(sent(&e).is_empty());
    assert!(
        e.iter()
            .all(|x| !matches!(x, Effect::PickExportFile { .. })),
        "no dialog: {e:?}"
    );
    let n = notice(&e).expect("a box");
    assert!(n.message.contains("newer rho"), "{}", n.message);
    assert!(
        !n.message.contains("import"),
        "it is export that is missing: {}",
        n.message
    );
}

#[test]
fn a_chosen_path_sends_export_session_a_cancel_sends_nothing() {
    let mut app = AppState::default();
    connected(&mut app);
    handle_command(&mut app, Command::ExportSession);
    // Cancel in the Save dialog.
    let e = handle_export_file_chosen(&mut app, None);
    assert!(sent(&e).is_empty(), "a cancel does nothing: {e:?}");
    assert!(
        app.pending.values().all(|k| k.name() != "exportSession"),
        "nothing pending"
    );

    // Pick a path.
    let e = handle_export_file_chosen(&mut app, Some("C:/elsewhere/rho-feedface.jsonl".into()));
    assert_eq!(
        sent(&e),
        vec![&RequestKind::ExportSession],
        "one request, no params"
    );
    assert_eq!(
        app.export_path.as_deref(),
        Some("C:/elsewhere/rho-feedface.jsonl"),
        "remembered for the reply"
    );
}

#[test]
fn the_export_reply_is_written_to_the_chosen_path_and_said_in_the_transcript() {
    let mut app = AppState::default();
    connected(&mut app);
    handle_command(&mut app, Command::ExportSession);
    handle_export_file_chosen(&mut app, Some("C:/elsewhere/rho-feedface.jsonl".into()));
    let e = reply_to(
        &mut app,
        &RequestKind::ExportSession,
        json!({"sessionId":"feedface","jsonl":"{\"type\":\"Header\",\"id\":\"feedface\"}\n","entryCount":142}),
    );
    let write = e
        .iter()
        .find_map(|x| match x {
            Effect::WriteExportFile { path, jsonl, .. } => Some((path.clone(), jsonl.clone())),
            _ => None,
        })
        .expect("the floor writes the file");
    assert_eq!(write.0, "C:/elsewhere/rho-feedface.jsonl");
    assert_eq!(
        write.1, "{\"type\":\"Header\",\"id\":\"feedface\"}\n",
        "the archive verbatim"
    );
    assert_eq!(app.export_path, None, "consumed");
    assert!(
        notice(&e).is_none(),
        "nothing to say until the write lands: {e:?}"
    );

    // The floor confirms the write.
    let e = handle_export_written(
        &mut app,
        "C:/elsewhere/rho-feedface.jsonl".into(),
        Ok(4096),
        142,
    );
    assert!(sent(&e).is_empty(), "nothing further is sent");
    assert!(
        app.transcript.blocks().iter().any(|b| matches!(
            b,
            block::ChatBlock::Info(t) if t.contains("Exported") && t.contains("142") && t.contains("rho-feedface.jsonl")
        )),
        "said in the transcript: {:?}",
        app.transcript.blocks().iter().filter_map(|b| match b { block::ChatBlock::Info(t) => Some(t), _ => None }).collect::<Vec<_>>()
    );
}

#[test]
fn a_failed_write_is_a_box_and_the_draft_is_untouched() {
    let mut app = AppState::default();
    connected(&mut app);
    app.composer.insert("unsent draft");
    handle_command(&mut app, Command::ExportSession);
    handle_export_file_chosen(&mut app, Some("C:/locked/rho-x.jsonl".into()));
    reply_to(
        &mut app,
        &RequestKind::ExportSession,
        json!({"sessionId":"x","jsonl":"{}\n","entryCount":0}),
    );
    let e = handle_export_written(
        &mut app,
        "C:/locked/rho-x.jsonl".into(),
        Err("a file with that name already exists".into()),
        0,
    );
    let n = notice(&e).unwrap_or_else(|| panic!("a box: {e:?}"));
    assert!(n.message.contains("already exists"), "{}", n.message);
    assert!(
        n.message.contains("rho-x.jsonl"),
        "names the file: {}",
        n.message
    );
    assert_eq!(
        app.composer.text, "unsent draft",
        "the draft survives a failed export"
    );
}

#[test]
fn a_refused_export_is_a_box_with_rhos_reason_and_nothing_is_written() {
    let mut app = AppState::default();
    connected(&mut app);
    handle_command(&mut app, Command::ExportSession);
    handle_export_file_chosen(&mut app, Some("C:/elsewhere/rho-x.jsonl".into()));
    let e = error_to(
        &mut app,
        &RequestKind::ExportSession,
        "this session is ephemeral: it has no file to export",
    );
    assert!(
        e.iter()
            .all(|x| !matches!(x, Effect::WriteExportFile { .. })),
        "nothing to write: {e:?}"
    );
    let n = notice(&e).unwrap_or_else(|| panic!("a box: {e:?}"));
    assert!(n.message.contains("ephemeral"), "{}", n.message);
    assert_eq!(app.export_path, None, "consumed");
}
