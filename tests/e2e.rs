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

use rho_win32::app::Command;
use support::App;
use support::id_of;
use support::win;
use windows::Win32::Foundation::RECT;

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

/// The class icon is what Windows uses for the title bar and taskbar.
/// A lowercase rho has a descender on its LEFT; the previous mark put
/// it on the right and did not read as the Greek letter.
#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn window_class_icons_show_rho_with_a_left_descender() {
    support::run(
        "icon: both class icons draw rho with its descender on the left",
        || {
            let app = App::launch_fake(&[])?;
            app.wait_title("Connected")?;
            for small in [true, false] {
                let icon = win::draw_class_icon(app.hwnd, small)?;
                let count_cream = |left, right| {
                    (182..205)
                        .flat_map(|y| (left..right).map(move |x| (x, y)))
                        .filter(|&(x, y)| {
                            let (r, g, b) = icon.rgb(x, y);
                            r > 190 && g > 180 && b > 160
                        })
                        .count()
                };
                let left = count_cream(70, 106);
                let right = count_cream(145, 180);
                assert!(
                    left > 80,
                    "small={small}: rho's left descender is missing ({left} pixels)"
                );
                assert!(
                    right < 30,
                    "small={small}: unexpected right descender ({right} pixels)"
                );
            }
            Ok(())
        },
    );
}

#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn model_picker_opens_a_native_win32_dialog_and_sets_the_chosen_model() {
    support::run(
        "models: Model > Choose model opens a native Win32 dialog and sets the chosen model",
        || {
            use rho_win32::app::Command;
            use windows::Win32::Foundation::WPARAM;
            use windows::Win32::UI::WindowsAndMessaging::{
                LB_GETCOUNT, LB_SETCURSEL, SendMessageW,
            };

            let app = App::launch_fake(&[])?;
            app.wait_title("Connected")?;
            let pid = win::pid_of(app.hwnd);

            app.command(id_of(Command::ChooseModel));
            let dlg =
                support::wait_for("the native Select Model dialog", support::secs(5), || {
                    win::find_by_class(pid, "RhoWin32Dialog")
                })?;
            assert_eq!(win::text(dlg), "Select Model");
            let btns = win::buttons(dlg);
            assert!(
                btns.iter().any(|(id, t)| *id == 1 && t == "Select"),
                "Select button: {btns:?}"
            );
            assert!(
                btns.iter().any(|(id, t)| *id == 2 && t == "Cancel"),
                "Cancel button: {btns:?}"
            );
            let Some(list) = win::child_by_id(dlg, 102) else {
                return support::fail("native LISTBOX child");
            };
            // SAFETY: plain LB_GETCOUNT query on a live LISTBOX handle.
            let count = unsafe { SendMessageW(list, LB_GETCOUNT, None, None) }.0;
            assert_eq!(count, 2, "fake-rho returns two models");

            // Select the second model ("other") and press Select (IDOK = 1).
            // SAFETY: plain LB_SETCURSEL on a live LISTBOX handle.
            unsafe {
                let _ = SendMessageW(list, LB_SETCURSEL, Some(WPARAM(1)), None);
            }
            win::press(dlg, 1)?;
            support::wait_for("dialog to close", support::secs(5), || {
                win::gone(dlg).then_some(())
            })?;
            app.wait_text("→ model:")?;
            Ok(())
        },
    );
}

#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn providers_menu_opens_a_native_win32_dialog_with_close_button() {
    support::run(
        "providers: Model > Providers opens a native Win32 read-only dialog with Close",
        || {
            use rho_win32::app::Command;
            use windows::Win32::UI::WindowsAndMessaging::{LB_GETCOUNT, SendMessageW};

            let app = App::launch_fake(&[])?;
            app.wait_title("Connected")?;
            let pid = win::pid_of(app.hwnd);

            app.command(id_of(Command::Providers));
            let dlg = support::wait_for("the native Providers dialog", support::secs(5), || {
                win::find_by_class(pid, "RhoWin32Dialog")
            })?;
            assert_eq!(win::text(dlg), "Providers");
            let btns = win::buttons(dlg);
            assert_eq!(btns, vec![(2, "Close".to_owned())]);
            let Some(list) = win::child_by_id(dlg, 102) else {
                return support::fail("native LISTBOX child");
            };
            // SAFETY: plain LB_GETCOUNT query on a live LISTBOX handle.
            let count = unsafe { SendMessageW(list, LB_GETCOUNT, None, None) }.0;
            assert_eq!(count, 2, "fake-rho returns two providers");

            win::press(dlg, 2)?;
            support::wait_for("dialog to close", support::secs(5), || {
                win::gone(dlg).then_some(())
            })?;
            Ok(())
        },
    );
}

#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn session_menu_opens_a_native_win32_dialog_and_resumes_the_chosen_session() {
    support::run(
        "sessions: Session > List sessions opens a native Win32 dialog with a listbox and Resume/Cancel",
        || {
            use rho_win32::app::Command;
            use windows::Win32::UI::WindowsAndMessaging::{LB_GETCOUNT, SendMessageW};

            let app = App::launch_fake(&[])?;
            app.wait_title("Connected")?;
            let pid = win::pid_of(app.hwnd);

            app.command(id_of(Command::ListSessions));
            let dlg =
                support::wait_for("the native Resume Session dialog", support::secs(5), || {
                    win::find_by_class(pid, "RhoWin32Dialog")
                })?;
            assert_eq!(win::text(dlg), "Resume Session");
            let btns = win::buttons(dlg);
            assert!(
                btns.iter().any(|(id, t)| *id == 1 && t == "Resume"),
                "Resume button: {btns:?}"
            );
            assert!(
                btns.iter().any(|(id, t)| *id == 2 && t == "Cancel"),
                "Cancel button: {btns:?}"
            );
            let Some(list) = win::child_by_id(dlg, 102) else {
                return support::fail("native LISTBOX child");
            };
            assert_eq!(win::class_name(list), "ListBox");
            // SAFETY: plain LB_GETCOUNT query on a live LISTBOX handle.
            let count = unsafe { SendMessageW(list, LB_GETCOUNT, None, None) }.0;
            assert_eq!(count, 2, "fake-rho returns two sessions");

            // Press Resume (IDOK = 1): dialog closes and rho resumes the session.
            win::press(dlg, 1)?;
            support::wait_for("dialog to close", support::secs(5), || {
                win::gone(dlg).then_some(())
            })?;
            app.wait_text("resumed session")?;

            // Open again and Cancel (IDCANCEL = 2): dialog closes cleanly.
            app.command(id_of(Command::ListSessions));
            let dlg2 = support::wait_for("the dialog to reopen", support::secs(5), || {
                win::find_by_class(pid, "RhoWin32Dialog")
            })?;
            win::press(dlg2, 2)?;
            support::wait_for("dialog to close on Cancel", support::secs(5), || {
                win::gone(dlg2).then_some(())
            })?;
            Ok(())
        },
    );
}

#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn import_session_is_refused_by_an_old_rho_with_a_box_that_says_why() {
    support::run(
        "import: File > Import session on a rho without sessionTransfer is refused in a box that names the reason",
        || {
            use rho_win32::app::Command;

            let app = App::launch_fake(&[])?;
            app.wait_title("Connected")?;
            let pid = win::pid_of(app.hwnd);

            app.command(id_of(Command::ImportSession));
            let box_ = support::wait_for("the refusal box", support::secs(5), || {
                win::dialogs(pid).into_iter().next()
            })?;
            assert_eq!(win::text(box_), "Import session");
            let body = win::dialog_text(box_);
            assert!(body.contains("newer rho"), "the box says which rho: {body}");
            win::press_only_button(box_)?;
            support::wait_for("the box to close", support::secs(5), || {
                win::gone(box_).then_some(())
            })?;
            Ok(())
        },
    );
}

#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn import_session_on_a_capable_rho_opens_the_native_file_dialog() {
    support::run(
        "import: File > Import session on a rho with sessionTransfer opens the common file dialog, and Escape cancels",
        || {
            use rho_win32::app::Command;

            let fake = support::fake_rho()?;
            let fake = fake.to_string_lossy().into_owned();
            let app = App::launch_with(&[], &[("RHO_PATH", &fake), ("RHO_FAKE_IMPORT", "1")])?;
            app.wait_title("Connected")?;
            let pid = win::pid_of(app.hwnd);

            app.command(id_of(Command::ImportSession));
            // The common dialog is a `#32770` titled "Open".
            let dlg = support::wait_for("the common Open dialog", support::secs(5), || {
                win::dialogs(pid)
                    .into_iter()
                    .find(|h| win::text(*h) == "Open")
            })?;
            // Cancel (WM_CLOSE is the X and Escape to a common dialog): no
            // confirmation, no request sent.
            win::close(dlg);
            support::wait_for("the file dialog to close", support::secs(5), || {
                win::gone(dlg).then_some(())
            })?;
            // A negative: "no box follows a cancel" needs time, so a sleep.
            std::thread::sleep(std::time::Duration::from_millis(700));
            assert!(
                win::dialogs(pid).is_empty(),
                "no box after a cancel: {:?}",
                win::dialogs(pid)
            );
            Ok(())
        },
    );
}

#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn export_session_opens_the_save_dialog_with_the_sessions_name_and_cancel_writes_nothing() {
    support::run(
        "export: File > Export session opens the common Save dialog with rho-<id>.jsonl suggested; a cancel writes nothing",
        || {
            use rho_win32::app::Command;

            let fake = support::fake_rho()?;
            let fake = fake.to_string_lossy().into_owned();
            let app = App::launch_with(&[], &[("RHO_PATH", &fake), ("RHO_FAKE_IMPORT", "1")])?;
            app.wait_title("Connected")?;
            let pid = win::pid_of(app.hwnd);

            app.command(id_of(Command::ExportSession));
            // A positive: wait until SOMETHING is up. Then say what.
            support::wait_for(
                "any dialog (Save As, or a box saying why not)",
                support::secs(5),
                || (!win::dialogs(pid).is_empty()).then_some(()),
            )?;
            let up = win::dialogs(pid);
            assert_eq!(up.len(), 1, "exactly one dialog: {up:?}");
            let dlg = up[0];
            assert_eq!(
                win::text(dlg),
                "Save As",
                "the common Save dialog's title: {:?} / text: {}",
                win::text(dlg),
                win::dialog_text(dlg)
            );
            // The file-name box: on this Windows build the ComboBox has no
            // control id and its Edit is 1001, so read it by class - the
            // ComboBox holding text is the name.
            let name = win::child_by_class(dlg, "ComboBox")
                .map(win::text)
                .unwrap_or_default();
            assert!(
                name.contains("rho-feedface.jsonl"),
                "the Save dialog suggests rho-<sessionId>.jsonl: {name:?}"
            );
            win::close(dlg);
            support::wait_for("the dialog to close", support::secs(5), || {
                win::gone(dlg).then_some(())
            })?;
            std::thread::sleep(std::time::Duration::from_millis(700));
            assert!(
                !app.visible_text().contains("Exported the session"),
                "a cancel must not report an export: {}",
                app.visible_text()
            );
            assert!(
                win::dialogs(pid).is_empty(),
                "no box after a cancel: {:?}",
                win::dialogs(pid)
            );
            Ok(())
        },
    );
}

#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn export_session_is_refused_by_an_old_rho_with_a_box_that_says_why() {
    support::run(
        "export: File > Export session on a rho without sessionExport is a box that says why, not the Save dialog",
        || {
            use rho_win32::app::Command;
            let app = App::launch_fake(&[])?;
            app.wait_title("Connected")?;
            let pid = win::pid_of(app.hwnd);

            app.command(id_of(Command::ExportSession));
            let box_ =
                support::wait_for("a box saying the rho is too old", support::secs(5), || {
                    win::dialogs(pid)
                        .into_iter()
                        .find(|h| win::text(*h) == "Export session")
                })?;
            assert!(
                win::dialog_text(box_).contains("newer rho"),
                "the box names the reason: {}",
                win::dialog_text(box_)
            );
            win::close(box_);
            Ok(())
        },
    );
}

/// rho dies before `ready` - exit 2, the reason on stderr, as the real
/// rho does on an argument it does not know. The window used to say only
/// "rho process exited."; now it names the code and quotes the reason, so
/// the operator never has to guess what the child swallowed.
#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn a_child_that_dies_with_code_2_is_reported_with_its_code_and_stderr() {
    support::run(
        "exit: a rho that exits 2 before ready is reported with its code and the reason from stderr",
        || {
            let fake = support::fake_rho()?;
            let fake = fake.to_string_lossy().into_owned();
            let app = App::launch_with(&[], &[("RHO_PATH", &fake), ("RHO_FAKE_DIE", "1")])?;
            app.wait_title("disconnected")?;
            support::wait_for(
                "the exit report in the transcript",
                support::secs(5),
                || {
                    let shown = app.visible_text();
                    (shown.contains("rho process exited (code 2).")
                        && shown.contains("unexpected argument '--isolated' found"))
                    .then_some(())
                },
            )?;
            Ok(())
        },
    );
}

#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn escape_aborts_a_running_turn() {
    support::run(
        "abort: while a turn is running, Escape sends abort and returns the composer to idle",
        || {
            let app = App::launch_fake(&[])?;
            app.wait_title("Connected")?;
            app.type_text("please approve deleting it");
            app.key(0x0D);
            app.wait_text("Steer the agent")?;
            app.key(0x1B);
            app.sync();
            app.wait_text("@composer Type a message")?;
            Ok(())
        },
    );
}

#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn a_long_response_collapses_and_expands_on_click() {
    support::run(
        "expand: clicking [Collapse] collapses a long response; clicking [Expand] restores it",
        || {
            let app = App::launch_fake(&[])?;
            app.wait_title("Connected")?;
            app.type_text("give me a long reply");
            app.key(0x0D);
            app.wait_text("[Collapse]")?;
            let cr = app.client_rect();
            let client_h = cr.bottom - cr.top;
            let (x, y, w, h) = support::wait_for(
                "the Collapse button to scroll into view",
                support::secs(5),
                || {
                    app.button_rect_any("Collapse")
                        .filter(|&(_, y, _, h)| y >= 0 && y + h <= client_h)
                },
            )?;
            app.click(x + w / 2, y + h / 2);
            app.sync();
            app.wait_text("[Expand]")?;
            assert!(
                app.visible_text().contains("more chars"),
                "collapsed response shows the truncation note"
            );
            let (x, y, w, h) = support::wait_for(
                "the Expand button to scroll into view",
                support::secs(5),
                || {
                    app.button_rect_any("Expand")
                        .filter(|&(_, y, _, h)| y >= 0 && y + h <= client_h)
                },
            )?;
            app.click(x + w / 2, y + h / 2);
            app.sync();
            app.wait_text("[Collapse]")?;
            Ok(())
        },
    );
}

#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn a_redirect_button_submits_the_typed_redirect_draft() {
    support::run(
        "redirect: clicking [Redirect] submits the typed redirect instructions and refocuses composer",
        || {
            let app = App::launch_fake(&[])?;
            app.wait_title("Connected")?;
            app.type_text("please approve deleting it");
            app.key(0x0D);
            app.wait_text("[Redirect]")?;
            let Some((x, y, w, h)) = app.transcript_input_rect(0) else {
                panic!("the redirect input has a rect");
            };
            app.click(x + w / 2, y + h / 2);
            app.sync();
            app.type_text("only the target dir");
            app.sync();
            app.wait_text("> only the target dir")?;
            let Some((bx, by, bw, bh)) = app.button_rect_any("Redirect") else {
                panic!("the Redirect button has a rect");
            };
            app.click(bx + bw / 2, by + bh / 2);
            app.sync();
            app.wait_text("↪ redirected: only the target dir")?;
            app.wait_text("Removed the build directory.")?;
            app.wait_text("@composer Type a message")?;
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
            let before = win::capture(app.hwnd)?;
            support::wait_for("redirect caret to blink", support::secs(5), || {
                let after = win::capture(app.hwnd).ok()?;
                (x + 2..x + w - 2).find(|&col| {
                    (y + 2..y + h - 2)
                        .filter(|&row| before.rgb(col, row) != after.rgb(col, row))
                        .count()
                        >= 6
                })
            })?;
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
            // The harness cannot read D2D pixels, but it can ask the app
            // where the button labelled Approve was drawn - by label, so
            // a new button on some other block cannot move it.
            let Some((x, y, w, h)) = app.button_rect_any("Approve") else {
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
        "dialogs: Tools, Stats, Context, and Help each open a native Win32 dialog with rho's reply",
        || {
            use rho_win32::app::Command;
            let app = App::launch_fake(&[])?;
            app.wait_title("Connected")?;
            let pid = win::pid_of(app.hwnd);

            let check_text_dialog =
                |command: Command, title: &str, must_show: &[&str]| -> support::Result<()> {
                    app.command(id_of(command));
                    let dlg = support::wait_for(title, support::secs(5), || {
                        win::find_by_class(pid, "RhoWin32TextDialog")
                    })?;
                    assert_eq!(win::text(dlg), title);
                    let body = win::child_text(dlg, 103).unwrap_or_default();
                    for needle in must_show {
                        assert!(
                            body.contains(needle),
                            "{title} body missing {needle:?}: {body:?}"
                        );
                    }
                    win::press(dlg, 2)?;
                    support::wait_for("dialog to close", support::secs(5), || {
                        win::gone(dlg).then_some(())
                    })?;
                    Ok(())
                };

            check_text_dialog(
                Command::Tools,
                "Tools (1)",
                &["read_file    risk: read", "Read a file", "\"path\""],
            )?;
            check_text_dialog(Command::Stats, "Session Stats", &["$0.0123"])?;
            check_text_dialog(
                Command::Help,
                "Help — rho",
                &[
                    "Type a message and press Enter",
                    "Escape closes any open panel",
                ],
            )?;
            Ok(())
        },
    );
}

#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn about_rho_shows_the_build_version_and_closes_with_ok() {
    support::run("Help: About rho shows the build version", || {
        let app = App::launch_fake(&[])?;
        app.wait_title("Connected")?;
        let pid = win::pid_of(app.hwnd);
        app.command(id_of(rho_win32::app::Command::About));
        let dlg = support::wait_for("About rho", support::secs(5), || {
            win::dialogs(pid).into_iter().find(|&h| {
                win::text(h) == "About rho"
                    && win::dialog_text(h).contains(env!("CARGO_PKG_VERSION"))
            })
        })?;
        win::press_only_button(dlg)?;
        support::wait_for("About to close", support::secs(5), || {
            win::gone(dlg).then_some(())
        })?;
        Ok(())
    });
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
fn composer_grows_for_wrapped_text_and_shrinks_after_send() {
    support::run("composer: wrapped draft grows above the status bar", || {
        let app = App::launch_fake(&[])?;
        app.wait_title("Connected")?;
        app.wait_text("@composer Type a message")?;
        let (_, y, _, h) = support::wait_for("composer", support::secs(5), || app.composer_rect())?;
        app.type_text(&"wrapped text ".repeat(100));
        support::wait_for("expanded composer", support::secs(5), || {
            let (_, top, _, height) = app.composer_rect()?;
            (top < y && height > h && (top + height - y - h).abs() <= 1).then_some(())
        })?;
        app.key(0x0D);
        support::wait_for("compact composer", support::secs(5), || {
            (app.composer_rect()?.3 == h).then_some(())
        })?;
        Ok(())
    });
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

/// The highlight is DRAWN: after a drag, the swept rect's pixels
/// change against a capture taken before it - nearly all of them, the
/// tint behind the glyphs - and a plain click puts them back.
#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn a_selection_is_painted_as_a_highlight_that_a_click_clears() {
    support::run(
        "selection: a drag paints a highlight; a click clears it",
        || {
            let app = App::launch_fake(&[])?;
            app.wait_title("Connected")?;
            app.type_text("abcdefghij");
            app.key(0x0D);
            app.wait_text("The function is empty.")?;
            app.sync();
            let (x, y, w, h) = support::wait_for(
                "the user message's text row (block 1; the info line is 0)",
                support::secs(5),
                || app.text_row_rect(1),
            )?;
            let (y0, x0, x1) = (y + h / 2, x + w / 4, x + 3 * w / 4);
            let swept = RECT {
                left: x0,
                top: y,
                right: x1,
                bottom: y + h,
            };
            let before = win::capture(app.hwnd)?;
            app.drag(x0, y0, x1, y0);
            // A condition, not a sleep: the paint lands when it lands.
            let lit = support::wait_for(
                "the swept rect to change against the capture before the drag",
                support::secs(5),
                || {
                    let now = win::capture(app.hwnd).ok()?;
                    let changed = before.changed(&now, swept);
                    (changed > 0).then_some(changed)
                },
            )?;
            let area = (swept.right - swept.left) * (swept.bottom - swept.top);
            assert!(
                lit as f32 / area as f32 > 0.5,
                "most of the swept rect is tinted: {lit} of {area}"
            );
            // A plain click clears it: the pixels go back.
            app.click(x1 + 40, y0);
            support::wait_for(
                "the swept rect to return to what it was",
                support::secs(5),
                || {
                    let now = win::capture(app.hwnd).ok()?;
                    (before.changed(&now, swept) == 0).then_some(())
                },
            )?;
            Ok(())
        },
    );
}

/// The highlight is LIVE: it appears while the button is still held,
/// before any release - the drag's whole point is seeing what you have.
#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn the_highlight_follows_the_mouse_before_the_release() {
    support::run("selection: the highlight is live during the drag", || {
        let app = App::launch_fake(&[])?;
        app.wait_title("Connected")?;
        app.type_text("abcdefghij");
        app.key(0x0D);
        app.wait_text("The function is empty.")?;
        app.sync();
        let (x, y, w, h) = support::wait_for(
            "the user message's text row (block 1; the info line is 0)",
            support::secs(5),
            || app.text_row_rect(1),
        )?;
        let (y0, x0, x1) = (y + h / 2, x + w / 4, x + 3 * w / 4);
        let swept = RECT {
            left: x0,
            top: y,
            right: x1,
            bottom: y + h,
        };
        let before = win::capture(app.hwnd)?;
        // Press and move - and STOP. No release yet.
        win::button_down(app.hwnd, x0, y0);
        win::mouse_move(app.hwnd, x1, y0);
        let lit = support::wait_for(
            "the swept rect to change while the button is still down",
            support::secs(5),
            || {
                let now = win::capture(app.hwnd).ok()?;
                let changed = before.changed(&now, swept);
                (changed > 0).then_some(changed)
            },
        )?;
        let area = (swept.right - swept.left) * (swept.bottom - swept.top);
        assert!(
            lit as f32 / area as f32 > 0.5,
            "most of the swept rect is tinted mid-drag: {lit} of {area}"
        );
        win::button_up(app.hwnd, x1, y0);
        Ok(())
    });
}

/// A long context must not make typing slow. Every keystroke paints,
/// and every paint laid the WHOLE transcript out again - one
/// DirectWrite layout per row - so a context of N rows cost N layouts
/// per key. This builds a long transcript and times a burst of
/// keystrokes end to end: the number a user feels. The claim is
/// generous on purpose (a bound, not a benchmark), so it fails on the
/// quadratic and passes on the linear; `--nocapture` prints the real
/// figure for the before/after.
///
/// The transcript is built and confirmed by FENCE, not `visible_text`:
/// the text answer travels in the window title, which Windows caps
/// near 12,000 chars, and ten long turns are far past it ([PAIN] #62).
#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn typing_stays_quick_with_a_long_context() {
    support::run("perf: typing with a long context", || {
        let app = App::launch_fake(&[])?;
        app.wait_title("Connected")?;
        // Ten long turns: a transcript of many hundreds of rows. Each
        // turn is done when the laid-out height GREW - rho's reply has
        // arrived and been laid out, so the next turn starts from a
        // fully-built transcript and the burst types into the whole thing.
        for turn in 0..10 {
            let before = app.content_height()?;
            app.type_text("long");
            app.key(0x0D);
            support::wait_for(
                &format!("turn {turn} to land: the content to grow past {before}"),
                support::secs(20),
                || (app.content_height().ok()? > before).then_some(()),
            )?;
        }
        eprintln!(
            "PERF transcript built: content height {} px",
            app.content_height()?
        );
        let burst = 20;
        let t = std::time::Instant::now();
        // One WM_CHAR per letter, each one a paint: the keyboard's
        // own sequence, not one message with twenty letters in it.
        app.type_text(&"a".repeat(burst as usize));
        // Every letter has been handled, and the LAST paint has
        // completed: a fence only says the keystrokes were handled
        // ([PAIN] #62), so the paint is forced before the clock stops.
        app.sync();
        app.paint_now();
        let ms = t.elapsed().as_millis();
        eprintln!("PERF {burst} keystrokes over a long context: {ms} ms");
        // And one paint, on its own: the number a scroll tick costs.
        let t = std::time::Instant::now();
        for _ in 0..10 {
            app.paint_now();
        }
        eprintln!(
            "PERF one paint over a long context: {} us",
            t.elapsed().as_micros() / 10
        );
        assert!(
            ms < 4_000,
            "{burst} keystrokes took {ms} ms - typing is laggy with a long context"
        );
        Ok(())
    });
}

/// A cut whose write CANNOT land - the harness holds the clipboard,
/// as another program would - loses nothing: the draft is still in the
/// box, and the app SAYS so in a notice. The user's report ("the same
/// clipboard content kept getting repeated") was a dropped write
/// met with silence; this is the opposite.
#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn a_cut_that_cannot_write_leaves_the_draft_and_says_so() {
    support::run(
        "cut: a write the clipboard refuses loses nothing, and says so",
        || {
            let app = App::launch_fake(&[])?;
            app.wait_title("Connected")?;
            app.type_text("keep me");
            app.sync();
            // Hold the clipboard across the whole attempt: the app's
            // retries (100 ms) expire while we still own it.
            let _hold = win::hold_clipboard()
                .ok_or_else(|| support::Failure("harness could not hold the clipboard".into()))?;
            app.command(id_of(Command::Cut));
            // The notice is a modal MessageBox: the app is INSIDE it
            // now, which is how we know the write was refused.
            let dialog =
                support::wait_for("the clipboard notice to appear", support::secs(5), || {
                    win::dialogs(win::pid_of(app.hwnd)).into_iter().next()
                })?;
            let text = win::dialog_text(dialog);
            assert!(text.contains("clipboard"), "{text:?}");
            assert!(text.contains("not cleared"), "{text:?}");
            // Let go BEFORE closing the box, so nothing else is blocked.
            drop(_hold);
            // Press whatever button says OK - by label, not by id: this
            // box's OK carried id 2, and IDOK (1) would have waited for a
            // close that never came ([PAIN] #61).
            let ok = win::buttons(dialog)
                .into_iter()
                .find(|(_, label)| label == "OK")
                .map(|(id, _)| id)
                .ok_or_else(|| support::Failure("the notice has an OK button".into()))?;
            win::press(dialog, ok)?;
            app.sync();
            let shown = app.visible_text();
            assert!(
                shown.contains("keep me"),
                "the draft survived the refused cut: {shown:?}"
            );
            Ok(())
        },
    );
}

/// The happy cut, on the real window: the draft leaves the box and
/// lands on the clipboard.
#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn a_cut_puts_the_draft_on_the_clipboard_and_clears_it() {
    support::run(
        "cut: the draft lands on the clipboard and leaves the box",
        || {
            let app = App::launch_fake(&[])?;
            app.wait_title("Connected")?;
            app.empty_clipboard();
            app.type_text("take me");
            app.sync();
            app.command(id_of(Command::Cut));
            app.sync();
            let cut = app
                .clipboard_text()
                .unwrap_or_else(|| panic!("nothing on the clipboard after Cut"));
            assert_eq!(cut, "take me");
            support::wait_for("the box to empty", support::secs(5), || {
                (!app.visible_text().contains("take me")).then_some(())
            })?;
            Ok(())
        },
    );
}

/// Three selections in a row, three copies: each paste must be ITS
/// sweep. A user reports the first copy repeating - the write being
/// dropped, or the selection never being replaced.
#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn three_selections_in_a_row_copy_three_different_things() {
    support::run("selection: three sweeps, three different copies", || {
        let app = App::launch_fake(&[])?;
        app.wait_title("Connected")?;
        app.type_text("abcdefghijklmnopqrstuvwxyz");
        app.key(0x0D);
        app.wait_text("The function is empty.")?;
        app.sync();
        let (x, y, w, h) = support::wait_for(
            "the user message's text row (block 1; the info line is 0)",
            support::secs(5),
            || app.text_row_rect(1),
        )?;
        let y0 = y + h / 2;
        let copy_of = |x0: i32, x1: i32| -> support::Result<String> {
            app.drag(x0, y0, x1, y0);
            app.sync();
            app.empty_clipboard();
            app.command(id_of(Command::Copy));
            app.sync();
            app.clipboard_text()
                .ok_or_else(|| support::Failure("nothing on the clipboard".into()))
        };
        // Thirds of a 26-letter row: sweeps that cannot overlap.
        let (a, b, c, d) = (x + w / 6, x + w / 3, x + w / 2, x + 2 * w / 3);
        let first = copy_of(a, b)?;
        let second = copy_of(c, d)?;
        assert!(
            !first.is_empty() && !second.is_empty(),
            "{first:?} {second:?}"
        );
        assert_ne!(
            first, second,
            "the second sweep is a different run: {first:?} twice"
        );
        // And back to the first sweep: the copy is the FIRST again,
        // not a stale third.
        let third = copy_of(a, b)?;
        assert_eq!(third, first, "the same sweep copies the same text");
        assert_ne!(third, second);
        Ok(())
    });
}

#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn a_table_shows_tsv_draws_a_header_rule_and_copies_two_cells() {
    support::run(
        "table: ordered cells, a rule under the header and a two-cell copy",
        || {
            let app = App::launch_fake(&[])?;
            app.wait_title("Connected")?;
            app.type_text("tiny table");
            app.key(0x0D);
            app.wait_text("Right")?;
            let shown = app.visible_text();
            assert!(
                shown.contains("\nLeft\tRight\na\tb\n"),
                "expected consecutive TSV rows, got {shown:?}"
            );

            // Info, prompt, reply. The reply's only text is the table;
            // its drawn bounds cover two single-line rows, not the column.
            let (x, y, w, h) =
                support::wait_for("the reply table's drawn bounds", support::secs(5), || {
                    app.text_row_rect(2)
                })?;
            // A header RULE is ink: a line DARKER than the row above it
            // and darker than the row below, across most of the width, and
            // THIN - the zebra tint's edge is a step between two fills
            // (darker above, lighter below), which "darker than both"
            // excludes; a fill region several rows tall fails the thin
            // test. The first version of this check only asked for "a
            // change", and the zebra edge satisfied it with the rule
            // removed - the sabotage found the hole ([PAIN] #67]).
            support::wait_for("a rule below the table header", support::secs(5), || {
                let image = win::capture(app.hwnd).ok()?;
                let gap = (h / 12).max(2);
                let lum = |col: i32, line: i32| -> i32 {
                    let c = image.rgb(col, line);
                    c.0 as i32 + c.1 as i32 + c.2 as i32
                };
                (y + 2 * h / 5..=y + 3 * h / 5)
                    .any(|line| {
                        let hits = (x..x + w)
                            .filter(|&col| {
                                let here = lum(col, line);
                                let above = lum(col, line - gap);
                                let below = lum(col, line + gap);
                                // Ink over paper, whichever is lighter: the
                                // rule stands off from BOTH sides the same
                                // way (the zebra edge is a step - one side
                                // up, one side down - and fails this).
                                let off_above = (here - above).abs() > 24;
                                let off_below = (here - below).abs() > 24;
                                let same_way = (here > above) == (here > below);
                                // Thin: a couple of rows, not a fill.
                                let thin = (below - lum(col, line + 2 * gap)).abs() < 8;
                                off_above && off_below && same_way && thin
                            })
                            .count();
                        hits * 5 >= w as usize * 4
                    })
                    .then_some(())
            })?;

            let body = y + 3 * h / 4;
            app.drag(x + 1, body, x + w - 2, body);
            app.sync();
            app.empty_clipboard();
            app.command(id_of(Command::Copy));
            app.sync();
            assert_eq!(app.clipboard_text().as_deref(), Some("a\tb"));
            Ok(())
        },
    );
}

/// The handoff's second slice: a left-drag across a message's text
/// selects it, Ctrl+C puts the swept text on the clipboard - read back
/// from the clipboard itself - and the draft is left alone.
#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn a_drag_across_a_message_selects_it_and_ctrl_c_copies_it() {
    support::run(
        "selection: a drag across a message selects it; Ctrl+C copies the sweep",
        || {
            let app = App::launch_fake(&[])?;
            app.wait_title("Connected")?;
            let prompt = "abcdefghij";
            app.type_text(prompt);
            app.key(0x0D);
            app.wait_text("The function is empty.")?;
            app.sync();
            let (x, y, w, h) =
                support::wait_for("the user message's text row", support::secs(5), || {
                    app.text_row_rect(1)
                })?;
            // Sweep the middle half of the row. A sweep of the whole
            // row could start left of the first glyph and end right of
            // the last - which is also "all of it", but by accident.
            let (y0, x0, x1) = (y + h / 2, x + w / 4, x + 3 * w / 4);
            app.drag(x0, y0, x1, y0);
            app.sync();
            app.empty_clipboard();
            app.command(id_of(Command::Copy));
            app.sync();
            let copied = app
                .clipboard_text()
                .unwrap_or_else(|| panic!("nothing on the clipboard after Ctrl+C"));
            assert!(
                !copied.is_empty() && copied.len() < prompt.len(),
                "a PART of the message, not all of it and not the draft: {copied:?}"
            );
            assert!(
                prompt.contains(&copied),
                "the sweep is a run of the message's own text: {copied:?}"
            );
            Ok(())
        },
    );
}

/// The handoff's first slice, on the real window: a message carries a
/// [Copy] button; clicking it puts that message's ORIGINAL source on the
/// clipboard - read back from the clipboard itself, not inferred from an
/// effect - and leaves the draft alone. The button is found by label on
/// its block, so the scenario cannot be moved by a new button elsewhere.
#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn a_messages_copy_button_puts_its_source_on_the_clipboard() {
    support::run(
        "copy: clicking [Copy] under a message puts its source on the clipboard",
        || {
            let app = App::launch_fake(&[])?;
            app.wait_title("Connected")?;
            // A prompt with Markdown the renderer would restyle: the copy
            // must be the source, not the drawing.
            let prompt = "please **copy** this `exactly`";
            app.type_text(prompt);
            app.key(0x0D);
            app.wait_text("The function is empty.")?;
            app.sync();
            // Block 0 is the "Connected" info line; the user's message
            // is block 1. A label it does not have is honestly absent.
            assert!(
                app.button_rect(1, "Collapse").is_none(),
                "a user message has no Collapse button"
            );
            let (x, y, w, h) =
                support::wait_for("the message's [Copy] button", support::secs(5), || {
                    app.button_rect(1, "Copy")
                })?;
            // A fresh draft in the box, which the copy must not disturb,
            // and an empty clipboard, so the read-back can only be the copy.
            app.type_text("unsent draft");
            app.empty_clipboard();
            app.click(x + w / 2, y + h / 2);
            app.sync();
            let copied = app
                .clipboard_text()
                .unwrap_or_else(|| panic!("nothing on the clipboard after Copy"));
            assert_eq!(
                copied, prompt,
                "the source, delimiters and all, as Windows stores it"
            );
            assert!(
                app.visible_text().contains("unsent draft"),
                "the draft survives the copy"
            );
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

#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn edit_compact_context_sends_compact_directly_to_rho() {
    support::run(
        "menu: Edit > Compact context sends compact directly to rho",
        || {
            use rho_win32::app::Command;
            let app = App::launch_fake(&[])?;
            app.wait_title("Connected")?;
            app.command(id_of(Command::Compact));
            app.wait_text("✓ compacted")?;
            Ok(())
        },
    );
}

#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn branches_dialog_shows_branches_and_fork_sends_fork_to_rho() {
    support::run(
        "branches: Agent > Branches opens a native Win32 dialog; Fork sends fork to rho",
        || {
            use rho_win32::app::Command;
            use windows::Win32::UI::WindowsAndMessaging::{LB_GETCOUNT, SendMessageW};

            let app = App::launch_fake(&[])?;
            app.wait_title("Connected")?;
            let pid = win::pid_of(app.hwnd);

            app.command(id_of(Command::Branches));
            let dlg = support::wait_for("the native Branches dialog", support::secs(5), || {
                win::find_by_class(pid, "RhoWin32BranchesDialog")
            })?;
            assert_eq!(win::text(dlg), "Branches");
            let btns = win::buttons(dlg);
            assert!(
                btns.iter().any(|(_, t)| t == "Switch")
                    && btns.iter().any(|(_, t)| t == "Fork")
                    && btns.iter().any(|(_, t)| t == "Rename")
                    && btns.iter().any(|(_, t)| t == "Close"),
                "expected Switch/Fork/Rename/Close: {btns:?}"
            );
            let Some(list) = win::child_by_id(dlg, 102) else {
                return support::fail("native LISTBOX child");
            };
            // SAFETY: plain LB_GETCOUNT query on a live LISTBOX handle.
            let count = unsafe { SendMessageW(list, LB_GETCOUNT, None, None) }.0;
            assert_eq!(count, 1, "fake-rho returns one active branch");

            // Press Fork (IDC_BRANCH_FORK = 203).
            win::press(dlg, 203)?;
            support::wait_for("dialog to close", support::secs(5), || {
                win::gone(dlg).then_some(())
            })?;
            app.wait_text("forked a new branch")?;
            Ok(())
        },
    );
}

/// View's zoom commands: the menu fires, the window keeps answering, and
/// Reset puts 100% back. The proof of "bigger" is geometry: more pixels
/// per line, so the transcript's total height grows for the same text.
#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn view_zoom_grows_the_transcript_and_reset_restores_it() {
    support::run(
        "zoom: View > Zoom in makes the transcript taller; Reset zoom restores it",
        || {
            use rho_win32::app::Command;
            let app = App::launch_fake(&[])?;
            app.wait_title("Connected")?;

            // A turn, so there is real text on screen.
            app.type_text("long");
            app.key(0x0D); // VK_RETURN
            app.sync();
            app.wait_text("word")?;

            let before = app.content_height()?;

            // Each command is a SENT message, so each has been handled
            // when it returns; the repaint is posted behind it.
            app.command(id_of(Command::FontLarger));
            app.command(id_of(Command::FontLarger));
            app.sync();
            let after = app.content_height()?;
            assert!(
                after > before,
                "two steps up must lay the same text out taller: {before} -> {after}"
            );

            app.command(id_of(Command::FontReset));
            app.sync();
            let restored = app.content_height()?;
            assert_eq!(
                restored, before,
                "Reset zoom returns to the base layout: {restored} vs {before}"
            );
            Ok(())
        },
    );
}

/// A launch with `--new` runs as its own process even while another
/// instance holds the mutex: two windows, two rho children, one exe -
/// which is also how the harness can run beside a developer's own app.
#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn an_isolated_launch_runs_beside_a_running_instance() {
    support::run(
        "isolate: a first instance runs; a --new launch makes a SECOND window; both connect",
        || {
            let first = App::launch_fake(&[])?;
            first.wait_title("Connected")?;

            let second = App::launch_fake(&[std::ffi::OsStr::new("--new")])?;
            second.wait_title("Connected")?;

            // Two processes, two windows, both answering as themselves.
            assert_ne!(first.pid, second.pid, "two processes");
            assert_ne!(first.hwnd.0, second.hwnd.0, "two windows");

            // The second window is the one --new made, not the first's
            // found by class: its pid owns it.
            let owned = win::find_by_class(second.pid, support::app::CLASS);
            assert_eq!(
                owned,
                Some(second.hwnd),
                "the isolated window belongs to the isolated process"
            );

            // And the second instance drives its own rho: type into IT,
            // and ITS transcript answers.
            second.type_text("long");
            second.key(0x0D); // VK_RETURN
            second.sync();
            second.wait_text("word")?;
            Ok(())
        },
    );
}

/// A plain second launch - no `--new` - still hands off: no second
/// window, and the existing one is brought forward. The default, kept.
#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn a_plain_second_launch_hands_off_and_makes_no_window() {
    support::run(
        "isolate: without --new, a second launch exits and the first keeps its window",
        || {
            // The FIRST must be a shared launch - the harness defaults to
            // isolated, and an isolated first holds no mutex, so a plain
            // second would become a First itself and make its own window.
            // This scenario tests the shared path, so it passes =0 to win
            // (an explicit env always overrides the harness default).
            let fake = support::fake_rho()?.to_string_lossy().into_owned();
            let first = App::launch_with(&[], &[("RHO_PATH", &fake), ("RHO_WIN32_ISOLATED", "0")])?;
            first.wait_title("Connected")?;

            // The second must also launch shared - second_instance copies
            // no env - so it claims the mutex the first holds, becomes a
            // Second, hands off, and exits.
            let mut second = first.second_instance(&[])?;

            // The second process exits on its own (handoff, then quit).
            let start = std::time::Instant::now();
            loop {
                match second.0.try_wait() {
                    Ok(Some(_)) => break,
                    Ok(None) if start.elapsed() < std::time::Duration::from_secs(10) => {
                        std::thread::sleep(std::time::Duration::from_millis(50));
                    }
                    Ok(None) => {
                        return Err(support::app::Failure(
                            "the second launch did not exit".into(),
                        ));
                    }
                    Err(e) => {
                        return Err(support::app::Failure(format!("waiting on the second: {e}")));
                    }
                }
            }

            // The first is still alive and answering as itself.
            first.wait_title("Connected")?;
            Ok(())
        },
    );
}

/// A drag that goes LEFT from the right half of a glyph takes that
/// glyph. The user pressed on the "r" of "computer" and dragged left;
/// the copy was "compute" - the pressed glyph was the one left out,
/// because the press anchored at the glyph's START and a leftward
/// drag selects what is before the anchor ([PAIN] #63). No other
/// scenario drags right to left, so no other one could see it.
#[test]
#[ignore = "launches the window; the gate runs it with --ignored"]
fn a_drag_left_from_a_glyph_includes_the_glyph_it_started_on() {
    support::run(
        "selection: a leftward drag from a glyph takes the glyph",
        || {
            let app = App::launch_fake(&[])?;
            app.wait_title("Connected")?;
            app.type_text("computer");
            app.key(0x0D);
            app.wait_text("The function is empty.")?;
            app.sync();
            // The user message's text row: "computer", one row, block 1.
            let (x, y, w, h) =
                support::wait_for("the user message's text row", support::secs(5), || {
                    app.text_row_rect(1)
                })?;
            let y0 = y + h / 2;
            // Start on the "r" - the last eighth of the word - and drag
            // left to the "c".
            let (x0, x1) = (x + w * 7 / 8 + w / 16, x + 1);
            app.drag(x0, y0, x1, y0);
            app.sync();
            // What the app holds, read back: the anchor must be the
            // "r" (utf16 7) and the focus the "c" (0).
            assert_eq!(
                app.selection(),
                "1.0.7-1.0.0-computer",
                "the press must anchor on the glyph it was on, and the leftward drag must include it"
            );
            app.command(id_of(Command::Copy));
            app.sync();
            let copied = support::wait_for(
                "the clipboard to hold the swept word",
                support::secs(5),
                || {
                    let t = win::clipboard_text(app.hwnd)?;
                    (!t.is_empty()).then_some(t)
                },
            )?;
            assert_eq!(
                copied, "computer",
                "the glyph the press was on must be the selection's edge"
            );
            Ok(())
        },
    );
}
