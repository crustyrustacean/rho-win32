# Changelog

All notable changes to this project are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com), and versions follow the tag.

## [Unreleased]

### Added
- The windowing floor, lifted from win32-boilerplate: the WndProc seam with
  its checked `BundlePtr` door, the Direct2D/DirectWrite renderer, the menu
  built from app data, the theme probes (light/dark/High Contrast), the
  message box, single-instance handoff, the icon resource.
- The rho subprocess (`win/rho.rs`): spawn `RHO_PATH`|`rho` with piped stdio,
  reader threads posting each stdout line to the window as `WM_APP+1`, a
  mutex'd stdin writer, kill-and-reap on `Drop`.
- The e2e harness (`tests/`), lifted and adapted: `App::launch` sets
  `RHO_PATH` from `support::rho()`; `visible_text` through `MSG_QUERY_TEXT`
  asks the window what it is showing.
- The `[PAIN]` table in the README: rows 1–55 inherited, #57 and #58 new.

### Fixed
- [PAIN] #57: a menu with no shortcuts failed at startup — an empty
  accelerator table is `E_INVALIDARG`. Now a null `HACCEL`.
- [PAIN] #58: `act` ran inside the bundle borrow at startup, re-entering
  WndProc on a live `&mut`. Effects are decided inside, acted on outside.
