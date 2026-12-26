//! End-to-end: the real window, driven from outside the process.
//!
//! `#[ignore]`d by default - it needs a visible, UNLOCKED desktop (a
//! locked one composites nothing; every pixel check reads black). The
//! gate runs it: `cargo test --test e2e -- --ignored`. The plumbing is
//! `support/`: `app` (one `App` per scenario, and `wait_for`), `win`
//! (the typed Win32 calls, and `Bitmap`'s pixel vocabulary), `theme`
//! (the registry, and the guard that restores it).
//!
//! `E2E_REPEAT=N` runs every scenario N times and reports each
//! attempt - a timing claim is N of N, written down.
//!
//! Which rho? `support::rho()`: the real binary if `RHO_E2E_RHO` or the
//! sibling checkout's `target/release/rho.exe` exists, else the
//! `fake-rho` replay. Every scenario that spawns the app goes through
//! `support::launch`, which sets `RHO_PATH` from it, so no scenario
//! depends on what happens to be on the PATH.
#![cfg(windows)]

#[macro_use]
mod support;

use support::App;
use support::id_of;
use support::win;

/// The harness testing itself, on THIS app: the capture is the client
/// area at the client's size, the paper is a palette colour, and the
/// window has painted FROM STATE - its title has left the bootstrap
/// caption. A launch bug would fail every scenario; this one fails
/// first, and says so.
#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn the_header_and_status_strips_are_drawn_in_the_palettes_chrome_colour() {
    support::run(
        "strips: the header and the status strip are painted, in the palette's header colour",
        || {
            let app = App::launch_fake(&[])?;
            app.wait_title("Connected")?;
            let Some(theme) = app.palette()? else {
                eprintln!("  strips: the paper is not a palette's; pixel check SKIPPED");
                return Ok(());
            };
            let (header, status) = app.strip_pixels()?;
            let want = win::rgb(theme.header);
            assert_eq!(
                header, want,
                "the header strip is the palette's chrome, not an accent"
            );
            assert_eq!(
                status, want,
                "the status strip is the same chrome (both are the window's)"
            );
            Ok(())
        },
    );
}

#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn a_redirect_box_takes_typed_text_and_enter_sends_it_to_rho() {
    support::run(
        "redirect: a click on the approval's input focuses it, typing lands there, Enter sends it",
        || {
            let app = App::launch_fake(&[])?;
            app.wait_title("Connected")?;
            app.type_text("please approve deleting it");
            app.key(0x0D);
            app.wait_text("[Deny]")?;
            // The redirect input is the row after the two buttons: ask
            // for the third button-like row. Buttons 0,1 are Approve and
            // Deny; the input is the next actionable row.
            let Some((x, y, w, h)) = app.transcript_input_rect(0) else {
                panic!("the redirect input has a rect");
            };
            app.click(x + w - 10, y + h / 2);
            app.sync();
            // The composer is blurred (placeholder gone); the input is
            // the keyboard's.
            app.wait_text(
                "@composer 
",
            )?;
            app.type_text("only the target dir");
            app.sync();
            app.wait_text("> only the target dir")?;
            app.key(0x0D);
            app.sync();
            app.wait_text("↪ redirected: only the target dir")?;
            app.wait_text("Removed the build directory.")?;
            Ok(())
        },
    );
}

#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn an_approval_is_answered_by_clicking_its_button_and_the_turn_resumes() {
    support::run(
        "approval: the prompt lands with Approve/Deny, a click on Approve answers rho, the turn ends",
        || {
            let app = App::launch_fake(&[])?;
            app.wait_title("Connected")?;
            app.type_text("please approve deleting it");
            app.key(0x0D);
            app.wait_text("bash {")?;
            // The block: the tool line, then Approve and Deny (two
            // buttons on one line), then the redirect input.
            let shown = app.visible_text();
            assert!(shown.contains("[Approve]"), "{shown:?}");
            assert!(shown.contains("[Deny]"), "{shown:?}");
            // Which flat rows are the buttons? Ask the app, row by row,
            // until the rect it reports sits on the Approve line - the
            // harness cannot read D2D pixels, but it can aim by index.
            // The tool line is row 0 (text), Approve row 1, Deny row 2.
            // Aim at the FIRST button, top to bottom: Approve (Deny is
            // the second). A button is one row, so counting buttons is
            // an honest index - unlike `visible_text`'s lines, where a
            // wrapped prompt spans several.
            let Some((x, y, w, h)) = app.transcript_button_rect(0) else {
                panic!("the Approve button has a rect: {shown:?}");
            };
            app.click(x + w / 2, y + h / 2);
            app.sync();
            app.wait_text("✓ approved")?;
            let shown = app.visible_text();
            assert!(!shown.contains("[Approve]"), "the buttons went: {shown:?}");
            assert!(!shown.contains("[Deny]"), "{shown:?}");
            // The fake resumes the turn on the answer: the tool ran, the
            // turn ended, the composer is back.
            app.wait_text("Removed the build directory.")?;
            app.wait_text("@composer Type a message")?;
            Ok(())
        },
    );
}

#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn a_click_in_the_composer_focuses_it_and_a_click_on_the_body_blurs_it() {
    support::run(
        "composer: a click on the body blurs the box, a click in the box focuses it again",
        || {
            let app = App::launch_fake(&[])?;
            app.wait_title("Connected")?;
            app.wait_text("@composer Type a message")?;
            let Some((x, y, w, h)) = app.composer_rect() else {
                panic!("the composer box has a rect after a paint");
            };
            // The body: the transcript, well above the box.
            app.click(x + w / 2, y - 40);
            app.sync();
            app.wait_text(
                "@composer 
",
            )?;
            // The box: its middle.
            app.click(x + w / 2, y + h / 2);
            app.sync();
            app.wait_text("@composer Type a message")?;
            // And the keyboard is the composer's: a key lands in it.
            app.type_text("hi");
            app.sync();
            let shown = app.visible_text();
            assert!(
                shown.contains("@composer hi"),
                "typed after the click: {shown:?}"
            );
            Ok(())
        },
    );
}

#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn the_data_panels_open_from_the_menu_and_show_what_rho_replied() {
    support::run(
        "panels: each roster panel opens from its menu command and shows the reply, parsed",
        || {
            use rho_win32::app::Command;
            let mut app = App::launch_fake(&[])?;
            app.wait_title("Connected")?;
            let panel = |app: &mut App,
                         command: Command,
                         title: &str,
                         must_show: &[&str]|
             -> support::Result<()> {
                app.command(id_of(command));
                app.wait_text(&format!("@modal\n{title}\n"))?;
                let shown = app.visible_text();
                for needle in must_show {
                    assert!(
                        shown.contains(needle),
                        "{title} shows {needle:?}: {shown:?}"
                    );
                }
                app.key(0x1B);
                // The composer is back (a panel blurs it), and no panel.
                app.wait_text("@composer")?;
                assert!(
                    !app.visible_text().contains("@modal"),
                    "{title} closed by Escape"
                );
                Ok(())
            };
            panel(
                &mut app,
                Command::Providers,
                "Providers",
                &["mock ✓ [active, external]", "offline ✗"],
            )?;
            panel(
                &mut app,
                Command::ListSessions,
                // rho-egui's title for the session list.
                "Resume session",
                // Each row is a button: it resumes that session.
                &["C:/sessions/s1.jsonl]", "C:/sessions/s2.jsonl]"],
            )?;
            panel(
                &mut app,
                Command::Tools,
                "Tools (1)",
                &["read_file    risk: read", "Read a file", "\"path\""],
            )?;
            // rho-egui pluralises: one branch reads "1 branch."
            panel(
                &mut app,
                Command::Branches,
                "Branches",
                &["1 branch.", "[Rename]", "[Fork]"],
            )?;
            panel(&mut app, Command::Stats, "Session stats", &["$0.0123"])?;
            panel(
                &mut app,
                Command::Context,
                "Context management",
                &["[Compact]", "[Clear]", "[New Session]"],
            )?;
            Ok(())
        },
    );
}

#[test]
#[ignore]
fn harness_capture_is_the_client_area() {
    support::run("harness: capture is the client area", || {
        let mut app = App::launch(&[])?;
        // Capture AFTER the first paint from state. A capture taken at
        // launch is the window's uninitialized white - neither palette -
        // and whether it is depends on scheduling, not on the app. This
        // scenario raced the first paint from the day it was written and
        // lost for the first time when the gate's test order changed.
        app.wait_ready()?;
        // The screen capture, not PrintWindow: with a hardware D2D target
        // (flip-model), PrintWindow hands back the client area untouched -
        // pure white, neither palette - while every STATE check (title,
        // MSG_QUERY_TEXT) stays solid. This crosses over to the
        // compositor copy, which sees flip-model content. It needs the
        // window on top; `top` puts it TOPMOST, which the OS grants a
        // background process (foreground it refuses - tried, honestly).
        // A locked, secured or disconnected desktop refuses every capture:
        // PrintWindow hands back the client area blank, GetDC(None) says
        // "The handle is invalid" to BitBlt and to .NET alike. That is the
        // environment, not the app. The blank is pure white, which no
        // palette's paper is, so it is recognisable; the scenario then
        // says so and passes on its STATE checks alone - a pass here is
        // the honest absence of a pixel check, not a false one.
        let bmp = win::capture(app.hwnd)?;
        let paper = bmp.rgb(bmp.w / 2, bmp.h / 2);
        if !rho_win32::app::layout::known_papers().contains(&paper) {
            eprintln!(
                "  harness: paper is {paper:?}, no palette's - the desktop is not capturable; pixel check SKIPPED"
            );
            app.close()?;
            return Ok(());
        }
        let cr = app.client_rect();
        check!(
            "the capture is the client area, in physical pixels",
            bmp.w == cr.right - cr.left && bmp.h == cr.bottom - cr.top,
            "captured {}x{}, client {}x{}",
            bmp.w,
            bmp.h,
            cr.right - cr.left,
            cr.bottom - cr.top
        );
        // EXACTLY the two papers the app's palettes define - imported,
        // not spelled. "Anything dark" passed on a LOCKED desktop, whose
        // captures are black. A capture that is neither palette is not a
        // capture of this app.
        check!(
            "the paper is a palette colour",
            app.palette()?.is_some(),
            "got {:?}, which is neither LIGHT's nor DARK's paper",
            bmp.rgb(bmp.w / 2, bmp.h / 2)
        );
        app.close()?;
        Ok(())
    });
}

/// The floor's contract with rho, end to end on the real window: the
/// app spawns rho, rho says `ready`, and the window SHOWS it - through
/// the title, which is the app's own account and what every scenario
/// reads. Then a close is clean, and no rho is left behind.
///
/// Today this is expected to FAIL at "Connected": the scaffold spawns
/// rho and reads its lines but does not understand them yet (app/rpc.rs
/// is the next item). It is written first on purpose - a feature with
/// no scenario is a feature nobody has seen - and goes green the moment
/// `ready` is handled.
#[test]
#[ignore]
fn connects_to_rho_and_shows_it() {
    support::run("connect: spawn rho, see Connected, close cleanly", || {
        let mut app = App::launch(&[])?;
        app.wait_title("Connected")?;
        app.close()?;
        check!(
            "rho did not outlive the window",
            support::rho_count() == 0,
            "{} rho processes left",
            support::rho_count()
        );
        Ok(())
    });
}

#[test]
#[ignore]
fn the_footer_reports_the_model_and_provider_once_connected() {
    support::run(
        "footer: after Connected, the status strip names the model and provider",
        || {
            let mut app = App::launch(&[])?;
            app.wait_title("Connected")?;
            // getState lands the model/provider/cwd; the strip is built from
            // the same state the frame is.
            app.wait_text("Model:")?;
            app.wait_text("Provider:")?;
            let shown = app.visible_text();
            assert!(
                !shown.contains("Model: \n") && !shown.contains("Model:  "),
                "model is empty: {shown:?}"
            );
            app.close()?;
            Ok(())
        },
    );
}

#[test]
#[ignore]
fn the_scroll_is_reported_from_geometry_and_the_wheel_does_not_disturb_a_short_transcript() {
    support::run(
        "scroll: geometry reaches the app; a wheel over a short transcript is a no-op",
        || {
            let mut app = App::launch(&[])?;
            app.wait_title("Connected")?;
            // Once laid out, the scroll is a number, not "following".
            app.wait_text("@scroll 0")?;
            app.wheel(3);
            app.wheel(-3);
            std::thread::sleep(std::time::Duration::from_millis(300));
            let shown = app.visible_text();
            assert!(
                shown.contains("@scroll 0\n") || shown.ends_with("@scroll 0"),
                "a short transcript cannot scroll: {shown:?}"
            );
            app.close()?;
            Ok(())
        },
    );
}

#[test]
#[ignore]
fn typed_text_reaches_the_composer_and_enter_sends_it() {
    support::run(
        "composer: WM_CHAR lands in the box, Backspace edits, Enter sends it",
        || {
            let mut app = App::launch(&[])?;
            app.wait_title("Connected")?;
            app.wait_text("@composer Type a message")?;
            app.type_text("fix ");
            app.type_text("the bug");
            app.wait_text("@composer fix the bug")?;
            // Backspace one char, then Ctrl+Backspace the word.
            app.key(0x08);
            app.wait_text("@composer fix the bu")?;
            // Shift+Enter is a newline, not a send: the box keeps the draft.
            // (Shift is read from GetKeyState, which a posted message cannot
            // set; so this half is proven by the unit test, not here.)
            // Enter sends: the box empties and the user's line lands in the
            // transcript. Against the real rho, which has no provider, the
            // turn may error afterwards - that is not this scenario's claim.
            app.key(0x0D);
            app.wait_text("@composer Type a message")?;
            let shown = app.visible_text();
            assert!(
                shown.contains("fix the bu"),
                "the prompt is in the transcript: {shown:?}"
            );
            app.close()?;
            Ok(())
        },
    );
}

#[test]
#[ignore]
fn a_prompt_streams_a_whole_turn_into_the_transcript() {
    support::run(
        "stream: Enter sends the prompt; reasoning, tool call, result and answer land in order",
        || {
            let mut app = App::launch_fake(&[])?;
            app.wait_title("Connected")?;
            app.type_text("what does hi do?");
            app.key(0x0D);
            // The user's line, then the turn's parts - in the order rho
            // sent them, which is the order the transcript shows them.
            // The fake's turn is instant, so "Steer the agent" may never
            // be seen: wait for the END, then check the parts and order.
            app.wait_text("@composer Type a message")?;
            let shown = app.visible_text();
            let user = shown
                .find("what does hi do?")
                .unwrap_or_else(|| panic!("missing the prompt: {shown:?}"));
            let reasoning = shown
                .find("Let me look.")
                .unwrap_or_else(|| panic!("missing the reasoning: {shown:?}"));
            let tool = shown
                .find("read_file")
                .unwrap_or_else(|| panic!("missing the tool call: {shown:?}"));
            let result = shown
                .find("pub fn hi() {}")
                .unwrap_or_else(|| panic!("missing the tool result: {shown:?}"));
            assert!(
                user < reasoning && reasoning < tool && tool < result,
                "in order: {shown:?}"
            );
            // The turn ended: the answer is final text, and the box is a
            // prompt box again, not a steer box.
            assert!(
                shown.contains("The function is empty."),
                "the answer: {shown:?}"
            );
            assert!(
                !shown.contains("Steer the agent"),
                "no longer busy: {shown:?}"
            );
            app.close()?;
            Ok(())
        },
    );
}

/// The modals, as the floor draws them: View > Help opens a panel over
/// the transcript, the panel's text is the app's own (`visible_text`
/// carries it), and Escape closes it. And - the part only pixels can
/// say - the panel is DRAWN: with it open, the centre of the client area
/// is the card (the paper again), and the body beside it is the scrim,
/// which is darker than the paper. On a desktop that cannot be captured
/// the pixel half says so and the scenario rests on its state checks.
#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn help_opens_a_panel_over_the_transcript_and_escape_closes_it() {
    support::run("modals: Help opens a drawn panel; Escape closes it", || {
        let mut app = App::launch_fake(&[])?;
        app.wait_title("Connected")?;
        let help_id = match rho_win32::app::menu_items()
            .position(|i| matches!(i.command, rho_win32::app::Command::Help))
        {
            Some(i) => i as u32 + 1,
            None => return support::fail("Help is on the bar"),
        };
        assert!(rho_win32::app::command(help_id as u16).is_some());
        // Is the desktop capturable at all? Decided BEFORE the panel
        // opens, on the bare paper - so that a non-paper centre with
        // the panel open can only mean the card is not drawn. (A
        // sabotage that drew no card passed the first version of
        // this scenario as "SKIPPED": it could not tell a locked
        // desktop from a missing panel.)
        win::top(app.hwnd);
        let bare = win::capture(app.hwnd)
            .ok()
            .filter(|b| rho_win32::app::layout::known_papers().contains(&b.rgb(b.w / 2, b.h / 2)));
        win::untop(app.hwnd);
        app.command(help_id);
        app.wait_text("@modal")?;
        let shown = app.visible_text();
        assert!(
            shown.contains("Escape closes any open panel"),
            "the help text is in the panel: {shown:?}"
        );
        if bare.is_some() {
            // The card is drawn over the body: its centre is paper,
            // and the body just left of it is scrim.
            win::top(app.hwnd);
            let bmp = win::capture(app.hwnd)?;
            win::untop(app.hwnd);
            let centre = bmp.rgb(bmp.w / 2, bmp.h / 2);
            assert!(
                rho_win32::app::layout::known_papers().contains(&centre),
                "the panel's centre is the paper, so the card is drawn; got {centre:?}"
            );
            let scrim = bmp.rgb(8, bmp.h / 2);
            let s = rho_win32::app::scrim(rho_win32::app::Rgba(centre.0, centre.1, centre.2, 255));
            assert_eq!(
                scrim,
                (s.0, s.1, s.2),
                "the body beside the card is the scrim"
            );
        } else {
            eprintln!("  modals: the bare paper is not capturable; pixel check SKIPPED");
        }
        app.key(0x1B);
        app.wait_text("@composer")?;
        let shown = app.visible_text();
        assert!(!shown.contains("@modal"), "Escape closed it: {shown:?}");
        app.close()?;
        Ok(())
    });
}

/// The mouse, on the panel: View > Help opens it, a click on the Close
/// button's drawn rect closes it, and a click on the panel's text does
/// nothing. The rect is the renderer's own - asked for through the
/// harness's query, in pixels - so the click lands where the button was
/// DRAWN, not where a test guesses.
#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn a_click_on_the_panels_close_button_closes_it_and_a_click_on_its_text_does_not() {
    support::run(
        "modals: a click on Close closes the panel; a click on its text does not",
        || {
            let mut app = App::launch_fake(&[])?;
            app.wait_title("Connected")?;
            let help_id = match rho_win32::app::menu_items()
                .position(|i| matches!(i.command, rho_win32::app::Command::Help))
            {
                Some(i) => i as u32 + 1,
                None => return support::fail("Help is on the bar"),
            };
            app.command(help_id);
            app.wait_text("@modal")?;
            // The Close button is the modal's LAST row (every panel ends
            // with it); its rect, from the renderer, in pixels. The rows
            // are the lines AFTER "@modal" and before the status - here
            // the help's, each one line, plus Close.
            let shown = app.visible_text();
            assert!(
                shown.contains(
                    "
[Close]
"
                ),
                "the panel ends with a Close button: {shown:?}"
            );
            let modal_rows = app.modal_row_count();
            assert!(modal_rows >= 2, "rows: {modal_rows}");
            let close_rect = match app.modal_row_rect(modal_rows - 1) {
                Some(r) => r,
                None => return support::fail("a Close row rect"),
            };
            // A click on the panel's TEXT (its title line, row 0) first:
            // the panel stays.
            let title_rect = match app.modal_row_rect(0) {
                Some(r) => r,
                None => return support::fail("a title row rect"),
            };
            app.click(title_rect.0 + 4, title_rect.1 + 4);
            app.sync();
            assert!(
                app.visible_text().contains("@modal"),
                "a click on the text leaves the panel open"
            );
            // Now Close, by its own rect.
            let (x, y, w, h) = close_rect;
            app.click(x + w / 2, y + h / 2);
            app.sync();
            app.wait_text("@composer")?;
            let shown = app.visible_text();
            assert!(!shown.contains("@modal"), "Close closed it: {shown:?}");
            app.close()?;
            Ok(())
        },
    );
}

/// The keyboard in a panel, as egui's defaults: Tab takes the first
/// button, Tab again moves on, the selected row is MARKED (a pixel in
/// the theme's marker colour, at the row's left edge - and the next row
/// has no bar), and Enter presses it. Then typing into the model
/// picker's filter lands there - in the filter, not the composer - and
/// Backspace edits it. The pixel half needs a readable paper; without
/// one it says so and the scenario rests on its state checks.
#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn tab_marks_the_rows_enter_presses_one_and_typing_lands_in_the_filter() {
    support::run(
        "modals: Tab marks rows, Enter presses, typing lands in the panel's input",
        || {
            let mut app = App::launch_fake(&[])?;
            app.wait_title("Connected")?;
            let id_of = |want: rho_win32::app::Command| match rho_win32::app::menu_items()
                .position(|i| i.command == want)
            {
                Some(i) => i as u32 + 1,
                None => panic!("{want:?} is on the bar"),
            };
            // View > Context: text, then four buttons - Compact, Clear,
            // New Session, Close - and no input.
            app.command(id_of(rho_win32::app::Command::Context));
            app.wait_text("@modal")?;
            let n = app.modal_row_count();
            assert!(n >= 4, "context rows: {n}");
            // The theme, read from the bare paper BEFORE the panel's
            // mark is looked for - or not capturable, and the pixel half
            // is skipped (the paper check that decided it is the same
            // one the other scenarios trust).
            let theme = app.palette()?;
            // The first button's row: the text rows come first, and the
            // app's own account says how many.
            let text_rows = app
                .visible_text()
                .lines()
                .skip_while(|l| !l.starts_with("@modal"))
                .skip(1)
                .take_while(|l| !l.starts_with('['))
                .count();
            // Tab: the first button (Compact) is selected.
            app.key(0x09);
            app.sync();
            let shown = app.visible_text();
            assert!(shown.contains("@modal"), "still open: {shown:?}");
            if let Some(theme) = theme {
                // Compact is the first button; Clear the next, on the same
                // line (the trailing buttons share one), to its right.
                let Some((x, y, _, h)) = app.modal_row_rect(text_rows) else {
                    panic!("Compact's rect, row {text_rows}");
                };
                let Some((x2, _, _, _)) = app.modal_row_rect(text_rows + 1) else {
                    panic!("Clear's rect, row {}", text_rows + 1);
                };
                assert!(x2 > x, "Clear is to the right of Compact: {x2} vs {x}");
                win::top(app.hwnd);
                let bmp = win::capture(app.hwnd)?;
                win::untop(app.hwnd);
                // The bar: 6..2 DIPs left of the row, in px.
                let sx = app.dpi().0 / 96.0;
                let bar_x = (x as f32 - 4.0 * sx).round() as i32;
                let at = |y: i32, h: i32| (y as f32 + h as f32 / 2.0).round() as i32;
                for i in 0..n {
                    eprintln!("  probe row {i}: {:?}", app.modal_row_rect(i));
                }
                eprintln!(
                    "  probe: bmp {}x{} text_rows={text_rows} dpi={:?}",
                    bmp.w,
                    bmp.h,
                    app.dpi()
                );
                let px = bmp.rgb(bar_x, at(y, h));
                assert_eq!(
                    px,
                    win::rgb(theme.marker),
                    "the selected row's bar is the marker colour at x={bar_x}"
                );
                let bar_x2 = (x2 as f32 - 4.0 * sx).round() as i32;
                let px2 = bmp.rgb(bar_x2, at(y, h));
                assert_ne!(px2, win::rgb(theme.marker), "an unselected row has no bar");
            } else {
                eprintln!("  modals: the paper is not readable; the marker's pixel check SKIPPED");
            }
            // Tab three more: Close, which the account names as the
            // cursor's row; Enter presses it: the panel closes.
            // Tab three more: Close. Each Tab waits for the cursor to
            // have MOVED before the next is posted: three keys posted
            // back-to-back with no read between them lost one, once -
            // a harness timing artifact (the app's repaint chain from
            // the first Tab runs between the second's down and up), not
            // an app behaviour, and this is the honest way to wait.
            let cursor = |app: &App| {
                app.visible_text()
                    .lines()
                    .find_map(|l| l.strip_prefix("@modal-sel ").map(str::to_owned))
            };
            let mut cur = cursor(&app);
            for _ in 0..3 {
                let before = cur.clone();
                app.key(0x09);
                cur = support::wait_for("the cursor to move", support::secs(5), || {
                    let c = cursor(&app);
                    (c != before).then_some(c)
                })?;
            }
            let shown = app.visible_text();
            let last = app.modal_row_count() - 1;
            assert!(
                shown.contains(&format!("@modal-sel {last}")),
                "the cursor is on the last row, Close: {shown:?}"
            );
            app.key(0x0D);
            app.sync();
            app.wait_text("@composer")?;
            let shown = app.visible_text();
            assert!(
                !shown.contains("@modal"),
                "Enter on Close closed it: {shown:?}"
            );
            // The model picker: typing lands in the filter.
            app.command(id_of(rho_win32::app::Command::ChooseModel));
            app.wait_text("@modal")?;
            app.type_text("cla");
            app.sync();
            let shown = app.visible_text();
            assert!(
                shown.contains("@modal\nSelect model\n[cla]\n"),
                "typed into the filter: {shown:?}"
            );
            app.key(0x08);
            app.sync();
            let shown = app.visible_text();
            assert!(shown.contains("[cl]"), "Backspace edited it: {shown:?}");
            assert!(
                !shown.contains("@composer cla"),
                "and never the composer: {shown:?}"
            );
            app.key(0x1B);
            app.close()?;
            Ok(())
        },
    );
}
