//! The composer, as rho-egui behaves: placeholder by busy, Enter takes
//! the text, Shift+Enter is a newline, nothing without focus, and a
//! blank draft never reaches rho.

use super::agent::Composer;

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
    // With nothing but space before the caret, just the space goes.
    let mut d = focused_with("word   ");
    d.backspace_word();
    assert_eq!(d.text, "word  ", "one space: a unit, not 'to the word'");
    assert_eq!(d.caret, 6);
    d.backspace_word();
    assert_eq!(d.text, "word ");
    d.backspace_word();
    assert_eq!(
        d.text, "",
        "then the space and the word together, as Ctrl+Backspace does"
    );
    assert_eq!(d.caret, 0);
    d.backspace_word();
    assert_eq!(d.text, "", "nothing left: a no-op");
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
