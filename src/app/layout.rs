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
use super::markdown::{self, MdBlock, Span};
use super::text::{cap_head, cap_head_lines, cap_tail};
use super::{Rgba, Theme};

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
    /// A Markdown heading (`#`..`######`).
    Heading(u8),
    /// A Markdown blockquote (`> ...`).
    Quote,
    /// A Markdown fenced code block body.
    CodeBlock,
    /// A Markdown horizontal rule (`---`).
    Rule,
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
    /// A run of plain text in a style.
    Text(String, Style),
    /// A run of Markdown text with UTF-16 inline formatting spans.
    RichText {
        text: String,
        spans: Vec<Span>,
        style: Style,
    },
    /// One measured grid. Selection offsets index the canonical TSV text.
    Table {
        text: String,
        align: Vec<markdown::Align>,
        rows: Vec<Vec<markdown::RichText>>,
    },
    /// A button, with the action it performs.
    Button { label: String, action: Action },
    /// A one-line text input: its draft (what the user has typed), the
    /// action for its submit, and the hint shown while the draft is
    /// empty - which is what makes an empty box say what it is for.
    Input {
        draft: String,
        action: Action,
        hint: String,
    },
}

/// What clicking something does. The app decides; the floor reports the
/// click and routes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    /// Copy the ORIGINAL Markdown source of the block at this index.
    CopyMarkdown(usize),
    /// Expand/collapse the block at this transcript index.
    ExpandToggle(usize),
    /// Approve, deny or redirect the approval at this index.
    Approve(usize),
    Deny(usize),
    FocusRedirect(usize),
    Redirect(usize),
    /// The model picker's filter, as typed.
    ModelFilter,
    /// Pick the model with this provider-qualified id.
    SetModel(String),
    /// Resume the session file at this path.
    ResumeSession(String),
    /// Context management: compact, clear, or start a new session.
    Compact,
    Clear,
    NewSession,
    /// The branch manager: fork the current branch, switch to one,
    /// rename (the draft is `branch_name_input`).
    Fork,
    SwitchBranch(String),
    RenameBranch,
    /// The manager's name input, as typed.
    BranchName,
    /// Close the open modal (Escape, or a Close button).
    CloseModal,
}

/// The rows for one block at `index`, with the frame it wants.
pub fn block_rows(
    index: usize,
    block: &ChatBlock,
    redirect_draft: Option<&str>,
) -> (Frame, Vec<Row>) {
    match block {
        ChatBlock::User(text) => (
            Frame::User,
            vec![Row::Text(text.clone(), Style::User), copy_markdown(index)],
        ),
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
        ChatBlock::ResponseStreaming(text) => {
            (Frame::None, markdown_rows(&cap_tail(text, RESPONSE_CAP)))
        }
        ChatBlock::Response { text, expanded } => {
            let (display, can_toggle) = display_of(text, *expanded, RESPONSE_CAP, cap_head_lines);
            let mut rows = markdown_rows(&display);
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

/// Convert a response's Markdown text into layout [`Row`]s.
fn markdown_rows(text: &str) -> Vec<Row> {
    let mut rows = Vec::new();
    for block in markdown::parse(text) {
        match block {
            MdBlock::Heading { level, text } => rows.push(Row::RichText {
                text: text.text,
                spans: text.spans,
                style: Style::Heading(level),
            }),
            MdBlock::Paragraph(text) => rows.push(Row::RichText {
                text: text.text,
                spans: text.spans,
                style: Style::Response,
            }),
            MdBlock::CodeBlock { lang, code } => {
                if let Some(lang) = lang {
                    rows.push(Row::Text(lang, Style::Note));
                }
                rows.push(Row::Text(code, Style::CodeBlock));
            }
            MdBlock::ListItem { marker, text } => {
                let shift = marker.encode_utf16().count() as u32;
                let spans = text
                    .spans
                    .into_iter()
                    .map(|sp| Span {
                        start: sp.start + shift,
                        len: sp.len,
                        kind: sp.kind,
                    })
                    .collect();
                rows.push(Row::RichText {
                    text: format!("{marker}{}", text.text),
                    spans,
                    style: Style::Response,
                });
            }
            MdBlock::BlockQuote(text) => rows.push(Row::RichText {
                text: text.text,
                spans: text.spans,
                style: Style::Quote,
            }),
            MdBlock::Table { rows: table, align } => {
                let lines = table.iter().map(|row| {
                    row.iter()
                        .map(|cell| cell.text.as_str())
                        .collect::<Vec<_>>()
                        .join("\t")
                });
                rows.push(Row::Table {
                    text: lines.collect::<Vec<_>>().join("\n"),
                    align,
                    rows: table,
                });
            }
            MdBlock::Rule => rows.push(Row::Text(String::new(), Style::Rule)),
        }
    }
    if rows.is_empty() && !text.is_empty() {
        rows.push(Row::Text(text.to_owned(), Style::Response));
    }
    rows
}

/// The per-message Copy button: the handoff's first slice. It copies the
/// block's source, not what is drawn - so a collapsed or Markdown
/// response still copies whole.
fn copy_markdown(index: usize) -> Row {
    Row::Button {
        label: "Copy".into(),
        action: Action::CopyMarkdown(index),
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
                action: Action::FocusRedirect(index),
                hint: "redirect with instructions…".into(),
            });
            rows.push(Row::Button {
                label: "Redirect".into(),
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

// -- Vertical geometry ------------------------------------------------------
//
// The floor measures text (DirectWrite); this module positions it. The
// inputs are the heights the floor measured, so the arithmetic - the
// order, the gaps, the frames' padding, the total - is testable with no
// font. Everything is in DIPs.

/// Gaps and paddings of the transcript column, in DIPs.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Metrics {
    /// Space between two blocks.
    pub block_gap: f32,
    /// Space between two rows of one block.
    pub row_gap: f32,
    /// Padding inside a framed block, on every side.
    pub padding: f32,
    /// A button's height; its width is its text's, plus this twice.
    pub button_h: f32,
    /// A text input's height.
    pub input_h: f32,
}

impl Default for Metrics {
    fn default() -> Self {
        Metrics {
            block_gap: 10.0,
            row_gap: 4.0,
            padding: 10.0,
            button_h: 26.0,
            input_h: 28.0,
        }
    }
}

/// One row, positioned: where it goes in the column and how tall it is.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placed {
    /// Top edge, in DIPs from the top of the transcript.
    pub top: f32,
    /// Height, in DIPs.
    pub height: f32,
    /// This row's block is framed.
    pub framed: bool,
}

/// Fit padded column maxima to the available width. Share spare room
/// equally. When shrinking, pin small columns at 32 DIPs and rescale
/// the rest proportionally. If even that won't fit, split evenly.
pub fn table_widths(natural: &[f32], available: f32) -> Vec<f32> {
    const MIN: f32 = 32.0;
    if natural.is_empty() {
        return Vec::new();
    }
    let count = natural.len() as f32;
    if available <= count * MIN {
        return vec![available.max(0.0) / count; natural.len()];
    }
    let mut widths: Vec<_> = natural.iter().map(|w| w.max(MIN)).collect();
    let mut total: f32 = widths.iter().sum();
    if total <= available {
        let extra = (available - total) / count;
        for w in &mut widths {
            *w += extra;
        }
        return widths;
    }

    // Once the smallest remaining column fits, all larger ones fit too.
    let mut sorted = widths.clone();
    sorted.sort_unstable_by(f32::total_cmp);
    let mut remaining = available;
    for w in sorted {
        if w * (remaining / total) >= MIN {
            break;
        }
        remaining -= MIN;
        total -= w;
    }
    let scale = remaining / total;
    for w in &mut widths {
        *w = (*w * scale).max(MIN);
    }
    widths
}

/// Position every row of every block. `frames` and `rows` are one entry
/// per block (what [`block_rows`] returned); `heights` holds the measured
/// height for each text row or whole table in order (buttons and inputs have
/// fixed heights). Returns each row's placement and the column's total
/// height.
pub fn place(
    blocks: &[(Frame, Vec<Row>)],
    heights: &[f32],
    m: &Metrics,
) -> (Vec<Vec<Placed>>, f32) {
    let mut y = 0.0;
    let mut out = Vec::with_capacity(blocks.len());
    let mut h = heights.iter();
    for (bi, (frame, rows)) in blocks.iter().enumerate() {
        if bi > 0 {
            y += m.block_gap;
        }
        let framed = *frame != Frame::None;
        if framed {
            y += m.padding;
        }
        let mut placed = Vec::with_capacity(rows.len());
        // Consecutive buttons share one line, the way a toolbar does; the
        // floor spaces them horizontally. Anything else is a line of its own.
        let mut on_button_line = false;
        let mut line_top = y;
        for (ri, row) in rows.iter().enumerate() {
            let is_button = matches!(row, Row::Button { .. });
            let same_line = is_button && on_button_line;
            if same_line {
                // Back up to where this line started: the first button on
                // it already advanced y past the line's height.
                y = line_top;
            } else if ri > 0 {
                y += m.row_gap;
                line_top = y;
            } else {
                line_top = y;
            }
            let height = match row {
                Row::Text(_, _) | Row::RichText { .. } | Row::Table { .. } => {
                    h.next().copied().unwrap_or(0.0)
                }
                Row::Button { .. } => m.button_h,
                Row::Input { .. } => m.input_h,
            };
            placed.push(Placed {
                top: y,
                height,
                framed,
            });
            y += height;
            on_button_line = is_button;
        }
        if framed {
            y += m.padding;
        }
        out.push(placed);
    }
    (out, y)
}

// -- Colour -----------------------------------------------------------------
//
// Which colour each style and frame gets is the app's decision, so it
// lives here. The floor converts `Rgba` to D2D and nothing more.

/// The transcript's palette: a fill for every frame, an ink for every style.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Palette {
    pub frame: [Rgba; 7],
    /// Subtle border drawn around each framed card.
    pub frame_edge: [Rgba; 7],
    pub ink: [Rgba; 9],
    /// A button's border, and an input's.
    pub edge: Rgba,
    /// Subtle divider line between chrome strips and the body.
    pub divider: Rgba,
    /// Fenced code block background fill.
    pub code_bg: Rgba,
    /// The transcript selection's highlight, painted BEHIND the ink -
    /// translucent, so the glyphs show through it.
    pub selection: Rgba,
    /// Inline code background / accent tint.
    pub code_inline_bg: Rgba,
    /// Accent colour for links and blockquote bars.
    pub accent: Rgba,
}

impl Palette {
    pub fn frame(&self, f: Frame) -> Rgba {
        self.frame[f as usize]
    }
    pub fn frame_edge(&self, f: Frame) -> Rgba {
        self.frame_edge[f as usize]
    }
    pub fn ink(&self, s: Style) -> Rgba {
        match s {
            Style::User => self.ink[0],
            Style::Steer => self.ink[1],
            Style::Reasoning => self.ink[2],
            Style::Response => self.ink[3],
            Style::Tool => self.ink[4],
            Style::Output => self.ink[5],
            Style::Info => self.ink[6],
            Style::Note => self.ink[7],
            Style::Button => self.ink[8],
            Style::Heading(_) => self.ink[3],
            Style::Quote => self.ink[5],
            Style::CodeBlock => self.ink[3],
            Style::Rule => self.edge,
        }
    }
}

/// rho-egui's transcript colours (its only theme).
pub const DARK_PALETTE: Palette = Palette {
    frame: [
        Rgba(0, 0, 0, 0),            // None
        Rgba(0x26, 0x30, 0x42, 255), // User   #263042
        Rgba(0x3a, 0x2a, 0x00, 255), // Steer  #3a2a00
        Rgba(0x2a, 0x2a, 0x2a, 255), // Tool   #2a2a2a
        Rgba(0x4a, 0x1d, 0x1d, 255), // ToolFailed #4a1d1d
        Rgba(0x3a, 0x30, 0x00, 255), // Approval #3a3000
        Rgba(0, 0, 0, 0),            // (unused)
    ],
    frame_edge: [
        Rgba(0, 0, 0, 0),            // None
        Rgba(0x36, 0x45, 0x61, 255), // User   #364561
        Rgba(0x5c, 0x43, 0x00, 255), // Steer  #5c4300
        Rgba(0x3a, 0x3a, 0x3a, 255), // Tool   #3a3a3a
        Rgba(0x73, 0x2e, 0x2e, 255), // ToolFailed #732e2e
        Rgba(0x5e, 0x4e, 0x00, 255), // Approval #5e4e00
        Rgba(0, 0, 0, 0),            // (unused)
    ],
    ink: [
        Rgba(0xf0, 0xf0, 0xf0, 255), // User
        Rgba(0xf0, 0xf0, 0xf0, 255), // Steer
        Rgba(0x8c, 0x8c, 0x8c, 255), // Reasoning
        Rgba(0xec, 0xec, 0xec, 255), // Response
        Rgba(0xd6, 0xd6, 0xd6, 255), // Tool
        Rgba(0xa8, 0xa8, 0xa8, 255), // Output
        Rgba(0x8c, 0x8c, 0x8c, 255), // Info
        Rgba(0xa0, 0xa0, 0xa0, 255), // Note
        Rgba(0xec, 0xec, 0xec, 255), // Button
    ],
    edge: Rgba(0x4a, 0x4a, 0x4a, 255),
    divider: Rgba(0x38, 0x38, 0x38, 255),
    code_bg: Rgba(0x28, 0x28, 0x2d, 255),
    code_inline_bg: Rgba(0x33, 0x33, 0x3a, 255),
    selection: Rgba(0x6e, 0xa8, 0xfe, 0x66),
    accent: Rgba(0x6e, 0xa8, 0xfe, 255),
};

/// The same roles, lightened for the light theme.
pub const LIGHT_PALETTE: Palette = Palette {
    frame: [
        Rgba(0, 0, 0, 0),
        Rgba(0xe2, 0xec, 0xf7, 255), // User
        Rgba(0xf5, 0xe9, 0xd6, 255), // Steer
        Rgba(0xe8, 0xe8, 0xe8, 255), // Tool
        Rgba(0xf7, 0xde, 0xde, 255), // ToolFailed
        Rgba(0xf7, 0xee, 0xd6, 255), // Approval
        Rgba(0, 0, 0, 0),
    ],
    frame_edge: [
        Rgba(0, 0, 0, 0),
        Rgba(0xbc, 0xcf, 0xe6, 255), // User
        Rgba(0xd9, 0xc2, 0x9c, 255), // Steer
        Rgba(0xd0, 0xd0, 0xd0, 255), // Tool
        Rgba(0xd9, 0xa3, 0xa3, 255), // ToolFailed
        Rgba(0xd9, 0xc2, 0x89, 255), // Approval
        Rgba(0, 0, 0, 0),
    ],
    ink: [
        Rgba(20, 20, 20, 255),       // User
        Rgba(20, 20, 20, 255),       // Steer
        Rgba(0x64, 0x64, 0x64, 255), // Reasoning
        Rgba(24, 24, 24, 255),       // Response
        Rgba(24, 24, 24, 255),       // Tool
        Rgba(0x3a, 0x3a, 0x3a, 255), // Output
        Rgba(0x64, 0x64, 0x64, 255), // Info
        Rgba(0x64, 0x64, 0x64, 255), // Note
        Rgba(24, 24, 24, 255),       // Button
    ],
    edge: Rgba(0xc2, 0xc2, 0xc2, 255),
    divider: Rgba(0xd2, 0xd2, 0xd2, 255),
    code_bg: Rgba(0xe8, 0xea, 0xee, 255),
    code_inline_bg: Rgba(0xdf, 0xe2, 0xe8, 255),
    selection: Rgba(0x1f, 0x5f, 0xb8, 0x40),
    accent: Rgba(0x1f, 0x5f, 0xb8, 255),
};

/// The palette for a theme.
pub fn palette_for(theme: &Theme) -> &'static Palette {
    if theme.paper.0 < 128 {
        &DARK_PALETTE
    } else {
        &LIGHT_PALETTE
    }
}

/// What the composer box shows: the draft if there is one, else the
/// placeholder - but only while the composer has the keyboard. Blurred,
/// the box is empty: "Enter to send" would be a promise about a key
/// that is the redirect box's, or a modal's.
pub fn composer_text(s: &super::AppState) -> String {
    if !s.composer.text.is_empty() {
        return s.composer.text.clone();
    }
    if s.composer.focused {
        s.composer.placeholder(s.busy).to_owned()
    } else {
        String::new()
    }
}

/// The modal card's rect - `(left, top, width, height)` in DIPs - for
/// content `w x h` in a viewport `vw x vh`. Centred when it fits; when
/// it does not, capped to the viewport less a margin, which leaves it
/// at the margin - top-aligned, so a tall panel reads from its title.
/// Never negative.
pub fn modal_card(w: f32, h: f32, vw: f32, vh: f32) -> (f32, f32, f32, f32) {
    let margin = 16.0;
    let w = w.min((vw - 2.0 * margin).max(0.0));
    let h = h.min((vh - 2.0 * margin).max(0.0));
    // Capped, (vw - w)/2 is exactly the margin; so one expression does
    // both. (An `if` here was dead logic: the two branches met at the
    // cap, and no test could tell them apart.)
    let left = ((vw - w) / 2.0).max(margin);
    let top = ((vh - h) / 2.0).max(margin);
    (left, top, w, h)
}

/// The open modal's content, as rows: `(frame, rows)` with no frame (a
/// modal is its own panel). rho-egui's text, in its order. No modal
/// open: no rows.
pub fn modal_rows(s: &super::AppState) -> (Frame, Vec<Row>) {
    modal_rows_at(s, now_secs())
}

/// [`modal_rows`] with the clock supplied, for the sessions' relative
/// times and for the tests.
pub fn modal_rows_at(s: &super::AppState, now: u64) -> (Frame, Vec<Row>) {
    let mut rows = Vec::new();
    fn t(rows: &mut Vec<Row>, text: &str) {
        rows.push(Row::Text(text.to_owned(), Style::Response));
    }
    fn tn(rows: &mut Vec<Row>, text: &str) {
        rows.push(Row::Text(text.to_owned(), Style::Note));
    }
    match s.open_modal {
        super::agent::ModalId::None => return (Frame::None, Vec::new()),
        super::agent::ModalId::Help => help_rows(&mut rows),
        super::agent::ModalId::Providers => {
            t(&mut rows, "Providers");
            for p in &s.providers {
                let state = if p.reachable { " ✓" } else { " ✗" };
                let flags = match (p.active, p.is_external) {
                    (true, true) => " [active, external]",
                    (true, false) => " [active]",
                    (false, true) => " [external]",
                    (false, false) => "",
                };
                rows.push(Row::Text(
                    format!("{}{state}{flags}", p.name),
                    Style::Response,
                ));
            }
        }
        super::agent::ModalId::Tools => {
            t(&mut rows, &format!("Tools ({})", s.tools.len()));
            if s.tools.is_empty() {
                tn(&mut rows, "No tools registered.");
            }
            for tool in &s.tools {
                let mut head = tool.name.clone();
                if !tool.risk.is_empty() {
                    head.push_str(&format!("    risk: {}", tool.risk));
                }
                rows.push(Row::Text(head, Style::Tool));
                if !tool.description.is_empty() {
                    tn(&mut rows, &tool.description);
                }
                if !tool.parameters.is_empty() {
                    rows.push(Row::Text(tool.parameters.clone(), Style::Output));
                }
            }
        }
        super::agent::ModalId::Models => model_rows(s, &mut rows),
        super::agent::ModalId::Sessions => session_rows(s, now, &mut rows),
        super::agent::ModalId::Branches => branch_rows(s, &mut rows),
        super::agent::ModalId::Stats => stats_rows("Session stats", &s.stats_body, &mut rows),
        super::agent::ModalId::Context => {
            stats_rows("Context management", &s.stats_body, &mut rows);
            rows.push(Row::Button {
                label: "Compact".into(),
                action: Action::Compact,
            });
            rows.push(Row::Button {
                label: "Clear".into(),
                action: Action::Clear,
            });
            rows.push(Row::Button {
                label: "New Session".into(),
                action: Action::NewSession,
            });
        }
    }
    // Every panel ends with Close, as rho-egui's do - one button, in
    // one place, so no panel can forget it. (Escape closes as well.)
    rows.push(Row::Button {
        label: "Close".into(),
        action: Action::CloseModal,
    });
    (Frame::None, rows)
}

fn model_rows(s: &super::AppState, rows: &mut Vec<Row>) {
    rows.push(Row::Text("Select model".into(), Style::Response));
    rows.push(Row::Input {
        draft: s.model_filter.clone(),
        action: Action::ModelFilter,
        hint: "filter…".into(),
    });
    let f = s.model_filter.to_lowercase();
    let mut shown = 0;
    for (id, provider) in &s.models {
        if !f.is_empty() && !id.to_lowercase().contains(&f) && !provider.to_lowercase().contains(&f)
        {
            continue;
        }
        shown += 1;
        let current = *id == s.current_model && *provider == s.current_provider;
        let label = if current {
            format!("✓ {provider} · {id}")
        } else {
            format!("{provider} · {id}")
        };
        rows.push(Row::Button {
            label,
            action: Action::SetModel(format!("{provider}:{id}")),
        });
    }
    if shown == 0 {
        rows.push(Row::Text("No models match.".into(), Style::Note));
    }
}

/// Format one session entry as a tabular row for the native Resume
/// Session picker (and the legacy modal layout tests).
pub fn format_session_row(e: &super::agent::SessionEntry, now: u64) -> String {
    format!(
        "{:<13}{:<14}{:<8}{}",
        super::usage::relative_time(e.mtime_secs, now),
        format!("{} entries", e.entry_count),
        super::usage::format_size_kb(e.size_kb),
        e.path
    )
}

/// Current unix timestamp in seconds, for relative session ages.
pub(crate) fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn session_rows(s: &super::AppState, now: u64, rows: &mut Vec<Row>) {
    rows.push(Row::Text("Resume session".into(), Style::Response));
    rows.push(Row::Text(
        "Modified     Entries      Size   Session".into(),
        Style::Note,
    ));
    for e in &s.sessions {
        rows.push(Row::Button {
            label: format_session_row(e, now),
            action: Action::ResumeSession(e.path.clone()),
        });
    }
}

fn branch_rows(s: &super::AppState, rows: &mut Vec<Row>) {
    rows.push(Row::Text("Branches".into(), Style::Response));
    let n = s.branches.len();
    rows.push(Row::Text(
        format!(
            "{} branch{}. Picking one makes it active; prompts then run on it.",
            n,
            if n == 1 { "" } else { "es" }
        ),
        Style::Note,
    ));
    if s.branches.is_empty() {
        rows.push(Row::Text("No branches yet.".into(), Style::Note));
    }
    for b in &s.branches {
        let label = if b.active {
            format!("✓ {}", b.label)
        } else {
            b.label.clone()
        };
        if b.active {
            rows.push(Row::Text(label, Style::Response));
        } else {
            rows.push(Row::Button {
                label,
                action: Action::SwitchBranch(b.cursor_id.clone()),
            });
        }
    }
    rows.push(Row::Input {
        draft: s.branch_name_input.clone(),
        action: Action::BranchName,
        hint: "branch name (empty clears)".into(),
    });
    rows.push(Row::Button {
        label: "Rename".into(),
        action: Action::RenameBranch,
    });
    rows.push(Row::Button {
        label: "Fork".into(),
        action: Action::Fork,
    });
}

fn stats_rows(title: &str, body: &[super::usage::StatSection], rows: &mut Vec<Row>) {
    rows.push(Row::Text(title.into(), Style::Response));
    if body.is_empty() {
        rows.push(Row::Text("Loading session statistics…".into(), Style::Note));
        return;
    }
    for section in body {
        rows.push(Row::Text(section.title.clone(), Style::Tool));
        for r in &section.rows {
            rows.push(Row::Text(
                format!("{}    {}", r.label, r.value),
                Style::Response,
            ));
        }
    }
}

/// Every paper a known palette can have, RGB only: what a blank from a
/// locked desktop (pure white) can be told apart from. The harness
/// asks this of the centre pixel before trusting any pixel check.
pub fn known_papers() -> Vec<(u8, u8, u8)> {
    [&super::LIGHT, &super::DARK, &super::HIGH_CONTRAST]
        .into_iter()
        .map(|t| (t.paper.0, t.paper.1, t.paper.2))
        .collect()
}

/// The transcript's blocks as `(frame, rows)`, the input to [`place`].
pub fn blocks(s: &super::AppState) -> Vec<(Frame, Vec<Row>)> {
    // The key is everything this reads: the transcript's generation
    // and the redirect texts. Equal means nothing moved, and the memo
    // is the answer ([PAIN] #62) - which is why every `&mut self` on
    // `Transcript` bumps the generation FIRST (its test names the one
    // that forgets). The redirect map is cloned per call: it is
    // usually empty, and a hash would be a second thing to keep true.
    let key = (s.transcript.generation(), s.redirect_texts.clone());
    {
        let memo = s.row_cache.borrow();
        if memo.key == key && !memo.rows.is_empty() {
            return memo.rows.clone();
        }
    }
    let rows: Vec<_> = s
        .transcript
        .blocks()
        .iter()
        .enumerate()
        .map(|(i, block)| block_rows(i, block, s.redirect_texts.get(&i).map(String::as_str)))
        .collect();
    *s.row_cache.borrow_mut() = super::RowCache {
        key,
        rows: rows.clone(),
    };
    rows
}

// -- Scroll -----------------------------------------------------------------
//
// How far the transcript has been scrolled up, as plain state. The floor
// reports the wheel and the viewport's height; this decides where the
// column goes. "Stick to bottom": while the newest content is in view,
// new rows keep it in view - the user never has to chase a stream.

/// The transcript's scroll position.
///
/// The default is FOLLOWING: the newest row is in view, and stays there
/// as the transcript grows. Scrolling up stops the following; coming
/// back to the bottom resumes it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Scroll {
    /// How far the top of the transcript is above the viewport's top, in
    /// DIPs. 0 = showing the first row.
    pub offset: f32,
    /// The user scrolled away from the bottom; growth no longer moves
    /// the view. Cleared when the bottom comes back into view.
    pub stuck: bool,
}

impl Default for Scroll {
    fn default() -> Self {
        Scroll {
            offset: f32::MAX,
            stuck: false,
        }
    }
}

impl Scroll {
    /// The furthest the transcript can scroll in a `viewport_h` tall
    /// window: 0 when it all fits.
    fn max_offset(content_h: f32, viewport_h: f32) -> f32 {
        (content_h - viewport_h).max(0.0)
    }

    /// Bring `offset` back into range. While following, this means the
    /// bottom; when stuck, it means the nearest edge.
    pub fn clamp(&mut self, content_h: f32, viewport_h: f32) {
        let max = Self::max_offset(content_h, viewport_h);
        self.offset = self.offset.clamp(0.0, max);
        if !self.stuck || self.offset >= max - 0.5 {
            self.offset = max;
            self.stuck = false;
        }
    }

    /// A wheel notch of `delta` DIPs (positive = scroll up, toward older).
    pub fn wheel(&mut self, delta: f32, content_h: f32, viewport_h: f32) {
        let max = Self::max_offset(content_h, viewport_h);
        // Where we were, resolved: following means the bottom.
        let from = if self.stuck { self.offset } else { max };
        self.offset = (from - delta).clamp(0.0, max);
        self.stuck = self.offset < max - 0.5;
    }

    /// Content grew by `growth` DIPs. If we were following, we still are:
    /// the newest row stays in view. Nothing else moves.
    pub fn grew(&mut self, _growth: f32, content_h: f32, viewport_h: f32) {
        self.clamp(content_h, viewport_h);
    }

    /// Has the offset been resolved against real geometry? The default's
    /// is a sentinel, not a position.
    pub fn is_resolved(&self) -> bool {
        self.offset != f32::MAX
    }

    /// The transcript's top edge relative to the viewport's top. While
    /// unresolved, the top.
    pub fn top(&self) -> f32 {
        if self.is_resolved() {
            -self.offset
        } else {
            0.0
        }
    }

    /// The offset as a position, for the frame: 0 while unresolved.
    pub fn resolved(&self) -> f32 {
        if self.is_resolved() { self.offset } else { 0.0 }
    }

    /// Is the bottom of the transcript in view?
    pub fn at_bottom(&self, content_h: f32, viewport_h: f32) -> bool {
        self.offset >= Self::max_offset(content_h, viewport_h) - 0.5
    }
}

/// Build the native Win32 text dialog for `Agent > Tools...`.
pub fn tools_dialog(tools: &[super::agent::ToolEntry]) -> super::TextDialog {
    let mut lines = Vec::new();
    if tools.is_empty() {
        lines.push("No tools registered.".to_owned());
    } else {
        for (i, tool) in tools.iter().enumerate() {
            if i > 0 {
                lines.push(String::new());
            }
            let mut head = tool.name.clone();
            if !tool.risk.is_empty() {
                head.push_str(&format!("    risk: {}", tool.risk));
            }
            lines.push(head);
            if !tool.description.is_empty() {
                lines.push(tool.description.clone());
            }
            if !tool.parameters.is_empty() {
                lines.push(tool.parameters.clone());
            }
        }
    }
    super::TextDialog {
        title: format!("Tools ({})", tools.len()),
        body: lines.join("\n"),
        monospace: true,
        buttons: Vec::new(),
    }
}

/// Build the native Win32 text dialog for `View > Stats...`.
pub fn stats_dialog(body: &[super::usage::StatSection]) -> super::TextDialog {
    super::TextDialog {
        title: "Session Stats".into(),
        body: format_stats_body(body),
        monospace: true,
        buttons: Vec::new(),
    }
}

/// Build the native Win32 text dialog for `Help > Quick reference`.
pub fn help_dialog() -> super::TextDialog {
    let mut rows = Vec::new();
    help_rows(&mut rows);
    let body = rows
        .into_iter()
        .filter_map(|r| match r {
            Row::Text(t, _) | Row::RichText { text: t, .. } | Row::Table { text: t, .. } => Some(t),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("\n");
    super::TextDialog {
        title: "Help — rho".into(),
        body,
        monospace: false,
        buttons: Vec::new(),
    }
}

fn format_stats_body(body: &[super::usage::StatSection]) -> String {
    if body.is_empty() {
        return "Loading session statistics…".into();
    }
    let mut lines = Vec::new();
    for (i, section) in body.iter().enumerate() {
        if i > 0 {
            lines.push(String::new());
        }
        lines.push(section.title.clone());
        for r in &section.rows {
            lines.push(format!("  {:<24} {}", r.label, r.value));
        }
    }
    lines.join("\n")
}

/// rho-egui's quick reference, with its menu-bar wording for the
/// buttons it draws as buttons, and the keys as they are bound here.
/// What this app does not have yet (text-size zoom) is not promised.
fn help_rows(rows: &mut Vec<Row>) {
    rows.push(Row::Text("rho — quick reference".into(), Style::Tool));
    let text = "Type a message and press Enter to chat with the agent.

Menu bar:
  File — start a new session; open a previous session; exit
  Edit — choose a model; see providers; manage branches; compact or clear context; abort a running turn
  View — session stats (usage, tokens, cost); inspect registered tool schemas
  Help — this quick reference; About rho

Input: Enter sends, Shift+Enter inserts a newline. Escape closes any open panel. When busy, Escape aborts the running turn.

While the agent is working, your message is sent as a mid-turn
steering prompt instead of starting a new turn.";
    for line in text.lines() {
        rows.push(Row::Text(line.to_owned(), Style::Response));
    }
}
