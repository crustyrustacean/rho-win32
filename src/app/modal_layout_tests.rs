//! The modals' content as rows - rho-egui's text, in its order. The
//! harness reads these through visible_text; the floor draws them with
//! the transcript's own row code.

use super::layout::{Action, Frame, Row, Style};
use crate::app::AppState;
use crate::app::agent::{BranchEntry, ModalId, ProviderEntry, SessionEntry, ToolEntry};
use crate::app::layout::modal_rows;
use serde_json::json;

/// Everything the panel says, buttons included: text rows, button
/// labels, input drafts - in order.
/// The panel's content, WITHOUT its Close button: that every panel
/// ends with one is `every_panel_ends_with_a_close_button`'s to say, and
/// these tests are about what each panel shows.
fn text(rows: &[Row]) -> Vec<&str> {
    let rows = match rows.last() {
        Some(Row::Button {
            action: Action::CloseModal,
            ..
        }) => &rows[..rows.len() - 1],
        _ => rows,
    };
    rows.iter()
        .map(|r| match r {
            Row::Text(t, _) | Row::RichText { text: t, .. } | Row::Table { text: t, .. } => {
                t.as_str()
            }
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
    let app = AppState {
        open_modal: ModalId::Help,
        ..AppState::default()
    };
    let (frame, rows) = modal_rows(&app);
    assert_eq!(frame, Frame::None);
    let t = joined(&rows);
    assert!(t.starts_with("rho — quick reference"), "{t}");
    assert!(t.contains("Type a message and press Enter to chat with the agent."));
    assert!(t.contains("Input: Enter sends, Shift+Enter inserts a newline."));
    assert!(t.contains("While the agent is working, your message is sent as a mid-turn"));
    // rho-egui's "Menu buttons" are a menu BAR here; the help says so
    // honestly rather than promising buttons that are not drawn.
    assert!(t.contains("File — start a new session; open a previous session; exit"));
    assert!(t.contains("Edit — choose a model; see providers; manage branches; compact or clear context; abort a running turn"));
    assert!(
        t.contains("View — session stats (usage, tokens, cost); inspect registered tool schemas")
    );
    assert!(t.contains("Help — this quick reference; About rho"));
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
    assert!(rows.iter().any(
        |r| matches!(r, Row::Input { draft, action: Action::ModelFilter, .. } if draft == "son")
    ));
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
    // Stats has no buttons of its own - Close, which every panel has,
    // is the only one.
    let buttons: Vec<_> = rows
        .iter()
        .filter_map(|r| match r {
            Row::Button { label, .. } => Some(label.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(buttons, ["Close"], "Stats: only Close");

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
    assert_eq!(labels, vec!["Compact", "Clear", "New Session", "Close"]);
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

// ---- 10d(1): what a click on a modal row does ---------------------------

/// The request kinds sent, by variant name (not their payloads).
fn sent_kinds(e: &crate::app::Effects) -> Vec<String> {
    e.iter()
        .filter_map(|x| match x {
            crate::app::Effect::Send(r) => {
                let d = format!("{:?}", r.kind);
                Some(d.split([' ', '{']).next().unwrap_or(&d).to_owned())
            }
            _ => None,
        })
        .collect()
}

fn first_request(e: &crate::app::Effects) -> crate::app::rpc::RequestKind {
    e.iter()
        .find_map(|x| match x {
            crate::app::Effect::Send(r) => Some(r.kind.clone()),
            _ => None,
        })
        .expect("a request")
}

#[test]
fn picking_a_model_sends_set_model_and_closes() {
    let mut app = AppState {
        open_modal: ModalId::Models,
        ..AppState::default()
    };
    let e = crate::app::handle_action(&mut app, Action::SetModel("anthropic:claude-opus".into()));
    // The WHOLE qualified id in `model` - rho's setModel has one field.
    assert_eq!(
        first_request(&e),
        crate::app::rpc::RequestKind::SetModel {
            model: "anthropic:claude-opus".into()
        }
    );
    assert_eq!(app.open_modal, ModalId::None);
    assert!(
        app.composer.focused,
        "and the composer has the keyboard back"
    );
}

#[test]
fn picking_a_session_sends_resume_and_closes() {
    let mut app = AppState {
        open_modal: ModalId::Sessions,
        ..AppState::default()
    };
    let e = crate::app::handle_action(&mut app, Action::ResumeSession("s.jsonl".into()));
    assert_eq!(sent_kinds(&e), vec!["ResumeSession"]);
    assert_eq!(app.open_modal, ModalId::None);
    assert!(app.composer.focused);
}

#[test]
fn context_buttons_send_compact_clear_new_session_and_close() {
    for (action, name) in [
        (Action::Compact, "Compact"),
        (Action::Clear, "Clear"),
        (Action::NewSession, "NewSession"),
    ] {
        let mut app = AppState {
            open_modal: ModalId::Context,
            ..AppState::default()
        };
        app.composer.blur();
        let e = crate::app::handle_action(&mut app, action.clone());
        assert_eq!(sent_kinds(&e), vec![name], "{name}");
        assert_eq!(app.open_modal, ModalId::None, "{name} closes");
        assert!(app.composer.focused, "{name}: keyboard back");
    }
}

#[test]
fn branch_buttons_send_and_keep_the_manager_open() {
    // rho-egui: a branch action does NOT close the modal - switch, then
    // rename, in one sitting.
    let mut app = AppState {
        open_modal: ModalId::Branches,
        branches: vec![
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
        ],
        branch_selected: Some("b".into()),
        ..AppState::default()
    };
    let e = crate::app::handle_action(&mut app, Action::Fork);
    assert_eq!(sent_kinds(&e), vec!["Fork"]);
    assert_eq!(app.open_modal, ModalId::Branches, "still open");
    let e = crate::app::handle_action(&mut app, Action::SwitchBranch("b".into()));
    assert_eq!(sent_kinds(&e), vec!["SwitchBranch"]);
    assert_eq!(app.open_modal, ModalId::Branches);
}

#[test]
fn rename_uses_the_draft_trimmed_and_sends_only_with_something_to_name() {
    let mut app = AppState {
        open_modal: ModalId::Branches,
        branches: vec![BranchEntry {
            cursor_id: "a".into(),
            label: "main".into(),
            active: true,
            is_named: false,
        }],
        branch_selected: Some("a".into()),
        branch_name_input: "  trunk  ".into(),
        ..AppState::default()
    };
    let e = crate::app::handle_action(&mut app, Action::RenameBranch);
    assert_eq!(sent_kinds(&e), vec!["NameBranch"], "{e:?}");
    assert_eq!(app.open_modal, ModalId::Branches);
    // Nothing selected: the button is disabled, nothing is sent.
    let mut app = AppState {
        open_modal: ModalId::Branches,
        branch_name_input: "x".into(),
        ..AppState::default()
    };
    let e = crate::app::handle_action(&mut app, Action::RenameBranch);
    assert!(sent_kinds(&e).is_empty(), "no target, no send");
}

#[test]
fn close_closes_and_refocuses() {
    let mut app = AppState {
        open_modal: ModalId::Help,
        ..AppState::default()
    };
    app.composer.blur();
    let e = crate::app::handle_action(&mut app, Action::CloseModal);
    assert!(sent_kinds(&e).is_empty());
    assert_eq!(app.open_modal, ModalId::None);
    assert!(app.composer.focused);
}

#[test]
fn typing_into_the_model_filter_and_branch_name_inputs_lands_in_the_fields() {
    let mut app = AppState {
        open_modal: ModalId::Models,
        ..AppState::default()
    };
    crate::app::handle_modal_input(&mut app, Action::ModelFilter, "son");
    assert_eq!(app.model_filter, "son");
    crate::app::handle_modal_input(&mut app, Action::ModelFilter, "net");
    assert_eq!(app.model_filter, "sonnet");
    app.open_modal = ModalId::Branches;
    crate::app::handle_modal_input(&mut app, Action::BranchName, "trunk");
    assert_eq!(app.branch_name_input, "trunk");
    // And the composer is untouched the whole time: the modal owns the keys.
    assert_eq!(app.composer.text, "");
}

/// Every panel ends with a Close button, as rho-egui's do. The 10c(ii)
/// commit SAID this and the code did not do it - found by the click e2e,
/// which asked for the Close row's rect and got none. One button, at the
/// end, whatever the panel; Escape still closes too.
#[test]
fn every_panel_ends_with_a_close_button() {
    let ids = [
        (ModalId::Help, "help"),
        (ModalId::Providers, "providers"),
        (ModalId::Tools, "tools"),
        (ModalId::Stats, "stats"),
        (ModalId::Context, "context"),
    ];
    for (id, name) in ids {
        let app = AppState {
            open_modal: id,
            ..AppState::default()
        };
        let (_, rows) = modal_rows(&app);
        let last = rows.last().expect("rows");
        assert!(
            matches!(last, Row::Button { label, action: Action::CloseModal } if label == "Close"),
            "{name}: the last row is Close, got {last:?}"
        );
        let closes = rows
            .iter()
            .filter(|r| {
                matches!(
                    r,
                    Row::Button {
                        action: Action::CloseModal,
                        ..
                    }
                )
            })
            .count();
        assert_eq!(closes, 1, "{name}: exactly one Close");
    }
    // And no modal, no button.
    let app = AppState::default();
    assert!(modal_rows(&app).1.is_empty());
}

/// Every input shows its hint when empty - rho-egui's words - and its
/// draft when not. The redirect box was an empty rectangle with no
/// label, which reads as "what is this?".
#[test]
fn an_empty_input_shows_its_hint_and_a_draft_hides_it() {
    use crate::app::block::{ApprovalResolution, ChatBlock};
    let mut app = AppState::default();
    app.transcript.push(ChatBlock::Approval {
        tool: "bash".into(),
        arguments: "{}".into(),
        risk: "high".into(),
        resolution: ApprovalResolution::Pending,
    });
    let text = crate::app::visible_text(&app);
    assert!(
        text.contains("> redirect with instructions…"),
        "the redirect box's hint: {text}"
    );
    // A draft replaces the hint.
    app.redirect_texts.insert(0, "only the target dir".into());
    let text = crate::app::visible_text(&app);
    assert!(text.contains("> only the target dir"), "{text}");
    assert!(!text.contains("redirect with instructions"), "{text}");

    // The model filter and the branch name, in rho-egui's words.
    let mut app = AppState::default();
    app.open_panel(ModalId::Models);
    let text = crate::app::visible_text(&app);
    assert!(
        text.contains("[filter…]"),
        "the model filter's hint: {text}"
    );
    app.open_panel(ModalId::Branches);
    let text = crate::app::visible_text(&app);
    assert!(
        text.contains("[branch name (empty clears)]"),
        "the branch name's hint: {text}"
    );
}
