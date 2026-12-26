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
fn providers_reply_opens_the_modal_with_reachability_and_flags() {
    let mut app = AppState::default();
    let e = handle_command(&mut app, Command::Providers);
    assert!(!sent(&e).is_empty(), "asked");
    reply(
        &mut app,
        json!({"providers":[
            {"name":"openrouter","reachable":true,"active":true,"isExternal":true},
            {"name":"anthropic","reachable":false,"active":false,"isExternal":false}
        ]}),
    );
    assert_eq!(app.open_modal, ModalId::Providers);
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
    assert!(!app.composer.focused, "the modal has the keyboard");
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
fn sessions_reply_sorts_newest_first_and_opens_the_picker() {
    let mut app = AppState::default();
    handle_command(&mut app, Command::ListSessions);
    reply(
        &mut app,
        json!({"sessions":[
            {"path":"old.jsonl","mtimeSecs":1000,"entryCount":3,"sizeKb":12},
            {"path":"new.jsonl","mtimeSecs":9000,"entryCount":40,"sizeKb":2048},
            {"path":"mid.jsonl","mtimeSecs":5000,"entryCount":7,"sizeKb":100}
        ]}),
    );
    assert_eq!(app.open_modal, ModalId::Sessions);
    let paths: Vec<&str> = app.sessions.iter().map(|s| s.path.as_str()).collect();
    assert_eq!(
        paths,
        vec!["new.jsonl", "mid.jsonl", "old.jsonl"],
        "newest first"
    );
    assert_eq!(app.sessions[1].entry_count, 7);
    assert_eq!(app.sessions[0].size_kb, 2048);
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
    reply(
        &mut app,
        json!({"tools":[
            {"name":"read_file","description":"Reads a file","risk":"low",
             "parameters":{"type":"object","properties":{"path":{"type":"string"}}}},
            {"name":"think","description":"","risk":"","parameters":null}
        ]}),
    );
    assert_eq!(app.open_modal, ModalId::Tools);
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
    reply(&mut app, json!({"tools":[]}));
    assert!(!app.busy);
    assert!(app.transcript.blocks().is_empty());
    assert_eq!(
        app.open_modal,
        ModalId::Tools,
        "an empty tool list still opens the inspector - it says so itself"
    );
}

#[test]
fn a_stats_reply_stores_the_sections_and_opens_context_when_it_was_asked_for() {
    let mut app = AppState::default();
    // Asked while loading: the flag is set, the modal waits.
    app.usage.status = agent::StatsStatus::Loading;
    handle_command(&mut app, Command::Context);
    assert!(app.context_modal_requested);
    let e = reply(
        &mut app,
        json!({"apiUsage":{"totalCost":1.0,"totalInputTokens":100,"requestCount":1},
               "contextWindow":1000,"estimatedUsed":250,"utilizationPercent":25}),
    );
    assert!(e.requests_repaint());
    assert_eq!(app.open_modal, ModalId::Context, "the reply opened it");
    assert!(!app.context_modal_requested, "the flag is spent");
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
