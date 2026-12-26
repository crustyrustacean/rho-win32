//! The modals' content as rows - rho-egui's text, in its order. The
//! harness reads these through visible_text; the floor draws them with
//! the transcript's own row code.

use super::layout::{Action, Frame, Row, Style};
use crate::app::agent::{BranchEntry, ModalId, ProviderEntry, SessionEntry, ToolEntry};
use crate::app::layout::modal_rows;
use crate::app::{AppState, Command, handle_command};
use serde_json::json;

/// Everything the panel says, buttons included: text rows, button
/// labels, input drafts - in order.
fn text(rows: &[Row]) -> Vec<&str> {
    rows.iter()
        .map(|r| match r {
            Row::Text(t, _) => t.as_str(),
            Row::Button { label, .. } => label.as_str(),
            Row::Input { draft, .. } => draft.as_str(),
        })
        .collect()
}

fn joined(rows: &[Row]) -> String {
    text(rows).join("\n")
}

#[test]
fn help_is_the_quick_reference_verbatim_with_the_win32_keys() {
    let mut app = AppState::default();
    handle_command(&mut app, Command::Help);
    let (frame, rows) = modal_rows(&app);
    assert_eq!(frame, Frame::None);
    let t = joined(&rows);
    assert!(t.starts_with("rho — quick reference"), "{t}");
    assert!(t.contains("Type a message and press Enter to chat with the agent."));
    assert!(t.contains("Input: Enter sends, Shift+Enter inserts a newline."));
    assert!(t.contains("While the agent is working, your message is sent as a mid-turn"));
    // rho-egui's "Menu buttons" are a menu BAR here; the help says so
    // honestly rather than promising buttons that are not drawn.
    assert!(t.contains("Session — list and resume previous sessions"));
    assert!(t.contains("Escape closes any open panel."));
    // And not rho-egui's egui-only affordances:
    assert!(!t.contains("Ctrl+="), "no text-size zoom here yet");
    assert!(!t.contains("RHO_TEXT_ZOOM"));
}

#[test]
fn providers_show_reachability_and_flags() {
    let mut app = AppState {
        open_modal: ModalId::Providers,
        ..AppState::default()
    };
    app.providers = vec![
        ProviderEntry {
            name: "openrouter".into(),
            reachable: true,
            active: true,
            is_external: true,
        },
        ProviderEntry {
            name: "anthropic".into(),
            reachable: false,
            active: false,
            is_external: false,
        },
        ProviderEntry {
            name: "local".into(),
            reachable: true,
            active: false,
            is_external: true,
        },
    ];
    let (_, rows) = modal_rows(&app);
    assert_eq!(
        text(&rows),
        vec![
            "Providers",
            "openrouter ✓ [active, external]",
            "anthropic ✗",
            "local ✓ [external]"
        ]
    );
}

#[test]
fn tools_show_name_risk_description_and_parameters() {
    let mut app = AppState {
        open_modal: ModalId::Tools,
        ..AppState::default()
    };
    app.tools = vec![
        ToolEntry {
            name: "read_file".into(),
            description: "Reads a file".into(),
            risk: "low".into(),
            parameters: "{\n  \"type\": \"object\"\n}".into(),
        },
        ToolEntry {
            name: "think".into(),
            description: String::new(),
            risk: String::new(),
            parameters: String::new(),
        },
    ];
    let (_, rows) = modal_rows(&app);
    let t = joined(&rows);
    assert!(t.starts_with("Tools (2)"), "{t}");
    assert!(
        t.contains("read_file    risk: low"),
        "name and risk on one line: {t}"
    );
    assert!(t.contains("Reads a file"));
    assert!(
        t.contains("{\n  \"type\": \"object\"\n}"),
        "parameters verbatim, multi-line"
    );
    assert!(
        t.ends_with(
            "
think"
        ),
        "a tool with nothing else is just its name: {t:?}"
    );
    // The name (and its risk, when it has one) is in the tool style.
    assert!(
        rows.iter()
            .any(|r| matches!(r, Row::Text(t, Style::Tool) if t.starts_with("read_file")))
    );
}

#[test]
fn no_tools_says_so() {
    let app = AppState {
        open_modal: ModalId::Tools,
        ..AppState::default()
    };
    let (_, rows) = modal_rows(&app);
    assert_eq!(joined(&rows), "Tools (0)\nNo tools registered.");
}

#[test]
fn sessions_are_a_table_newest_first_with_relative_time_and_size() {
    let mut app = AppState {
        open_modal: ModalId::Sessions,
        ..AppState::default()
    };
    app.sessions = vec![
        SessionEntry {
            path: "new.jsonl".into(),
            mtime_secs: 9_000_000,
            entry_count: 40,
            size_kb: 2048,
        },
        SessionEntry {
            path: "old.jsonl".into(),
            mtime_secs: 9_000_000 - 3 * 3600,
            entry_count: 3,
            size_kb: 12,
        },
    ];
    let (_, rows) = crate::app::layout::modal_rows_at(&app, 9_000_000 + 10);
    let t = joined(&rows);
    assert!(t.starts_with("Resume session\n"), "{t}");
    assert!(t.contains("Modified"), "column heads: {t}");
    assert!(t.contains("just now"), "{t}");
    assert!(t.contains("3h ago"), "{t}");
    assert!(t.contains("40 entries"), "{t}");
    assert!(t.contains("2.0M"), "{t}");
    assert!(t.contains("12K"), "{t}");
    assert!(t.contains("new.jsonl"));
    assert!(t.contains("old.jsonl"));
    // new.jsonl's row precedes old.jsonl's.
    let new_at = t.find("new.jsonl").unwrap();
    let old_at = t.find("old.jsonl").unwrap();
    assert!(new_at < old_at);
    // And every session row is something the floor can route a click to.
    assert!(rows.iter().any(
        |r| matches!(r, Row::Button { action: Action::ResumeSession(p), .. } if p == "new.jsonl")
    ));
}

#[test]
fn no_sessions_opens_nothing_so_there_is_nothing_to_show() {
    // rho-egui never opens the picker on an empty list; neither do we
    // (an Info line instead). So the modal is None, and the rows say so.
    let app = AppState::default();
    let (_, rows) = modal_rows(&app);
    assert!(rows.is_empty(), "no modal, no rows");
}

#[test]
fn models_are_filtered_case_insensitively_on_id_or_provider_and_mark_the_current() {
    let mut app = AppState {
        open_modal: ModalId::Models,
        ..AppState::default()
    };
    // Mixed case in the DATA: a case-sensitive filter would miss these.
    app.models = vec![
        ("claude-sonnet-4.6".into(), "Anthropic".into()),
        ("gpt-5".into(), "OpenAI".into()),
        ("claude-opus".into(), "Anthropic".into()),
    ];
    app.current_model = "gpt-5".into();
    app.current_provider = "OpenAI".into();
    let (_, rows) = modal_rows(&app);
    let t = joined(&rows);
    assert!(
        t.starts_with(
            "Select model
"
        ),
        "{t}"
    );
    assert!(
        t.contains("✓ OpenAI · gpt-5"),
        "current, provider-qualified: {t}"
    );
    assert!(t.contains("Anthropic · claude-sonnet-4.6"));
    // A lowercase filter against mixed-case data - the case a plain
    // contains() gets wrong.
    app.model_filter = "claude".into();
    let (_, rows) = modal_rows(&app);
    let t = joined(&rows);
    assert!(
        t.contains("claude-sonnet-4.6") && t.contains("claude-opus"),
        "{t}"
    );
    assert!(!t.contains("gpt-5"), "filtered out: {t}");
    app.model_filter = "anthropic".into();
    let (_, rows) = modal_rows(&app);
    assert!(
        joined(&rows).contains("claude-opus"),
        "provider matches too"
    );
    // And an UPPERCASE filter against lowercase data.
    app.model_filter = "CLAUDE".into();
    let (_, rows) = modal_rows(&app);
    assert!(joined(&rows).contains("claude-opus"));
    // A filter that matches nothing says so.
    app.model_filter = "zzz".into();
    let (_, rows) = modal_rows(&app);
    assert!(
        joined(&rows).contains("No models match."),
        "an empty list is not a blank panel"
    );
    // A model row routes a click to the qualified id.
    app.model_filter.clear();
    let (_, rows) = modal_rows(&app);
    assert!(rows.iter().any(|r| matches!(r, Row::Button { action: Action::SetModel(q), .. } if q == "Anthropic:claude-opus")));
}

#[test]
fn the_model_filter_is_an_input_row() {
    let mut app = AppState {
        open_modal: ModalId::Models,
        ..AppState::default()
    };
    app.model_filter = "son".into();
    let (_, rows) = modal_rows(&app);
    assert!(
        rows.iter().any(
            |r| matches!(r, Row::Input { draft, action: Action::ModelFilter } if draft == "son")
        )
    );
}

#[test]
fn branches_show_the_count_rows_and_the_rename_fork_controls() {
    let mut app = AppState {
        open_modal: ModalId::Branches,
        ..AppState::default()
    };
    app.branches = vec![
        BranchEntry {
            cursor_id: "a".into(),
            label: "main".into(),
            active: true,
            is_named: true,
        },
        BranchEntry {
            cursor_id: "b".into(),
            label: "side".into(),
            active: false,
            is_named: true,
        },
    ];
    app.branch_selected = Some("a".into());
    app.branch_name_input = "trunk".into();
    let (_, rows) = modal_rows(&app);
    let t = joined(&rows);
    assert!(
        t.starts_with("Branches\n2 branches. Picking one makes it active; prompts then run on it."),
        "{t}"
    );
    assert!(t.contains("✓ main"), "active is ticked: {t}");
    assert!(t.contains("\nside\n"), "inactive is plain: {t}");
    assert!(
        rows.iter()
            .any(|r| matches!(r, Row::Button { label, .. } if label == "Fork"))
    );
    assert!(
        rows.iter()
            .any(|r| matches!(r, Row::Button { label, .. } if label == "Rename"))
    );
    assert!(
        rows.iter()
            .any(|r| matches!(r, Row::Input { draft, .. } if draft == "trunk"))
    );
}
#[test]
fn stats_and_context_show_the_sections_context_adds_its_three_buttons() {
    let mut app = AppState::default();
    app.stats_body = crate::app::usage::stats_sections(
        &json!({"contextWindow":200000,"estimatedUsed":17000,"utilizationPercent":9,
                "apiUsage":{"totalCost":1.0,"totalInputTokens":100,"requestCount":1}}),
        crate::app::usage::Expenditure::from_api_usage(Some(&json!({"totalCost":1.0}))),
    );
    app.open_modal = ModalId::Stats;
    let (_, rows) = modal_rows(&app);
    let t = joined(&rows);
    assert!(t.starts_with("Session stats\nContext\n"), "{t}");
    assert!(
        t.contains("window    200.0k"),
        "two columns, four spaces: {t}"
    );
    assert!(t.contains("used    17.0k (9%)"));
    assert!(t.contains("API usage"));
    assert!(t.contains("cost    $1.0000"));
    assert!(
        !rows.iter().any(|r| matches!(r, Row::Button { .. })),
        "Stats has no buttons"
    );

    app.open_modal = ModalId::Context;
    let (_, rows) = modal_rows(&app);
    assert!(joined(&rows).starts_with("Context management"));
    let labels: Vec<&str> = rows
        .iter()
        .filter_map(|r| match r {
            Row::Button { label, .. } => Some(label.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(labels, vec!["Compact", "Clear", "New Session"]);
}

#[test]
fn an_empty_stats_body_says_loading_rather_than_nothing() {
    let app = AppState {
        open_modal: ModalId::Stats,
        ..AppState::default()
    };
    let (_, rows) = modal_rows(&app);
    assert_eq!(joined(&rows), "Session stats\nLoading session statistics…");
}

#[test]
fn visible_text_carries_the_open_modal_its_rows_in_order() {
    let mut app = AppState {
        open_modal: ModalId::Providers,
        ..AppState::default()
    };
    app.providers = vec![ProviderEntry {
        name: "openrouter".into(),
        reachable: true,
        active: true,
        is_external: true,
    }];
    let text = crate::app::visible_text(&app);
    let at = text
        .find(
            "@modal
Providers
",
        )
        .expect("the modal, then its title row");
    let after = &text[at..];
    assert!(
        after.contains(
            "@modal
Providers
openrouter ✓ [active, external]
"
        ),
        "{after:?}"
    );
    // Closed: nothing.
    app.open_modal = ModalId::None;
    assert!(!crate::app::visible_text(&app).contains("@modal"));
}
