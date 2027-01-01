# rho-win32

A native Windows frontend for [rho](https://github.com/crustyrustacean/rho-coding-agent),
the Rust coding agent. It spawns `rho` as a subprocess, talks to it over
JSON-RPC 2.0 on stdin/stdout, and renders the agent stream as a chat — the
same contract [rho-egui](https://github.com/crustyrustacean/rho-egui) fulfils
with egui, here on the Win32 floor: Direct2D draws, DirectWrite shapes the
text, and there is no GUI toolkit between this code and the OS.

**The app decides; the floor acts.** `src/app.rs` and `src/app/` are what
the program IS — plain Rust, `#![forbid(unsafe_code)]`, unit-tested with no
window. State in, `Effect` out. `src/win/` is the floor — the only tree that
names `windows::Win32`; it owns the message pump, the WndProc, and the one
function that turns an `Effect` into a call. The architecture, the rules and
the development loop are lifted from
[win32-boilerplate](https://github.com/crustyrustacean/win32-boilerplate);
read its README for the picture and this repo's `AGENTS.md` for the loop.

## Features

(Each is listed as it lands, with the e2e scenario that proves it on the
real window. The list is the plan as much as the record.)

- **Connect to rho** — spawn `rho` (`RHO_PATH`, else PATH) with piped stdio;
  reader threads post each stdout line to the window as a message. A close
  kills the child; a forced kill of the UI leaves none behind either, since
  rho exits on stdin EOF.
- **Chat interface** — scrollable transcript of user, steer, reasoning,
  response, tool-call, approval and info blocks; stick-to-bottom.
- **Streaming** — real-time `message/delta` and `reasoning/delta`.
- **Approvals** — approve, deny, or redirect a tool call with instructions.
- **Models, providers, sessions, branches, tools, context, stats, help** —
  the rho-egui modal set, as in-window panels.
- **Theme** — light or dark follows Windows (`AppsUseLightTheme`), and High
  Contrast uses the user's own system colours. (rho-egui is dark-only.)

## Getting started

- `rho` on your `PATH`, or `RHO_PATH` pointed at the executable. The
  sibling checkout's release build is what the e2e harness uses:
  `..\rho-coding-agent\target\release\rho.exe`. Note that a `rho` on the
  PATH may be older than the protocol this app speaks (`getHistory`,
  `fork`, `listBranches` arrived after 0.33).
- Rust toolchain, edition 2024, and the Windows SDK's `rc.exe` (for the
  icon; `build.rs` fails the build without it, on purpose).
- The pre-push hook, once per clone - git only looks in `.git/hooks` by
  default, so a fresh checkout pushes without the gate:

  ```sh
  git config core.hooksPath .githooks
  ```

```sh
cargo build --release
target\release\rho-win32.exe
```

## The gate

```sh
powershell -File tools/gate.ps1              # fmt, clippy -D warnings, test, release build, e2e
powershell -File tools/gate.ps1 -SkipE2E     # the fast path, mid-change
```

The same script runs from `.githooks/pre-push` on every push, once the
hook is installed (see *Getting started*); nothing leaves the machine
until it passes.

The e2e step drives `target\release\rho-win32.exe` from outside the
process (`tests/e2e.rs`): launch, read the title, post menu commands and
keystrokes, capture pixels, ask the window what it is showing. It needs an
unlocked desktop. Run it alone with
`cargo test --test e2e -- --ignored --nocapture`.

## Development

Everything about how work proceeds here — the loop, the rules, the harness
contract, what an AI agent may and may not do — is in `AGENTS.md`. The
one-line version: **do it → gate it → see it → polish it**; the gate is the
only definition of sound; say what you did not test.

## License

MIT

## The `[PAIN]` table


Every `[PAIN] #n` in the source cites a row here. Rows 1–55 are inherited
verbatim from win32-boilerplate: the floor was lifted with the comments that
cite them, so the record was lifted too. Not every inherited row is cited by
this app — #6, #13, #19, #20, #23–#28, #34, #36, #40–#45, #49 describe code
this app does not carry (the file dialog, WinHTTP, the click marker) — but a
renumbered catalogue is a catalogue nobody can cross-reference, so they stay.
New rows continue the sequence from #57.

| # | Pain | Where | Status |
|---|---|---|---|

| 1 | A missing crate feature gives an "unresolved import" that does not name it | `win/mod.rs` | documented: use the [feature search](#reference) |
| 2 | `WndProc` has no `self`; state is smuggled through `GWLP_USERDATA` | `win/airlock.rs` | implemented |
| 3 | `WndProc` re-enters itself; a held `&mut` becomes undefined behavior | `win/airlock.rs` | **fixed by rule** (owned data) |
| 4 | Raw-pointer choreography: park, recover, free, by hand | `win/airlock.rs` | implemented, each dereference justified |
| 5 | `COLORREF` is BGR byte order, not RGB | — | **retired with GDI**; D2D colors are RGBA floats, still undocumented in the type (see `d2d.rs`) |
| 6 | UTF-16 everywhere; `w!` covers literals only | `win/d2d.rs` | documented (`CreateTextLayout` takes `&[u16]`) |
| 7 | GDI objects leak unless `DeleteObject` is called | — | **retired with GDI**; COM references own D2D/DWrite objects, and brushes are created once, not per paint |
| 8 | `GetModuleHandleW(None)` is "my own exe" | `win/mod.rs` | documented |
| 9 | Resource IDs masquerade as strings (`IDC_ARROW`) | `win/mod.rs` | documented |
| 10 | Message loop, `WM_QUIT`, `PostQuitMessage`: nothing checks they agree | `win/mod.rs` | documented |
| 11 | `GetMessageW` returns **-1 on error**, not just 0 on quit | `win/mod.rs` | **fixed** (`<= 0`) |
| 12 | D2D's `BeginDraw`/`EndDraw` do not validate the update region; GDI's `BeginPaint`/`EndPaint` did it for you | `win/d2d.rs` | **fixed** (`ValidateRect` after the frame, before `EndDraw`) |
| 13 | D2D names `DrawText`, GDI named `DrawTextW`; module membership moves between crate versions | `win/d2d.rs` | documented: check the generated source, not memory |
| 14 | The light/dark choice lives in the registry (`AppsUseLightTheme`), not in any exported Win32 call; the WinRT alternative needs a COM apartment | `win/theme.rs` | documented (`RegGetValueW` + `RRF_RT_REG_DWORD`) |
| 15 | `WM_SETTINGCHANGE`'s lParam masquerades as a pointer to UTF-16 naming the setting (`"ImmersiveColorSet"`) | `win/airlock.rs` | **handled** (bounded decode; `None` = not ours) |
| 16 | Ctrl combinations never arrive as `WM_CHAR`; only an accelerator table makes Ctrl+S mean "save" and not "type s" | `win/menu.rs`, `win/mod.rs` | **fixed** (`TranslateAcceleratorW` before `TranslateMessage`) |
| 17 | `AppendMenuW`'s first argument is *which list*; the flags say *what kind of item* | `win/menu.rs` | documented; the floor only translates `MENUS` |
| 18 | With `MF_POPUP`, the popup's `HMENU` rides in the `usize` slot and the last argument is the label — the signature says otherwise | `win/menu.rs` | **handled** (commented at the call) |
| 19 | The common dialog's filter is ONE string with embedded nulls and a *double* null terminator; `lStructSize` must be exact or it fails silently | `win/dialog.rs` | **handled** (buffer built by hand; size from `size_of`) |
| 20 | The file dialog is modal and pumps messages, so `WndProc` re-enters while it is up | `win/dialog.rs`, `win/airlock.rs` | **fixed by rule** (owned snapshot before the dialog; no borrow live across it) |
| 21 | `MessageBoxW` is *the* message pump: `WndProc` re-enters while the box is up | `win/message.rs` | **fixed by construction** (`Effect::Report` carries an owned `Notice`; no borrow live in `execute`) |
| 22 | Ownership crosses a C boundary as a raw pointer in an `LPARAM`: a boxed result posted from a worker, reclaimed by the arm | `win/bridge.rs` | **fixed by rule** (`take` frees the box even when the result is refused; a late arrival after `WM_NCDESTROY` is safe, a failed post at shutdown leaks one box - bounded, and said out loud) |
| 23 | WinHTTP's handle chain is asymmetric in the crate: `Open`/`Connect`/`OpenRequest` return a raw pointer, null on failure; `Send`/`Receive`/`Read`/`Close` return `Result` | `win/http.rs` | **fixed** (`AutoHttp` RAII closes every link; `checked` turns null into an `Err`) |
| 24 | The body arrives in chunks: `QueryDataAvailable` then `ReadData`, until zero. Read once and the body is silently truncated | `win/http.rs` | **fixed** (the loop) |
| 25 | The status code comes back from `WinHttpQueryHeaders` as a WIDE STRING in bytes - and the crate ships only the string flag, not `_NUMBER`. A `u32` buffer is `ERROR_INSUFFICIENT_BUFFER` | `win/http.rs` | **fixed** (size query, fill, parse - found by the hand-run smoke test) |
| 26 | `HWND` is a raw pointer in a newtype, so it is not `Send`: a thread closure cannot capture it | `win/bridge.rs` | **fixed** (carried as the `isize` it is, rebuilt on the worker) |
| 27 | A message box is modal, but it is not *blocking* for the window: it pumps messages, so the menu works while the "save changes?" box is up. A second New/Open/close arriving then would show a second box, and two answers land on one document | `app.rs`, `win/airlock.rs` | **fixed by rule** (`discard_verdict` refuses any request while one is pending - the FIRST question wins; `pending` is app state, so the rule is a windowless test) |
| 28 | A Rust match GUARD that returns false falls through to the next arm. `Some(Command::New) if may_discard(..)` meant "if the user cancels, treat it as not-New" - and the next arm ran New anyway, discarding the document on every Cancel | `win/airlock.rs` | **fixed** (an explicit `if` inside the arm). Shipped in 0.8.1, caught by the smoke harness the next day - the hand-run screenshot was taken before the repaint |
| 29 | Nothing declares DPI awareness, so the process is DPI-unaware: Windows bitmap-stretches the window on a scaled monitor (blurry), and `GetDpi` reports 96 because that is all an unaware process may see. Every screenshot looked fine on a 125% session and was a stretched 96-DPI bitmap | `win/mod.rs` | **fixed** (`SetProcessDpiAwarenessContext(PER_MONITOR_AWARE_V2)` before any window; the other half is scaling the requested DIP size to pixels at creation, or the aware window is just a small one) |
| 30 | `WM_DPICHANGED`: `wParam`'s HIWORD is the new DPI and `lParam` is a POINTER to a RECT - Windows' suggested size at the new scale. Ignoring it leaves the window the wrong size for its content; a null pointer (a message posted from outside the process) must not be dereferenced | `win/airlock.rs` | **fixed** (resizes to the suggestion; the renderer drops its target so it is rebuilt at the new DPI - the device-loss recovery, for the same reason) |
| 31 | `WM_COPYDATA` lives in `UI::WindowsAndMessaging`, but its `COPYDATASTRUCT` lives in `System::DataExchange` - its own Cargo feature. And `CreateMutexW` is gated on `Win32_Security` *as well as* `Win32_System_Threading`, because its first parameter is a `SECURITY_ATTRIBUTES` pointer - even when you pass `None`. A function's feature gate covers every type in its signature | `win/instance.rs` | **documented**; the compiler finds both, memory finds neither |
| 32 | A `Copy` pointer to state parked in a window, held in a local across a modal call. The MessageBox pumps; the user closes the window under it; `WM_NCDESTROY` frees the state and nulls the slot; the outer frame's *copy* is still non-null, so its null check passes and the next use is a use-after-free | `win/airlock.rs` | **fixed**: `BundlePtr` is not `Copy`, every access is a fresh `bundle(hwnd)` at the point of use, and nothing passes one across a call that pumps. Found by audit (#1) |
| 33 | A `SAFETY:` comment asserting "the bundle is parked" beside a raw `&*bundle.0` - four times - with nothing enforcing it. A message arriving before `WM_NCCREATE` or after `WM_NCDESTROY` would have made each one undefined behaviour | `win/airlock.rs` | **fixed**: the raw pointer is private to `BundlePtr`; every access goes through a checked `with_bundle`/`with`/`read`, so the null check cannot be skipped. `clippy::undocumented_unsafe_blocks` is now `deny`. Found by audit (#2) |
| 34 | `WM_COPYDATA` is deliverable by **any process on the desktop**, and every field is the sender's word: the struct pointer, `dwData`, `cbData`, `lpData`. Windows marshals the payload, so the pointer is *readable* for the call - but `from_raw_parts` on a null `lpData` is undefined behaviour even at length 0, a `cbData` of 2 GB is a 2 GB read, and a `dwData` nobody checks means any sender's bytes are your path. The sender had `dwData: 0 // our one and only message type` and the receiver never looked | `win/airlock.rs` | **fixed**: `copydata_path` checks in order - lParam non-null, `dwData` == our tag, `0 < cbData <= 32 KiB`, `lpData` non-null - before the slice; the bytes half is a pure, tested decoder. Verified with hostile messages from outside the process. Found by audit (#3) |
| 35 | `draw()` documented "nothing from here to EndDraw may return early" and then had two `?` between `BeginDraw` and `EndDraw` - one of them `CreateSolidColorBrush` *inside* a `PushAxisAlignedClip`/`Pop` pair. A failed brush creation would skip `ValidateRect` (infinite `WM_PAINT`, [PAIN] #12 again) AND leave D2D's clip stack unbalanced. Plus a brush allocated per frame, against the module's own rule | `win/d2d.rs` | **fixed** structurally: every fallible call - `GetMetrics` for the status panes included - runs *before* `BeginDraw` into owned data; the document's brush is a long-lived `Target` member recolored per frame. The draw section is now a straight line with nothing left to `?`. Found by audit (#4) |
| 36 | `WM_LBUTTONDOWN`'s coordinates are **client** coordinates - origin at the client area's top-left, which is exactly D2D's origin - and the marker added `HEADER_HEIGHT` to y as if they were window-relative. Every click drew its marker 60 DIPs below the click. Lived since the D2D swap; invisible to every title-based test | `win/d2d.rs` | **fixed**: the term is gone. The smoke harness now scans a column for the marker and asserts its centre is the click - verified by restoring the bug and watching the harness fail (centre at y=224.5 for a click at y=150). Found by audit (#9) |
| 37 | The no-bundle `WM_PAINT` fallback called `InvalidateRect` where its own comment (and [PAIN] #12) said `ValidateRect` - the exact opposite. A `WM_PAINT` on that path would have stormed at 90/s. **Latent**: the branch only runs before `WM_NCCREATE` parks the bundle or after `WM_NCDESTROY` frees it, and no paint arrives in either window today - so it was a loaded trap on an unreached path, from the D2D swap until the audit. The harness's idle-CPU check (2 s of an idle window under 60 ms) would catch any storm that *does* get reached | `win/airlock.rs` | **fixed**. Also made honest: the `Err` path in `wndproc` used to `InvalidateRect` before `DefWindowProcW`, which then validated it away - a re-request that did nothing; the comment now says so. Found by audit (#5) |
| 38 | The `WM_SETTINGCHANGE` arm read the app's chrome policy and did `if dark == Some(true) { set_dark_mode(hwnd, true) }`. The `false` case was never sent: dark chrome was turned on and never off, so a dark → light flip repainted the client and left the title bar dark. The mechanism (`set_dark_mode(bool`) was fine; the caller only ever passed `true` | `win/airlock.rs` | **fixed**: both values are sent. Not driveable from outside - a cross-process `WM_SETTINGCHANGE` cannot carry the `"ImmersiveColorSet"` pointer, only the system's own broadcast can - so the flip itself is a try-by-hand (Settings → Colors). Found by audit (#6) |
| 39 | `dpi()` returned `(96, 96)` while there was no render target - and there is none for the **first** `layout()`, because `layout` runs *before* `draw` creates the target. On a 125% display the first frame was laid out as if the window were 982 DIPs wide (it is 785.6) with 96-DPI text, then overwritten within milliseconds by the second paint. A one-frame flicker on every scaled monitor, invisible to any screenshot taken after the second paint | `win/d2d.rs` | **fixed**: with no target, `dpi()` asks the window (`GetDpiForWindow`), and 0 - what that returns for a null hwnd, *not* 96 - falls back to 96 rather than dividing by zero. Verified by instrumenting the single first layout: `w=785.6` at 120 with the fix, `w=982` at 96 without. Found by audit (#8) |
| 40 | `file_layout` (the remembered line endings and BOM) was set when a file was opened and **nowhere else**. New or Fetch left the previous file's layout in force - so "open a BOM file, New, Save As" wrote the new file with a BOM it never had. **Measured**: an empty new document saved as 3 bytes - a BOM and nothing else. Nothing showed it until the bytes were compared | `win/airlock.rs` | **fixed**: one door, `install_document`, through which text becomes the document - open, New and fetch-done all use it, and the caller states the layout (`Layout::NEW` for anything that did not come from a file). In the smoke harness. Found by audit (#10) |
| 41 | `save_file` in the floor poked `s.doc.path = Some(path)` directly into `AppState` before calling the app's handler. Every other mutation went through an app function; this one didn't, and the rule was only a convention | `src/app.rs` | **fixed**: `handle_save_done(s, path)` - the app remembers the path, the floor hands it over. The rule is now true by inspection: no `s.doc.` assignment outside `app.rs`. Found by audit (#13, part 3) |
| 42 | `http::get` failed as a `windows::core::Error` built from a message string, and the airlock put `e.to_string()` into the dialog - and that `Display` **appends the HRESULT**: "Could not fetch …: connection failed (0x80004005)." The floor's plumbing, showing through the app's words. And `MSG_DONE` hard-coded `EXAMPLE_URL` for the failure message, so a second kind of fetch would have been reported under the wrong name | `win/http.rs`, `win/bridge.rs`, `win/airlock.rs` | **fixed**: a typed `HttpError` (`BadUrl`, `WinHttp`, `Os(code)`, `Status`, `BadStatus`, `NotUtf8`) whose `Display` is the sentence - the OS supplies its own words for a Win32 code when it has them (`FormatMessageW`), the number otherwise; and the worker's `Outcome` carries the URL back **with** the answer. Verified on the real window: a fetch to an unresolvable host shows "…the connection failed (error 12007)." and no HRESULT. Found by audit (#13) |
| 43 | The status bar said "high contrast" only if `theme == HIGH_CONTRAST` - the last-resort **constant**. With the user's own system colours in force (which is the whole point of real High Contrast), the palette is never that constant, so the bar said "dark" or "light" while the screen was in High Contrast. The label was derived from colours instead of from the fact the app was told | `src/app.rs` | **fixed**: `AppState.high_contrast` records the fact when the settings are read, and the label reads it. A test with a non-constant system palette pins it. Found by audit (#11) |
| 44 | Six small things in startup and single-instance, all "true by accident". `handoff` returned a bool for a fallback that `run` discarded - a second launch that found no window exited silently with the user's file unopened. `Claim::First` carried a bare `HANDLE` with `#[allow(dead_code)]`, so "held for the process's life" held because nothing dropped it on purpose; `Claim::Second` leaked its handle. `RegisterClassExW`'s result was unchecked. `Box::into_raw(bundle)` leaked if `CreateWindowExW` failed before `WM_NCCREATE`. The class name was spelled in two files. And two more raw bundle derefs in `mod.rs` | `win/mod.rs`, `win/instance.rs` | **fixed**: `handoff` falls through to running as the app; a `MutexGuard` closes on drop (and does not close the null fallback); `RegisterClassExW` is checked (`Error::from_thread`); the bundle is taken back on creation failure; `instance::CLASS` is the one spelling; the derefs go through the checked door. Found by audit (#14) |
| 45 | WinHTTP's defaults are a minute to resolve and, in practice, **never** on receive - a server that accepts the connection and then says nothing hung the worker forever, and the status bar said "fetching..." forever. And the read loop had no cap: a hostile or mistaken URL was an unbounded allocation on the worker | `win/http.rs` | **fixed**: `WinHttpSetTimeouts` at 10 s per phase; an 8 MB body cap with a `TooLarge` variant in the user's words. Verified: a fetch to a black-hole address fails in 12 s instead of hanging. Found by audit (#14) |
| 46 | The smoke harness made two assumptions about the DESKTOP, and the desktop did not hold them. `FileBox-Cancel` (rusty-notepad) posted Cancel and returned without waiting for the common dialog to close, so the next `WM_CLOSE` queued behind a still-modal Save As and four checks failed three steps later. And the theme check measured the title bar's *luma* from a pixel, assuming a title bar is white or black - with "show accent colour on title bars" on, the frame is the accent, and a dark accent read as "dark" in both modes. Both passed on the machine they were written on, at the settings it had | `tools/smoke.ps1` | **fixed by rule**: a harness check asserts what the app *controls*, read back from the API it controls it through (`DwmGetWindowAttribute`, not a pixel), and every "do X, then Y" waits for X to have happened (`Wait-Gone`). A check that encodes a desktop setting it never reads tests the desktop. Both found by the gate's first run, in rusty-notepad |
| 47 | `LoadImageW`'s `name` is a `PCWSTR`, but a resource made from an integer ID is `MAKEINTRESOURCE(i)` - the integer **as the pointer's value**, not a string at that address. There is no helper in the `windows` crate, and nothing stops a `PCWSTR::from_raw("1")`, which compiles and finds nothing | `win/icon.rs` (notepad) | **fixed**: `PCWSTR(id as usize as *const u16)` is the idiom, written once in `icon::load`, with the comment at the line. The smoke check reads the class icons back through `GetClassLongPtrW` and would catch a miss |
| 48 | `WM_GETICON` reports only **window**-level icons (`WM_SETICON`) and returns 0 for a class icon - by design. A check that asks the window "do you have an icon?" gets a truthful `no` for every app that sets `hIcon` on the class, which is every app | `tools/smoke.ps1` (notepad) | **fixed**: the check reads `GCLP_HICON` / `GCLP_HICONSM` from the class instead. Documented in `icon.rs`'s header so the next test does not rediscover it |
| 49 | SVG: a **gradient stroke on a zero-height `<line>`** is degenerate and paints nothing - Chrome and Inkscape agree, and neither warns. The icon's writing lines vanished twice before the cause was found | `assets/icon.svg` (notepad) | **fixed**: the lines are `<rect>`s with a height, which a gradient can cross. Noted where the next drawing will be edited |
| 50 | `embed-resource` resolves `.rc` paths **relative to the `.rc` file's directory**, not the crate root, so `"assets/icon.ico"` from a `res/app.rc` is `res/assets/icon.ico` - and `rc.exe` fails with `Cannot open filename` that names neither directory | `res/app.rc`, `build.rs` (notepad) | **fixed**: `"../assets/icon.ico"`, and the `.rc`'s comment says which directory is meant |
| 51 | `Process.MainWindowHandle` is non-zero the moment `CreateWindowExW` returns - **before** the first `WM_SIZE` and the first paint. A harness that returns from "wait for the window" on that, then sleeps a fixed 700 ms and captures, is racing the window's own sizing: the crop came back 782x453 one second and 982x553 the next, and a pixel check at "client height - 8" read paper where the status strip would be. Passed 1 run in 3 on one OS build, 3 in 3 the day before - the sleep was enough yesterday and a race today | `tools/smoke.ps1`, when it was the harness | **fixed**: `Wait-Ready` polled `GetClientRect` until it was non-empty and unchanged across two reads, and `Start-App` returned only then. Red-first: with the call stubbed out, the original failure reproduces (1 in 3); with it, 3 in 3 green, both repos. Found by the gate, on a refactor that changed nothing the harness could see. The Rust harness keeps the second half as `App::wait_ready` (`tests/support/app.rs`) - and measured, honestly, that this harness never runs the race: its first wait requires a visible, TITLED window, which is already past the first `WM_SIZE` |
| 52 | A Direct2D `FillRectangle` whose right edge is `f32::MAX` is **culled whole** on some drivers - not clipped to the window, drawn NOTHING. Five rects here used it for "as wide as the window": the header strip, the body, the document background, the status strip and its rule. The window rendered paper, text and the click marker, and nothing else - and no test looked at those strips for two releases (`smoke.ps1` checked paper and marker; the capture self-test, the same). The e2e `status_bar` scenario found it on its first run: zero chrome-coloured pixels in any row, confirmed by the screen capture as well as `PrintWindow`. The fix is what the rect MEANT: `right: frame_width` | `win/d2d.rs` (one comment, five rects) | **fixed**: all five rects end at `frame_width`. Red-first by the hypothesis test itself: one rect changed, the header rendered (`982/982` chrome pixels per row) while the other four stayed invisible; all five changed, 11/11 scenarios green |
| 53 | `PrintWindow` lives in `windows::Win32::Storage::Xps` in the `windows` crate. A user32 call *about windows*, filed by the SDK's header grouping (`printwindow.h` ships with XPS) rather than by what it does - and the feature flag is `Win32_Storage_Xps`, so a harness that only asks for `UI` never finds it | `Cargo.toml`, `tests/support/win.rs` (the harness port) | **documented at the use**: the import says why it is where it is, so the next reader does not go looking under `UI::WindowsAndMessaging` |
| 54 | The file-name Edit of an open file dialog has id `0x480` ("edt1") per the docs, and that is what the old-style dialog uses - but the Explorer-style dialog Windows has shown since 7 gives it `0x3E9` (1001), the ComboBox's inner Edit. A harness that sets the file name by the documented id silently types into nothing, and the "Save" presses OK on an empty name | `tests/support/win.rs` (the harness port) | **fixed by enumeration**: `file_name_edit` walks the dialog's children for the Edit (`id=0x03e9 class=Edit, first in the walk`); `dump_children` is kept as the debugging aid that found it, for the day another id is wrong |
| 55 | `WM_MOUSEWHEEL`'s LPARAM is the pointer's **screen** position - every other mouse message's is client. The delta is the signed `i16` in WPARAM's high word, not the low. A handler that treats it like `WM_MOUSEMOVE` scrolls as if the pointer were somewhere else entirely, and on a window at the origin it is *correct by accident*, so the bug ships and is found on the first multi-monitor move | `win/airlock.rs` (`on_wheel`) | **fixed**: `ScreenToClient` before `px_to_dip`, at the line. Owned by the e2e `wheel_position_is_client` scenario, which posts a wheel at a window **not** at the origin (precondition asserted) and reads where the marker landed; the M2 harness had no wheel scenario at all, and removing the call left 12/12 green |
| 57 | `CreateAcceleratorTableW` with an **empty** table is `E_INVALIDARG`, not an empty table. The starter's bar always had shortcuts so it never met this; a menu with none — this app's scaffold, and any bar without accelerators — failed at startup with "The parameter is incorrect" and no hint which call. Each Win32 call in `build()` was then proven in isolation (all `Ok`), which is what pointed at the one call the probe had NOT made | `win/menu.rs` | **fixed**: an empty table skips the call and carries a null `HACCEL`, which `TranslateAcceleratorW` accepts and `Drop` leaves alone. Red-first by the windowless `builds_from_the_app_data`, which failed by name before the fix |
| 58 | `airlock::act` was called **inside** `with_bundle`'s closure at startup: `act` sets the title, `SetWindowTextW` sends `WM_SETTEXT` synchronously, WndProc re-enters and re-fetches the bundle — while the outer `&mut WindowBundle` is still live. An aliased `&mut` is undefined behaviour; it surfaced as a bogus `E_INVALIDARG` from `run`, and only bisecting with `inspect_err` found it. This is [PAIN] #3 wearing a new hat, introduced in the one new place this app calls `act` | `win/mod.rs` | **fixed**: the effects are computed inside the borrow and `act` runs after it returns. The rule is unchanged and now has a second scar: *decide inside, act outside* |
| 59 | XML forbids `--` **inside a comment**, and an SVG comment is the natural place to write `cargo build --release`. The parser stops; Chrome's `<img>` draws its broken-image placeholder - opaque at the corner, grey, black, a green leaf - and the packer packs THAT at every size and says "wrote 6 sizes". The `.ico` is well-formed and wrong, and no `identify` can tell you: the file is exactly what it says. The first icon's source was also never committed, so when it was deleted the `.ico` outlived its own drawing | `tools/render-icon.sh`, `assets/icon.svg` | **fixed by looking**: the script checks each of the six renders before packing - transparent at the corner, oxide somewhere - and stops by file name otherwise; proven with a deliberately malformed SVG (blocks at `detailed-48.png`). The SVGs are committed before the first render. Found by viewing the `.ico` at all six sizes, which is the step the pipeline did not have |
| 60 | Two index spaces, one number: `text_row_of` answers a row's index **within its block**, and `transcript_row_rect_px` takes an index into the **flat** rows across every block. Block 1's text row is row 0 - of block 1 - so the harness's query answered block 0's rect, the drag landed on the info line, and the scenario copied the latest-message fallback while every piece was individually correct. The probe that found it printed `block=1 row=0` and the reader read past it | `win/d2d.rs` (`text_row_rect_px`) | **fixed**: the block's offset - the rows before it - is added before the flat lookup. The e2e scenario failed by name until it was, with the fallback text as the diagnosis |
| 61 | A `MessageBoxW` shown from inside a `WM_COMMAND` handler - two modal loops deep - had an OK button with control id **2**, not `IDOK` (1). The harness pressed 1, waited for the box to close, and every poll said "still there" while a probe of `dialog_buttons` read `(2, "OK")` and was not believed. Three probes chased a vanished HWND that had never vanished | `tests/e2e.rs` (the refused-cut scenario) | **fixed by asking**: the scenario finds the button labelled "OK" and presses ITS id. The lesson is the harness's own rule - aim by what the window says, never by an ordinal |
| 62 | A long context lagged on every keystroke and scroll tick, because `layout::blocks` re-parsed the WHOLE transcript's Markdown on every paint - twice, once for the rows and once for the selection ranges. Ten 13 KB replies cost 11 ms per call, 22 ms per keystroke, before a single pixel. The rows are memoised now, keyed on the transcript's generation AND the redirect texts (edited per keystroke, and they feed the rows); the key is everything the function reads, so equal means nothing moved. The generation is bumped FIRST by every `&mut self` on `Transcript`, and a test drives each mutator by name - a new one that forgets fails with its own name. Proven by sabotage three ways: a forgotten bump (`prepend_history did not bump`), a key that ignored the redirect map (`the_row_cache_hits_on_no_change_and_misses_on_either_input`, line 933), and the number itself - 11.2 ms to 41 µs, 270×. |
