//! The `visible_text` half of rho-egui's `history_tests`, and the chat
//! view's display rules, over rows instead of egui shapes.

use super::block::{ApprovalResolution, ChatBlock, ToolStatus};
use super::layout::{Action, Frame, Metrics, Placed, Row, Scroll, Style, block_rows, place};
use super::rpc;
use super::rpc::{RequestKind, RhoEvent};
use super::{AppState, Effect, Effects};
use serde_json::json;

/// The text a frame would show: every `Row::Text`, joined by spaces.
fn visible_text(app: &AppState) -> String {
    app.transcript
        .blocks()
        .iter()
        .enumerate()
        .flat_map(|(i, b)| block_rows(i, b, app.redirect_texts.get(&i).map(String::as_str)).1)
        .filter_map(|r| match r {
            Row::Text(t, _) => Some(t),
            Row::Button { label, .. } => Some(label),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Route a reply through the parser as if rho had sent it for request `1`.
fn deliver(app: &mut AppState, kind: RequestKind, fixture: serde_json::Value) -> Effects {
    let mut line = fixture;
    line["id"] = json!(1);
    let mut pending = super::rpc::Pending::default();
    pending.insert(1, kind);
    match super::rpc::parse_line(&line.to_string(), &mut pending) {
        Some(RhoEvent::Response { kind, result }) => app.handle_response(kind, result),
        Some(RhoEvent::RequestError { kind, error }) => {
            app.handle_event(RhoEvent::RequestError { kind, error })
        }
        _ => panic!("fixture did not parse as a reply: {line}"),
    }
}

/// The history request the app actually made, taken from its effects -
/// so a reply is answered to the real `cursor`, as the pending map would.
fn outstanding_history(effects: &Effects) -> RequestKind {
    effects
        .iter()
        .find_map(|e| match e {
            Effect::Send(
                rpc @ rpc::Request {
                    kind: RequestKind::GetHistory { .. },
                    ..
                },
            ) => Some(rpc.kind.clone()),
            _ => None,
        })
        .expect("a getHistory request")
}

fn switch_to(app: &mut AppState, cursor: &str) -> RequestKind {
    let effects = app.handle_response(
        RequestKind::SwitchBranch {
            cursor_id: cursor.into(),
        },
        json!({"cursorId":cursor}),
    );
    outstanding_history(&effects)
}

fn resume(app: &mut AppState) -> RequestKind {
    let effects = app.handle_response(
        RequestKind::ResumeSession {
            path: String::new(),
        },
        json!({"path":"a.jsonl", "cwd":".", "model":"mock", "entryCount":2}),
    );
    outstanding_history(&effects)
}

/// Deliver a reply to an outstanding `getHistory`.
fn history(app: &mut AppState, request: RequestKind, fixture: serde_json::Value) {
    deliver(app, request, fixture);
}

#[test]
fn restored_originals_show_resolution_indicators() {
    let mut app = AppState::default();
    let req = switch_to(&mut app, "b");
    history(
        &mut app,
        req,
        json!({"result":{"cursorId":"b","entries":[
            {"entryId":"1","role":"user","content":"original","resolution":"compacted"},
            {"entryId":"2","role":"assistant","content":"decision","toolCalls":[],"resolution":"pinned"}
        ]}}),
    );
    let text = visible_text(&app).to_lowercase();
    assert!(
        text.contains("pinned") && text.contains("compacted"),
        "{text}"
    );
}

#[test]
fn same_name_tools_are_collapsed_neutral_and_paired_by_id() {
    let mut app = AppState::default();
    let req = resume(&mut app);
    history(
        &mut app,
        req,
        json!({"result":{"cursorId":"a", "entries":[
            {"entryId":"1","role":"assistant","content":"","resolution":"full","toolCalls":[
                {"id":"a1","name":"echo_tool","arguments":"[1]"},
                {"id":"a2","name":"echo_tool","arguments":"[2]"}]},
            {"entryId":"2","role":"tool","toolCallId":"a2","content":"second-output","resolution":"full"},
            {"entryId":"3","role":"tool","toolCallId":"a1","content":"first-output","resolution":"full"}
        ]}}),
    );
    let blocks = app.transcript.blocks();
    assert!(
        !blocks
            .iter()
            .any(|b| matches!(b, ChatBlock::Approval { .. }))
    );
    let text = visible_text(&app);
    assert_eq!(text.matches("echo_tool").count(), 2, "{text}");
    assert!(!text.contains("-output"), "{text}");
    for status in ["running", "done", "failed", "denied"] {
        assert!(!text.contains(status), "{text}");
    }
    let first = blocks
        .iter()
        .position(
            |b| matches!(b, ChatBlock::ToolCall { args, expanded: false, .. } if args == "[1]"),
        )
        .unwrap();
    app.transcript.toggle_expand(first);
    let expanded = visible_text(&app);
    assert!(
        expanded.contains("first-output") && !expanded.contains("second-output"),
        "{expanded}"
    );
}

#[test]
fn mismatched_cursor_warns_without_loading_another_branch() {
    let mut app = AppState::default();
    let req = switch_to(&mut app, "b");
    history(
        &mut app,
        req,
        json!({"result":{"cursorId":"a","entries":[
            {"entryId":"1","role":"user","content":"wrong branch","resolution":"full"}
        ]}}),
    );
    // Info lines are fine; a user turn from the wrong branch is not.
    assert!(
        !app.transcript
            .blocks()
            .iter()
            .any(|b| matches!(b, ChatBlock::User(_))),
        "wrong branch was loaded: {:?}",
        app.transcript.blocks()
    );
    assert!(
        visible_text(&app).contains("different branch"),
        "{}",
        visible_text(&app)
    );
}

#[test]
fn recovery_event_shows_label_text_and_pin_after_switch() {
    let mut app = AppState::default();
    let req = switch_to(&mut app, "b");
    history(
        &mut app,
        req,
        json!({"result":{"cursorId":"b","entries":[
            {"entryId":"2","role":"user","origin":"agentRecovery","content":"Retry the response.","resolution":"pinned"}
        ]}}),
    );
    let text = visible_text(&app);
    assert!(
        text.contains("Agent recovery")
            && text.contains("Retry the response.")
            && text.contains("Pinned"),
        "{text}"
    );
}

#[test]
fn recovery_words_without_origin_remain_an_ordinary_user_message() {
    let mut app = AppState::default();
    let req = resume(&mut app);
    history(
        &mut app,
        req,
        json!({"result":{"cursorId":"a", "entries":[
            {"entryId":"1","role":"user","content":"Your previous response was empty.","resolution":"full"}
        ]}}),
    );
    let text = visible_text(&app);
    assert!(text.contains("Your previous response was empty."), "{text}");
    assert!(!text.contains("Agent recovery"), "{text}");
}

// -- The chat view's own display rules, block by block --

#[test]
fn reasoning_shows_thinking_while_live_and_thought_with_time_once_done() {
    let (frame, rows) = block_rows(
        0,
        &ChatBlock::ReasoningStreaming {
            text: "half a thought".into(),
        },
        None,
    );
    assert_eq!(frame, Frame::None);
    assert!(
        rows.contains(&Row::Text("? thinking".into(), Style::Reasoning)),
        "{rows:?}"
    );
    let (_, rows) = block_rows(
        0,
        &ChatBlock::Reasoning {
            text: "whole thought".into(),
            elapsed_secs: "3.2s".into(),
        },
        None,
    );
    assert!(
        rows.contains(&Row::Text("? thought · 3.2s".into(), Style::Reasoning)),
        "{rows:?}"
    );
}

fn approval(resolution: ApprovalResolution) -> ChatBlock {
    ChatBlock::Approval {
        tool: "bash".into(),
        arguments: "ls".into(),
        risk: "high".into(),
        resolution,
    }
}

fn tool_call(status: ToolStatus, output: Option<&str>) -> ChatBlock {
    ChatBlock::ToolCall {
        name: "bash".into(),
        args: "ls".into(),
        status,
        output: output.map(str::to_owned),
        expanded: false,
    }
}

#[test]
fn a_pending_approval_offers_three_actions_and_shows_its_redirect_draft() {
    let (frame, rows) = block_rows(4, &approval(ApprovalResolution::Pending), Some("use tabs"));
    assert_eq!(frame, Frame::Approval);
    assert_eq!(rows[0], Row::Text("bash ls (high)".into(), Style::Tool));
    assert!(
        rows.contains(&Row::Button {
            label: "Approve".into(),
            action: Action::Approve(4)
        }),
        "{rows:?}"
    );
    assert!(
        rows.contains(&Row::Button {
            label: "Deny".into(),
            action: Action::Deny(4)
        }),
        "{rows:?}"
    );
    assert!(
        rows.contains(&Row::Input {
            draft: "use tabs".into(),
            action: Action::FocusRedirect(4),
            hint: "redirect with instructions…".into()
        }),
        "{rows:?}"
    );
    assert!(
        rows.contains(&Row::Button {
            label: "Redirect".into(),
            action: Action::Redirect(4)
        }),
        "{rows:?}"
    );
    for (resolution, stamp) in [
        (ApprovalResolution::Approved, "✓ approved"),
        (ApprovalResolution::Denied, "✗ denied"),
        (
            ApprovalResolution::Redirected("do it softer".into()),
            "↪ redirected: do it softer",
        ),
    ] {
        let (_, rows) = block_rows(4, &approval(resolution), None);
        assert!(
            rows.iter()
                .any(|row| matches!(row, Row::Text(t, Style::Note) if t == stamp)),
            "{stamp:?} not in {rows:?}"
        );
        assert!(
            !rows.iter().any(|r| matches!(r, Row::Button { .. })),
            "a resolved approval still offers buttons: {rows:?}"
        );
    }
}

#[test]
fn a_recorded_tool_call_collapses_to_a_button_and_expands_to_args_and_output() {
    let block = ChatBlock::ToolCall {
        name: "read_file".into(),
        args: "{\"path\":\"a\"}".into(),
        status: ToolStatus::Recorded(None),
        output: Some("contents".into()),
        expanded: false,
    };
    let (frame, rows) = block_rows(2, &block, None);
    assert_eq!(frame, Frame::Tool);
    assert_eq!(
        rows,
        vec![Row::Button {
            label: "▸ read_file · Recorded".into(),
            action: Action::ExpandToggle(2)
        }]
    );
    let ChatBlock::ToolCall {
        name,
        args,
        status,
        output,
        ..
    } = block
    else {
        unreachable!()
    };
    let expanded = ChatBlock::ToolCall {
        name,
        args,
        status,
        output,
        expanded: true,
    };
    let (_, rows) = block_rows(2, &expanded, None);
    assert!(
        rows.contains(&Row::Text("{\"path\":\"a\"}".into(), Style::Output)),
        "{rows:?}"
    );
    assert!(
        rows.contains(&Row::Text("contents".into(), Style::Output)),
        "{rows:?}"
    );
}

#[test]
fn a_live_tool_call_shows_name_args_and_status_in_one_line() {
    let (frame, rows) = block_rows(0, &tool_call(ToolStatus::Pending, None), None);
    assert_eq!(frame, Frame::Tool);
    assert_eq!(
        rows,
        vec![Row::Text("bash ls ⟳ running".into(), Style::Tool)]
    );
    let failed = tool_call(ToolStatus::Error, Some("boom"));
    let (frame, rows) = block_rows(0, &failed, None);
    assert_eq!(frame, Frame::ToolFailed);
    assert_eq!(rows[0], Row::Text("bash ls ✗ failed".into(), Style::Tool));
    assert!(
        rows.contains(&Row::Text("boom".into(), Style::Output)),
        "{rows:?}"
    );
}

#[test]
fn long_text_offers_expand_and_collapse_but_short_text_does_not() {
    // Response: collapsed shows the head + a toggle; expanded shows all + a toggle.
    let long: String = (0..300).map(|_| "line\n").collect(); // 1500 chars > RESPONSE_CAP? no - make it bigger
    let long = long.repeat(10); // 15_000 chars
    assert!(long.chars().count() > 12_000);
    let collapsed = ChatBlock::Response {
        text: long.clone(),
        expanded: false,
    };
    let (_, rows) = block_rows(0, &collapsed, None);
    assert!(
        rows.contains(&Row::Button {
            label: "Expand".into(),
            action: Action::ExpandToggle(0)
        }),
        "{rows:?}"
    );
    assert!(
        rows.iter().any(|r| matches!(r, Row::Text(t, _) | Row::RichText { text: t, .. } if t.contains("more chars"))),
        "collapsed shows the head with a note: {rows:?}"
    );
    let expanded = ChatBlock::Response {
        text: long,
        expanded: true,
    };
    let (_, rows) = block_rows(0, &expanded, None);
    assert!(
        rows.contains(&Row::Button {
            label: "Collapse".into(),
            action: Action::ExpandToggle(0)
        }),
        "{rows:?}"
    );

    let short = ChatBlock::Response {
        text: "hi".into(),
        expanded: false,
    };
    let (_, rows) = block_rows(0, &short, None);
    assert!(
        !rows.iter().any(|r| matches!(r, Row::Button { .. })),
        "short text needs no toggle: {rows:?}"
    );

    // Tool output over its own cap: a toggle when expanded, none when collapsed.
    let out = "x".repeat(11_000);
    let make = |expanded| ChatBlock::ToolCall {
        name: "bash".into(),
        args: String::new(),
        status: ToolStatus::Success,
        output: Some(out.clone()),
        expanded,
    };
    let tool = make(true);
    let (_, rows) = block_rows(3, &tool, None);
    assert!(
        rows.contains(&Row::Button {
            label: "Collapse".into(),
            action: Action::ExpandToggle(3)
        }),
        "{rows:?}"
    );
    let collapsed_tool = make(false);
    let (_, rows) = block_rows(3, &collapsed_tool, None);
    assert!(
        !rows.iter().any(|r| matches!(r, Row::Button { .. })),
        "a collapsed live tool shows the head with no toggle: {rows:?}"
    );
    assert!(
        matches!(&rows[1], Row::Text(t, Style::Output) if t.contains("more chars")),
        "{rows:?}"
    );
}

// -- Vertical geometry --

#[test]
fn place_stacks_blocks_with_gaps_and_pads_only_framed_ones() {
    let m = super::layout::Metrics {
        block_gap: 10.0,
        row_gap: 2.0,
        padding: 5.0,
        button_h: 20.0,
        input_h: 22.0,
    };
    let blocks = vec![
        (
            Frame::None,
            vec![Row::Text("plain info".into(), Style::Info)],
        ), // unframed, h 14
        (
            Frame::User,
            vec![
                Row::Text("hello".into(), Style::User),
                Row::Text("more".into(), Style::User),
            ],
        ), // framed, h 16, 18
        (
            Frame::Approval,
            vec![
                Row::Button {
                    label: "Approve".into(),
                    action: Action::Approve(0),
                },
                Row::Button {
                    label: "Deny".into(),
                    action: Action::Deny(0),
                },
                Row::Input {
                    draft: String::new(),
                    action: Action::Redirect(0),
                    hint: "redirect with instructions…".into(),
                },
            ],
        ),
    ];
    let (placed, total) = place(&blocks, &[14.0, 16.0, 18.0], &m);
    // block 0: text at 0, height 14. y -> 14
    assert_eq!(
        placed[0],
        vec![Placed {
            top: 0.0,
            height: 14.0,
            framed: false
        }]
    );
    // gap 10 -> 24; padding 5 -> 29; text 16 -> 45; gap 2 -> 47; text 18 -> 65; padding 5 -> 70
    assert_eq!(
        placed[1],
        vec![
            Placed {
                top: 29.0,
                height: 16.0,
                framed: true
            },
            Placed {
                top: 47.0,
                height: 18.0,
                framed: true
            }
        ]
    );
    // gap 10 -> 80; padding 5 -> 85 (an approval IS framed). Both buttons
    // share the line at 85 (consecutive buttons run side by side); 20 -> 105;
    // gap 2 -> 107; input 22 -> 129; padding 5 -> 134
    assert_eq!(
        placed[2],
        vec![
            Placed {
                top: 85.0,
                height: 20.0,
                framed: true
            },
            Placed {
                top: 85.0,
                height: 20.0,
                framed: true
            },
            Placed {
                top: 107.0,
                height: 22.0,
                framed: true
            },
        ]
    );
    assert_eq!(total, 134.0);
}

#[test]
fn place_with_no_blocks_is_empty_and_zero_tall() {
    let (placed, total) = place(&[], &[], &Metrics::default());
    assert!(placed.is_empty());
    assert_eq!(total, 0.0);
}

// -- Colour --

#[test]
fn every_style_and_frame_has_a_colour_in_every_palette_and_its_ink_reads_on_its_frame() {
    use super::layout::{DARK_PALETTE, LIGHT_PALETTE, palette_for};
    use super::{DARK, HIGH_CONTRAST, LIGHT};
    for p in [&DARK_PALETTE, &LIGHT_PALETTE] {
        for s in [
            Style::User,
            Style::Steer,
            Style::Reasoning,
            Style::Response,
            Style::Tool,
            Style::Output,
            Style::Info,
            Style::Note,
            Style::Button,
        ] {
            let ink = p.ink(s);
            assert!(ink.3 == 255, "{s:?} is opaque in {p:?}");
        }
        for f in [
            Frame::User,
            Frame::Steer,
            Frame::Tool,
            Frame::ToolFailed,
            Frame::Approval,
        ] {
            let fill = p.frame(f);
            assert!(fill.3 == 255, "{f:?} is an opaque fill");
        }
        // A user message reads on its frame: the ink is lighter than the fill in dark, darker in light.
        let lum = |c: super::Rgba| u32::from(c.0) + u32::from(c.1) + u32::from(c.2);
        let reads = if p == &DARK_PALETTE {
            lum(p.ink(Style::User)) > lum(p.frame(Frame::User))
        } else {
            lum(p.ink(Style::User)) < lum(p.frame(Frame::User))
        };
        assert!(reads, "user ink does not read on its frame: {p:?}");
    }
    // By value: a `const` has no single address, so pointer comparison
    // would compare two inlined copies.
    assert_eq!(*palette_for(&DARK), DARK_PALETTE);
    assert_eq!(*palette_for(&LIGHT), LIGHT_PALETTE);
    assert_eq!(
        *palette_for(&HIGH_CONTRAST),
        DARK_PALETTE,
        "high contrast's paper is black: dark inks read on it"
    );
}

// -- Scroll --

#[test]
fn scroll_clamps_to_the_content_and_the_top_when_short() {
    let mut s = Scroll {
        offset: 500.0,
        stuck: true,
    };
    s.clamp(1000.0, 300.0);
    assert_eq!(s.offset, 500.0, "stuck: clamped in place, no jump");
    s.offset = 500.0;
    s.clamp(200.0, 300.0);
    assert_eq!(s.offset, 0.0, "short content sits at the top");
}

#[test]
fn wheel_up_reveals_older_rows_and_marks_stuck_until_the_bottom_again() {
    let mut s = Scroll::default();
    // A 1000-tall transcript in a 300-tall viewport, at the bottom.
    s.clamp(1000.0, 300.0);
    assert_eq!(s.offset, 700.0);
    assert!(!s.stuck);
    s.wheel(120.0, 1000.0, 300.0);
    assert_eq!(s.offset, 580.0);
    assert!(s.stuck, "scrolled away from the bottom");
    assert!(!s.at_bottom(1000.0, 300.0));
    s.wheel(-120.0, 1000.0, 300.0);
    assert_eq!(s.offset, 700.0);
    assert!(!s.stuck, "back at the bottom: following again");
    // At the very top, scrolling further up is a no-op.
    let mut t = Scroll {
        offset: 0.0,
        stuck: true,
    };
    t.wheel(50.0, 1000.0, 300.0);
    assert_eq!(t.offset, 0.0);
    assert!(t.stuck, "still away from the bottom");
    // Scrolling down from the top (a fresh, following view) goes to the
    // bottom: that is what following means.
    let mut f = Scroll::default();
    f.wheel(-120.0, 1000.0, 300.0);
    assert_eq!(f.offset, 700.0);
}

#[test]
fn new_rows_keep_the_bottom_in_view_only_while_following() {
    let mut s = Scroll::default();
    s.clamp(1000.0, 300.0);
    assert_eq!(s.offset, 700.0);
    s.grew(150.0, 1150.0, 300.0);
    assert_eq!(s.offset, 850.0, "followed the growth: still at the bottom");
    assert!(s.at_bottom(1150.0, 300.0));
    // Scrolled up: growth must not move the view.
    s.wheel(400.0, 1150.0, 300.0);
    assert_eq!(s.offset, 450.0);
    s.grew(150.0, 1300.0, 300.0);
    assert_eq!(s.offset, 450.0, "the rows under the eye did not move");
    assert!(s.stuck);
}

#[test]
fn a_short_transcript_never_scrolls_and_growth_is_silent_until_it_overflows() {
    let mut s = Scroll::default();
    s.grew(100.0, 100.0, 300.0);
    assert_eq!(s.offset, 0.0);
    s.grew(150.0, 250.0, 300.0);
    assert_eq!(s.offset, 0.0);
    s.grew(150.0, 400.0, 300.0);
    assert_eq!(s.offset, 100.0, "overflowed: now following the bottom");
    assert!(!s.stuck);
}

#[test]
fn growing_the_viewport_until_the_bottom_is_in_view_resumes_following() {
    let mut s = Scroll {
        offset: 0.0,
        stuck: true,
    };
    // A 1000-tall transcript in a shrinking-then-growing window.
    s.clamp(1000.0, 300.0);
    assert_eq!(s.offset, 0.0);
    assert!(s.stuck, "the top is far from the bottom: still stuck");
    // The window grows to show all but 100 DIPs; still not the bottom.
    s.clamp(1000.0, 900.0);
    assert_eq!(s.offset, 0.0);
    assert!(s.stuck);
    // Now everything fits: there is no "away from the bottom" any more.
    s.clamp(1000.0, 1000.0);
    assert_eq!(s.offset, 0.0);
    assert!(
        !s.stuck,
        "it all fits: following again, so growth will track"
    );
    // And growth now follows.
    s.grew(300.0, 1300.0, 1000.0);
    assert_eq!(s.offset, 300.0, "at the bottom of the taller transcript");
}

// ---- 10d(2): the modal card's geometry ------------------------------------

#[test]
fn the_modal_card_is_centred_capped_and_inside_the_viewport() {
    use crate::app::layout::modal_card;
    // A short modal in a tall viewport: centred, at its content's height
    // plus padding, and the panel's max width.
    let (w, h, vw, vh) = (900.0, 200.0, 1200.0, 800.0);
    let r = modal_card(w, h, vw, vh);
    assert_eq!(r.0, (1200.0 - 900.0) / 2.0, "centred horizontally");
    assert_eq!(r.1, (800.0 - 200.0) / 2.0, "centred vertically");
    assert_eq!(r.2, 900.0);
    assert_eq!(r.3, 200.0);
    // Taller content than the viewport: capped, with a margin either side,
    // and the card starts at the top margin - a tall panel scrolls, but
    // from the top, never centred off-screen.
    let r = modal_card(900.0, 5000.0, 1200.0, 800.0);
    assert_eq!(r.1, 16.0, "top margin");
    assert_eq!(r.3, 800.0 - 32.0, "capped to the viewport less margins");
    // Wider content than the viewport: capped the same way.
    let r = modal_card(3000.0, 200.0, 1200.0, 800.0);
    assert_eq!(r.0, 16.0);
    assert_eq!(r.2, 1200.0 - 32.0);
    // A tiny viewport never yields a negative size.
    let r = modal_card(900.0, 200.0, 10.0, 10.0);
    assert!(r.2 >= 0.0 && r.3 >= 0.0, "{r:?}");
}

#[test]
fn response_blocks_emit_markdown_rows_for_headings_lists_and_code() {
    let md = "# Summary

Use **bold** and `code`.

```rust
fn main() {}
```

- one

> note

---";
    let (_, rows) = block_rows(
        0,
        &ChatBlock::Response {
            text: md.into(),
            expanded: true,
        },
        None,
    );
    assert!(rows.iter().any(
        |r| matches!(r, Row::RichText { text, style: Style::Heading(1), .. } if text == "Summary")
    ));
    assert!(rows.iter().any(|r| matches!(r, Row::RichText { text, spans, style: Style::Response } if text == "Use bold and code." && spans.len() == 2)));
    assert!(
        rows.iter()
            .any(|r| matches!(r, Row::Text(t, Style::Note) if t == "rust"))
    );
    assert!(
        rows.iter()
            .any(|r| matches!(r, Row::Text(t, Style::CodeBlock) if t == "fn main() {}"))
    );
    assert!(rows.iter().any(
        |r| matches!(r, Row::RichText { text, style: Style::Response, .. } if text == "• one")
    ));
    assert!(
        rows.iter().any(
            |r| matches!(r, Row::RichText { text, style: Style::Quote, .. } if text == "note")
        )
    );
    assert!(rows.iter().any(|r| matches!(r, Row::Text(_, Style::Rule))));
}

#[test]
fn framed_blocks_have_distinct_card_borders_in_both_themes() {
    for pal in [&super::layout::DARK_PALETTE, &super::layout::LIGHT_PALETTE] {
        for f in [
            Frame::User,
            Frame::Steer,
            Frame::Tool,
            Frame::ToolFailed,
            Frame::Approval,
        ] {
            let fill = pal.frame(f);
            let edge = pal.frame_edge(f);
            assert!(
                fill.3 > 0 && edge.3 > 0,
                "{f:?} should have fill and border"
            );
            assert_ne!(fill, edge, "{f:?} border should contrast against its fill");
        }
        assert_eq!(pal.frame_edge(Frame::None).3, 0);
    }
}

/// The per-paint cost, as a number: `layout::blocks` re-parses the
/// WHOLE transcript's Markdown on every paint, so its row count and
/// its time are what a keystroke costs. This pins the shape of a long
/// context - ten long turns - so a change that makes it quadratic (or
/// stops collapsing, or re-parses twice) shows up as a figure, not a
/// feeling. It is a unit test: it claims the count, and PRINTS the
/// time for the before/after, not asserts it (timings flake on a
/// shared CI box; the count does not).
#[test]
fn a_long_context_lays_out_in_bounded_rows() {
    let mut app = AppState::default();
    let reply = "word ".repeat(2600);
    for _ in 0..10 {
        app.handle_event(RhoEvent::AgentStart);
        app.handle_event(RhoEvent::AgentEnd {
            reply: reply.clone(),
            duration_ms: 400,
        });
        // The user prompt that preceded it, so the transcript is real.
        app.transcript.push(ChatBlock::User("long".into()));
    }
    let t = std::time::Instant::now();
    let blocks = super::layout::blocks(&app);
    let first = t.elapsed();
    let rows: usize = blocks.iter().map(|(_, r)| r.len()).sum();
    // A paint that changed nothing - a composer keystroke, a scroll
    // tick, a caret blink - is the common one, and must be the memo:
    // the second call over the same state is a clone of the answer,
    // not a re-parse ([PAIN] #62).
    let t = std::time::Instant::now();
    let again = super::layout::blocks(&app);
    let second = t.elapsed();
    eprintln!(
        "PERF layout::blocks over 10 long turns: {rows} rows, first {first:?}, memo {second:?}"
    );
    assert_eq!(rows, again.iter().map(|(_, r)| r.len()).sum::<usize>());
    assert!(
        second < first / 10,
        "the memoised call ({second:?}) is not a tenth of the parse ({first:?}) - is the cache serving?"
    );
    // Collapsing is what keeps a long context small: ten 13 KB replies
    // are NOT ten thousand rows. The bound is generous - it is the
    // order of magnitude, not the exact count.
    assert!(
        rows < 500,
        "a long context laid out to {rows} rows - is collapsing broken?"
    );
}

/// The transcript remembers when it changed. `layout::blocks` is
/// re-run on every paint, and a paint happens per keystroke and per
/// scroll tick; re-parsing the whole transcript's Markdown each time
/// is what made a long context laggy. A cache keyed on this counter
/// is only sound if EVERY mutator bumps it - so this drives each one
/// and reads the counter after. A new mutator that forgets fails here
/// by name, with its own line in the list.
#[test]
fn every_transcript_mutator_bumps_the_generation() {
    use super::block::ToolStatus;
    fn bumped(before: u64, after: u64, what: &str) {
        assert!(after > before, "{what} did not bump the generation");
    }
    let mut t = super::store::Transcript::default();
    fn g(t: &super::store::Transcript) -> u64 {
        t.generation()
    }
    let b = g(&t);
    t.push(ChatBlock::User("hi".into()));
    bumped(b, g(&t), "push");
    let b = g(&t);
    t.prepend_history(vec![ChatBlock::User("old".into())]);
    bumped(b, g(&t), "prepend_history");
    // A finalized response is the collapsible block; `toggle_expand`
    // on a block that cannot expand is a no-op, and must NOT bump.
    t.append_streaming_response(&"long enough to collapse ".repeat(20));
    t.finalize_streaming_response();
    let b = g(&t);
    t.toggle_expand(0);
    bumped(b, g(&t), "toggle_expand");
    // A no-op MAY bump (a spurious re-parse is cheap; a MISSED bump
    // would serve stale rows), so nothing here asserts that it does not.
    let b = g(&t);
    t.push_pending_tool_call("ls", "{}");
    bumped(b, g(&t), "push_pending_tool_call");
    let b = g(&t);
    t.finalize_tool_call("ls", ToolStatus::Success, Some(String::new()));
    bumped(b, g(&t), "finalize_tool_call");
    let b = g(&t);
    t.append_streaming_response("a");
    bumped(b, g(&t), "append_streaming_response");
    let b = g(&t);
    t.finalize_streaming_response();
    bumped(b, g(&t), "finalize_streaming_response");
    let b = g(&t);
    t.append_streaming_reasoning("r");
    bumped(b, g(&t), "append_streaming_reasoning");
    let b = g(&t);
    t.finalize_reasoning("1s".into());
    bumped(b, g(&t), "finalize_reasoning");
    let b = g(&t);
    t.push_approval("rm", "{}", "low");
    bumped(b, g(&t), "push_approval");
    let b = g(&t);
    t.resolve_approval(0, ApprovalResolution::Approved);
    bumped(b, g(&t), "resolve_approval");
}

/// The row cache: `layout::blocks` is memoised on what it reads -
/// the transcript's generation AND the redirect texts (which are
/// edited per keystroke and feed the rows). A cached answer is served
/// only when both are equal to what produced it; any difference is a
/// re-parse. This pins the hit path AND the two miss paths.
#[test]
fn the_row_cache_hits_on_no_change_and_misses_on_either_input() {
    let mut app = AppState::default();
    app.transcript.push(ChatBlock::User("hi".into()));
    let hit = |a: &AppState| super::layout::blocks(a);
    let (g0, r0) = (hit(&app).len(), app.transcript.generation());
    // A keystroke in the composer: neither input moved, so this is a hit.
    app.handle_char("x");
    assert_eq!(hit(&app).len(), g0);
    // The transcript moved: a miss, and the rows follow.
    app.transcript.push(ChatBlock::User("again".into()));
    assert_eq!(hit(&app).len(), g0 + 1);
    assert!(app.transcript.generation() > r0);
    // The redirect text moved: a miss, and the rows follow.
    app.transcript.push(ChatBlock::Approval {
        tool: "rm".into(),
        arguments: "{}".into(),
        risk: "low".into(),
        resolution: ApprovalResolution::Pending,
    });
    let before = hit(&app).len();
    app.redirect_texts.insert(2, "use tabs".into()); // the approval's index
    assert_eq!(hit(&app).len(), before, "a redirect text adds no block");
    let r = hit(&app);
    let last = r.last().unwrap();
    assert!(
        last.1
            .iter()
            .any(|row| matches!(row, Row::Input { draft, .. } if draft == "use tabs")),
        "the redirect text must reach the input row"
    );
}

#[test]
fn table_keeps_rich_cells_and_consumes_one_height() {
    let block = ChatBlock::Response {
        text: "| L | R |\n| :--- | ---: |\n| **a** | b |\n\nafter".into(),
        expanded: false,
    };
    let grid = block_rows(0, &block, None);
    let Row::Table { text, align, rows } = &grid.1[0] else {
        panic!("lost table structure");
    };
    use super::markdown::{Align, SpanKind};
    assert_eq!(text, "L\tR\na\tb");
    assert_eq!(align, &[Align::Left, Align::Right]);
    assert_eq!(rows[1][0].spans[0].kind, SpanKind::Bold);
    let metrics = Metrics {
        block_gap: 0.,
        row_gap: 2.,
        padding: 0.,
        button_h: 20.,
        input_h: 22.,
    };
    let (placed, _) = place(&[grid], &[60., 15.], &metrics);
    assert_eq!(placed[0][0].height, 60.);
    assert_eq!(placed[0][1].top, 62.);
    assert_eq!(placed[0][1].height, 15.);
}

#[test]
fn table_widths_fill_the_column_without_crushing_short_cells() {
    use super::layout::table_widths;
    assert!(table_widths(&[], 100.).is_empty());
    assert_eq!(table_widths(&[0., 0.], 120.), [60., 60.]);
    assert_eq!(table_widths(&[40., 60.], 140.), [60., 80.]);
    assert_eq!(table_widths(&[100., 200.], 150.), [50., 100.]);
    assert_eq!(table_widths(&[32., 120., 240.], 212.), [32., 60., 120.]);
    assert_eq!(table_widths(&[40., 400.], 20.), [10., 10.]);
}
