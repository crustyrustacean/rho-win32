// src/app.rs
//
// Sub-system: the app. What the program IS, as opposed to how it is drawn or
// driven: the state and the rules for changing it. It cannot name a Win32
// type (the next line forbids it), so all of it runs in `cargo test` with no
// window - the reason for the layer.
//
// The scaffold's half of the public API, in full (the chat state machine
// in `agent.rs`, `layout.rs` and the rest adds the handlers and the words
// for everything rho says):
//
// - [`AppState`]     the state; the window is a pure function of it
// - [`Effect`], [`Effects`]   what a handler asks the floor to do
// - [`Rgba`], [`Theme`], [`LIGHT`], [`DARK`], [`HIGH_CONTRAST`]  a palette, as data
// - [`ThemeChoice`], [`theme_for`], [`wants_dark_chrome`]  the theming contract
// - [`handle_resize`], [`handle_dpi_changed`], [`handle_settings_changed`]
// - [`title_text`], [`header_text`], [`status_text`]  the words the window shows
// - [`Notice`], [`Severity`], [`Incident`], [`describe`]  errors, as data
// - [`handle_key`], [`handle_char`], [`handle_action`], [`handle_command`]  input
// - [`visible_text`], [`transcript_rows`]  the window's own account of what it shows
//
// Contract for every handler: take `&mut AppState`, return an `Effects` -
// what should happen, never how. `src/win/` decides how.
//
// To add state: a field on [`AppState`], a rule as a function here with a
// test, and if it must reach the screen, a field on `Frame` (win/d2d.rs)
// drawn in win/d2d.rs. Nothing else changes.

#![forbid(unsafe_code)]

// The sub-modules of the app: each is pure like this file, and each has
// its own tests. `rpc.rs` is the protocol; the chat modules follow.
pub mod agent;
pub mod block;
pub mod history;
pub mod layout;
pub mod markdown;
pub mod rpc;
pub mod store;
pub mod text;
pub mod usage;

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod composer_tests;
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod export_tests;
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod font_scale_tests;
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod history_state_tests;
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod import_tests;
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod isolation_tests;
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod launch_args_tests;
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod layout_tests;
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod modal_layout_tests;
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod modal_tests;
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod model_tests;
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod roster_tests;
pub mod selection;
#[cfg(test)]
mod selection_tests;
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod stream_tests;
#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod theme_tests;
#[cfg(test)]
// Spec tests unwrap and expect: that is what tests are for.
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod usage_tests;

/// The app's name, from `Cargo.toml` at compile time.
pub const APP_NAME: &str = env!("CARGO_PKG_NAME");

// ---------------------------------------------------------------------------
// Theming
//
// Lifted whole from win32-boilerplate: the palette is data, the floor
// probes the user's settings and reports plain data back, and the app
// decides what the settings mean.
// ---------------------------------------------------------------------------

/// A color: red, green, blue, alpha, 0-255 each.
///
/// Not a Win32 type on purpose. GDI's COLORREF was BGR with no note in the
/// type ([PAIN] #5); this one is RGBA, documented, and `Eq`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgba(pub u8, pub u8, pub u8, pub u8);

/// The scrim behind a modal: the paper darkened toward black, so the
/// transcript reads as behind the panel in every theme. A LIGHT paper
/// (0xF0F0F0) goes to mid grey; the DARK paper (0x20) goes nearly
/// black; alpha is untouched.
pub fn scrim(paper: Rgba) -> Rgba {
    let Rgba(r, g, b, a) = paper;
    let d = |c: u8| (u16::from(c) * 35 / 100) as u8;
    Rgba(d(r), d(g), d(b), a)
}

/// Whether the window should rasterise on the CPU. The e2e harness
/// sets `RHO_WIN32_SOFTWARE=1` for every launch: it launches the real
/// window dozens of times per run, each creating and destroying a GPU
/// render target, and on a hybrid-GPU laptop that took the display
/// driver down - a VIDEO_TDR_FAILURE bugcheck, the whole machine
/// rebooted - which is not a thing a test may do. Software rendering
/// is the same Direct2D with no GPU: the same pixels, read honestly.
/// A user never sets it; the app ships hardware.
pub fn software_rendering() -> bool {
    software_rendering_for(std::env::var("RHO_WIN32_SOFTWARE").ok().as_deref())
}

/// The decision, pure: exactly `Some("1")` - absent, empty, or any
/// other value means hardware. The harness's safety depends on the
/// "1" being the only spelling that counts.
pub fn software_rendering_for(value: Option<&str>) -> bool {
    value == Some("1")
}

/// A named palette: every color the window draws with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Theme {
    /// The window's background, the "paper".
    pub paper: Rgba,
    /// Text drawn on the paper.
    pub ink: Rgba,
    /// The header strip's background.
    pub header: Rgba,
    /// Text drawn on the header strip.
    pub header_text: Rgba,
    /// The accent: a streaming cursor, a selected row.
    pub marker: Rgba,
}

/// The light palette, for the user's `AppsUseLightTheme = 1`.
///
/// The header is a strip of chrome, not a brand: a step off the paper
/// in the paper's own grey family, its text the ink. (It was the
/// notepad's classic blue, inherited with the floor - the one colour
/// in the window that competed with the transcript's frames.)
pub const LIGHT: Theme = Theme {
    paper: Rgba(240, 240, 240, 255),
    ink: Rgba(16, 16, 16, 255),
    header: Rgba(224, 224, 224, 255),
    header_text: Rgba(16, 16, 16, 255),
    marker: Rgba(255, 215, 0, 255),
};

/// The dark palette, for the user's `AppsUseLightTheme = 0`.
pub const DARK: Theme = Theme {
    paper: Rgba(32, 32, 32, 255),
    ink: Rgba(240, 240, 240, 255),
    header: Rgba(44, 44, 44, 255),
    header_text: Rgba(240, 240, 240, 255),
    marker: Rgba(255, 215, 0, 255),
};

/// The High Contrast palette of LAST RESORT.
pub const HIGH_CONTRAST: Theme = Theme {
    paper: Rgba(0, 0, 0, 255),
    ink: Rgba(255, 255, 255, 255),
    header: Rgba(0, 0, 255, 255),
    header_text: Rgba(255, 255, 255, 255),
    marker: Rgba(255, 255, 0, 255),
};

/// What the floor learned from the user's settings. Plain data: `app`
/// cannot name the registry, and the floor cannot decide.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThemeChoice {
    /// The user asked for dark apps (registry `AppsUseLightTheme = 0`).
    pub dark: bool,
    /// High Contrast mode is on (`SPI_GETHIGHCONTRAST`).
    pub high_contrast: bool,
    /// In High Contrast: the user's own system colors (`GetSysColor`),
    /// as a palette. `None` otherwise, or if the floor could not read
    /// them - then the fallback is ours.
    pub system: Option<Theme>,
}

impl ThemeChoice {
    /// Light, no High Contrast, no system palette.
    pub const LIGHT: ThemeChoice = ThemeChoice {
        dark: false,
        high_contrast: false,
        system: None,
    };

    /// Dark, no High Contrast, no system palette.
    pub const DARK: ThemeChoice = ThemeChoice {
        dark: true,
        high_contrast: false,
        system: None,
    };
}

/// The palette for a [`ThemeChoice`]. High Contrast wins: accessibility
/// beats preference. And in High Contrast the colors are the USER's, not
/// ours - so `system` is used when the floor could read it, and
/// [`HIGH_CONTRAST`] is only the fallback.
pub fn theme_for(choice: ThemeChoice) -> Theme {
    if choice.high_contrast {
        choice.system.unwrap_or(HIGH_CONTRAST)
    } else if choice.dark {
        DARK
    } else {
        LIGHT
    }
}

/// Rec.709 luma of a color, 0.0-1.0.
fn luma(c: Rgba) -> f32 {
    (0.2126 * c.0 as f32 + 0.7152 * c.1 as f32 + 0.0722 * c.2 as f32) / 255.0
}

/// Whether this palette calls for dark window chrome (title bar). A
/// property of the PALETTE, decided here - "dark paper is a dark app".
pub fn wants_dark_chrome(theme: Theme) -> bool {
    luma(theme.paper) < 0.5
}

// ---------------------------------------------------------------------------
// Notices
// ---------------------------------------------------------------------------

/// How serious a [`Notice`] is. The app picks the severity; the floor
/// picks the icon.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
    Question,
    Info,
}

/// A message for the user, as data: everything the floor needs to show a
/// dialog, and nothing that names a window.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub title: String,
    pub message: String,
    pub severity: Severity,
    pub question: Option<Question>,
}

/// A question's shape, as the app specifies it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Question {
    YesNo,
    YesNoCancel,
}

impl Notice {
    /// An error, which only acknowledges.
    pub fn error(title: &str, message: String) -> Self {
        Self {
            title: title.to_owned(),
            message,
            severity: Severity::Error,
            question: None,
        }
    }

    /// Information, which only acknowledges.
    pub fn info(title: &str, message: String) -> Self {
        Self {
            title: title.to_owned(),
            message,
            severity: Severity::Info,
            question: None,
        }
    }

    /// A warning, which only acknowledges until a `question` is set on it.
    pub fn warning(title: &str, message: String) -> Self {
        Self {
            title: title.to_owned(),
            message,
            severity: Severity::Warning,
            question: None,
        }
    }
}

/// What went wrong, in the app's vocabulary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Incident {
    /// The rho subprocess could not be started.
    SpawnFailed {
        /// The program that was tried (`RHO_PATH`, or `rho`).
        program: String,
        /// What the OS said, in plain words.
        reason: String,
    },
    /// The clipboard was busy - another process held it longer than
    /// the app waits. A copy put nothing there; a cut cleared nothing.
    ClipboardUnavailable {
        /// What was being tried, so the words can say what did NOT
        /// happen to the draft.
        was: CopyOrCut,
    },
}

/// Which clipboard-writing command was being tried.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CopyOrCut {
    Copy,
    Cut,
}

/// Words an incident for the user. Pure: same incident, same message.
pub fn describe(incident: &Incident) -> Notice {
    match incident {
        Incident::ClipboardUnavailable { was } => Notice::error(
            match was {
                CopyOrCut::Copy => "Copy",
                CopyOrCut::Cut => "Cut",
            },
            match was {
                CopyOrCut::Copy => "The clipboard is in use by another program. Nothing was copied - try again in a moment.".into(),
                CopyOrCut::Cut => "The clipboard is in use by another program. Nothing was cut, and the draft is not cleared - try again in a moment.".into(),
            },
        ),
        Incident::SpawnFailed { program, reason } => Notice::error(
            "Start rho",
            format!(
                "Could not start {program}: {reason}.\n\n\
                 Put rho on your PATH, or set RHO_PATH to the rho executable."
            ),
        ),
    }
}

// ---------------------------------------------------------------------------
// State and effects
// ---------------------------------------------------------------------------

/// The state of the app. The window is a pure function of this: `WM_PAINT`
/// renders from it and nothing else.
#[derive(Debug, Clone, PartialEq)]
pub struct AppState {
    /// Client size in pixels, kept current on resize.
    pub size: (u32, u32),
    /// The palette the window is drawn with.
    pub theme: Theme,
    /// The window's current DPI (96 = 100%).
    pub dpi: u32,
    /// The transcript's text scale, chosen from View's zoom commands.
    pub font_scale: FontScale,
    /// The app's account of the rho subprocess.
    pub connection: Connection,
    /// The requests in flight, by id (`rpc::Pending`): how an answer is
    /// routed back to the kind that asked.
    pub pending: rpc::Pending,
    /// The footer's figures.
    pub usage: agent::UsageState,
    /// The current model and its provider, as `getState` last reported.
    /// Both: a model id is shared across providers (E07).
    pub current_model: String,
    pub current_provider: String,
    /// rho's working directory.
    pub current_cwd: String,
    /// The models `listModels` returned, as (id, provider), sorted by
    /// provider then id.
    pub models: Vec<(String, String)>,
    /// Whether the agent is running a turn.
    pub busy: bool,
    /// The composer: the draft being typed, and whether the keyboard
    /// is its. Fed by [`handle_char`] and [`handle_key`].
    pub composer: agent::Composer,
    /// Whether the focused input's blinking caret is currently drawn on screen.
    /// Toggled by the floor's blink timer; reset to `true` on any edit.
    pub caret_visible: bool,
    /// rho's last `state/change`, for the working badge ("running",
    /// "steered", "aborting").
    pub working_state: String,
    /// Steering messages sent during the current turn.
    pub steer_count: u32,
    /// When the current turn started, for the elapsed badge.
    pub working_start: Option<std::time::Instant>,
    /// The branch roster (`listBranches`), and the generation that makes
    /// a delayed reply harmless: a reply for an older generation is dropped.
    pub branches: Vec<agent::BranchEntry>,
    /// The three lists their modals show, filled by their replies.
    pub providers: Vec<agent::ProviderEntry>,
    pub sessions: Vec<agent::SessionEntry>,
    pub tools: Vec<agent::ToolEntry>,
    /// The largest archive rho will import, as `getState.limits.maxImportBytes`
    /// reports it. `None` until a rho that advertises
    /// `features.sessionTransfer` answers - and so also "this rho cannot
    /// import": missing means unavailable.
    pub max_import_bytes: Option<u64>,
    /// The path of a just-imported copy, for the next `listSessions` reply
    /// to pre-select. Set by the import reply, consumed by the list reply.
    pub import_selection: Option<String>,
    /// Whether rho can export the active session (`features.sessionExport`).
    /// `false` until a state reply says so; missing means unavailable.
    pub can_export: bool,
    /// The active session's id, from `getState.sessionId`; empty until a
    /// state reply. Names the export's suggested file.
    pub session_id: String,
    /// Where the operator asked the export to be saved, between the Save
    /// dialog and the export reply. Set by the chosen path, consumed by the
    /// reply so the floor can write the archive straight there.
    pub export_path: Option<String>,
    /// The Stats and Context modals' body: the last stats reply, as
    /// sections. Empty until one arrives (the modal says so).
    pub stats_body: Vec<usage::StatSection>,
    pub roster_generation: u64,
    /// The generation for `getHistory`, bumped whenever the transcript is
    /// cleared, so a delayed history cannot reintroduce a previous branch.
    pub history_generation: u64,
    /// The branch manager's selection and rename draft (UI state the
    /// roster rules depend on: a background refresh must not eat a draft).
    pub branch_selected: Option<String>,
    pub branch_name_input: String,
    /// Which modal panel is open, if any. Set through `open_panel` /
    /// `close_panel`, which keep `modal_sel` in step.
    pub open_modal: agent::ModalId,
    /// The keyboard cursor in the open panel: a row index into
    /// `modal_rows`, on a clickable row (a button or an input). Tab and
    /// Shift+Tab move it; Enter or Space press it. None when no panel is
    /// open, and until the first Tab after one opens.
    pub modal_sel: Option<usize>,
    /// The model picker's filter, as typed. Cleared when the picker opens.
    pub model_filter: String,
    /// View > Stats... was asked for: the stats reply opens the native
    /// Session Stats dialog.
    pub stats_dialog_requested: bool,
    /// Model > Choose model... was asked for: the listModels reply opens
    /// the native Select Model dialog (startup's background listModels does not).
    pub model_picker_requested: bool,
    /// The transcript's scroll, and the two heights it needs: the laid-out
    /// transcript and the viewport. The floor reports them from its last
    /// layout; the app never measures anything.
    pub scroll: layout::Scroll,
    pub scroll_content_h: f32,
    pub scroll_viewport_h: f32,
    /// In-flight redirect-message drafts, by transcript block index. A
    /// repaint keeps what the user typed into an approval's redirect box.
    pub redirect_texts: std::collections::HashMap<usize, String>,
    /// The approval whose redirect box has the keyboard, if any: typed
    /// text goes to its draft, Enter submits it.
    pub redirect_focus: Option<usize>,
    /// The transcript: the chat's blocks.
    pub transcript: store::Transcript,
    /// The transcript selection, if any - logical positions plus the
    /// text they covered when the drag ended.
    pub selection: Option<selection::Selection>,
    /// Where the mouse went down on the transcript, while a drag may be
    /// happening. `Some` from press to release; becomes `selection`
    /// at release if the mouse moved.
    selection_anchor: Option<selection::Pos>,
    /// The next request id. Ids are never reused within a session.
    next_id: u64,
    /// The rows of every block, as last laid out, and what produced
    /// them. `layout::blocks` re-parses the transcript's Markdown when
    /// either key moves; a paint that changed neither - a composer
    /// keystroke, a scroll tick, a caret blink - serves the memo
    /// ([PAIN] #62). A `RefCell` because `frame` takes `&AppState`.
    row_cache: std::cell::RefCell<RowCache>,
}

/// What [`layout::blocks`] reads, and what it produced. A derived
/// `Clone` would copy the (potentially long) rows on every clone; an
/// empty memo is a miss, so a clone starts empty. The memo is not
/// part of the app's equality - two apps with the same state and
/// different memos are the same app.
#[derive(Default)]
struct RowCache {
    key: (u64, std::collections::HashMap<usize, String>),
    rows: Vec<(layout::Frame, Vec<layout::Row>)>,
}

impl Clone for RowCache {
    fn clone(&self) -> Self {
        Self::default()
    }
}

impl std::fmt::Debug for RowCache {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RowCache")
            .field("key", &self.key.0)
            .field("rows", &self.rows.len())
            .finish()
    }
}

impl PartialEq for RowCache {
    fn eq(&self, _other: &Self) -> bool {
        true // the memo is not state
    }
}

impl Default for AppState {
    fn default() -> Self {
        Self {
            size: (0, 0),
            theme: LIGHT,
            dpi: 96,
            connection: Connection::Starting,
            selection: None,
            selection_anchor: None,
            pending: rpc::Pending::default(),
            usage: agent::UsageState::default(),
            current_model: String::new(),
            current_provider: String::new(),
            current_cwd: String::new(),
            models: Vec::new(),
            busy: false,
            composer: agent::Composer::default(),
            font_scale: FontScale::default(),
            caret_visible: true,
            working_state: String::new(),
            steer_count: 0,
            working_start: None,
            branches: Vec::new(),
            providers: Vec::new(),
            sessions: Vec::new(),
            tools: Vec::new(),
            max_import_bytes: None,
            import_selection: None,
            can_export: false,
            session_id: String::new(),
            export_path: None,
            stats_body: Vec::new(),
            roster_generation: 0,
            history_generation: 0,
            branch_selected: None,
            branch_name_input: String::new(),
            open_modal: agent::ModalId::None,
            modal_sel: None,
            model_filter: String::new(),
            stats_dialog_requested: false,
            model_picker_requested: false,
            scroll: layout::Scroll::default(),
            scroll_content_h: 0.0,
            scroll_viewport_h: 0.0,
            redirect_texts: std::collections::HashMap::new(),
            redirect_focus: None,
            transcript: store::Transcript::default(),
            next_id: 0,
            row_cache: std::cell::RefCell::new(RowCache::default()),
        }
    }
}

/// What a native Win32 picker dialog is choosing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PickerKind {
    ResumeSession,
    SetModel,
    /// Read-only inspection list (e.g. Providers): single Close button.
    Inspect,
}

/// One row of a native Win32 picker dialog: what the listbox displays
/// and the opaque value handed back when chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PickerItem {
    pub label: String,
    pub value: String,
}

/// Owned data for a native Win32 modal picker dialog ([PAIN] #20/#21:
/// modal dialogs pump messages, so nothing may be borrowed across them).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Picker {
    pub kind: PickerKind,
    pub title: String,
    pub prompt: String,
    /// Label of the accept button (`Resume`, `Select`). `None` for a
    /// read-only dialog with a single `Close` button.
    pub ok_label: Option<String>,
    pub items: Vec<PickerItem>,
    /// Index into `items` to highlight initially (e.g. the active model).
    pub selected: Option<usize>,
}

/// Action button along the bottom of a native Win32 text dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DialogButton {
    pub id: u16,
    pub label: String,
}

/// Owned data for a native Win32 scrollable read-only text dialog
/// (Tools, Stats, Context, Help).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextDialog {
    pub title: String,
    pub body: String,
    pub monospace: bool,
    pub buttons: Vec<DialogButton>,
}

/// What the user chose in the native Win32 Branches dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BranchDialogResult {
    Switch(String),
    Rename { cursor_id: String, name: String },
    Fork,
}

/// Owned data for the native Win32 Branches modal dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BranchesDialog {
    pub branches: Vec<agent::BranchEntry>,
}

/// One row of a common file dialog's type list: what the user reads, and
/// the pattern Win32 matches. Data, so `win/` never words a file type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFilter {
    pub label: &'static str,
    pub pattern: &'static str,
}

/// The type list for Export session: rho's native archive. (Save offers
/// one row; the operator can still type any name.)
pub const EXPORT_FILTERS: &[FileFilter] = &[FileFilter {
    label: "rho session (JSONL)",
    pattern: "*.jsonl",
}];

/// The type list for Import session: rho's native archive, then anything,
/// so an archive with an unusual extension can still be picked. The floor
/// encodes it ([PAIN] #19); the words stay here.
pub const IMPORT_FILTERS: &[FileFilter] = &[
    FileFilter {
        label: "rho session (JSONL)",
        pattern: "*.jsonl",
    },
    FileFilter {
        label: "All files",
        pattern: "*.*",
    },
];

/// What a handler asks the floor to do: an intention, not an action.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Effect {
    /// Repaint.
    Repaint,
    /// Show a notice to the user. Owned data ([PAIN] #21: the box pumps
    /// messages, so nothing may be borrowed across it).
    Report(Notice),
    /// Show a native Win32 modal picker dialog. Owned data ([PAIN] #20).
    ShowPicker(Picker),
    /// Show a native Win32 scrollable text dialog (Tools, Stats, Context, Help).
    ShowTextDialog(TextDialog),
    /// Show the native Win32 Branches modal dialog.
    ShowBranchesDialog(BranchesDialog),
    /// Write a request to rho. The app assigns the id and keeps the
    /// `Pending` entry (`AppState::send`); the floor only writes the line.
    Send(rpc::Request),
    /// Place UTF-8 text on the system clipboard.
    CopyToClipboard(String),
    /// Write the text to the clipboard AND, once the floor confirms the
    /// write, clear the active input's draft (`cut_confirmed`). A cut
    /// that is not confirmed clears nothing - the handoff's rule that a
    /// failed write must never lose text.
    CutToClipboard(String),
    /// Read UTF-8 text from the system clipboard and feed it back through
    /// [`handle_paste`].
    PasteFromClipboard,
    /// Open the native file dialog for a session archive, and feed the
    /// chosen path (or `None`, cancelled) back through
    /// [`handle_import_file_chosen`] with the file's size.
    PickImportFile,
    /// Ask the operator the trusted-copy question in `notice` (a Yes/No
    /// box, shown once), and feed the answer - with `path` - back through
    /// [`handle_import_confirmed`].
    ConfirmImport { notice: Notice, path: String },
    /// Read the archive at `path` (bounded) and feed the text, or the
    /// reason it could not be read, back through [`handle_import_file_read`].
    ReadImportFile { path: String },
    /// Open the native Save dialog with `suggested` pre-filled, and feed
    /// the chosen path (or `None`, cancelled) back through
    /// [`handle_export_file_chosen`]. Nothing is sent until a path is chosen.
    PickExportFile { suggested: String },
    /// Write `jsonl` to `path` - never over an existing file - and feed
    /// the result back through [`handle_export_written`]: `entry_count`
    /// rides along so the success line can say what the archive holds.
    WriteExportFile {
        path: String,
        jsonl: String,
        entry_count: u64,
    },
}

/// A handler's whole answer: zero or more [`Effect`]s, in execution order.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Effects(Vec<Effect>);

impl Effects {
    /// The effects, in execution order.
    pub fn iter(&self) -> impl Iterator<Item = &Effect> {
        self.0.iter()
    }

    pub fn none() -> Self {
        Self(Vec::new())
    }

    pub fn one(effect: Effect) -> Self {
        Self(vec![effect])
    }

    pub fn many(effects: impl IntoIterator<Item = Effect>) -> Self {
        Self(effects.into_iter().collect())
    }

    pub fn push(&mut self, effect: Effect) {
        self.0.push(effect);
    }

    pub fn extend(&mut self, effects: impl IntoIterator<Item = Effect>) {
        self.0.extend(effects);
    }

    pub fn as_slice(&self) -> &[Effect] {
        &self.0
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn requests_repaint(&self) -> bool {
        self.0.contains(&Effect::Repaint)
    }
}

impl IntoIterator for Effects {
    type Item = Effect;
    type IntoIter = std::vec::IntoIter<Effect>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

impl<'a> IntoIterator for &'a Effects {
    type Item = &'a Effect;
    type IntoIter = std::slice::Iter<'a, Effect>;

    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

/// The window was resized to `width` x `height` pixels.
pub fn handle_resize(s: &mut AppState, width: u32, height: u32) -> Effects {
    s.size = (width, height);
    // The window class repaints on resize (CS_HREDRAW | CS_VREDRAW).
    Effects::none()
}

/// The DPI changed (WM_DPICHANGED).
pub fn handle_dpi_changed(s: &mut AppState, dpi: u32) -> Effects {
    s.dpi = dpi;
    Effects::one(Effect::Repaint)
}

/// The user changed a system setting. Repaint only if the palette moved.
pub fn handle_settings_changed(s: &mut AppState, choice: ThemeChoice) -> Effects {
    let theme = theme_for(choice);
    if theme == s.theme {
        Effects::none()
    } else {
        s.theme = theme;
        Effects::one(Effect::Repaint)
    }
}

/// The window title: what the taskbar and Alt+Tab show. The app's own
/// account of its connection, so it changes the moment the first `act`
/// runs - which is what the harness reads as "painted from state"
/// (the bootstrap caption is `APP_NAME` alone).
pub fn title_text(s: &AppState) -> String {
    match &s.connection {
        Connection::Starting => format!("{APP_NAME} — Connecting…"),
        Connection::SpawnFailed => format!("{APP_NAME} — rho not started"),
        Connection::Ready => format!("{APP_NAME} — Connected"),
        Connection::Closed => format!("{APP_NAME} — rho disconnected"),
    }
}

/// The app's account of the rho subprocess. `Ready` arrives as a
/// protocol event (app/rpc.rs) and lands with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Connection {
    /// Spawned (or spawning); rho has not said `ready` yet.
    Starting,
    /// rho said `ready`: the protocol is up.
    Ready,
    /// rho could not be started; a Notice said so.
    SpawnFailed,
    /// rho's stdout closed after it was up: it exited, or crashed.
    Closed,
}

/// The header strip's text.
pub fn header_text(_s: &AppState) -> String {
    "rho — Rust programming assistant".to_owned()
}

/// The status bar's panes, left to right: the usage line (rho-egui's
/// footer, as one line), then the model, the provider, and the cwd.
pub fn status_text(s: &AppState) -> Vec<String> {
    let mut panes = vec![s.usage.footer()];
    if !s.current_model.is_empty() {
        panes.push(format!("Model: {}", s.current_model));
    }
    if !s.current_provider.is_empty() {
        panes.push(format!("Provider: {}", s.current_provider));
    }
    if !s.current_cwd.is_empty() {
        panes.push(s.current_cwd.clone());
    }
    panes
}

/// The transcript as one text per row, in draw order: the single source
/// both the frame and [`visible_text`] are built from. A button reads as
/// `[label]`, an input as `> draft`, so the harness can tell them from
/// text without a font.
/// The transcript's rows as the window lays them out: block by block,
/// each `Row` one entry - the index a click is aimed by, and the index
/// the renderer reports a rect for. (A wrapped text row is one Row
/// across several drawn lines.)
pub fn transcript_rows(s: &AppState) -> Vec<layout::Row> {
    s.transcript
        .blocks()
        .iter()
        .enumerate()
        .flat_map(|(i, block)| {
            layout::block_rows(i, block, s.redirect_texts.get(&i).map(String::as_str)).1
        })
        .collect()
}

/// Block `block`'s first text row - where a drag over a message
/// starts. (`selection::text_row_of`, beside its kin here.)
pub use selection::text_row_of;

/// The first block whose rows include a button labelled `label`, or
/// `None`. "The block with the Approve button" is what a scenario means
/// to click; which index that is depends on what rho sent before it.
pub fn block_with_button(
    blocks: &[(layout::Frame, Vec<layout::Row>)],
    label: &str,
) -> Option<usize> {
    blocks.iter().position(|(_, rows)| {
        rows.iter()
            .any(|r| matches!(r, layout::Row::Button { label: l, .. } if l == label))
    })
}

/// The transcript row holding BLOCK `block`'s button with `label`, or
/// `None` when that block has no such button. By label, not ordinal: a
/// new button on one block must not move what another block's ordinal
/// means. (The harness aims clicks by this; `visible_text` counts rows.)
///
/// Works on the laid-out blocks - one row list per block - because that
/// is what both the state and the renderer's `Frame` hold.
pub fn button_row_with_label(
    blocks: &[(layout::Frame, Vec<layout::Row>)],
    block: usize,
    label: &str,
) -> Option<usize> {
    let (_, rows) = blocks.get(block)?;
    let within = rows
        .iter()
        .position(|r| matches!(r, layout::Row::Button { label: l, .. } if l == label))?;
    Some(blocks[..block].iter().map(|(_, r)| r.len()).sum::<usize>() + within)
}

pub fn transcript_lines(s: &AppState) -> Vec<String> {
    transcript_rows(s)
        .into_iter()
        .map(|row| match row {
            layout::Row::Text(t, _)
            | layout::Row::RichText { text: t, .. }
            | layout::Row::Table { text: t, .. } => t,
            layout::Row::Button { label, .. } => format!("[{label}]"),
            layout::Row::Input { draft, hint, .. } => {
                format!("> {}", if draft.is_empty() { hint } else { draft })
            }
        })
        .collect()
}

/// Everything the window is showing, as one text - the harness's answer
/// to "what are you showing?" (MSG_QUERY_TEXT). Built from the same
/// functions the frame is, so what it says is what is drawn.
pub fn visible_text(s: &AppState) -> String {
    let mut lines = vec![title_text(s), header_text(s)];
    lines.extend(transcript_lines(s));
    // The composer, as drawn: the draft, the placeholder, or empty
    // (blurred). Prefixed so a harness can tell an empty box from none.
    lines.push(format!("@composer {}", layout::composer_text(s)));
    // The open modal, as drawn: its title line and rows, between the
    // composer and the status. Built from the same rows the panel draws.
    if s.open_modal != agent::ModalId::None {
        let (_, rows) = layout::modal_rows(s);
        lines.push("@modal".to_owned());
        for row in &rows {
            match row {
                layout::Row::Text(t, _)
                | layout::Row::RichText { text: t, .. }
                | layout::Row::Table { text: t, .. } => lines.push(t.clone()),
                layout::Row::Button { label, .. } => lines.push(format!("[{label}]")),
                layout::Row::Input { draft, hint, .. } => {
                    let shown = if draft.is_empty() { hint } else { draft };
                    lines.push(format!("[{shown}]"));
                }
            }
        }
        // The keyboard cursor's row, when one is selected - what the
        // frame marks.
        if let Some(i) = s.modal_sel {
            lines.push(format!("@modal-sel {i}"));
        }
    }
    lines.extend(status_text(s));
    // The scroll, as the app's own account of it: the harness cannot
    // read a position off pixels, and this is what the frame was built
    // from. "following" is the default state, before any geometry.
    lines.push(match s.scroll.is_resolved() {
        true => format!(
            "@scroll {}{}",
            s.scroll.offset as u32,
            if s.scroll.stuck { " stuck" } else { "" }
        ),
        false => "@scroll following".to_owned(),
    });
    lines.join(
        "
",
    )
}

// ---------------------------------------------------------------------------
// Input vocabulary
// ---------------------------------------------------------------------------

/// A position in the window's client area, in DIPs (1/96 inch). The floor
/// hands these over already converted from the pixels Win32 reports.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}

// ---------------------------------------------------------------------------
// Isolation
// ---------------------------------------------------------------------------

/// Whether this launch joins the single-instance handoff or runs as its
/// own process. The default is shared - a second launch from Explorer
/// means "show me the window I already have". `--new` (or the harness's
/// `RHO_WIN32_ISOLATED=1`) means "a second, independent app": its own
/// window, its own rho subprocess, nothing shared but the exe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Isolation {
    /// Hand off to the running instance and exit (the default).
    Shared,
    /// Run as an independent process, even if one is already running.
    Isolated,
}

/// The decision, pure: `--new` or `--isolated` among the arguments, or
/// exactly `RHO_WIN32_ISOLATED=1` in the environment. Any other spelling
/// is ignored - the same rule `software_rendering_for` keeps, because a
/// half-recognised switch is a bug waiting for a user.
pub fn isolation_for(args: &[String], env: Option<&str>) -> Isolation {
    let flagged = args.iter().any(|a| a == "--new" || a == "--isolated");
    let envged = env == Some("1");
    if flagged || envged {
        Isolation::Isolated
    } else {
        Isolation::Shared
    }
}

/// The launch's isolation, as the floor reads it: the process's own
/// arguments, and the one environment switch.
pub fn isolation() -> Isolation {
    isolation_for(
        &std::env::args().skip(1).collect::<Vec<_>>(),
        std::env::var("RHO_WIN32_ISOLATED").ok().as_deref(),
    )
}

// ---------------------------------------------------------------------------
// Launch arguments for rho
// ---------------------------------------------------------------------------

/// Extra command-line arguments the user asked rho to be started with,
/// parsed from rho-win32's own command line. This is a WHITELIST, not a
/// forward-everything: rho-win32 is a conversational frontend, so any
/// argument that changes what rho IS (a one-shot `--prompt-file`, a
/// help/version print, `--ephemeral`'s throwaway session) would make the
/// window a lie. The session arguments - which model, which prompt, which
/// root, how much context - shape the conversation and are passed through.
///
/// `--accept-external-provider` is always appended by the floor itself
/// (rho-win32 cannot answer rho's stdin consent prompt), so it is not
/// accepted here; passing it twice is harmless but pointless.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LaunchArgs {
    /// The passthrough arguments, in the order given.
    pub args: Vec<String>,
    /// An argument was refused; the window will say which and why on
    /// startup, instead of silently ignoring it.
    pub refused: Vec<String>,
}

/// One flag with a value that follows it (`--model gpt-5`).
const VALUE_FLAGS: &[&str] = &[
    "--model",
    "-m",
    "--system",
    "-s",
    "--root",
    "--token-budget",
    "--session",
];

/// One standalone flag.
const BARE_FLAGS: &[&str] = &["--compact"];

/// Parse rho-win32's own arguments into what rho may be started with.
/// Unknown arguments are refused (named in `refused`), not passed: a
/// typo must be visible, not silently change rho's behaviour.
pub fn launch_args_for(argv: &[String]) -> LaunchArgs {
    let mut out = LaunchArgs::default();
    let mut i = 0;
    while i < argv.len() {
        let arg = argv[i].as_str();
        // rho-win32's own switches - never forwarded.
        if arg == "--new" || arg == "--isolated" {
            i += 1;
            continue;
        }
        if arg == "--help" || arg == "-h" || arg == "--version" || arg == "-V" {
            out.refused.push(arg.to_owned());
            i += 1;
            continue;
        }
        if VALUE_FLAGS.contains(&arg) {
            let Some(value) = argv.get(i + 1) else {
                out.refused.push(format!("{arg} (no value given)"));
                break;
            };
            out.args.push(arg.to_owned());
            out.args.push(value.clone());
            i += 2;
            continue;
        }
        if BARE_FLAGS.contains(&arg) {
            out.args.push(arg.to_owned());
            i += 1;
            continue;
        }
        if arg == "--ephemeral" || arg == "--prompt-file" || arg == "--accept-external-provider" {
            out.refused.push(arg.to_owned());
            i += 1;
            continue;
        }
        // Anything else - including `=`-joined values, which keep the
        // whitelist honest by being visibly refused rather than guessed.
        out.refused.push(arg.to_owned());
        i += 1;
    }
    out
}

/// rho-win32's own arguments, as the floor reads them.
pub fn launch_args() -> LaunchArgs {
    launch_args_for(&std::env::args().skip(1).collect::<Vec<_>>())
}

// ---------------------------------------------------------------------------
// Font scale
// ---------------------------------------------------------------------------

/// The transcript's text scale, chosen from the View > Font menu. A ratio
/// against the design size (100%), carried as basis points so every step
/// is exact in integers - `0.85` is 8500, not a float that drifts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FontScale(u16);

impl FontScale {
    /// The raw basis points (10_000 = 100%). The floor multiplies its
    /// design sizes by `basis_points / 10_000`.
    pub fn basis_points(self) -> u16 {
        self.0
    }
}

impl FontScale {
    pub const BASE: Self = Self(10_000);

    /// Every step the View > Font menu offers, smallest first.
    pub const STEPS: [Self; 7] = [
        Self(8500),
        Self(9250),
        Self(10_000),
        Self(11_500),
        Self(13_000),
        Self(15_000),
        Self(17_500),
    ];

    /// The ratio, e.g. 1.15 for 115%.
    pub fn ratio(self) -> f32 {
        f32::from(self.0) / 10_000.0
    }

    /// The menu's word for this step: "100%" for the base.
    pub fn label(self) -> String {
        format!("{}%", self.0 / 100)
    }

    /// This step's position in [`FontScale::STEPS`], for the check mark.
    pub fn index(self) -> usize {
        Self::STEPS.iter().position(|&s| s == self).unwrap_or(2) // the base, if a stale value ever arrives
    }

    /// The next step up, or `None` at the top.
    pub fn larger(self) -> Option<Self> {
        self.index()
            .checked_add(1)
            .and_then(|i| Self::STEPS.get(i))
            .copied()
    }

    /// The next step down, or `None` at the bottom.
    pub fn smaller(self) -> Option<Self> {
        self.index()
            .checked_sub(1)
            .and_then(|i| Self::STEPS.get(i))
            .copied()
    }
}

impl Default for FontScale {
    fn default() -> Self {
        Self::BASE
    }
}

/// Zoom in: the next larger step, or stay (the menu item disables at the
/// top). Repaints - the floor rebuilds its text formats from the scale.
pub fn zoom_in(s: &mut AppState) -> Effects {
    match s.font_scale.larger() {
        Some(next) => {
            s.font_scale = next;
            Effects::one(Effect::Repaint)
        }
        None => Effects::none(),
    }
}

/// Zoom out: the next smaller step, or stay at the bottom.
pub fn zoom_out(s: &mut AppState) -> Effects {
    match s.font_scale.smaller() {
        Some(next) => {
            s.font_scale = next;
            Effects::one(Effect::Repaint)
        }
        None => Effects::none(),
    }
}

/// Back to 100%.
pub fn zoom_reset(s: &mut AppState) -> Effects {
    if s.font_scale == FontScale::BASE {
        return Effects::none();
    }
    s.font_scale = FontScale::BASE;
    Effects::one(Effect::Repaint)
}

/// Which modifier keys were down at the moment of an input event.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Modifiers {
    pub ctrl: bool,
    pub shift: bool,
    pub alt: bool,
}

impl Modifiers {
    pub const NONE: Self = Self {
        ctrl: false,
        shift: false,
        alt: false,
    };
}

/// A key, as far as an app needs to name it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Escape,
    Enter,
    Backspace,
    Delete,
    Tab,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    Space,
    Other(u16),
}

/// A key event: which key, which modifiers, and whether this is the
/// auto-repeat of a held key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct KeyEvent {
    pub key: Key,
    pub modifiers: Modifiers,
    pub repeat: bool,
}

/// Pairs the UTF-16 units of `WM_CHAR` into `char`s. Windows posts a
/// supplementary character (an emoji, say) as two messages: a high
/// surrogate, then a low one. The high is held until the low arrives;
/// anything unpaired is dropped, by Unicode's rule for ill-formed
/// text - never emitted as a char, never merged with its neighbour.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Utf16Decoder {
    /// The high surrogate waiting for its low half.
    pending: Option<u16>,
}

impl Utf16Decoder {
    /// Feed one unit. `Some(char)` when one is complete.
    pub fn push(&mut self, unit: u16) -> Option<char> {
        match (self.pending.take(), unit) {
            // A high surrogate while none is pending: hold it.
            (None, (0xD800..=0xDBFF)) => {
                self.pending = Some(unit);
                None
            }
            // Pending high + low: the pair.
            (Some(high), (0xDC00..=0xDFFF)) => {
                let c = 0x10000 + (((high - 0xD800) as u32) << 10) + (unit - 0xDC00) as u32;
                char::from_u32(c)
            }
            // Anything else with a pending high: the high was unpaired
            // (dropped), and this unit is judged on its own - which a
            // high surrogate means holding.
            (Some(_), _) => self.push(unit),
            // No pending, a normal unit: the char.
            (None, u) => char::from_u32(u as u32),
        }
    }
}

/// The floor has laid the transcript out: it is `content_h` tall in a
/// `viewport_h` tall window. The app clamps the scroll to the new
/// geometry - which is also how growth follows the bottom and how a
/// resize resumes following - and repaints if the offset moved.
pub fn handle_layout(s: &mut AppState, content_h: f32, viewport_h: f32) -> Effects {
    // The sentinel means "following", not a position: the first layout
    // resolves it, and that is not a move.
    let before = if s.scroll.is_resolved() {
        Some(s.scroll.offset)
    } else {
        None
    };
    s.scroll_content_h = content_h;
    s.scroll_viewport_h = viewport_h;
    s.scroll.grew(0.0, content_h, viewport_h);
    match before {
        Some(before) if before != s.scroll.offset => Effects::one(Effect::Repaint),
        _ => Effects::none(),
    }
}

/// A wheel notch over the transcript. `delta` is in DIPs, positive
/// toward older rows (the sign Win32 reports, converted). The app only
/// moves the scroll; the floor repaints.
pub fn handle_wheel(s: &mut AppState, delta: f32) -> Effects {
    let (content, viewport) = (s.scroll_content_h, s.scroll_viewport_h);
    s.scroll.wheel(delta, content, viewport);
    Effects::one(Effect::Repaint)
}

/// Blink only when the composer or a redirect input owns the keyboard.
pub fn handle_caret_blink(s: &mut AppState) -> Effects {
    if s.open_modal != agent::ModalId::None || (!s.composer.focused && s.redirect_focus.is_none()) {
        return Effects::none();
    }
    s.caret_visible = !s.caret_visible;
    Effects::one(Effect::Repaint)
}

/// A key press. Routed by what owns the keyboard: an approval's
/// redirect box, an open panel, else the composer - in that order,
/// one function each, so each gate is visible as a `return`.
pub fn handle_key(s: &mut AppState, event: KeyEvent) -> Effects {
    if let Some(i) = s.redirect_focus {
        return handle_redirect_key(s, i, event);
    }
    if s.open_modal != agent::ModalId::None {
        return handle_modal_key(s, event);
    }
    handle_composer_key(s, event)
}

/// A key while an approval's redirect box has the keyboard: Backspace
/// edits its draft, Shift+Enter is a newline, Enter submits (if the
/// draft says anything) and hands the keyboard back, Escape leaves it.
fn handle_redirect_key(s: &mut AppState, i: usize, event: KeyEvent) -> Effects {
    use Key::*;
    match event.key {
        Backspace => {
            s.caret_visible = true;
            if let Some(d) = s.redirect_texts.get_mut(&i) {
                d.pop();
            }
            Effects::one(Effect::Repaint)
        }
        Enter => {
            if event.modifiers.shift {
                s.caret_visible = true;
                s.redirect_texts.entry(i).or_default().push('\n');
                return Effects::one(Effect::Repaint);
            }
            let has_draft = s
                .redirect_texts
                .get(&i)
                .map(|d| !d.trim().is_empty())
                .unwrap_or(false);
            if !has_draft {
                return Effects::none();
            }
            s.redirect_focus = None;
            s.composer.refocus();
            let msg = s.redirect_texts.remove(&i).unwrap_or_default();
            s.resolve_approval(i, false, Some(msg))
        }
        Escape => {
            s.redirect_focus = None;
            s.composer.refocus();
            Effects::one(Effect::Repaint)
        }
        Other(k) if event.modifiers.ctrl && !event.modifiers.alt => match k as u8 as char {
            'C' => handle_command(s, Command::Copy),
            'X' => handle_command(s, Command::Cut),
            'V' => handle_command(s, Command::Paste),
            _ => Effects::none(),
        },
        _ => Effects::none(),
    }
}

/// A key for the composer: the editing keys move or change the draft
/// and light the caret; Enter submits (Shift+Enter is a newline);
/// Escape aborts a running turn.
fn handle_composer_key(s: &mut AppState, event: KeyEvent) -> Effects {
    use Key::*;
    match event.key {
        Backspace => {
            if event.modifiers.ctrl {
                s.composer.backspace_word();
            } else {
                s.composer.backspace();
            }
            s.caret_visible = true;
            Effects::one(Effect::Repaint)
        }
        Delete => {
            s.composer.delete();
            s.caret_visible = true;
            Effects::one(Effect::Repaint)
        }
        Left => {
            s.composer.move_left();
            s.caret_visible = true;
            Effects::one(Effect::Repaint)
        }
        Right => {
            s.composer.move_right();
            s.caret_visible = true;
            Effects::one(Effect::Repaint)
        }
        Home => {
            s.composer.move_home();
            s.caret_visible = true;
            Effects::one(Effect::Repaint)
        }
        End => {
            s.composer.move_end();
            s.caret_visible = true;
            Effects::one(Effect::Repaint)
        }
        Enter => {
            s.caret_visible = true;
            if event.modifiers.shift {
                s.composer.newline();
                return Effects::one(Effect::Repaint);
            }
            // Auto-repeat on a submit is harmless by construction: the
            // box is empty after the first, and an empty draft never
            // submits. Letting the repeat through is what makes that a
            // tested property rather than a hope.
            match s.composer.submit() {
                Some(text) => s.submit_message(&text),
                None => Effects::one(Effect::Repaint),
            }
        }
        Escape => {
            if s.busy {
                s.abort()
            } else if s.selection.take().is_some() {
                // Idle, and something is selected: Escape ends the
                // selection. Abort, a panel and the redirect box all
                // claim Escape first.
                Effects::one(Effect::Repaint)
            } else {
                Effects::none()
            }
        }
        Other(k) if event.modifiers.ctrl && !event.modifiers.alt => match k as u8 as char {
            'C' => handle_command(s, Command::Copy),
            'X' => handle_command(s, Command::Cut),
            'V' => handle_command(s, Command::Paste),
            _ => Effects::none(),
        },
        _ => Effects::none(),
    }
}

/// A key with a panel open - egui's defaults, as the app decides them:
/// Tab and Shift+Tab walk the clickable rows (buttons and inputs) and
/// wrap; Enter or Space press the selected button (an input does not
/// submit); Backspace edits the panel's input; Escape closes. Nothing
/// here reaches the composer.
pub fn handle_modal_key(s: &mut AppState, event: KeyEvent) -> Effects {
    use Key::*;
    let rows = layout::modal_rows(s).1;
    let clickable: Vec<usize> = rows
        .iter()
        .enumerate()
        .filter(|(_, r)| matches!(r, layout::Row::Button { .. } | layout::Row::Input { .. }))
        .map(|(i, _)| i)
        .collect();
    match event.key {
        Escape => {
            s.close_panel();
            Effects::one(Effect::Repaint)
        }
        Tab => {
            if clickable.is_empty() {
                return Effects::none();
            }
            let pos = s
                .modal_sel
                .and_then(|cur| clickable.iter().position(|&i| i == cur));
            let next = match (pos, event.modifiers.shift) {
                (None, false) => 0,
                (None, true) => clickable.len() - 1,
                (Some(p), false) => (p + 1) % clickable.len(),
                (Some(p), true) => (p + clickable.len() - 1) % clickable.len(),
            };
            s.modal_sel = Some(clickable[next]);
            Effects::one(Effect::Repaint)
        }
        Enter | Space => match s.modal_sel.and_then(|i| rows.get(i)) {
            Some(layout::Row::Button { action, .. }) => {
                let action = action.clone();
                handle_action(s, action)
            }
            // An input, or a row that is gone (the list changed since
            // the cursor was set): nothing.
            _ => Effects::none(),
        },
        Backspace => {
            let Some(action) = rows.iter().find_map(|r| match r {
                layout::Row::Input { action, .. } => Some(action.clone()),
                _ => None,
            }) else {
                return Effects::none();
            };
            let field = match action {
                layout::Action::ModelFilter => &mut s.model_filter,
                layout::Action::BranchName => &mut s.branch_name_input,
                _ => return Effects::none(),
            };
            field.pop();
            Effects::one(Effect::Repaint)
        }
        _ => Effects::none(),
    }
}

// ---------------------------------------------------------------------------
// The menu, as data
// ---------------------------------------------------------------------------

/// What the user asked the app to do, by menu item or accelerator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    /// File > New session: starts a fresh session.
    NewSession,
    /// File > Open session...: lists; the reply opens the picker.
    ListSessions,
    /// File > Import session...: picks a file, confirms, imports it as a
    /// new copy and offers it in the session list.
    ImportSession,
    /// File > Export session...: asks where to save, exports the active
    /// session there as its native JSONL, and says so.
    ExportSession,
    /// Close the window, which ends the message loop.
    Exit,
    /// Edit > Cut: copies the active input draft and clears it.
    Cut,
    /// Edit > Copy: copies the active input draft, or the latest response.
    Copy,
    /// Edit > Paste: inserts clipboard text at the active input caret.
    Paste,
    /// Edit > Choose model...: lists models, opens the picker.
    ChooseModel,
    /// Edit > Providers...: lists providers; the reply opens the modal.
    Providers,
    /// Edit > Manage branches...: requests the roster with the manager flag.
    Branches,
    /// Edit > Compact context: compacts the active session context.
    Compact,
    /// Edit > Clear context: clears the active session context.
    Clear,
    /// Edit > Abort turn: stops a running turn.
    Abort,
    /// View > Font > Increase: the next larger transcript text.
    FontLarger,
    /// View > Font > Decrease: the next smaller transcript text.
    FontSmaller,
    /// View > Font > Reset: back to 100%.
    FontReset,
    /// View > Session stats...: refreshes the figures and opens.
    Stats,
    /// View > Tools...: lists; the reply opens the inspector.
    Tools,
    /// Help > Quick reference...: opens, sends nothing.
    Help,
    /// Help > About rho...: local build information.
    About,
}

impl Command {
    /// Every command, for a harness that mints ids by round trip.
    pub const ALL: &[Command] = &[
        Command::NewSession,
        Command::ListSessions,
        Command::ImportSession,
        Command::ExportSession,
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
        Command::FontLarger,
        Command::FontSmaller,
        Command::FontReset,
        Command::Stats,
        Command::Tools,
        Command::Help,
        Command::About,
    ];
}

/// A shortcut key with modifiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shortcut {
    pub key: char,
    pub ctrl: bool,
    pub shift: bool,
}

/// One line of a menu.
#[derive(Debug, PartialEq, Eq)]
pub struct MenuItem {
    pub label: &'static str,
    pub shortcut: Option<Shortcut>,
    pub command: Command,
}

/// One row of a dropdown menu: a clickable command or a horizontal separator.
#[derive(Debug, PartialEq, Eq)]
pub enum MenuEntry {
    Item(MenuItem),
    Separator,
}

/// One top-level menu: a name on the bar, and its entries.
pub struct Menu {
    pub name: &'static str,
    pub items: &'static [MenuEntry],
}

const fn item(label: &'static str, shortcut: Option<Shortcut>, command: Command) -> MenuEntry {
    MenuEntry::Item(MenuItem {
        label,
        shortcut,
        command,
    })
}

/// The menu bar, as data. Ids are not written here: the floor numbers the
/// clickable items by position across all menus, flattened in order (`command`
/// inverts that), skipping separators, so adding an entry is data and nothing
/// else moves.
pub const MENUS: &[Menu] = &[
    Menu {
        name: "File",
        items: &[
            item("New session", None, Command::NewSession),
            item("Open session...", None, Command::ListSessions),
            item("Import session...", None, Command::ImportSession),
            item("Export session...", None, Command::ExportSession),
            MenuEntry::Separator,
            item("Exit", None, Command::Exit),
        ],
    },
    Menu {
        name: "Edit",
        items: &[
            item(
                "Cut",
                Some(Shortcut {
                    key: 'X',
                    ctrl: true,
                    shift: false,
                }),
                Command::Cut,
            ),
            item(
                "Copy",
                Some(Shortcut {
                    key: 'C',
                    ctrl: true,
                    shift: false,
                }),
                Command::Copy,
            ),
            item(
                "Paste",
                Some(Shortcut {
                    key: 'V',
                    ctrl: true,
                    shift: false,
                }),
                Command::Paste,
            ),
            MenuEntry::Separator,
            item("Choose model...", None, Command::ChooseModel),
            item("Providers...", None, Command::Providers),
            MenuEntry::Separator,
            item("Manage branches...", None, Command::Branches),
            item("Compact context", None, Command::Compact),
            item("Clear context", None, Command::Clear),
            MenuEntry::Separator,
            item("Abort turn", None, Command::Abort),
        ],
    },
    Menu {
        name: "View",
        items: &[
            item("Zoom in", None, Command::FontLarger),
            item("Zoom out", None, Command::FontSmaller),
            item("Reset zoom", None, Command::FontReset),
            MenuEntry::Separator,
            item("Session stats...", None, Command::Stats),
            item("Tools...", None, Command::Tools),
        ],
    },
    Menu {
        name: "Help",
        items: &[
            item("Quick reference...", None, Command::Help),
            MenuEntry::Separator,
            item("About rho...", None, Command::About),
        ],
    },
];

/// Every clickable item on the bar, in id order (ids are this index plus one).
pub fn menu_items() -> impl Iterator<Item = &'static MenuItem> {
    MENUS.iter().flat_map(|m| {
        m.items.iter().filter_map(|e| match e {
            MenuEntry::Item(it) => Some(it),
            MenuEntry::Separator => None,
        })
    })
}

/// The command for a menu id. Ids are indices into the flattened [`MENUS`]
/// plus one, so id 0 never names an item.
pub fn command(id: u16) -> Option<Command> {
    let index = (id as usize).checked_sub(1)?;
    menu_items().nth(index).map(|item| item.command)
}

/// A click on a modal's row - a button, say. What each does is
/// rho-egui's: picking a model or a session sends and CLOSES; the
/// Context buttons send and close; a branch action sends and KEEPS the
/// manager open (switch, then rename, in one sitting); Close closes.
/// Closing hands the keyboard back to the composer.
pub fn handle_action(s: &mut AppState, action: layout::Action) -> Effects {
    use layout::Action::*;
    match action {
        SetModel(qualified) => {
            s.open_panel(agent::ModalId::None);
            s.composer.refocus();
            // rho's setModel takes ONE field: the provider-qualified id,
            // "provider:model", sent whole (rho-protocol SetModelParams).
            Effects::one(s.send(rpc::RequestKind::SetModel { model: qualified }))
        }
        ResumeSession(path) => {
            s.open_panel(agent::ModalId::None);
            s.composer.refocus();
            Effects::one(s.send(rpc::RequestKind::ResumeSession { path }))
        }
        Compact => {
            s.open_panel(agent::ModalId::None);
            s.composer.refocus();
            Effects::one(s.send(rpc::RequestKind::Compact))
        }
        Clear => {
            s.open_panel(agent::ModalId::None);
            s.composer.refocus();
            Effects::one(s.send(rpc::RequestKind::Clear))
        }
        NewSession => {
            s.open_panel(agent::ModalId::None);
            s.composer.refocus();
            Effects::one(s.send(rpc::RequestKind::NewSession))
        }
        Fork => s.handle_branch_action(agent::BranchAction::Fork),
        SwitchBranch(id) => s.handle_branch_action(agent::BranchAction::Switch(id)),
        RenameBranch => match s.branch_action_rename() {
            Some(action) => s.handle_branch_action(action),
            None => Effects::none(),
        },
        CloseModal => {
            s.open_panel(agent::ModalId::None);
            s.composer.refocus();
            Effects::one(Effect::Repaint)
        }
        // The approval's answers: the transcript's own rows, routed by
        // the same click path as a panel's. Each resolves the block and
        // tells rho (agent::resolve_approval); the draft of a redirect
        // goes with it.
        Approve(i) => s.resolve_approval(i, true, None),
        Deny(i) => s.resolve_approval(i, false, None),
        FocusRedirect(i) => {
            s.caret_visible = true;
            s.redirect_focus = Some(i);
            s.composer.blur();
            Effects::one(Effect::Repaint)
        }
        Redirect(i) => {
            // With a draft, this is the Redirect button: send it and hand
            // the keyboard back to the composer. With none, focus the box
            // so the user can type their instructions.
            match s.redirect_texts.get(&i).map(String::as_str) {
                Some(d) if !d.trim().is_empty() => {
                    s.redirect_focus = None;
                    s.composer.refocus();
                    let msg = s.redirect_texts.remove(&i).unwrap_or_default();
                    s.resolve_approval(i, false, Some(msg))
                }
                _ => handle_action(s, FocusRedirect(i)),
            }
        }
        // A panel's input actions: reached through handle_modal_input,
        // which knows the text; a bare action has none.
        ModelFilter | BranchName => Effects::none(),
        // The message's source, verbatim (the handoff's first slice).
        CopyMarkdown(i) => match markdown_source_of(s, i) {
            Some(source) => Effects::one(Effect::CopyToClipboard(source.to_owned())),
            None => Effects::none(),
        },
        // A response or recorded tool call's expand/collapse toggle.
        ExpandToggle(i) => {
            s.transcript.toggle_expand(i);
            Effects::one(Effect::Repaint)
        }
    }
}

/// File > Import session...: the gates come first, each with its own
/// words, and only then does the floor open the file dialog. Nothing is
/// sent yet - the file has not been chosen.
pub fn handle_import_command(s: &mut AppState) -> Effects {
    if s.busy {
        return Effects::one(Effect::Report(Notice::warning(
            "Import session",
            "A turn is running. Let it finish, or abort it, before importing a session.".into(),
        )));
    }
    if s.max_import_bytes.is_none() {
        return Effects::one(Effect::Report(Notice::warning(
            "Import session",
            "This rho cannot import sessions. It needs a newer rho (one that reports              `sessionTransfer` in `getState`)."
            .into(),
        )));
    }
    Effects::one(Effect::PickImportFile)
}

/// The file dialog closed. A chosen file is sized by the floor (`size`),
/// refused here if it is past the limit rho advertised - before any
/// confirmation - and otherwise put to the operator as a trusted-copy
/// question. Nothing is sent yet.
pub fn handle_import_file_chosen(s: &AppState, path: String, size: u64) -> Effects {
    let Some(limit) = s.max_import_bytes else {
        return Effects::none();
    };
    if size > limit {
        return Effects::one(Effect::Report(Notice::warning(
            "Import session",
            format!("{path} is {size} bytes; this rho imports at most {limit}."),
        )));
    }
    let _ = size;
    Effects::one(Effect::ConfirmImport {
        notice: import_warning(&path),
        path,
    })
}

/// The operator answered the trusted-copy question. `false` (No, Cancel,
/// the X) sends nothing and changes nothing. `true` asks the floor to read
/// the file - on the floor's side, so a large archive is never read under
/// a borrow of the state.
pub fn handle_import_confirmed(s: &AppState, path: String, yes: bool) -> Effects {
    if !yes {
        return Effects::none();
    }
    let _ = s;
    Effects::one(Effect::ReadImportFile { path })
}

/// The floor read the archive (or could not). A failure is reported with
/// the floor's reason and nothing is sent. The text goes to rho whole:
/// parsing and the store are rho's, and rho's refusal names the record.
pub fn handle_import_file_read(
    s: &mut AppState,
    path: String,
    text: Result<String, String>,
) -> Effects {
    match text {
        Ok(jsonl) => Effects::one(s.send(rpc::RequestKind::ImportSession { jsonl })),
        Err(reason) => Effects::one(Effect::Report(Notice::error(
            "Import session",
            format!("Could not read {path}: {reason}."),
        ))),
    }
}

/// The words of the trusted-copy question: every claim the operator needs
/// to decide - that history can influence future turns, that raw sessions
/// are not sanitised, and that the original is untouched.
fn import_warning(path: &str) -> Notice {
    let mut n = Notice::warning(
        "Import session",
        format!(
            "Import this trusted session as a new copy into this project?

             File: {path}

             The copy keeps the conversation, every branch and its usage history,              and gets a new session id. The original file will not be modified.

             Raw sessions can include prompts, local paths, tool output and              secrets. JSONL is neither encrypted nor sanitised. Imported              history can influence future model turns. Only import a session              from a source you trust; for third-party material, review it              instead."
        ),
    );
    n.question = Some(Question::YesNo);
    n
}

/// File > Export session...: the gates come first, each with its own
/// words, and only then does the floor open the Save dialog. Nothing is
/// sent until the operator has chosen a path.
pub fn handle_export_command(s: &mut AppState) -> Effects {
    // rho would queue the export behind the turn (its worker is serial),
    // but a wait with no word is the thing this gate exists to prevent.
    if s.busy {
        return Effects::one(Effect::Report(Notice::warning(
            "Export session",
            "A turn is running. Let it finish, or abort it, before exporting the session.".into(),
        )));
    }
    if !s.can_export {
        return Effects::one(Effect::Report(Notice::warning(
            "Export session",
            "This rho cannot export sessions. It needs a newer rho (one that reports `sessionExport` in `getState`)."
                .into(),
        )));
    }
    Effects::one(Effect::PickExportFile {
        suggested: format!("rho-{}.jsonl", s.session_id),
    })
}

/// The Save dialog closed: `None` is a cancel and does nothing. A chosen
/// path is remembered and the export is asked for - in that order, so the
/// reply finds where to put the archive.
pub fn handle_export_file_chosen(s: &mut AppState, path: Option<String>) -> Effects {
    let Some(path) = path else {
        return Effects::none();
    };
    s.export_path = Some(path);
    Effects::one(s.send(rpc::RequestKind::ExportSession))
}

/// The floor wrote the archive (or could not). A failure is a box naming
/// the file and the reason, and nothing else changes - the session is
/// untouched, the draft is untouched. A success is a transcript line.
pub fn handle_export_written(
    s: &mut AppState,
    path: String,
    written: Result<u64, String>,
    entry_count: u64,
) -> Effects {
    match written {
        Ok(_) => {
            s.push_block(block::ChatBlock::Info(format!(
                "Exported the session ({entry_count} entries) to {path}."
            )));
            Effects::one(Effect::Repaint)
        }
        Err(reason) => Effects::one(Effect::Report(Notice::error(
            "Export session",
            format!("Could not write {path}: {reason}"),
        ))),
    }
}

/// The user accepted an item in a native Win32 picker dialog.
pub fn handle_picker_result(s: &mut AppState, kind: PickerKind, value: String) -> Effects {
    match kind {
        PickerKind::ResumeSession => handle_action(s, layout::Action::ResumeSession(value)),
        PickerKind::SetModel => handle_action(s, layout::Action::SetModel(value)),
        PickerKind::Inspect => Effects::none(),
    }
}

/// The user clicked an action button in a native Win32 text dialog.
pub fn handle_text_dialog_result(_s: &mut AppState, _button_id: u16) -> Effects {
    Effects::none()
}

/// The user chose an action in the native Win32 Branches dialog.
pub fn handle_branches_dialog_result(s: &mut AppState, result: BranchDialogResult) -> Effects {
    match result {
        BranchDialogResult::Switch(id) => s.handle_branch_action(agent::BranchAction::Switch(id)),
        BranchDialogResult::Rename { cursor_id, name } => {
            s.handle_branch_action(agent::BranchAction::Name(cursor_id, name.trim().to_owned()))
        }
        BranchDialogResult::Fork => s.handle_branch_action(agent::BranchAction::Fork),
    }
}

/// Text typed into one of the modals' inputs, appended to its field.
pub fn handle_modal_input(s: &mut AppState, action: layout::Action, text: &str) -> Effects {
    match action {
        layout::Action::ModelFilter => s.model_filter.push_str(text),
        layout::Action::BranchName => s.branch_name_input.push_str(text),
        _ => return Effects::none(),
    }
    Effects::one(Effect::Repaint)
}

/// The ORIGINAL source a Copy may put on the clipboard for block `i`:
/// user messages, steers, and responses (live or final) keep theirs
/// verbatim. Reasoning, approvals and info lines are not the user's to
/// copy - and a bad index is `None`, never a panic.
pub fn markdown_source_of(s: &AppState, i: usize) -> Option<&str> {
    match s.transcript.blocks().get(i)? {
        block::ChatBlock::User(t)
        | block::ChatBlock::Steer(t)
        | block::ChatBlock::ResponseStreaming(t)
        | block::ChatBlock::Response { text: t, .. } => Some(t),
        block::ChatBlock::Reasoning { .. }
        | block::ChatBlock::ReasoningStreaming { .. }
        | block::ChatBlock::ToolCall { .. }
        | block::ChatBlock::Approval { .. }
        | block::ChatBlock::Info(_) => None,
    }
}

/// Cut the active input's text (redirect box or composer) to the clipboard.
fn handle_cut(s: &mut AppState) -> Effects {
    if let Some(i) = s.redirect_focus {
        let Some(text) = s.redirect_texts.get_mut(&i) else {
            return Effects::none();
        };
        if text.is_empty() {
            return Effects::none();
        }
        let taken = text.clone();
        s.caret_visible = true;
        // The draft is NOT cleared here: `cut_confirmed` clears it once
        // the floor has written the text.
        return Effects::many([Effect::CutToClipboard(taken)]);
    }
    if s.composer.focused && !s.composer.text.is_empty() {
        let taken = s.composer.text.clone();
        s.caret_visible = true;
        return Effects::many([Effect::CutToClipboard(taken)]);
    }
    Effects::none()
}

/// The floor wrote a cut's text: now - and only now - the active
/// input's draft is cleared. The redirect box if it has the keyboard,
/// else the composer.
pub fn cut_confirmed(s: &mut AppState) -> Effects {
    if let Some(i) = s.redirect_focus {
        if let Some(text) = s.redirect_texts.get_mut(&i) {
            *text = String::new();
        }
    } else if s.composer.focused {
        s.composer.text = String::new();
        s.composer.caret = 0;
    }
    s.caret_visible = true;
    Effects::one(Effect::Repaint)
}

/// The floor could not write a copy or a cut: nothing was copied and
/// nothing was cleared. Said in words, so the user knows the paste
/// will not be what they expect. Pure - the state is untouched, which
/// is the point: a failed write changes nothing.
pub fn handle_clipboard_unavailable(was: CopyOrCut) -> Effects {
    Effects::one(Effect::Report(describe(&Incident::ClipboardUnavailable {
        was,
    })))
}

/// Copy the active input's draft (if non-empty), or else the latest
/// response/message/tool output from the transcript.
fn handle_copy(s: &mut AppState) -> Effects {
    // A selection is the user's deliberate target; it wins over the
    // draft, and copying it does not clear it - Ctrl+C twice copies
    // twice. A plain click or Escape ends it.
    if let Some(sel) = &s.selection
        && !sel.text.is_empty()
    {
        return Effects::one(Effect::CopyToClipboard(sel.text.clone()));
    }
    if let Some(i) = s.redirect_focus
        && let Some(text) = s.redirect_texts.get(&i)
        && !text.is_empty()
    {
        return Effects::one(Effect::CopyToClipboard(text.clone()));
    }
    if s.composer.focused && !s.composer.text.is_empty() {
        return Effects::one(Effect::CopyToClipboard(s.composer.text.clone()));
    }
    let fallback = s.transcript.blocks().iter().rev().find_map(|b| match b {
        block::ChatBlock::Response { text, .. }
        | block::ChatBlock::ResponseStreaming(text)
        | block::ChatBlock::User(text)
        | block::ChatBlock::Steer(text)
            if !text.is_empty() =>
        {
            Some(text.clone())
        }
        block::ChatBlock::ToolCall {
            output: Some(out), ..
        } if !out.is_empty() => Some(out.clone()),
        _ => None,
    });
    match fallback {
        Some(text) => Effects::one(Effect::CopyToClipboard(text)),
        None => Effects::none(),
    }
}

/// Insert pasted clipboard text into whichever input currently owns the
/// keyboard (redirect box, open modal input, or composer).
pub fn handle_paste(s: &mut AppState, text: &str) -> Effects {
    if text.is_empty() {
        return Effects::none();
    }
    let clean = text.replace("\r\n", "\n").replace('\r', "\n");
    if s.open_modal != agent::ModalId::None {
        let single_line = clean.replace('\n', " ");
        let action = layout::modal_rows(s).1.into_iter().find_map(|r| match r {
            layout::Row::Input { action, .. } => Some(action),
            _ => None,
        });
        return match action {
            Some(a) => handle_modal_input(s, a, &single_line),
            None => Effects::none(),
        };
    }
    if let Some(i) = s.redirect_focus {
        s.redirect_texts.entry(i).or_default().push_str(&clean);
        s.caret_visible = true;
        return Effects::one(Effect::Repaint);
    }
    if s.composer.focused {
        s.composer.insert(&clean);
        s.caret_visible = true;
        return Effects::one(Effect::Repaint);
    }
    Effects::none()
}

/// A menu item fired. What each one does is rho-egui's menu button's
/// behaviour: some send a request and open on the reply (the reply has
/// the rows), some open at once. Whatever opens takes the keyboard from
/// the composer.
pub fn handle_command(s: &mut AppState, command: Command) -> Effects {
    match command {
        Command::Exit => Effects::none(),
        Command::NewSession => handle_action(s, layout::Action::NewSession),
        Command::Cut => handle_cut(s),
        Command::Copy => handle_copy(s),
        Command::Paste => Effects::one(Effect::PasteFromClipboard),
        Command::ChooseModel => {
            s.model_filter.clear();
            s.model_picker_requested = true;
            Effects::one(s.send(rpc::RequestKind::ListModels))
        }
        Command::Providers => Effects::one(s.send(rpc::RequestKind::ListProviders)),
        Command::ListSessions => Effects::one(s.send(rpc::RequestKind::ListSessions)),
        Command::ImportSession => handle_import_command(s),
        Command::ExportSession => handle_export_command(s),
        Command::Tools => Effects::one(s.send(rpc::RequestKind::ListTools)),
        Command::Branches => s.request_roster(true),
        Command::Compact => handle_action(s, layout::Action::Compact),
        Command::Clear => handle_action(s, layout::Action::Clear),
        Command::Abort => {
            if s.busy {
                s.abort()
            } else {
                Effects::none()
            }
        }
        Command::FontLarger => zoom_in(s),
        Command::FontSmaller => zoom_out(s),
        Command::FontReset => zoom_reset(s),
        Command::Stats => {
            s.stats_dialog_requested = true;
            s.refresh_stats()
        }
        Command::Help => Effects::one(Effect::ShowTextDialog(layout::help_dialog())),
        Command::About => Effects::one(Effect::Report(Notice::info(
            "About rho",
            concat!(
                "rho for Windows\r\nVersion ",
                env!("CARGO_PKG_VERSION"),
                "\r\n\r\nAn artificially intelligent programming assistant.\r\n",
                "Copyright © 2026 Crusty Rustacean\r\n\r\n",
                "Nostalgia mode: 640 KB\r\nArtificial intelligence: Enabled"
            )
            .into(),
        ))),
    }
}

// ---------------------------------------------------------------------------
// The rho subprocess, as the app sees it
// ---------------------------------------------------------------------------

/// rho was spawned and its readers are running. The app's account of the
/// connection starts here; `ready` (a protocol event) confirms it.
pub fn handle_started(_s: &mut AppState) -> Effects {
    Effects::none()
}

/// rho could not be started. The floor classified; `describe` words it.
pub fn handle_spawn_failed(s: &mut AppState, incident: &Incident) -> Effects {
    s.connection = Connection::SpawnFailed;
    Effects::one(Effect::Report(describe(incident)))
}

/// One stdout line from rho. Parsed by `rpc` (pure), routed here.
pub fn handle_line(s: &mut AppState, line: &str) -> Effects {
    let Some(event) = rpc::parse_line(line, &mut s.pending) else {
        return Effects::none();
    };
    s.handle_event(event)
}

/// rho's stdout closed, cleanly or not known yet: the door every other
/// event uses.
pub fn handle_closed(s: &mut AppState) -> Effects {
    handle_closed_with(s, rpc::Exit::default())
}

/// rho left, and the floor knows how: the exit code and stderr tail go
/// through the same door.
pub fn handle_closed_with(s: &mut AppState, exit: rpc::Exit) -> Effects {
    s.handle_event(rpc::RhoEvent::Closed { exit })
}

/// What the transcript says when rho leaves. Pure: code in, words out.
/// A clean exit (0, or no code) is one line; anything else names the code
/// and quotes the last lines of stderr, which is where a child that died
/// before `ready` says why ("unexpected argument '--isolated' found").
/// The tail is capped: a wall of log is not a diagnosis.
pub fn describe_exit(exit: &rpc::Exit) -> Vec<block::ChatBlock> {
    const TAIL: usize = 6;
    // No code means the WINDOW closed and took rho with it (`kill` got
    // there before the reaper): a normal shutdown, and the budget lines
    // rho happened to print are not a diagnosis. One quiet line.
    let Some(code) = exit.code else {
        return vec![block::ChatBlock::Info("rho process exited.".into())];
    };
    if code == 0 && exit.stderr_tail.is_empty() {
        return vec![block::ChatBlock::Info("rho process exited.".into())];
    }
    let mut out = Vec::new();
    out.push(block::ChatBlock::Info(format!(
        "rho process exited (code {code})."
    )));
    for line in exit.stderr_tail.iter().rev().take(TAIL).rev() {
        out.push(block::ChatBlock::Info(format!("[rho] {line}")));
    }
    out
}

impl AppState {
    /// The mouse went down at transcript position `at`. Nothing is
    /// selected yet - a press alone is not a drag.
    pub fn selection_anchor(&mut self, at: selection::Pos) {
        self.selection_anchor = Some(at);
    }

    /// The mouse, held down, moved to `at`. The selection FOLLOWS the
    /// mouse so the highlight is live - but its text is left empty
    /// until `selection_end`, which captures it once, from the laid-out
    /// rows, so a streaming reply growing under the highlight cannot
    /// change what a copy of a finished sweep means.
    pub fn selection_extend(&mut self, at: selection::Pos) {
        let Some(anchor) = self.selection_anchor else {
            return;
        };
        if anchor == at {
            self.selection = None;
            return;
        }
        self.selection = Some(selection::Selection {
            anchor,
            focus: at,
            text: String::new(),
        });
    }

    /// The drag was abandoned - the mouse came up off the transcript.
    /// The press is forgotten; an existing selection is left alone.
    pub fn selection_cancel(&mut self) {
        self.selection_anchor = None;
    }

    /// The mouse came up at `at`. Moved from the anchor: a selection,
    /// its text read from `rows` as the layout has them now. Not
    /// moved: that was a click, and a click clears.
    pub fn selection_end(&mut self, at: selection::Pos, rows: &[Vec<layout::Row>]) {
        let Some(anchor) = self.selection_anchor.take() else {
            return;
        };
        if anchor == at {
            self.selection = None;
            return;
        }
        let text = selection::text(
            rows,
            &selection::Selection {
                anchor,
                focus: at,
                text: String::new(),
            },
        );
        self.selection = if text.is_empty() {
            None
        } else {
            Some(selection::Selection {
                anchor,
                focus: at,
                text,
            })
        };
    }

    /// A click on the window's body: `in_composer` says whether it
    /// landed in the composer box (the floor's hit test, from the rect
    /// it drew). Inside gives the composer the keyboard; outside takes
    /// it away - unless a panel is up, which owns the keyboard while it
    /// is. One repaint if the focus moved.
    pub fn handle_body_click(&mut self, in_composer: bool) -> Effects {
        if self.open_modal != agent::ModalId::None {
            return Effects::none();
        }
        let was = self.composer.focused;
        self.composer.focused = in_composer;
        // A plain click on the body is also how a selection ends.
        self.selection = None;
        if in_composer {
            self.caret_visible = true;
        }
        if was == self.composer.focused {
            Effects::none()
        } else {
            Effects::one(Effect::Repaint)
        }
    }

    /// Opens a panel: the one door every open goes through, so the
    /// keyboard cursor starts clean each time.
    pub fn open_panel(&mut self, id: agent::ModalId) {
        self.open_modal = id;
        self.modal_sel = None;
    }

    /// Closes the panel, if one is open, and hands the keyboard back to
    /// the composer. The one door every close goes through.
    pub fn close_panel(&mut self) {
        self.open_modal = agent::ModalId::None;
        self.modal_sel = None;
        self.composer.refocus();
    }

    /// Text the user typed or pasted, into whichever input owns the
    /// keyboard: a panel's input, an approval's redirect draft, else the
    /// composer - which ignores it when it does not have the keyboard.
    /// One repaint for the batch.
    pub fn handle_char(&mut self, text: &str) -> Effects {
        // A panel's input owns the keyboard while the panel is open;
        // the composer is blurred (and would refuse anyway).
        if self.open_modal != agent::ModalId::None {
            return self.handle_modal_char(text);
        }
        // A redirect box has the keyboard: the text is its draft's.
        if let Some(i) = self.redirect_focus {
            self.caret_visible = true;
            self.redirect_texts.entry(i).or_default().push_str(text);
            return Effects::one(Effect::Repaint);
        }
        self.composer.insert(text);
        self.caret_visible = true;
        Effects::one(Effect::Repaint)
    }

    /// Typed text with a panel open: into its input, if it has one. A
    /// panel without an input drops the text - it is not the composer's.
    /// A bare Space while a button has the keyboard cursor was already
    /// handled as a button press by `handle_modal_key`, so it is not
    /// also appended to the panel's input.
    fn handle_modal_char(&mut self, text: &str) -> Effects {
        let rows = layout::modal_rows(self).1;
        if text == " "
            && self
                .modal_sel
                .and_then(|i| rows.get(i))
                .is_some_and(|r| matches!(r, layout::Row::Button { .. }))
        {
            return Effects::none();
        }
        let action = match rows.iter().find_map(|r| match r {
            layout::Row::Input { action, .. } => Some(action.clone()),
            _ => None,
        }) {
            Some(a) => a,
            None => return Effects::none(),
        };
        handle_modal_input(self, action, text)
    }

    /// Decide to send a request: assign its id, remember the kind if an
    /// answer will come back, build the line. The floor only writes it.
    pub fn send(&mut self, kind: rpc::RequestKind) -> Effect {
        self.next_id += 1;
        let id = self.next_id;
        if kind.expects_response() {
            self.pending.insert(id, kind.clone());
        }
        let line = kind.line(id);
        Effect::Send(rpc::Request { kind, id, line })
    }
}

#[cfg(test)]
// Tests unwrap: that is what tests are for.
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn the_scrime_is_the_paper_at_a_third_and_keeps_alpha() {
        assert_eq!(
            scrim(Rgba(0xF0, 0xF0, 0xF0, 255)),
            Rgba(0x54, 0x54, 0x54, 255),
            "a light paper goes to mid grey"
        );
        assert_eq!(
            scrim(Rgba(0x20, 0x20, 0x20, 255)),
            Rgba(0x0B, 0x0B, 0x0B, 255),
            "the dark paper goes nearly black"
        );
        assert_eq!(scrim(Rgba(255, 128, 0, 7)).3, 7, "alpha untouched");
        assert_eq!(
            scrim(Rgba(255, 128, 0, 255)),
            Rgba(89, 44, 0, 255),
            "each channel independently, truncated"
        );
    }

    #[test]
    fn visible_text_is_the_transcript_in_order_then_the_chrome() {
        let mut s = AppState::default();
        s.transcript.push(block::ChatBlock::User("hello".into()));
        s.transcript.push(block::ChatBlock::Response {
            text: "hi there".into(),
            expanded: false,
        });
        s.transcript
            .push(block::ChatBlock::Info("✓ compacted".into()));
        let text = visible_text(&s);
        let body = text.lines().skip(2).collect::<Vec<_>>().join(
            "
",
        );
        assert_eq!(
            body,
            "hello
[Copy]
hi there
✓ compacted
@composer Type a message... (Enter to send, Shift+Enter for newline)
Session statistics unavailable
@scroll following",
            "{text}"
        );
    }

    #[test]
    fn expand_toggle_flips_a_block_and_repaints() {
        let mut s = AppState::default();
        let long = "a".repeat(13_000);
        s.transcript.push(block::ChatBlock::Response {
            text: long,
            expanded: true,
        });
        assert!(transcript_lines(&s).iter().any(|l| l == "[Collapse]"));
        let e = handle_action(&mut s, layout::Action::ExpandToggle(0));
        assert!(e.requests_repaint(), "{e:?}");
        assert!(
            transcript_lines(&s).iter().any(|l| l == "[Expand]"),
            "toggled to collapsed: {:?}",
            transcript_lines(&s)
        );
        let e = handle_action(&mut s, layout::Action::ExpandToggle(0));
        assert!(e.requests_repaint(), "{e:?}");
        assert!(
            transcript_lines(&s).iter().any(|l| l == "[Collapse]"),
            "toggled back to expanded: {:?}",
            transcript_lines(&s)
        );
    }

    /// The handoff's first slice, as a sentence: Copy on a message puts
    /// that message's ORIGINAL source on the clipboard - delimiters,
    /// fences and all - whatever is drawn, and touches nothing else.
    #[test]
    fn copy_markdown_puts_that_blocks_source_on_the_clipboard_verbatim() {
        let mut s = AppState::default();
        let source = "Please **copy** this:

```rust
fn main() {}
```
";
        s.transcript.push(block::ChatBlock::User("older".into()));
        s.transcript.push(block::ChatBlock::Response {
            text: source.into(),
            expanded: false,
        });
        s.composer.text = "a draft that must survive".into();
        let e = handle_action(&mut s, layout::Action::CopyMarkdown(1));
        let Some(Effect::CopyToClipboard(copied)) = e.iter().next() else {
            panic!("Copy must copy; got {e:?}")
        };
        assert_eq!(copied, source, "the source, not the rendering");
        assert_eq!(s.composer.text, "a draft that must survive");
        assert_eq!(
            s.transcript.blocks()[1],
            block::ChatBlock::Response {
                text: source.into(),
                expanded: false
            },
            "the block is untouched"
        );
        // An index with no copyable source is a no-op, never a panic.
        let e = handle_action(&mut s, layout::Action::CopyMarkdown(99));
        assert!(
            !e.iter().any(|x| matches!(x, Effect::CopyToClipboard(_))),
            "{e:?}"
        );
    }

    /// A button a scenario wants to click is often the ONLY one with its
    /// label (the one Approve, the one Collapse) - so "the block that has
    /// a button labelled X" is the honest question, independent of how
    /// many blocks precede it.
    #[test]
    fn the_block_holding_the_only_button_with_a_label_is_found() {
        let mut s = AppState::default();
        s.transcript
            .push(block::ChatBlock::Info("connected".into()));
        s.transcript.push(block::ChatBlock::User("please".into()));
        s.transcript.push(block::ChatBlock::Approval {
            tool: "rm".into(),
            arguments: "{}".into(),
            risk: "high".into(),
            resolution: block::ApprovalResolution::Pending,
        });
        let blocks = layout::blocks(&s);
        assert_eq!(
            block_with_button(&blocks, "Approve"),
            Some(2),
            "the approval"
        );
        assert_eq!(
            block_with_button(&blocks, "Copy"),
            Some(1),
            "the user's Copy"
        );
        assert_eq!(block_with_button(&blocks, "Deny"), Some(2));
        assert_eq!(
            block_with_button(&blocks, "Collapse"),
            None,
            "nothing has one"
        );
    }

    /// A per-message Copy button must be findable by LABEL, not by
    /// ordinal: adding it shifts every later button's ordinal, and the
    /// scenarios that click Approve or Expand count ordinals.
    #[test]
    fn a_button_is_found_by_its_label_among_the_rows() {
        let mut s = AppState::default();
        s.transcript.push(block::ChatBlock::User("first".into()));
        s.transcript.push(block::ChatBlock::Response {
            text: "a".repeat(13_000),
            expanded: true,
        });
        // The user block is one text row; its Copy button is the next row.
        let copy = button_row_with_label(&layout::blocks(&s), 0, "Copy")
            .expect("the user message offers a Copy button");
        assert_eq!(copy, 1, "rows: {:?}", transcript_rows(&s));
        let collapse = button_row_with_label(&layout::blocks(&s), 1, "Collapse")
            .expect("the long response offers Collapse");
        assert!(collapse > copy, "later blocks sit at later rows");
        assert!(
            button_row_with_label(&layout::blocks(&s), 0, "Collapse").is_none(),
            "a label the block does not have is None"
        );
    }

    #[test]
    fn visible_text_names_a_pending_approval_with_its_buttons_and_its_draft() {
        let mut s = AppState::default();
        s.handle_event(rpc::RhoEvent::ApprovalRequest {
            tool: "bash".into(),
            arguments: "ls".into(),
            risk: "high".into(),
        });
        s.redirect_texts.insert(0, "use tabs".into());
        let lines = transcript_lines(&s);
        // Buttons and the input are told from text by their punctuation,
        // so the punctuation is what the test pins.
        assert_eq!(
            lines,
            vec![
                "bash ls (high)".to_owned(),
                "[Approve]".to_owned(),
                "[Deny]".to_owned(),
                "> use tabs".to_owned(),
                "[Redirect]".to_owned(),
            ]
        );
    }

    #[test]
    fn status_text_is_the_usage_line_then_model_provider_and_cwd() {
        let mut s = AppState {
            current_model: "gpt-x".into(),
            current_provider: "openai".into(),
            current_cwd: "C:/dev".into(),
            usage: agent::UsageState {
                status: agent::StatsStatus::Unavailable,
                ..agent::UsageState::default()
            },
            ..AppState::default()
        };
        let panes = status_text(&s);
        assert_eq!(panes[0], "Session statistics unavailable", "{panes:?}");
        assert_eq!(
            panes[1..],
            ["Model: gpt-x", "Provider: openai", "C:/dev"],
            "{panes:?}"
        );
        s.usage.status = agent::StatsStatus::Available;
        let panes = status_text(&s);
        assert!(panes[0].starts_with("Input: "), "{}", panes[0]);
        assert!(panes[0].contains("Session expenditure: "), "{}", panes[0]);
        // While nothing is known, the strip says so and shows NO blank
        // panes: no "Model: " with nothing after it.
        let blank = status_text(&AppState::default());
        assert_eq!(
            blank,
            vec!["Session statistics unavailable".to_owned()],
            "{blank:?}"
        );
    }

    #[test]
    fn a_wheel_notch_moves_the_scroll_and_asks_for_a_repaint() {
        let mut s = AppState {
            scroll_content_h: 1000.0,
            scroll_viewport_h: 300.0,
            ..AppState::default()
        };
        assert!(
            s.scroll.at_bottom(1000.0, 300.0),
            "following: at the bottom"
        );
        let e = handle_wheel(&mut s, 120.0);
        assert!(e.requests_repaint(), "{e:?}");
        assert_eq!(s.scroll.offset, 580.0);
        assert!(s.scroll.stuck);
    }

    #[test]
    fn layout_heights_clamp_the_scroll_and_growth_follows_the_bottom() {
        let mut s = AppState::default();
        // Short transcript: nothing to scroll.
        let e = handle_layout(&mut s, 100.0, 300.0);
        assert!(e.is_empty(), "{e:?}: no repaint for a no-op");
        assert_eq!(s.scroll.offset, 0.0);
        // It grows past the viewport: the offset follows to the bottom,
        // and one repaint is asked for.
        let e = handle_layout(&mut s, 1000.0, 300.0);
        assert!(e.requests_repaint(), "{e:?}");
        assert_eq!(s.scroll.offset, 700.0);
        // Scrolled up, then more arrives: the offset holds, no repaint.
        handle_wheel(&mut s, 400.0);
        assert_eq!(s.scroll.offset, 300.0);
        assert!(handle_layout(&mut s, 1300.0, 300.0).is_empty());
        assert_eq!(
            s.scroll.offset, 300.0,
            "stuck: growth does not move the view"
        );
        // The window grows to fit it all: following resumes.
        handle_layout(&mut s, 300.0, 300.0);
        assert!(!s.scroll.stuck);
    }

    #[test]
    fn settings_change_repaints_only_when_the_palette_moves() {
        let mut s = AppState::default();
        assert!(handle_settings_changed(&mut s, ThemeChoice::LIGHT).is_empty());
        assert!(handle_settings_changed(&mut s, ThemeChoice::DARK).requests_repaint());
        assert_eq!(s.theme, DARK);
    }

    #[test]
    fn ready_means_connected_and_the_title_says_so() {
        let mut s = AppState::default();
        let e = handle_line(&mut s, r#"{"method":"ready","params":{}}"#);
        assert_eq!(s.connection, Connection::Ready);
        assert!(title_text(&s).contains("Connected"), "{}", title_text(&s));
        // WHAT ready asks for is model_tests::ready_asks_for_state_models_and_stats.
        assert!(!e.is_empty());
    }

    #[test]
    fn a_line_that_is_not_an_event_changes_nothing() {
        let mut s = AppState::default();
        let _ = handle_line(&mut s, "garbage");
        let _ = handle_line(&mut s, r#"{"method":"something/new"}"#);
        assert_eq!(s.connection, Connection::Starting);
    }

    /// rho died before `ready`, exit 2, and said why on stderr: the
    /// transcript names the code and quotes the reason - so the operator
    /// never has to guess what the window swallowed.
    #[test]
    fn an_abnormal_exit_is_described_with_its_code_and_the_tail_of_stderr() {
        let exit = rpc::Exit {
            code: Some(2),
            stderr_tail: vec![
                "session: C:/x.jsonl".to_owned(),
                "error: unexpected argument '--isolated' found".to_owned(),
            ],
        };
        let lines = describe_exit(&exit);
        let texts: Vec<String> = lines
            .iter()
            .map(|b| match b {
                block::ChatBlock::Info(t) => t.clone(),
                _ => String::new(),
            })
            .collect();
        assert_eq!(texts[0], "rho process exited (code 2).");
        assert!(
            texts[2].contains("unexpected argument '--isolated'"),
            "{texts:?}"
        );
        assert_eq!(texts.len(), 3, "the head and both stderr lines: {texts:?}");
    }

    /// A clean exit is still one quiet line - nothing to quote.
    #[test]
    fn a_clean_exit_is_one_line() {
        let lines = describe_exit(&rpc::Exit {
            code: Some(0),
            stderr_tail: vec!["session: C:/x.jsonl".to_owned()],
        });
        let texts: Vec<String> = lines
            .iter()
            .map(|b| match b {
                block::ChatBlock::Info(t) => t.clone(),
                _ => String::new(),
            })
            .collect();
        assert_eq!(texts[0], "rho process exited (code 0).");
        assert!(
            texts[1].contains("session:"),
            "a code-0 exit with stderr still shows it: {texts:?}"
        );
    }

    /// No code at all: the window closed and took rho with it. The budget
    /// lines rho printed on startup are not a diagnosis - one quiet line,
    /// as the log from a real session showed (`code=None` on every close).
    #[test]
    fn an_unreaped_exit_is_one_quiet_line_whatever_stderr_held() {
        let lines = describe_exit(&rpc::Exit {
            code: None,
            stderr_tail: vec!["budget: 32768T context".to_owned()],
        });
        assert_eq!(lines.len(), 1, "nothing to quote when WE closed it");
        assert!(matches!(&lines[0], block::ChatBlock::Info(t) if t == "rho process exited."));
    }

    /// The tail is capped: a wall of log is not a diagnosis.
    #[test]
    fn the_stderr_tail_is_capped_at_six_lines() {
        let exit = rpc::Exit {
            code: Some(101),
            stderr_tail: (0..30).map(|i| format!("line {i}")).collect(),
        };
        let lines = describe_exit(&exit);
        assert_eq!(lines.len(), 7, "head + six");
        let last = match lines.last() {
            Some(block::ChatBlock::Info(t)) => t.clone(),
            _ => String::new(),
        };
        assert!(
            last.ends_with("line 29"),
            "the LAST six, newest last: {last}"
        );
    }

    /// The event carries the facts into the state machine, and the state
    /// machine hands them to `describe_exit`.
    #[test]
    fn a_closed_event_with_an_exit_code_reaches_the_transcript() {
        let mut s = AppState::default();
        let _ = handle_line(&mut s, r#"{"method":"ready","params":{}}"#);
        handle_closed_with(
            &mut s,
            rpc::Exit {
                code: Some(2),
                stderr_tail: vec!["error: nope".to_owned()],
            },
        );
        assert_eq!(s.connection, Connection::Closed);
        let shown = visible_text(&s);
        assert!(shown.contains("rho process exited (code 2)."), "{shown}");
        assert!(shown.contains("error: nope"), "{shown}");
    }

    #[test]
    fn closed_after_ready_means_disconnected_and_the_title_says_so() {
        let mut s = AppState::default();
        let _ = handle_line(&mut s, r#"{"method":"ready","params":{}}"#);
        handle_closed(&mut s);
        assert_eq!(s.connection, Connection::Closed);
        assert!(
            title_text(&s).contains("disconnected"),
            "{}",
            title_text(&s)
        );
    }

    #[test]
    fn the_title_leaves_the_bootstrap_caption_on_the_first_act() {
        let mut s = AppState::default();
        assert_ne!(
            title_text(&s),
            APP_NAME,
            "a title equal to the bootstrap caption reads as 'not painted from state'"
        );
        assert!(title_text(&s).contains("Connecting"));
        handle_spawn_failed(
            &mut s,
            &Incident::SpawnFailed {
                program: "rho".into(),
                reason: "x".into(),
            },
        );
        assert!(title_text(&s).contains("not started"));
    }

    #[test]
    fn spawn_failure_names_the_program_and_the_fix() {
        let n = describe(&Incident::SpawnFailed {
            program: "rho".into(),
            reason: "The system cannot find the file specified. (os error 2)".into(),
        });
        assert_eq!(n.title, "Start rho");
        assert!(
            n.message
                .starts_with("Could not start rho: The system cannot find")
        );
        assert!(n.message.contains("RHO_PATH"), "{}", n.message);
    }
}
