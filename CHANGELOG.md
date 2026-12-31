# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com), and versions follow the tag.

## [Unreleased]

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
