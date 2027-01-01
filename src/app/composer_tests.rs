//! The composer, as rho-egui behaves: placeholder by busy, Enter takes
//! the text, Shift+Enter is a newline, nothing without focus, and a
//! blank draft never reaches rho.

use super::agent::Composer;
use super::*;
use crate::app::block::ChatBlock;
use crate::app::rpc::{RequestKind, RhoEvent};

fn focused_with(text: &str) -> Composer {
    Composer {
        text: text.into(),
        caret: text.len(),
        focused: true,
    }
}

#[test]
fn placeholder_says_steer_while_the_agent_runs() {
    let c = Composer::default();
    assert!(c.placeholder(true).starts_with("Steer the agent"));
    assert!(c.placeholder(false).starts_with("Type a message"));
    // Both say how to get a newline: the one thing a user cannot guess.
    assert!(c.placeholder(true).contains("Shift+Enter for newline"));
    assert!(c.placeholder(false).contains("Shift+Enter for newline"));
}

#[test]
fn typing_inserts_at_the_caret_and_moves_it() {
    let mut c = focused_with("hello");
    c.caret = 0;
    c.insert("say ");
    assert_eq!(c.text, "say hello");
    assert_eq!(c.caret, "say ".len());
    c.insert("world, ");
    assert_eq!(c.text, "say world, hello");
}

#[test]
fn backspace_deletes_one_char_before_the_caret() {
    let mut c = focused_with("hello");
    c.backspace();
    assert_eq!(c.text, "hell");
    assert_eq!(c.caret, 4);
    // At the start there is nothing to delete, and it stays there.
    c.caret = 0;
    c.backspace();
    assert_eq!(c.text, "hell");
    assert_eq!(c.caret, 0);
}

#[test]
fn backspace_counts_chars_not_bytes() {
    // 4 bytes, 2 chars: the e-acute is two bytes in UTF-8.
    let mut c = focused_with("café");
    c.backspace();
    assert_eq!(c.text, "caf");
    assert_eq!(c.caret, 3);
}

#[test]
fn ctrl_backspace_cuts_the_word_and_the_space_before_the_caret() {
    let mut c = focused_with("fix the bug ");
    c.backspace_word();
    assert_eq!(c.text, "fix the ");
    assert_eq!(c.caret, 8, "where 'bug ' was: after 'the '");
    c.backspace_word();
    assert_eq!(c.text, "fix ");
    assert_eq!(c.caret, 4);
    // Only space before the caret: all of it goes, and the word with it.
    let mut d = focused_with("word   ");
    d.backspace_word();
    assert_eq!(d.text, "", "space+word together, as Ctrl+Backspace does");
    assert_eq!(d.caret, 0);
    d.backspace_word();
    assert_eq!(d.text, "", "nothing left: a no-op");
    // The common case: a word right at the caret, no trailing space.
    let mut e = focused_with("hello world");
    e.backspace_word();
    assert_eq!(e.text, "hello ");
    assert_eq!(e.caret, 6);
    // A word at the very start.
    let mut f = focused_with("word");
    f.backspace_word();
    assert_eq!(f.text, "");
}

#[test]
fn shift_enter_is_a_newline_at_the_caret() {
    let mut c = focused_with("ab");
    c.caret = 1;
    c.newline();
    assert_eq!(c.text, "a\nb");
    assert_eq!(c.caret, 2);
}

#[test]
fn submit_takes_the_text_and_clears_the_box() {
    let mut c = focused_with("  do it  ");
    let text = c.submit().expect("a draft with words submits");
    assert_eq!(
        text, "  do it  ",
        "taken verbatim; submit_message trims its own view"
    );
    assert_eq!(c.text, "", "the box is empty for the next prompt");
    assert_eq!(c.caret, 0);
    // Twice is nothing: there is no draft left to send.
    assert!(c.submit().is_none());
}

#[test]
fn caret_blink_flips_only_while_composer_is_focused_and_typing_resets_it() {
    let mut s = AppState::default();
    assert!(s.caret_visible);
    let e = handle_caret_blink(&mut s);
    assert!(e.requests_repaint());
    assert!(!s.caret_visible);
    // Typing makes the caret visible again immediately.
    s.handle_char("a");
    assert!(s.caret_visible);
    // Blurred: blinking is a no-op.
    s.composer.blur();
    let e = handle_caret_blink(&mut s);
    assert!(e.is_empty());
}

#[test]
fn redirect_focus_blinks_and_typing_restores_the_caret() {
    let mut s = AppState::default();
    handle_caret_blink(&mut s);
    handle_action(&mut s, layout::Action::FocusRedirect(3));
    assert!(s.caret_visible);
    assert!(handle_caret_blink(&mut s).requests_repaint());
    assert!(!s.caret_visible);
    s.handle_char("hello");
    assert!(s.caret_visible);
}

#[test]
fn arrow_home_end_and_delete_move_and_edit_at_the_caret() {
    let mut s = AppState::default();
    let press = |key| KeyEvent {
        key,
        modifiers: Modifiers::NONE,
        repeat: false,
    };
    s.handle_char("café");
    assert_eq!(s.composer.caret, "café".len());

    // Left moves by one char (2 bytes for 'é').
    handle_key(&mut s, press(Key::Left));
    assert_eq!(s.composer.caret, 3);
    // Home jumps to start; Left at start is a no-op.
    handle_key(&mut s, press(Key::Home));
    assert_eq!(s.composer.caret, 0);
    handle_key(&mut s, press(Key::Left));
    assert_eq!(s.composer.caret, 0);
    // Right moves forward one char; Delete removes the char after caret ('a').
    handle_key(&mut s, press(Key::Right));
    assert_eq!(s.composer.caret, 1);
    handle_key(&mut s, press(Key::Delete));
    assert_eq!(s.composer.text, "cfé");
    assert_eq!(s.composer.caret, 1);
    // Typing inserts at the moved caret.
    s.handle_char("o");
    assert_eq!(s.composer.text, "cofé");
    // End jumps to the end; Delete at end is a no-op.
    handle_key(&mut s, press(Key::End));
    assert_eq!(s.composer.caret, "cofé".len());
    handle_key(&mut s, press(Key::Delete));
    assert_eq!(s.composer.text, "cofé");
}

#[test]
fn escape_aborts_when_busy_and_is_a_no_op_when_idle() {
    let mut s = AppState::default();
    let e = handle_key(
        &mut s,
        KeyEvent {
            key: Key::Escape,
            modifiers: Modifiers::NONE,
            repeat: false,
        },
    );
    assert!(e.is_empty(), "idle Escape does nothing: {e:?}");

    s.busy = true;
    let e = handle_key(
        &mut s,
        KeyEvent {
            key: Key::Escape,
            modifiers: Modifiers::NONE,
            repeat: false,
        },
    );
    assert_eq!(s.working_state, "aborting");
    assert!(
        e.iter()
            .any(|x| matches!(x, Effect::Send(r) if r.kind == RequestKind::Abort)),
        "busy Escape sends Abort: {e:?}"
    );
}

#[test]
fn a_blank_draft_never_submits() {
    let mut c = focused_with("   \n  ");
    assert!(c.submit().is_none(), "whitespace-only is not a prompt");
    assert_eq!(
        c.text, "   \n  ",
        "and it is NOT taken: the user keeps their spaces"
    );
}

#[test]
fn without_focus_nothing_happens() {
    // The redirect box, or a modal, owns the keyboard: the composer
    // neither edits nor submits.
    let mut c = focused_with("hello");
    c.blur();
    c.insert(" no");
    c.backspace();
    c.newline();
    assert_eq!(c.text, "hello");
    assert!(c.submit().is_none(), "Enter is the redirect box's");
    c.refocus();
    assert_eq!(
        c.submit().as_deref(),
        Some("hello"),
        "and back once refocused"
    );
}

#[test]
fn an_out_of_range_caret_is_snapped_to_a_boundary() {
    let mut c = focused_with("ab");
    c.caret = 99;
    c.insert("c");
    assert_eq!(c.text, "abc", "past the end means the end");
    c.caret = 1;
    c.text = "aé".into(); // the caret is now mid-char
    c.insert("x");
    assert_eq!(
        c.text, "axé",
        "a mid-char caret snaps down, never splits a char"
    );
}

#[test]
fn the_composer_starts_focused() {
    assert!(
        Composer::default().focused,
        "lock_focus: the first keystroke is the composer's"
    );
}

// ---- the floor's keys, as the app decides them ---------------------------

fn key(key: Key) -> KeyEvent {
    KeyEvent {
        key,
        modifiers: Modifiers {
            ctrl: false,
            shift: false,
            alt: false,
        },
        repeat: false,
    }
}

fn key_with(k: Key, ctrl: bool, shift: bool) -> KeyEvent {
    KeyEvent {
        modifiers: Modifiers {
            ctrl,
            shift,
            alt: false,
        },
        ..key(k)
    }
}

/// Every request the effects send, in order.
fn sent(effects: &Effects) -> Vec<&RequestKind> {
    effects
        .iter()
        .filter_map(|e| match e {
            Effect::Send(r) => Some(&r.kind),
            _ => None,
        })
        .collect()
}

/// A fresh app with a draft typed, as the floor would deliver it.
fn drafted(text: &str) -> AppState {
    let mut app = AppState::default();
    app.handle_char(text);
    app
}

#[test]
fn typed_text_reaches_the_composer() {
    let mut app = AppState::default();
    let e = app.handle_char("hel");
    app.handle_char("lo");
    assert_eq!(app.composer.text, "hello");
    assert!(e.requests_repaint(), "typing repaints");
}

#[test]
fn backspace_key_reaches_the_composer() {
    let mut app = drafted("hello world");
    let e = handle_key(&mut app, key(Key::Backspace));
    assert!(sent(&e).is_empty(), "a backspace sends nothing");
    assert_eq!(app.composer.text, "hello worl");
    // Ctrl: the word before the caret.
    handle_key(&mut app, key_with(Key::Backspace, true, false));
    assert_eq!(app.composer.text, "hello ");
}

#[test]
fn enter_submits_the_draft_as_a_prompt() {
    let mut app = drafted("fix the bug");
    let e = handle_key(&mut app, key(Key::Enter));
    assert_eq!(
        sent(&e),
        vec![&RequestKind::Prompt {
            message: "fix the bug".into(),
            steer: false,
        }],
        "Enter sends the prompt, unsteered while idle"
    );
    assert_eq!(app.composer.text, "", "and empties the box");
    assert!(
        app.transcript
            .blocks()
            .iter()
            .any(|b| matches!(b, ChatBlock::User(t) if t == "fix the bug")),
        "the user's line is in the transcript"
    );
    // An empty draft: Enter sends nothing.
    let e = handle_key(&mut app, key(Key::Enter));
    assert!(sent(&e).is_empty());
}

#[test]
fn shift_enter_is_a_newline_not_a_submit() {
    let mut app = drafted("line one");
    let e = handle_key(&mut app, key_with(Key::Enter, false, true));
    assert!(sent(&e).is_empty(), "Shift+Enter never sends");
    assert_eq!(
        app.composer.text,
        "line one
"
    );
}

#[test]
fn enter_while_busy_is_a_steer() {
    let mut app = AppState::default();
    app.handle_event(RhoEvent::AgentStart);
    assert!(app.busy);
    app.handle_char("use tabs");
    let e = handle_key(&mut app, key(Key::Enter));
    assert_eq!(
        sent(&e),
        vec![&RequestKind::Prompt {
            message: "use tabs".into(),
            steer: true,
        }],
        "while the agent runs, Enter steers"
    );
}

#[test]
fn a_blurred_composer_ignores_keys() {
    // The redirect box owns the keyboard: neither text nor Enter is
    // the composer's.
    let mut app = AppState::default();
    app.composer.blur();
    app.handle_char("hello");
    let e = handle_key(&mut app, key(Key::Enter));
    assert!(sent(&e).is_empty());
    assert_eq!(
        app.composer.text, "",
        "the keystrokes were not ours to take"
    );
}

#[test]
fn a_held_enter_does_not_double_submit() {
    // Holding Enter fires WM_KEYDOWN repeatedly; one prompt, not a stream
    // - the box is empty after the first, so there is nothing to send.
    let mut app = drafted("go");
    handle_key(&mut app, key(Key::Enter));
    let mut again = key(Key::Enter);
    again.repeat = true;
    let effects = handle_key(&mut app, again);
    assert!(sent(&effects).is_empty(), "the repeat found an empty box");
}

// ---- what the composer box shows -----------------------------------------

#[test]
fn an_empty_composer_shows_the_placeholder_a_draft_shows_itself() {
    let mut app = AppState::default();
    let shown = crate::app::layout::composer_text(&app);
    assert_eq!(
        shown,
        "Type a message... (Enter to send, Shift+Enter for newline)"
    );
    app.handle_char("fix the bug");
    assert_eq!(
        crate::app::layout::composer_text(&app),
        "fix the bug",
        "the draft, verbatim"
    );
}

#[test]
fn the_placeholder_says_steer_once_the_agent_runs() {
    let mut app = AppState::default();
    app.handle_event(RhoEvent::AgentStart);
    assert!(
        crate::app::layout::composer_text(&app).starts_with("Steer the agent"),
        "busy: the empty box offers a steer"
    );
}

#[test]
fn the_placeholder_says_which_box_has_the_keyboard() {
    // Blurred: the redirect box or a modal owns Enter. The placeholder
    // must not promise "Enter to send" for a key that is not ours.
    let mut app = AppState::default();
    app.composer.blur();
    assert_eq!(crate::app::layout::composer_text(&app), "");
}

// ---- WM_CHAR's UTF-16 units, paired --------------------------------------

#[test]
fn utf16_units_pair_into_chars_and_lone_ones_are_dropped() {
    use crate::app::Utf16Decoder;
    let mut d = Utf16Decoder::default();
    // BMP chars come straight through, one unit each.
    assert_eq!(d.push(b'a' as u16), Some('a'));
    assert_eq!(d.push(0x00E9), Some('é'));
    // A supplementary char is two units: the high surrogate is HELD
    // until the low one arrives - never emitted alone, never dropped.
    assert_eq!(d.push(0xD83D), None, "the high surrogate waits");
    assert_eq!(d.push(0xDE00), Some('\u{1F600}'), "and the pair is 😀");
    // A lone low surrogate is not a char: dropped, by Unicode's rule.
    assert_eq!(d.push(0xDE00), None);
    // A lone HIGH surrogate followed by a normal char: the surrogate is
    // dropped and the char comes through - not swallowed with it.
    assert_eq!(d.push(0xD83D), None);
    assert_eq!(d.push(b'b' as u16), Some('b'));
    // A high surrogate followed by another high surrogate: the first is
    // dropped (replaced), the second is held.
    assert_eq!(d.push(0xD83D), None);
    assert_eq!(d.push(0xD83D), None);
    assert_eq!(d.push(0xDE00), Some('\u{1F600}'));
}

#[test]
fn visible_text_carries_the_composer() {
    let mut app = AppState::default();
    let text = crate::app::visible_text(&app);
    let line = text
        .lines()
        .find(|l| l.starts_with("@composer "))
        .expect("a @composer line");
    assert!(
        line.contains("Type a message"),
        "the placeholder, as drawn: {line}"
    );
    app.handle_char("fix the bug");
    let text = crate::app::visible_text(&app);
    assert!(
        text.contains("@composer fix the bug"),
        "the draft, as drawn"
    );
    assert!(
        !text.contains("Type a message"),
        "and no longer the placeholder"
    );
}

#[test]
fn the_fake_turn_lands_in_visible_text() {
    let mut app = AppState::default();
    // fake-rho's TURN, verbatim (it pins these to the parser in its own
    // test; a dev-dependency on it would be circular).
    let turn = [
        r#"{"jsonrpc":"2.0","method":"agent/start","params":{}}"#,
        r#"{"jsonrpc":"2.0","method":"reasoning/delta","params":{"delta":"Let me look."}}"#,
        r#"{"jsonrpc":"2.0","method":"tool/call","params":{"name":"read_file","arguments":"{\"path\":\"src/lib.rs\"}"}}"#,
        r#"{"jsonrpc":"2.0","method":"tool/result","params":{"name":"read_file","output":"pub fn hi() {}","is_error":false}}"#,
        r#"{"jsonrpc":"2.0","method":"message/delta","params":{"delta":"The function "}}"#,
        r#"{"jsonrpc":"2.0","method":"message/delta","params":{"delta":"is empty."}}"#,
        r#"{"jsonrpc":"2.0","method":"agent/end","params":{"reply":"The function is empty.","durationMs":1200}}"#,
    ];
    for line in turn {
        crate::app::handle_line(&mut app, line);
    }
    let shown = crate::app::visible_text(&app);
    assert!(shown.contains("Let me look."), "reasoning");
    assert!(shown.contains("The function is empty."), "answer");
    assert!(!app.busy, "the turn ended");
}

#[test]
fn cut_and_copy_and_paste_operate_on_the_composer() {
    let mut app = drafted("hello world");
    let eff = handle_command(&mut app, Command::Copy);
    assert_eq!(
        eff.as_slice(),
        &[Effect::CopyToClipboard("hello world".into())]
    );
    assert_eq!(app.composer.text, "hello world");

    // A cut carries the text and clears NOTHING yet: the floor confirms
    // the write, and THEN the draft goes (`cut_confirmed`).
    let eff = handle_command(&mut app, Command::Cut);
    assert_eq!(
        eff.as_slice(),
        &[Effect::CutToClipboard("hello world".into())]
    );
    assert_eq!(app.composer.text, "hello world", "intact until confirmed");
    let eff = cut_confirmed(&mut app);
    assert_eq!(eff.as_slice(), &[Effect::Repaint]);
    assert_eq!(app.composer.text, "");
    assert_eq!(app.composer.caret, 0);

    let eff = handle_command(&mut app, Command::Paste);
    assert_eq!(eff.as_slice(), &[Effect::PasteFromClipboard]);

    let eff = handle_paste(&mut app, "line one\r\nline two");
    assert_eq!(eff.as_slice(), &[Effect::Repaint]);
    assert_eq!(app.composer.text, "line one\nline two");
}

#[test]
fn copy_falls_back_to_latest_response_when_composer_is_empty() {
    let mut app = AppState::default();
    app.transcript.push(crate::app::block::ChatBlock::Response {
        text: "Latest answer".into(),
        expanded: true,
    });
    let eff = handle_command(&mut app, Command::Copy);
    assert_eq!(
        eff.as_slice(),
        &[Effect::CopyToClipboard("Latest answer".into())]
    );
}

#[test]
fn paste_and_cut_route_to_redirect_box_when_focused() {
    let mut app = AppState::default();
    app.composer.blur();
    app.redirect_focus = Some(0);
    handle_paste(&mut app, "do it differently\r\nplease");
    assert_eq!(
        app.redirect_texts.get(&0).map(String::as_str),
        Some("do it differently\nplease")
    );
    let eff = handle_command(&mut app, Command::Cut);
    assert_eq!(
        eff.as_slice(),
        &[Effect::CutToClipboard("do it differently\nplease".into())]
    );
    assert_eq!(
        app.redirect_texts.get(&0).map(String::as_str),
        Some("do it differently\nplease"),
        "intact until confirmed"
    );
    cut_confirmed(&mut app);
    assert_eq!(app.redirect_texts.get(&0).map(String::as_str), Some(""));
}
