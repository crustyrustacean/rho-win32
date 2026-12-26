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
use support::win;

/// The harness testing itself, on THIS app: the capture is the client
/// area at the client's size, the paper is a palette colour, and the
/// window has painted FROM STATE - its title has left the bootstrap
/// caption. A launch bug would fail every scenario; this one fails
/// first, and says so.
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
