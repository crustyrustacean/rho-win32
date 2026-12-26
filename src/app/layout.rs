//! The transcript as things to draw, decided without a window.
//!
//! Every block becomes rows: a frame (background colour), text lines in
//! one of three styles, and buttons. The floor draws what this module
//! decides; the tests compare `Row`s. Nothing here knows about pixels,
//! fonts or Windows - only about order and style.
//!
//! Ported from rho-egui's `ui/chat_view.rs`, minus the pixel work.
#![forbid(unsafe_code)]

use super::block::{ApprovalResolution, ChatBlock, ToolStatus};
use super::text::{cap_head, cap_head_lines, cap_tail};

/// Character budget for a finalized response shown collapsed.
const RESPONSE_CAP: usize = 12_000;
/// Character budget for tool output, which is usually raw and rarely the
/// thing being read.
const TOOL_OUTPUT_CAP: usize = 10_000;

/// Which visual style a run of text gets. This is the whole palette
/// decision, expressed as a name the floor maps to a colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Style {
    /// The user's own words, in a frame.
    User,
    /// A mid-turn steer, in a frame.
    Steer,
    /// Reasoning, live or finished - the quiet grey.
    Reasoning,
    /// The assistant's answer.
    Response,
    /// A tool call's name and arguments.
    Tool,
    /// Tool output: raw monospace.
    Output,
    /// A system/info line.
    Info,
    /// The resolution stamp under an approval.
    Note,
    /// A button's label.
    Button,
}

/// A framed group of rows - a card in the transcript.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Frame {
    None,
    User,
    Steer,
    Tool,
    ToolFailed,
    Approval,
}

/// One thing to draw.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    /// A run of text in a style.
    Text(String, Style),
    /// A button, with the action it performs.
    Button { label: String, action: Action },
    /// A one-line text input, with its draft and the action for its submit.
    Input { draft: String, action: Action },
}

/// What clicking something does. The app decides; the floor reports the
/// click and routes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Expand/collapse the block at this transcript index.
    ExpandToggle(usize),
    /// Approve, deny or redirect the approval at this index.
    Approve(usize),
    Deny(usize),
    Redirect(usize),
}

/// The rows for one block at `index`, with the frame it wants.
pub fn block_rows(
    index: usize,
    block: &ChatBlock,
    redirect_draft: Option<&str>,
) -> (Frame, Vec<Row>) {
    match block {
        ChatBlock::User(text) => (Frame::User, vec![Row::Text(text.clone(), Style::User)]),
        ChatBlock::Steer(text) => (Frame::Steer, vec![Row::Text(text.clone(), Style::Steer)]),
        ChatBlock::Reasoning { text, elapsed_secs } => (
            Frame::None,
            vec![
                Row::Text(format!("? thought · {elapsed_secs}"), Style::Reasoning),
                Row::Text(cap_head(text, 4000), Style::Reasoning),
            ],
        ),
        ChatBlock::ReasoningStreaming { text } => (
            Frame::None,
            vec![
                Row::Text("? thinking".into(), Style::Reasoning),
                Row::Text(cap_tail(text, 4000), Style::Reasoning),
            ],
        ),
        ChatBlock::ResponseStreaming(text) => (
            Frame::None,
            vec![Row::Text(cap_tail(text, RESPONSE_CAP), Style::Response)],
        ),
        ChatBlock::Response { text, expanded } => {
            let (display, can_toggle) = display_of(text, *expanded, RESPONSE_CAP, cap_head_lines);
            let mut rows = vec![Row::Text(display, Style::Response)];
            if can_toggle {
                rows.push(toggle(*expanded, index));
            }
            (Frame::None, rows)
        }
        ChatBlock::Info(text) => (Frame::None, vec![Row::Text(text.clone(), Style::Info)]),
        ChatBlock::ToolCall {
            name,
            args,
            status,
            output,
            expanded,
        } => tool_rows(index, name, args, status, output.as_deref(), *expanded),
        ChatBlock::Approval {
            tool,
            arguments,
            risk,
            resolution,
        } => (
            Frame::Approval,
            approval_rows(index, tool, arguments, risk, resolution, redirect_draft),
        ),
    }
}

fn toggle(expanded: bool, index: usize) -> Row {
    Row::Button {
        label: if expanded { "Collapse" } else { "Expand" }.into(),
        action: Action::ExpandToggle(index),
    }
}

/// The collapsed/expanded display text, and whether a toggle is offered.
fn display_of(
    text: &str,
    expanded: bool,
    cap: usize,
    head: fn(&str, usize) -> String,
) -> (String, bool) {
    if expanded {
        (text.to_owned(), text.chars().count() > cap)
    } else {
        (head(text, cap), text.chars().count() > cap)
    }
}

fn tool_rows(
    index: usize,
    name: &str,
    args: &str,
    status: &ToolStatus,
    output: Option<&str>,
    expanded: bool,
) -> (Frame, Vec<Row>) {
    let (frame, status_text) = match status {
        ToolStatus::Recorded(_) => (Frame::Tool, "Recorded"),
        ToolStatus::Success => (Frame::Tool, "✓ done"),
        ToolStatus::Pending => (Frame::Tool, "⟳ running"),
        ToolStatus::Error => (Frame::ToolFailed, "✗ failed"),
        ToolStatus::Denied => (Frame::Tool, "⊘ denied"),
    };
    let mut rows = Vec::new();
    match status {
        ToolStatus::Recorded(marker) => {
            let arrow = if expanded { "▾" } else { "▸" };
            let mut label = format!("{arrow} {name} · {status_text}");
            if let Some(resolution) = marker {
                label.push_str(" · ");
                label.push_str(resolution);
            }
            rows.push(Row::Button {
                label,
                action: Action::ExpandToggle(index),
            });
            if !expanded {
                return (frame, rows);
            }
            if !args.is_empty() {
                rows.push(Row::Text(args.to_owned(), Style::Output));
            }
            if output.is_none() {
                rows.push(Row::Text("No result recorded".into(), Style::Note));
            }
        }
        _ => rows.push(Row::Text(
            format!("{name} {args} {status_text}"),
            Style::Tool,
        )),
    }
    if let Some(out) = output {
        let (display, can_toggle) = if expanded {
            (
                out.to_owned(),
                !matches!(status, ToolStatus::Recorded(_)) && out.chars().count() > TOOL_OUTPUT_CAP,
            )
        } else {
            (cap_head_lines(out, TOOL_OUTPUT_CAP), false)
        };
        if !display.is_empty() {
            rows.push(Row::Text(display, Style::Output));
        }
        if can_toggle {
            rows.push(toggle(expanded, index));
        }
    }
    (frame, rows)
}

fn approval_rows(
    index: usize,
    tool: &str,
    arguments: &str,
    risk: &str,
    resolution: &ApprovalResolution,
    redirect_draft: Option<&str>,
) -> Vec<Row> {
    let mut rows = vec![Row::Text(
        format!("{tool} {arguments} ({risk})"),
        Style::Tool,
    )];
    match resolution {
        ApprovalResolution::Pending => {
            rows.push(Row::Button {
                label: "Approve".into(),
                action: Action::Approve(index),
            });
            rows.push(Row::Button {
                label: "Deny".into(),
                action: Action::Deny(index),
            });
            rows.push(Row::Input {
                draft: redirect_draft.unwrap_or("").to_owned(),
                action: Action::Redirect(index),
            });
        }
        ApprovalResolution::Approved => rows.push(Row::Text("✓ approved".into(), Style::Note)),
        ApprovalResolution::Denied => rows.push(Row::Text("✗ denied".into(), Style::Note)),
        ApprovalResolution::Redirected(msg) => {
            rows.push(Row::Text(format!("↪ redirected: {msg}"), Style::Note))
        }
    }
    rows
}
