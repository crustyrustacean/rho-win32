//! The menu commands that open the modals, as rho-egui's menu buttons
//! behave: which request each one sends first, and which modal opens.

use super::*;
use crate::app::agent::ModalId;
use crate::app::rpc::RequestKind;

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
    for c in [
        Command::ChooseModel,
        Command::Providers,
        Command::ListSessions,
        Command::Tools,
        Command::Branches,
        Command::Context,
        Command::Stats,
        Command::Help,
    ] {
        assert!(commands.contains(&c), "{c:?} is on a menu");
    }
    assert!(commands.contains(&Command::Exit));
}

#[test]
fn choose_model_clears_the_filter_opens_the_picker_and_lists() {
    let mut app = AppState {
        model_filter: "sonnet".into(),
        ..AppState::default()
    };
    let e = handle_command(&mut app, Command::ChooseModel);
    assert_eq!(app.open_modal, ModalId::Models);
    assert_eq!(app.model_filter, "", "rho-egui clears the filter on open");
    assert_eq!(
        sent(&e),
        vec![&RequestKind::ListModels],
        "sync_model_list re-lists"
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
fn stats_refreshes_then_opens() {
    let mut app = AppState::default();
    let e = handle_command(&mut app, Command::Stats);
    assert_eq!(sent(&e), vec![&RequestKind::GetSessionStats]);
    assert_eq!(app.open_modal, ModalId::Stats, "Stats opens at once");
}

#[test]
fn context_opens_if_the_figures_are_in_hand_else_refreshes_and_opens_on_the_reply() {
    let mut app = AppState::default();
    // Loading (a refresh in flight): rho-egui sets the "wanted" flag and
    // waits for the reply to open it.
    app.usage.status = agent::StatsStatus::Loading;
    let e = handle_command(&mut app, Command::Context);
    assert_eq!(sent(&e), vec![&RequestKind::GetSessionStats]);
    assert_eq!(app.open_modal, ModalId::None);
    assert!(app.context_modal_requested, "the reply will open it");
    // The figures in hand: opens at once, sends nothing.
    let mut app = AppState::default();
    app.usage.status = agent::StatsStatus::Available;
    let e = handle_command(&mut app, Command::Context);
    assert!(sent(&e).is_empty(), "nothing to fetch");
    assert_eq!(app.open_modal, ModalId::Context);
    assert!(!app.composer.focused);
}

#[test]
fn help_opens_at_once_and_sends_nothing() {
    let mut app = AppState::default();
    let e = handle_command(&mut app, Command::Help);
    assert!(sent(&e).is_empty());
    assert_eq!(app.open_modal, ModalId::Help);
}

#[test]
fn opening_a_modal_blurs_the_composer() {
    // A modal owns the keyboard: typed text must not reach the draft.
    let mut app = AppState::default();
    assert!(app.composer.focused);
    handle_command(&mut app, Command::Help);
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
