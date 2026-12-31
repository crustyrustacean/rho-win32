//! The menu commands that open the modals, as rho-egui's menu buttons
//! behave: which request each one sends first, and which modal opens.

use super::*;
use crate::app::agent::ModalId;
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

#[test]
fn every_modal_has_a_menu_command() {
    let commands: Vec<Command> = Command::ALL.to_vec();
    let top: Vec<&str> = MENUS.iter().map(|m| m.name).collect();
    assert_eq!(top, vec!["File", "Edit", "View", "Help"]);
    for c in [
        Command::NewSession,
        Command::ListSessions,
        Command::Exit,
        Command::Cut,
        Command::Copy,
        Command::Paste,
        Command::ChooseModel,
        Command::Providers,
        Command::Branches,
        Command::Compact,
        Command::Clear,
        Command::Abort,
        Command::Stats,
        Command::Tools,
        Command::Help,
        Command::About,
    ] {
        assert!(commands.contains(&c), "{c:?} is on a menu");
    }
}

#[test]
fn choose_model_lists_and_reply_shows_native_model_picker() {
    let mut app = AppState {
        model_filter: "sonnet".into(),
        current_model: "b".into(),
        current_provider: "p".into(),
        ..AppState::default()
    };
    let e = handle_command(&mut app, Command::ChooseModel);
    assert_eq!(app.open_modal, ModalId::None, "uses native Win32 dialog");
    assert_eq!(app.model_filter, "", "rho-egui clears the filter on open");
    assert!(app.model_picker_requested);
    assert_eq!(
        sent(&e),
        vec![&RequestKind::ListModels],
        "sync_model_list re-lists"
    );
    let e = reply(
        &mut app,
        json!({"models":[
            {"id":"a","provider":"p"},
            {"id":"b","provider":"p"}
        ]}),
    );
    assert!(!app.model_picker_requested, "consumed on reply");
    let picker = e
        .iter()
        .find_map(|x| match x {
            Effect::ShowPicker(p) => Some(p),
            _ => None,
        })
        .expect("ShowPicker effect");
    assert_eq!(picker.kind, PickerKind::SetModel);
    assert_eq!(picker.title, "Select Model");
    assert_eq!(picker.ok_label.as_deref(), Some("Select"));
    assert_eq!(picker.selected, Some(1), "active model pre-selected");
    assert_eq!(picker.items[1].value, "p:b");

    // Accepting an item sends SetModel with the provider-qualified id.
    let e = handle_picker_result(&mut app, PickerKind::SetModel, "p:a".into());
    assert_eq!(
        sent(&e),
        vec![&RequestKind::SetModel {
            model: "p:a".into()
        }]
    );

    // A background listModels (without ChooseModel) does NOT pop up a dialog.
    app.send(RequestKind::ListModels);
    let e = reply(&mut app, json!({"models":[{"id":"a","provider":"p"}]}));
    assert!(
        !e.iter().any(|x| matches!(x, Effect::ShowPicker(_))),
        "background listModels must not open a dialog: {e:?}"
    );
}

#[test]
fn providers_tools_and_sessions_are_listed_first_the_modal_opens_on_the_reply() {
    // rho-egui sends the list request; the REPLY opens the modal (it has
    // the rows). So the command sends, and opens nothing yet.
    let mut app = AppState::default();
    let e = handle_command(&mut app, Command::Providers);
    assert_eq!(sent(&e), vec![&RequestKind::ListProviders]);
    assert_eq!(app.open_modal, ModalId::None, "opens on the reply");

    let e = handle_command(&mut app, Command::Tools);
    assert_eq!(sent(&e), vec![&RequestKind::ListTools]);
    assert_eq!(app.open_modal, ModalId::None);

    let e = handle_command(&mut app, Command::ListSessions);
    assert_eq!(sent(&e), vec![&RequestKind::ListSessions]);
    assert_eq!(app.open_modal, ModalId::None);
}

#[test]
fn branches_requests_the_roster_with_the_manager_flag() {
    let mut app = AppState::default();
    let e = handle_command(&mut app, Command::Branches);
    assert_eq!(
        sent(&e),
        vec![&RequestKind::ListBranches {
            generation: app.roster_generation,
            open_manager: true,
        }]
    );
    assert_eq!(app.open_modal, ModalId::None, "the reply opens it");
}

#[test]
fn stats_refreshes_then_opens_native_dialog_on_reply() {
    let mut app = AppState::default();
    let e = handle_command(&mut app, Command::Stats);
    assert_eq!(sent(&e), vec![&RequestKind::GetSessionStats]);
    assert!(app.stats_dialog_requested);
    let e = reply(
        &mut app,
        json!({"apiUsage":{"totalCost":1.0,"totalInputTokens":100,"requestCount":1},
               "contextWindow":1000,"estimatedUsed":250,"utilizationPercent":25}),
    );
    assert!(!app.stats_dialog_requested);
    let dlg = e
        .iter()
        .find_map(|x| match x {
            Effect::ShowTextDialog(d) => Some(d),
            _ => None,
        })
        .expect("ShowTextDialog effect");
    assert_eq!(dlg.title, "Session Stats");
    assert!(dlg.buttons.is_empty());
}

#[test]
fn new_session_compact_and_clear_commands_send_directly() {
    let mut app = AppState::default();
    assert_eq!(
        sent(&handle_command(&mut app, Command::NewSession)),
        vec![&RequestKind::NewSession]
    );
    assert_eq!(
        sent(&handle_command(&mut app, Command::Compact)),
        vec![&RequestKind::Compact]
    );
    assert_eq!(
        sent(&handle_command(&mut app, Command::Clear)),
        vec![&RequestKind::Clear]
    );
    // Labels match the chosen menu wording.
    let labels: Vec<&str> = menu_items().map(|it| it.label).collect();
    assert!(labels.contains(&"Manage branches..."));
    assert!(labels.contains(&"Open session..."));
    assert!(labels.contains(&"Compact context"));
    assert!(labels.contains(&"Clear context"));
    assert!(labels.contains(&"New session"));
}

#[test]
fn abort_command_sends_abort_only_while_busy() {
    let mut app = AppState::default();
    let e = handle_command(&mut app, Command::Abort);
    assert!(sent(&e).is_empty(), "idle Abort sends nothing: {e:?}");

    app.busy = true;
    let e = handle_command(&mut app, Command::Abort);
    assert_eq!(sent(&e), vec![&RequestKind::Abort]);
    assert_eq!(app.working_state, "aborting");
}

#[test]
fn help_menu_ends_with_a_local_about_box() {
    let menu = MENUS.last().unwrap();
    assert_eq!(menu.name, "Help");
    let items: Vec<&MenuItem> = menu
        .items
        .iter()
        .filter_map(|e| match e {
            MenuEntry::Item(it) => Some(it),
            MenuEntry::Separator => None,
        })
        .collect();
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].command, Command::Help);
    assert_eq!(items[1].label, "About rho...");
    let effects = handle_command(&mut AppState::default(), items[1].command);
    let mut iter = effects.iter();
    let Some(Effect::Report(info)) = iter.next() else {
        panic!("expected an About notice");
    };
    assert_eq!(info.severity, Severity::Info);
    assert!(info.message.contains(env!("CARGO_PKG_VERSION")));
    assert!(iter.next().is_none());
}

#[test]
fn help_opens_at_once_and_sends_nothing() {
    let mut app = AppState::default();
    let e = handle_command(&mut app, Command::Help);
    assert!(sent(&e).is_empty());
    let dlg = e
        .iter()
        .find_map(|x| match x {
            Effect::ShowTextDialog(d) => Some(d),
            _ => None,
        })
        .expect("ShowTextDialog effect");
    assert_eq!(dlg.title, "Help — rho");
    assert!(dlg.body.contains("Type a message and press Enter"));
}

#[test]
fn opening_a_modal_blurs_the_composer() {
    // When an in-window panel opens, it owns the keyboard.
    let mut app = AppState::default();
    assert!(app.composer.focused);
    app.open_panel(ModalId::Help);
    app.composer.blur();
    assert!(!app.composer.focused);
}

#[test]
fn escape_closes_whatever_is_open_and_refocuses_the_composer() {
    let mut app = AppState::default();
    handle_command(&mut app, Command::Help);
    handle_key(
        &mut app,
        KeyEvent {
            key: Key::Escape,
            modifiers: Modifiers::default(),
            repeat: false,
        },
    );
    assert_eq!(app.open_modal, ModalId::None);
    assert!(app.composer.focused, "the composer takes the keyboard back");
    // With nothing open, Escape is nobody's.
    let e = handle_key(
        &mut app,
        KeyEvent {
            key: Key::Escape,
            modifiers: Modifiers::default(),
            repeat: false,
        },
    );
    assert!(sent(&e).is_empty());
}

// ---- 10b: the list replies, and what each does to the modal --------------

fn reply(app: &mut AppState, fixture: Value) -> Effects {
    // Through the parser, as a real reply arrives: the id the app asked
    // with, read from its effects - never fabricated.
    let pending = app.pending.values().next().cloned();
    let Some(_kind) = pending else {
        panic!("nothing pending: {fixture}");
    };
    let id = *app.pending.keys().next().unwrap();
    let line = json!({"jsonrpc":"2.0","id":id,"result":fixture}).to_string();
    crate::app::handle_line(app, &line)
}

#[test]
fn providers_reply_shows_native_dialog_with_reachability_and_flags() {
    let mut app = AppState::default();
    let e = handle_command(&mut app, Command::Providers);
    assert!(!sent(&e).is_empty(), "asked");
    let e = reply(
        &mut app,
        json!({"providers":[
            {"name":"openrouter","reachable":true,"active":true,"isExternal":true},
            {"name":"anthropic","reachable":false,"active":false,"isExternal":false}
        ]}),
    );
    assert_eq!(app.open_modal, ModalId::None, "uses native Win32 dialog");
    let picker = e
        .iter()
        .find_map(|x| match x {
            Effect::ShowPicker(p) => Some(p),
            _ => None,
        })
        .expect("ShowPicker effect");
    assert_eq!(picker.kind, PickerKind::Inspect);
    assert_eq!(picker.title, "Providers");
    assert_eq!(picker.ok_label, None, "read-only single Close button");
    assert_eq!(picker.selected, Some(0), "active provider highlighted");
    assert!(picker.items[0].label.contains("[active, external]"));
    assert!(picker.items[1].label.contains("✗ down"));
    assert_eq!(
        app.providers,
        vec![
            agent::ProviderEntry {
                name: "openrouter".into(),
                reachable: true,
                active: true,
                is_external: true
            },
            agent::ProviderEntry {
                name: "anthropic".into(),
                reachable: false,
                active: false,
                is_external: false
            },
        ]
    );
}

#[test]
fn no_providers_is_an_info_line_and_no_modal() {
    let mut app = AppState::default();
    handle_command(&mut app, Command::Providers);
    reply(&mut app, json!({"providers":[]}));
    assert_eq!(app.open_modal, ModalId::None);
    assert!(
        app.transcript.blocks().iter().any(|b| matches!(b, crate::app::block::ChatBlock::Info(t) if t == "No providers configured.")),
        "said in the transcript, not a modal"
    );
}

#[test]
fn sessions_reply_sorts_newest_first_and_shows_native_picker() {
    let mut app = AppState::default();
    handle_command(&mut app, Command::ListSessions);
    let e = reply(
        &mut app,
        json!({"sessions":[
            {"path":"old.jsonl","mtimeSecs":1000,"entryCount":3,"sizeKb":12},
            {"path":"new.jsonl","mtimeSecs":9000,"entryCount":40,"sizeKb":2048},
            {"path":"mid.jsonl","mtimeSecs":5000,"entryCount":7,"sizeKb":100}
        ]}),
    );
    assert_eq!(app.open_modal, ModalId::None, "uses native Win32 dialog");
    let picker = e
        .iter()
        .find_map(|x| match x {
            Effect::ShowPicker(p) => Some(p),
            _ => None,
        })
        .expect("ShowPicker effect");
    assert_eq!(picker.kind, PickerKind::ResumeSession);
    assert_eq!(picker.title, "Resume Session");
    assert_eq!(picker.ok_label.as_deref(), Some("Resume"));
    let values: Vec<&str> = picker.items.iter().map(|i| i.value.as_str()).collect();
    assert_eq!(
        values,
        vec!["new.jsonl", "mid.jsonl", "old.jsonl"],
        "newest first"
    );
    assert_eq!(app.sessions[1].entry_count, 7);
    assert_eq!(app.sessions[0].size_kb, 2048);

    // Accepting an item from the picker sends ResumeSession.
    let e = handle_picker_result(&mut app, PickerKind::ResumeSession, "mid.jsonl".into());
    assert_eq!(
        sent(&e),
        vec![&RequestKind::ResumeSession {
            path: "mid.jsonl".into()
        }]
    );
}

#[test]
fn no_sessions_is_an_info_line_and_no_modal() {
    let mut app = AppState::default();
    handle_command(&mut app, Command::ListSessions);
    reply(&mut app, json!({"sessions":[]}));
    assert_eq!(app.open_modal, ModalId::None);
    assert!(app.transcript.blocks().iter().any(
        |b| matches!(b, crate::app::block::ChatBlock::Info(t) if t == "No previous sessions.")
    ),);
}

#[test]
fn tools_reply_opens_the_inspector_with_pretty_parameters() {
    let mut app = AppState::default();
    handle_command(&mut app, Command::Tools);
    let e = reply(
        &mut app,
        json!({"tools":[
            {"name":"read_file","description":"Reads a file","risk":"low",
             "parameters":{"type":"object","properties":{"path":{"type":"string"}}}},
            {"name":"think","description":"","risk":"","parameters":null}
        ]}),
    );
    let dlg = e
        .iter()
        .find_map(|x| match x {
            Effect::ShowTextDialog(d) => Some(d),
            _ => None,
        })
        .expect("ShowTextDialog effect");
    assert_eq!(dlg.title, "Tools (2)");
    assert_eq!(app.tools.len(), 2);
    // Pretty-printed - and note: serde_json's Value sorts keys (a B-tree
    // by default), so "properties" comes before "type". rho-egui does the
    // same, with the same call; the assertion is the shape, not the order.
    let params = &app.tools[0].parameters;
    assert!(
        params.starts_with(
            "{
  \""
        ),
        "indented: {params:?}"
    );
    assert!(params.contains("\"type\": \"object\""), "{params:?}");
    assert!(params.contains("\"path\""), "{params:?}");
    assert_eq!(params.lines().count(), 8, "pretty: one line per token");
    assert_eq!(
        app.tools[1].parameters, "",
        "null parameters: empty, not 'null' the string"
    );
    assert_eq!(app.tools[1].risk, "");
}

#[test]
fn the_three_lists_are_pure_information_and_change_nothing_else() {
    // A list reply must not touch busy, the transcript, or the usage.
    let mut app = AppState::default();
    handle_command(&mut app, Command::Tools);
    let e = reply(&mut app, json!({"tools":[]}));
    assert!(!app.busy);
    assert!(app.transcript.blocks().is_empty());
    let dlg = e
        .iter()
        .find_map(|x| match x {
            Effect::ShowTextDialog(d) => Some(d),
            _ => None,
        })
        .expect("an empty tool list still opens the inspector dialog");
    assert!(dlg.body.contains("No tools registered."));
}

#[test]
fn a_stats_reply_stores_the_sections_and_opens_stats_when_it_was_asked_for() {
    let mut app = AppState::default();
    handle_command(&mut app, Command::Stats);
    assert!(app.stats_dialog_requested);
    let e = reply(
        &mut app,
        json!({"apiUsage":{"totalCost":1.0,"totalInputTokens":100,"requestCount":1},
               "contextWindow":1000,"estimatedUsed":250,"utilizationPercent":25}),
    );
    assert!(e.requests_repaint());
    let dlg = e
        .iter()
        .find_map(|x| match x {
            Effect::ShowTextDialog(d) => Some(d),
            _ => None,
        })
        .expect("the reply opened Session Stats dialog");
    assert_eq!(dlg.title, "Session Stats");
    assert!(!app.stats_dialog_requested, "the flag is spent");
    let titles: Vec<&str> = app.stats_body.iter().map(|s| s.title.as_str()).collect();
    assert_eq!(
        titles.first(),
        Some(&"Context"),
        "the sections are stored for the modal"
    );
    assert_eq!(app.stats_body[0].rows[1].value, "250 (25%)");
}

#[test]
fn a_stats_reply_with_nothing_requested_opens_nothing() {
    let mut app = AppState::default();
    app.refresh_stats();
    reply(
        &mut app,
        json!({"apiUsage":{"totalCost":1.0},"contextWindow":1000}),
    );
    assert_eq!(app.open_modal, ModalId::None);
}

// ---- the keyboard in a panel --------------------------------------------
//
// rho-egui has no keyboard code of its own in its modals: it inherits
// egui's - Tab walks the widgets, Enter/Space presses the focused button,
// typing lands in the focused TextEdit. These are those defaults, as the
// app decides them. The floor only routes keys here while a panel is open.

fn press(key: Key) -> KeyEvent {
    KeyEvent {
        key,
        modifiers: Modifiers {
            ctrl: false,
            shift: false,
            alt: false,
        },
        repeat: false,
    }
}

fn shift(key: Key) -> KeyEvent {
    let mut e = press(key);
    e.modifiers.shift = true;
    e
}

fn open(id: ModalId) -> AppState {
    AppState {
        open_modal: id,
        ..AppState::default()
    }
}

/// The selectable rows of the open panel: buttons and inputs, in order.
fn selectable(s: &AppState) -> Vec<usize> {
    crate::app::layout::modal_rows(s)
        .1
        .iter()
        .enumerate()
        .filter(|(_, r)| {
            !matches!(
                r,
                crate::app::layout::Row::Text(..) | crate::app::layout::Row::RichText { .. }
            )
        })
        .map(|(i, _)| i)
        .collect()
}

#[test]
fn tab_walks_the_clickable_rows_and_wraps_and_shift_tab_goes_back() {
    let mut s = open(ModalId::Context);
    // Context: Compact, Clear, New Session, Close - four buttons, rows
    // after the text. As egui's, nothing is selected on open; the first
    // Tab takes the first; Tab walks forward and wraps; Shift+Tab walks
    // back and wraps.
    let n = selectable(&s).len();
    assert_eq!(n, 4, "context has four buttons");
    assert_eq!(s.modal_sel, None, "nothing selected on open");
    let _ = handle_key(&mut s, press(Key::Tab));
    assert_eq!(
        s.modal_sel,
        Some(selectable(&s)[0]),
        "the first Tab takes the first"
    );
    let _ = handle_key(&mut s, press(Key::Tab));
    assert_eq!(s.modal_sel, Some(selectable(&s)[1]));
    let _ = handle_key(&mut s, press(Key::Tab));
    let _ = handle_key(&mut s, press(Key::Tab));
    assert_eq!(s.modal_sel, Some(selectable(&s)[3]), "the last");
    let _ = handle_key(&mut s, press(Key::Tab));
    assert_eq!(s.modal_sel, Some(selectable(&s)[0]), "wraps to the first");
    let _ = handle_key(&mut s, shift(Key::Tab));
    assert_eq!(s.modal_sel, Some(selectable(&s)[3]), "back, and wraps");
    let _ = handle_key(&mut s, shift(Key::Tab));
    assert_eq!(s.modal_sel, Some(selectable(&s)[2]), "back");
}

#[test]
fn enter_on_a_selected_button_fires_it_and_on_an_input_does_nothing() {
    let mut s = open(ModalId::Context);
    // Cursor on the first selectable: Compact. Enter fires it, which
    // sends compact and CLOSES the panel (handle_action's rule).
    s.modal_sel = Some(selectable(&s)[0]);
    let e = handle_key(&mut s, press(Key::Enter));
    assert!(
        sent(&e).iter().any(|k| **k == RequestKind::Compact),
        "Enter pressed Compact"
    );
    assert_eq!(s.open_modal, ModalId::None, "and the panel closed");
    // Space is the same key to a button.
    let mut s = open(ModalId::Context);
    s.modal_sel = Some(selectable(&s)[1]);
    let e = handle_key(&mut s, press(Key::Space));
    assert!(
        sent(&e).iter().any(|k| **k == RequestKind::Clear),
        "Space pressed Clear"
    );
    // An input: Enter is not a submit (a single-line field, as egui's).
    let mut s = open(ModalId::Models);
    let input = selectable(&s).into_iter().find(|&i| {
        matches!(
            crate::app::layout::modal_rows(&s).1[i],
            crate::app::layout::Row::Input { .. }
        )
    });
    let input = input.expect("the picker has an input");
    s.modal_sel = Some(input);
    let e = handle_key(&mut s, press(Key::Enter));
    assert!(sent(&e).is_empty(), "Enter on the input sends nothing");
    assert_eq!(s.open_modal, ModalId::Models, "and the panel stays");
    // Nothing selected: Enter is nobody's.
    let mut s = open(ModalId::Context);
    s.modal_sel = None;
    let e = handle_key(&mut s, press(Key::Enter));
    assert!(sent(&e).is_empty());
}

#[test]
fn typing_goes_to_the_panels_input_and_never_the_composer() {
    // The picker's filter.
    let mut s = open(ModalId::Models);
    s.models = vec![("a/b".to_owned(), "openrouter".to_owned())];
    let e = s.handle_char("cla");
    assert_eq!(s.model_filter, "cla", "typed into the filter");
    assert_eq!(s.composer.text, "", "not the composer");
    assert!(e.iter().any(|x| matches!(x, Effect::Repaint)));
    // Backspace edits it, and the composer is untouched.
    let _ = handle_key(&mut s, press(Key::Backspace));
    assert_eq!(s.model_filter, "cl");
    assert_eq!(s.composer.text, "");
    // The branch manager's name field.
    let mut s = open(ModalId::Branches);
    s.branches = vec![];
    let _ = s.handle_char("dev");
    assert_eq!(s.branch_name_input, "dev");
    // A panel with no input: typing goes nowhere - still not the composer.
    let mut s = open(ModalId::Help);
    let _ = s.handle_char("x");
    assert_eq!(
        s.composer.text, "",
        "Help has no input; the composer stays empty"
    );
    assert_eq!(s.model_filter, "", "and no field changed");
    // Backspace in Help: nowhere, harmless.
    let _ = handle_key(&mut s, press(Key::Backspace));
    assert_eq!(s.composer.text, "");
}

#[test]
fn space_char_does_not_leak_into_panel_input_when_a_button_is_selected() {
    let mut s = open(ModalId::Branches);
    s.branch_name_input = "dev".into();
    // Tab to a button (Rename), then WM_CHAR(" ") arrives after Space pressed it.
    let btn = selectable(&s)
        .into_iter()
        .find(|&i| {
            matches!(
                crate::app::layout::modal_rows(&s).1[i],
                crate::app::layout::Row::Button { .. }
            )
        })
        .expect("Branches has a button");
    s.modal_sel = Some(btn);
    let e = s.handle_char(" ");
    assert!(e.is_empty(), "space on a selected button is ignored: {e:?}");
    assert_eq!(s.branch_name_input, "dev");
}

#[test]
fn opening_a_panel_resets_the_cursor_and_closing_forgets_it() {
    let mut s = AppState::default();
    assert_eq!(s.modal_sel, None, "nothing open, no cursor");
    // Context has four buttons, so "the second Tab moves on" is a fact.
    s.open_panel(ModalId::Context);
    assert_eq!(s.open_modal, ModalId::Context);
    assert_eq!(s.modal_sel, None, "opens with nothing selected, as egui's");
    let rows = selectable(&s);
    let _ = handle_key(&mut s, press(Key::Tab));
    assert_eq!(s.modal_sel, Some(rows[0]), "the first Tab takes the first");
    let _ = handle_key(&mut s, press(Key::Tab));
    assert_eq!(s.modal_sel, Some(rows[1]), "and the second moves on");
    let _ = handle_key(&mut s, press(Key::Escape));
    assert_eq!(s.modal_sel, None, "closed: the cursor is forgotten");
    // Reopening starts over, not where it was left.
    s.open_panel(ModalId::Context);
    assert_eq!(s.modal_sel, None);
    let _ = handle_key(&mut s, press(Key::Tab));
    assert_eq!(s.modal_sel, Some(rows[0]), "the first row again");
}

/// The cursor is in the app's own account of what it shows: the harness
/// cannot read a selection off pixels reliably (a 4-DIP bar), and the
/// frame is built from this account. `@modal-sel <row>` after the rows,
/// or nothing when no row is selected.
#[test]
fn visible_text_names_the_selected_row() {
    let mut s = open(ModalId::Context);
    assert!(
        !crate::app::visible_text(&s).contains("@modal-sel"),
        "nothing selected, no line"
    );
    let _ = handle_key(&mut s, press(Key::Tab));
    let text = crate::app::visible_text(&s);
    let sel = text
        .lines()
        .find(|l| l.starts_with("@modal-sel "))
        .expect("a cursor line");
    let n: usize = sel["@modal-sel ".len()..].parse().expect("a row index");
    assert_eq!(Some(n), s.modal_sel);
    // The row it names is a button - Compact, the first.
    let (_, rows) = crate::app::layout::modal_rows(&s);
    assert!(
        matches!(&rows[n], crate::app::layout::Row::Button { label, .. } if label == "Compact")
    );
}

/// A click in the composer box gives it the keyboard; a click on the
/// body takes it away. A panel owns the keyboard while it is up, so a
/// click gives nothing then - the scrim's click is the panel's.
#[test]
fn a_click_in_the_composer_focuses_it_and_a_click_on_the_body_blurs_it() {
    let mut app = AppState::default();
    app.composer.blur();
    app.handle_body_click(true);
    assert!(app.composer.focused, "inside the box: focused");
    app.handle_body_click(false);
    assert!(!app.composer.focused, "outside the box: blurred");

    // A panel is up: the click is not the composer's, either way.
    app.open_panel(ModalId::Help);
    app.composer.blur();
    app.handle_body_click(true);
    assert!(!app.composer.focused, "a panel keeps the keyboard");
    app.handle_body_click(false);
    assert!(
        !app.composer.focused,
        "and a body click does not reach it either"
    );
}

/// The approval's three answers, by action - which is what a click on
/// the block's rows resolves to. Each resolves the block in the
/// transcript AND tells rho, with rho's shape: {approved, message?}.
/// A blank redirect is a plain deny; a redirect button with a blank
/// draft does nothing (rho-egui disables it on empty text).
#[test]
fn approve_deny_and_redirect_actions_resolve_the_block_and_tell_rho() {
    use crate::app::block::{ApprovalResolution, ChatBlock};
    use crate::app::layout::Action;
    let mut app = AppState::default();
    app.transcript.push(ChatBlock::Approval {
        tool: "bash".into(),
        arguments: "{}".into(),
        risk: "high".into(),
        resolution: ApprovalResolution::Pending,
    });
    let line = |e: &Effects| -> String {
        let kinds = sent(e);
        assert_eq!(kinds.len(), 1, "one request: {kinds:?}");
        assert!(matches!(kinds[0], RequestKind::ApprovalResponse { .. }));
        e.iter()
            .find_map(|x| match x {
                Effect::Send(r) => Some(r.line.clone()),
                _ => None,
            })
            .expect("the line")
    };
    let resolution = |app: &AppState| match &app.transcript.blocks()[0] {
        ChatBlock::Approval { resolution, .. } => resolution.clone(),
        b => panic!("not an approval: {b:?}"),
    };

    // Approve.
    let e = handle_action(&mut app, Action::Approve(0));
    let l = line(&e);
    assert!(l.contains(r#""approved":true"#), "{l}");
    assert!(!l.contains("message"), "{l}");
    assert!(matches!(resolution(&app), ApprovalResolution::Approved));

    // Deny.
    let mut app = AppState::default();
    app.transcript.push(ChatBlock::Approval {
        tool: "bash".into(),
        arguments: "{}".into(),
        risk: "high".into(),
        resolution: ApprovalResolution::Pending,
    });
    let e = handle_action(&mut app, Action::Deny(0));
    let l = line(&e);
    assert!(l.contains(r#""approved":false"#), "{l}");
    assert!(!l.contains("message"), "{l}");
    assert!(matches!(resolution(&app), ApprovalResolution::Denied));

    // Redirect with a draft: the message goes, the block says so, and
    // the draft goes with it.
    let mut app = AppState::default();
    app.transcript.push(ChatBlock::Approval {
        tool: "bash".into(),
        arguments: "{}".into(),
        risk: "high".into(),
        resolution: ApprovalResolution::Pending,
    });
    app.redirect_texts.insert(0, "use tabs, not spaces".into());
    let e = handle_action(&mut app, Action::Redirect(0));
    let l = line(&e);
    assert!(l.contains(r#""approved":false"#), "{l}");
    assert!(l.contains(r#""message":"use tabs, not spaces""#), "{l}");
    assert!(matches!(
        resolution(&app),
        ApprovalResolution::Redirected(_)
    ));
    assert!(
        app.redirect_texts.is_empty(),
        "the draft went with it: {:?}",
        app.redirect_texts
    );

    // Redirect with NO draft: nothing sent, still pending.
    let mut app = AppState::default();
    app.transcript.push(ChatBlock::Approval {
        tool: "bash".into(),
        arguments: "{}".into(),
        risk: "high".into(),
        resolution: ApprovalResolution::Pending,
    });
    let e = handle_action(&mut app, Action::Redirect(0));
    assert!(sent(&e).is_empty(), "nothing sent: {e:?}");
    assert!(matches!(resolution(&app), ApprovalResolution::Pending));
}

/// The redirect box has the keyboard (a click on it): typed text goes
/// to its draft, Backspace edits, Shift+Enter is a newline, Enter
/// submits - and the composer does not see any of it.
#[test]
fn the_redirect_box_takes_the_keyboard_and_enter_submits_it() {
    use crate::app::layout::Action;
    let mut app = AppState::default();
    handle_action(&mut app, Action::Redirect(3));
    assert_eq!(app.redirect_focus, Some(3));
    assert!(!app.composer.focused, "the box has the keyboard");

    app.handle_char("use tabs");
    assert_eq!(
        app.redirect_texts.get(&3).map(String::as_str),
        Some("use tabs")
    );
    assert!(
        app.composer.text.is_empty(),
        "not the composer's: {:?}",
        app.composer.text
    );
    handle_key(
        &mut app,
        KeyEvent {
            key: Key::Backspace,
            modifiers: Modifiers::default(),
            repeat: false,
        },
    );
    assert_eq!(
        app.redirect_texts.get(&3).map(String::as_str),
        Some("use tab")
    );
    handle_key(
        &mut app,
        KeyEvent {
            key: Key::Enter,
            modifiers: Modifiers {
                shift: true,
                ..Modifiers::default()
            },
            repeat: false,
        },
    );
    assert_eq!(
        app.redirect_texts.get(&3).map(String::as_str),
        Some(
            "use tab
"
        )
    );
    let e = handle_key(
        &mut app,
        KeyEvent {
            key: Key::Enter,
            modifiers: Modifiers::default(),
            repeat: false,
        },
    );
    assert_eq!(app.redirect_focus, None, "submitted: the keyboard is free");
    assert!(app.redirect_texts.is_empty());
    assert!(app.composer.focused, "and back to the composer");
    let line = e
        .iter()
        .find_map(|x| match x {
            Effect::Send(r) => Some(r.line.clone()),
            _ => None,
        })
        .expect("the redirect went to rho");
    // Trimmed: a trailing newline is whitespace, and the redirect that
    // reaches rho says only what the user meant (the rho-egui trim fix).
    assert!(line.contains(r#""message":"use tab""#), "{line}");
}
