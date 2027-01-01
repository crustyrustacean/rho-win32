# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com), and versions follow the tag.

## [Unreleased]

Nothing yet.

## [0.7.0] - 2027-01-01

Tables render as grids, sessions import and export, and the window says why
rho left.

### Added
- **File > Import session...** opens the common file dialog for a rho
  session archive (`.jsonl`), asks the operator to confirm the trusted
  copy - the original is untouched; the copy keeps the conversation, every
  branch and its usage history, and gets a new session id - and sends the
  archive to rho as `importSession`. On success the session list refreshes
  and the copy is the selected row; it is **not** resumed (open it from
  File > Open session...). The feature is offered only when rho advertises
  `features.sessionTransfer` in `getState`, and a file larger than
  `limits.maxImportBytes` is refused before any confirmation. While a turn
  is running the command is refused. A refusal from rho (a corrupt archive,
  a record number) is a box, not only a transcript line.
- **File > Export session...** opens the common Save dialog with
  `rho-<session id>.jsonl` suggested and, once a path is chosen, asks rho
  for `exportSession` and writes the whole native archive there - every
  branch, every record verbatim, inline image data included. The floor never
  overwrites an existing file (the dialog's prompt is a courtesy; the
  refusal is the rule), and the success line in the transcript names the
  file and its entry count. Refused with its own words while a turn is
  running, on a rho that does not advertise `features.sessionExport`, and
  when rho itself refuses (an ephemeral session, a torn file, past the
  limit); a cancel at the dialog sends nothing. The backend half is in
  rho-coding-agent from `f4cb446`.
- `Notice::warning` - the first warnings in the app: the import refusals
  and the trusted-copy question.
- `win/import.rs`: a bounded file read (never a truncated Ok) and the
  file's size, so the floor owns the filesystem facts and the app only
  decides.
- `fake-rho` understands `importSession` when `RHO_FAKE_IMPORT=1` is set:
  it advertises the feature, makes a copy, lists it, and refuses an
  archive containing "bad" with a record number.

### Fixed

- **The window's diagnostics go to a file, and rho's exit is reported.** A
  GUI-subsystem process has no stdout or stderr, so the floor's
  `eprintln!`s went nowhere - and anything that opened a console showed an
  empty window that stole focus. Now: `%LOCALAPPDATA%\rho-win32\window.log`
  (rotated at 1 MiB) carries the window's notes and rho's stderr; and when
  the child leaves, a reaper waits for its exit code, the transcript says
  `rho process exited (code 2).` and quotes the last lines of its stderr -
  the one place a child that died before `ready` can say why. `[PAIN] #68`.

- **Markdown tables** render as a grid instead of raw pipes across wrapped
  paragraphs. The parser emits a `Table` block (escaped and code-span pipes
  honoured, the `:---:` alignment row read per column, a table ends at a block
  boundary); the app carries it as one row whose text is the canonical TSV,
  so `visible_text`, selection and the clipboard all read one string; the
  floor measures each cell at its natural width and reflows the same layout
  at its column's width (bold header and inline spans intact), with a
  `table_widths` that fills, then shrinks with a floor, then splits evenly.
  Zebra bands, a header rule in the ink, hairlines, a frame. A drag across
  two cells copies `a\tb` - what a spreadsheet expects. Two parser fixes
  came out of the review: the emphasis scanners split a multibyte character
  after a backslash (`[PAIN] #66`), and the synthetic-cell padding budget is
  per response, not per table.

## [0.6.0] - 2027-01-01

The transcript becomes selectable, every message carries its source, and a
long context no longer lags.

### Added
- **Selection.** A drag across the transcript selects text, with a live
  highlight that follows the mouse and wraps with the text; Ctrl+C copies
  the sweep as plain text, with no markup. The model is pure
  (`app/selection.rs`): a position is a block, a row, and a UTF-16 offset,
  and the copied text is captured once, at release, so a reply streaming
  under the highlight cannot change what a finished sweep means. Escape and
  a plain click clear it; copying does not.
- **Copy Markdown.** Every message carries a `[Copy]` button that puts its
  SOURCE on the clipboard - the Markdown as rho sent it, not what is on
  screen. The source is kept beside the display text for live, streaming
  and restored messages alike, so copying is lossless without
  reverse-engineering the render.
- A harness query for the transcript selection (`MSG_QUERY_SELECTION`):
  anchor, focus and text as the app holds them, to the UTF-16 unit.

- `fake-rho` answers `exportSession` with a two-line archive, advertises
  `sessionExport` and `sessionId` under `RHO_FAKE_IMPORT=1`, and with
  `RHO_FAKE_DIE=1` dies as the real rho does on an unknown argument (exit
  2, the reason on stderr) for the exit-report scenario.
- Harness: `child_texts` / `child_by_class` (the Save dialog's file-name
  box has control id 0 on this Windows), the header-rule pixel predicate
  that names a rule (ink, same-direction standoff, thin) rather than "a
  change" (`[PAIN] #67`), and the exit-report scenario.
### Fixed
- **A refused clipboard write loses nothing, and says so.** The clipboard
  helper opened once and gave up silently if another process held it; a
  refused copy pasted the PREVIOUS copy, and a refused cut lost the draft.
  It retries over ~100 ms now, a cut is two-phase (the draft clears only
  on success), and a refusal is a notice, not silence ([PAIN] #61).
- **A click in a code block lands on the glyph under the mouse.** The draw
  shifts a code block's text by its padding; the hit test did not, so a
  padding-wide strip at the start of every block - the first character -
  could never start a selection ([PAIN] #63).
- **A press grabs its glyph.** A leftward drag from the "r" of "computer"
  copied "compute": the press anchored at the glyph's start and a
  leftward drag selects what is before the anchor. The anchor takes its
  glyph whole now, whichever half the mouse was on; the release reads the
  mouse's half, as every editor does ([PAIN] #63).

### Changed
- **Performance with a long context.** Three per-paint costs, each
  measured on the real window with a forced paint ([PAIN] #62):
  - `layout::blocks` re-parsed the WHOLE transcript's Markdown on every
    paint, twice. Memoised on the transcript's generation and the
    redirect texts; 11.2 ms -> 41 µs.
  - every row's `IDWriteTextLayout` was rebuilt every paint. Cached on
    the row, its width, and the format scale (the zoom scenario caught
    the first cache serving old-size layouts).
  - `draw_rows` submitted every row to Direct2D, clipped or not, and D2D
    processes what it is given. Culled to the viewport.

  One paint over ten 13 KB turns: **12.7 ms -> 2.9 ms**.

### Harness
- A fence does NOT include the paint: `WM_PAINT` is generated when the
  queue goes idle, after a posted marker. The perf scenario was timing
  keystroke handling and no paints; it forces a paint
  (`RedrawWindow(RDW_UPDATENOW)`) before it stops the clock ([PAIN] #62).
- No scenario dragged right to left, which is how a directional
  selection bug survived 33 green ones. One does now ([PAIN] #63).
- The harness clicks buttons by LABEL (`button_rect_any`), not ordinal,
  so a new button does not shift every scenario's target.

## [0.5.0] - 2026-12-31

Font zoom, isolated launches, and rho launch arguments.

### Added
- `View > Zoom in` / `Zoom out` / `Reset zoom`: a seven-step font ladder
  (85% to 175%) over every text in the window, decided in the app layer
  (`FontScale`, exact basis points) and applied by the floor rebuilding
  its DirectWrite formats.
- Isolated launches: `rho-win32 --new` (or `--isolated`, or
  `RHO_WIN32_ISOLATED=1`) runs as an independent process with its own
  window and its own rho subprocess instead of the single-instance
  handoff. The e2e harness launches isolated by default, so the gate can
  run beside a rho-win32 in use.
- Whitelisted rho launch arguments: `--model`/`-m`, `--system`/`-s`,
  `--root`, `--token-budget`, `--session`, and `--compact` pass through
  to the rho subprocess in order; `--ephemeral`, `--prompt-file`,
  `-h`/`--help`/`-V`/`--version`, and `--accept-external-provider` are
  refused by name, as is any unknown word (a typo is visible, not a
  silent behaviour change).

## [0.4.0] - 2026-12-31

Rebuilt menu bar, Markdown rendering, visual polish, and Win32 clipboard integration.

### Added
- Pure CommonMark-subset Markdown parser (`src/app/markdown.rs`) with UTF-16 span
  ranges and DirectWrite rich-text rendering for headings, bold, italic,
  bold+italic, inline monospace code, strikethrough, links, fenced code blocks,
  lists, blockquotes, and horizontal rules.
- Win32 clipboard integration (`src/win/clipboard.rs`) with `Edit > Cut/Copy/Paste`
  and `Ctrl+X`/`Ctrl+C`/`Ctrl+V` support for the composer, redirect box, and
  modal inputs (with copy fallback to the latest transcript message/output).
- Menu separators as data (`MenuEntry::Separator` rendered via `MF_SEPARATOR`)
  while keeping command IDs contiguous.

### Changed
- Rebuilt the menu bar from six menus into `File`, `Edit`, `View`, and `Help`.
  Inlined `New session`, `Compact context`, and `Clear context` directly into the
  menus (dropping the redundant Context dialog), and renamed `Branches...` to
  `Manage branches...`.
- Updated dark and light palettes, card borders (`frame_edge`), chrome dividers
  (`divider`), rounded composer/button/input corners, spacing, and typography to
  match the iterated mockup.

## [0.3.0] - 2026-12-31

The app gains its own rho-inspired icon and a reproducible icon pipeline.

### Added
- The app's own icon: rho's letter in a speech bubble, oxide over umber, with
  the two SVGs committed and a render script that refuses to pack an
  unrendered one ([PAIN] #59).

### Fixed
- The icon now shows a clean lowercase Greek rho, with its descender on
  the left; the render script validates output before replacing the icon.
- The pre-push hook was never installed by a fresh clone - git only looks in
  `.git/hooks`, and nothing said to point it at `.githooks`, so a new
  checkout pushed with no gate. *Getting started* now carries the one-time
  `git config core.hooksPath .githooks`, and *The gate* says what it buys.

## [0.2.0] - 2026-12-27

The first release: a native Win32 front-end for the rho coding agent - no GUI
toolkit between this code and the OS. Direct2D draws, DirectWrite shapes, rho is
a subprocess spoken to over JSON-RPC on its stdio, and the app layer that decides
everything is pure Rust with no window in it.

### Added
- A dedicated Help menu with the quick reference moved from View and a
  classic About rho dialog showing the build version.
- The windowing floor, lifted from win32-boilerplate: the WndProc seam with
  its checked `BundlePtr` door, the Direct2D/DirectWrite renderer, the menu
  built from app data, the theme probes (light/dark/High Contrast), the
  message box, single-instance handoff, the icon resource.
- The rho subprocess (`win/rho.rs`): spawn `RHO_PATH`|`rho` with piped stdio,
  reader threads posting each stdout line to the window as `WM_APP+1`, a
  mutex'd stdin writer, kill-and-reap on `Drop`.
- The pure protocol and chat state machine (`app/rpc.rs`, `app/block.rs`,
  `app/store.rs`, `app/history.rs`, `app/usage.rs`, `app/agent.rs`,
  `app/layout.rs`): streaming responses and reasoning, tool calls and results,
  approvals (Approve, Deny, and keyboard Redirect), session history restore,
  usage/expenditure footer, branch roster, and stick-to-bottom scrolling.
- The composer: auto-growing multiline input with internal caret-following
  scroll, blinking caret (following Windows' caret blink rate),
  Backspace/Ctrl+Backspace, Delete, Left/Right/Home/End caret movement,
  Shift+Enter newline, Enter to submit or steer while busy, click to
  focus/blur.
- Turn abort via `Escape` (when busy with no panel open) and `Agent > Abort`.
- Transcript expand/collapse toggle (`Action::ExpandToggle`) for long
  responses and recorded tool calls, plus a clickable `[Redirect]` button
  beside the approval redirect input.
- Native Win32 modal dialogs (`win/dialog.rs`) for every menu command:
  `Resume Session`, `Select Model`, `Providers`, `Tools`, `Branches`
  (switch, rename, fork), `Context Management` (Compact, Clear, New Session),
  `Session Stats`, `Help > Quick reference...`, and `Help > About rho...`.
- `fake-rho` scripted agent workspace member and the e2e harness (`tests/`)
  running against software-rasterised Direct2D (`RHO_WIN32_SOFTWARE=1`).
- The `[PAIN]` table in the README: rows 1–55 inherited, #57 and #58 new.

### Changed
- The three biggest functions the `debtmap` pass found were split, each a
  pure move gated end to end and proven by sabotage: `handle_response` (330
  lines, one arm per `RequestKind`) is a router over `on_<request>` methods;
  `handle_key` is a four-line router over `handle_redirect_key`,
  `handle_modal_key` and `handle_composer_key`; the seven `MSG_QUERY_*`
  arms in the WndProc go through one `answer_in_title` door. Total debt score
  1759 → 1492 (−15%), `dispatch`'s cognitive load 78 → 40. The split
  surfaced two porting gaps against rho-egui, filed as #8 and #9.

### Fixed
- [PAIN] #57: a menu with no shortcuts failed at startup — an empty
  accelerator table is `E_INVALIDARG`. Now a null `HACCEL`.
- [PAIN] #58: `act` ran inside the bundle borrow at startup, re-entering
  WndProc on a live `&mut`. Effects are decided inside, acted on outside.
- Pressing Space on a selected modal button no longer also appends a space
  character to the panel's text input.
