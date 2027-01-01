//! The transcript selection, as pure state: a logical position is a
//! block, a row and a UTF-16 offset - never a pixel.

use super::block::ChatBlock;
use super::layout::Row;
use super::{
    AppState, Command, CopyOrCut, Effect, Incident, Key, KeyEvent, Modifiers, cut_confirmed,
    describe, handle_clipboard_unavailable, handle_command, handle_key, layout, selection,
};

/// A transcript with two one-row messages, so positions are easy to
/// name and nothing hides in a wrap.
fn two_messages() -> AppState {
    let mut s = AppState::default();
    s.transcript.push(ChatBlock::Info("connected".into()));
    s.transcript
        .push(ChatBlock::User("first user message".into()));
    s.transcript.push(ChatBlock::Response {
        text: "alpha beta gamma".into(),
        expanded: false,
    });
    s.transcript.push(ChatBlock::Response {
        text: "delta epsilon".into(),
        expanded: false,
    });
    s
}

/// The rows of every block, as the layout draws them.
fn all_rows(s: &AppState) -> Vec<Vec<Row>> {
    layout::blocks(s)
        .into_iter()
        .map(|(_, rows)| rows)
        .collect()
}

/// Block `b`'s first text row, wherever the Copy button put it.
fn text_row(s: &AppState, b: usize) -> usize {
    let Some(r) = all_rows(s)[b]
        .iter()
        .position(|r| selection::row_text(r).is_some())
    else {
        panic!("block {b} has no text row")
    };
    r
}

/// Make a selection the way the floor will: anchor, focus, and the
/// text captured between them.
fn select(s: &AppState, anchor: selection::Pos, focus: selection::Pos) -> selection::Selection {
    let text = selection::text(
        &all_rows(s),
        &selection::Selection {
            anchor,
            focus,
            text: String::new(),
        },
    );
    selection::Selection {
        anchor,
        focus,
        text,
    }
}

#[test]
fn a_selection_within_one_row_is_sliced_by_utf16_offset() {
    let s = two_messages();
    let r = text_row(&s, 2);
    // "alpha beta gamma" - offsets 6..10 are "beta".
    let sel = select(
        &s,
        selection::Pos {
            block: 2,
            row: r,
            utf16: 6,
            trailing: false,
        },
        selection::Pos {
            block: 2,
            row: r,
            utf16: 10,
            trailing: false,
        },
    );
    assert_eq!(sel.text, "beta");
}

#[test]
fn a_selection_across_blocks_inserts_a_blank_line() {
    let s = two_messages();
    let sel = select(
        &s,
        selection::Pos {
            block: 2,
            row: text_row(&s, 2),
            utf16: 6,
            trailing: false,
        },
        selection::Pos {
            block: 3,
            row: text_row(&s, 3),
            utf16: 5,
            trailing: false,
        },
    );
    assert_eq!(sel.text, "beta gamma\n\ndelta");
}

#[test]
fn a_selection_is_read_in_document_order_whichever_way_it_was_made() {
    let s = two_messages();
    let r = text_row(&s, 2);
    // Anchor on the space after "beta" (10), dragged left onto the
    // "b" (6). The ANCHOR is the press: its glyph is the user's, so
    // the trailing space is in. The focus is the release on the "b"'s
    // left half: the edge is the "b"'s start. "beta " either way.
    let sel = select(
        &s,
        selection::Pos {
            block: 2,
            row: r,
            utf16: 10,
            trailing: false,
        },
        selection::Pos {
            block: 2,
            row: r,
            utf16: 6,
            trailing: false,
        },
    );
    assert_eq!(sel.text, "beta ");
    // The same two positions with the press on the "b" and the release
    // on the space: the "b" is the anchor's glyph and the space is the
    // release's left half - so "beta" without it.
    let sel = select(
        &s,
        selection::Pos {
            block: 2,
            row: r,
            utf16: 6,
            trailing: false,
        },
        selection::Pos {
            block: 2,
            row: r,
            utf16: 10,
            trailing: false,
        },
    );
    assert_eq!(sel.text, "beta");
}

#[test]
fn a_stale_position_yields_no_text_rather_than_panicking() {
    let s = two_messages();
    let sel = select(
        &s,
        selection::Pos {
            block: 2,
            row: text_row(&s, 2),
            utf16: 6,
            trailing: false,
        },
        selection::Pos {
            block: 9,
            row: 0,
            utf16: 2,
            trailing: false,
        },
    );
    assert_eq!(sel.text, "", "a block that is not there selects nothing");
}

/// Two text rows in ONE block: a Markdown reply with a heading and a
/// paragraph. The rows are joined by a single newline, not a blank one.
#[test]
fn two_rows_in_one_block_are_joined_by_one_newline() {
    let mut s = AppState::default();
    s.transcript.push(ChatBlock::Response {
        text: "# Title\n\nbody text".into(),
        expanded: false,
    });
    let rows = all_rows(&s)[0].clone();
    let heading = rows
        .iter()
        .position(|r| matches!(r, Row::RichText { text, .. } if text == "Title"))
        .unwrap_or_else(|| panic!("no Title row: {rows:?}"));
    let body = rows
        .iter()
        .position(|r| matches!(r, Row::RichText { text, .. } if text == "body text"))
        .unwrap_or_else(|| panic!("no body row: {rows:?}"));
    let sel = select(
        &s,
        selection::Pos {
            block: 0,
            row: heading,
            utf16: 0,
            trailing: false,
        },
        selection::Pos {
            block: 0,
            row: body,
            utf16: 4,
            trailing: false,
        },
    );
    assert_eq!(sel.text, "Title\nbody");
}

/// Copy, with a selection: the selection wins over the draft and over
/// the latest-message fallback, and copying does not clear it - Ctrl+C
/// twice copies twice.
#[test]
fn copy_puts_the_selection_on_the_clipboard_and_keeps_it() {
    let mut s = two_messages();
    s.composer.focused = true;
    s.composer.text = "a draft".into();
    s.selection = Some(select(
        &s,
        selection::Pos {
            block: 2,
            row: text_row(&s, 2),
            utf16: 6,
            trailing: false,
        },
        selection::Pos {
            block: 2,
            row: text_row(&s, 2),
            utf16: 10,
            trailing: false,
        },
    ));
    let effects = handle_command(&mut s, Command::Copy);
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::CopyToClipboard(t) if t == "beta")),
        "the selection, not the draft: {effects:?}"
    );
    assert_eq!(s.composer.text, "a draft", "the draft is untouched");
    assert!(s.selection.is_some(), "copying keeps the selection");
}

/// Copy with no selection is what it was: the draft, then the fallback.
#[test]
fn copy_without_a_selection_still_takes_the_draft() {
    let mut s = two_messages();
    s.composer.focused = true;
    s.composer.text = "a draft".into();
    let effects = handle_command(&mut s, Command::Copy);
    assert!(
        effects
            .iter()
            .any(|e| matches!(e, Effect::CopyToClipboard(t) if t == "a draft")),
        "{effects:?}"
    );
}

/// A click on the transcript clears a selection.
#[test]
fn a_plain_click_clears_the_selection() {
    let mut s = two_messages();
    s.selection = Some(select(
        &s,
        selection::Pos {
            block: 2,
            row: text_row(&s, 2),
            utf16: 6,
            trailing: false,
        },
        selection::Pos {
            block: 2,
            row: text_row(&s, 2),
            utf16: 10,
            trailing: false,
        },
    ));
    s.handle_body_click(false);
    assert!(s.selection.is_none());
}

/// The row a drag starts on: block `b`'s first text row, as an index
/// into the flat rows - found by the layout, not counted by a test.
#[test]
fn the_first_text_row_of_a_block_is_found_or_absent() {
    let s = two_messages();
    let blocks = layout::blocks(&s);
    assert_eq!(
        super::text_row_of(&blocks, 1),
        Some(0),
        "the user message's text is its first row"
    );
    let (_, rows1) = &blocks[1];
    assert!(matches!(&rows1[0], Row::Text(..) | Row::RichText { .. }));
    assert_eq!(super::text_row_of(&blocks, 99), None, "no such block");
}

/// Making a selection: press at `a`, drag to `b`, release. The text is
/// captured at RELEASE - the floor hands the app positions and the app
/// does the reading.
#[test]
fn a_drag_from_a_to_b_selects_the_text_between_them() {
    let mut s = two_messages();
    let r = text_row(&s, 2);
    let a = selection::Pos {
        block: 2,
        row: r,
        utf16: 6,
        trailing: false,
    };
    let b = selection::Pos {
        block: 2,
        row: r,
        utf16: 10,
        trailing: false,
    };
    s.selection_anchor(a);
    s.selection_extend(b);
    // The highlight follows the mouse; the TEXT waits for the release.
    assert_eq!(s.selection.as_ref().map(|sel| sel.text.as_str()), Some(""));
    s.selection_end(b, &all_rows(&s));
    assert_eq!(
        s.selection.as_ref().map(|sel| sel.text.as_str()),
        Some("beta")
    );
}

/// A press and a release at the same place is a CLICK: it clears.
#[test]
fn a_press_and_release_at_one_place_clears_the_selection() {
    let mut s = two_messages();
    let r = text_row(&s, 2);
    let p = selection::Pos {
        block: 2,
        row: r,
        utf16: 6,
        trailing: false,
    };
    s.selection_anchor(p);
    s.selection_end(p, &all_rows(&s));
    assert!(s.selection.is_none());
}

/// A drag that ends where it began, having moved, is a selection of
/// nothing - cleared, not an empty highlight.
#[test]
fn a_drag_back_to_its_start_clears() {
    let mut s = two_messages();
    let r = text_row(&s, 2);
    let a = selection::Pos {
        block: 2,
        row: r,
        utf16: 6,
        trailing: false,
    };
    s.selection_anchor(a);
    s.selection_extend(selection::Pos {
        block: 2,
        row: r,
        utf16: 12,
        trailing: false,
    });
    s.selection_end(a, &all_rows(&s));
    assert!(s.selection.is_none());
}

/// What the floor paints: for each row the selection touches, the
/// UTF-16 range within that row that is selected. A row wholly inside
/// is 0..len; a row at an end is sliced.
#[test]
fn the_ranges_of_a_selection_are_per_row() {
    let s = two_messages();
    let (r2, r3) = (text_row(&s, 2), text_row(&s, 3));
    let sel = select(
        &s,
        selection::Pos {
            block: 2,
            row: r2,
            utf16: 6,
            trailing: false,
        },
        selection::Pos {
            block: 3,
            row: r3,
            utf16: 5,
            trailing: false,
        },
    );
    let rows = all_rows(&s);
    let ranges = selection::ranges(&rows, &sel);
    // The Copy button rows have no text and are skipped.
    assert_eq!(
        ranges,
        vec![
            (2, r2, 6, 16), // "beta gamma": 6..16 of 16 units
            (3, r3, 0, 5),  // "delta"
        ]
    );
}

/// A selection inside one row is one range, sliced at both ends.
#[test]
fn the_ranges_of_a_selection_inside_one_row() {
    let s = two_messages();
    let r = text_row(&s, 2);
    let sel = select(
        &s,
        selection::Pos {
            block: 2,
            row: r,
            utf16: 6,
            trailing: false,
        },
        selection::Pos {
            block: 2,
            row: r,
            utf16: 10,
            trailing: false,
        },
    );
    assert_eq!(selection::ranges(&all_rows(&s), &sel), vec![(2, r, 6, 10)]);
}

/// Escape with a selection and nothing running: clears it, and repaints.
#[test]
fn escape_clears_a_selection_when_nothing_else_claims_it() {
    let mut s = two_messages();
    s.composer.refocus();
    s.selection = Some(select(
        &s,
        selection::Pos {
            block: 2,
            row: text_row(&s, 2),
            utf16: 6,
            trailing: false,
        },
        selection::Pos {
            block: 2,
            row: text_row(&s, 2),
            utf16: 10,
            trailing: false,
        },
    ));
    let effects = handle_key(
        &mut s,
        KeyEvent {
            key: Key::Escape,
            modifiers: Modifiers::default(),
            repeat: false,
        },
    );
    assert!(s.selection.is_none(), "Escape ends the selection");
    assert!(
        effects.iter().any(|e| matches!(e, Effect::Repaint)),
        "{effects:?}"
    );
}

/// Escape while a turn runs is still Abort, selection or no selection.
#[test]
fn escape_while_busy_still_aborts_rather_than_clearing() {
    let mut s = two_messages();
    s.composer.refocus();
    s.selection = Some(select(
        &s,
        selection::Pos {
            block: 2,
            row: text_row(&s, 2),
            utf16: 6,
            trailing: false,
        },
        selection::Pos {
            block: 2,
            row: text_row(&s, 2),
            utf16: 10,
            trailing: false,
        },
    ));
    s.busy = true;
    handle_key(
        &mut s,
        KeyEvent {
            key: Key::Escape,
            modifiers: Modifiers::default(),
            repeat: false,
        },
    );
    assert!(
        s.selection.is_some(),
        "Abort took Escape; the selection stays"
    );
}

/// A clipboard write the floor could not make is REPORTED, never
/// silent: the handoff's rule - "never report success merely because
/// a command was invoked", and the converse, never say nothing when
/// it failed. The notice says what to do.
#[test]
fn a_failed_clipboard_write_is_reported_in_words() {
    let effects = handle_clipboard_unavailable(CopyOrCut::Cut);
    let Some(Effect::Report(notice)) = effects.iter().next() else {
        panic!("a report, not silence: {effects:?}");
    };
    assert!(
        notice.message.contains("clipboard"),
        "it names the clipboard: {}",
        notice.message
    );
    assert!(
        notice.message.contains("not cleared"),
        "and that the draft survived: {}",
        notice.message
    );
}

/// The words differ by what was being tried: a cut's draft must not be
/// described as if it had gone.
#[test]
fn a_failed_cut_says_the_draft_is_still_there() {
    let n = describe(&Incident::ClipboardUnavailable {
        was: CopyOrCut::Cut,
    });
    assert_eq!(n.title, "Cut", "the title names the command that failed");
    assert!(n.message.contains("not cleared"), "{}", n.message);
}

/// A cut does NOT clear the draft until the floor says the write
/// landed. The effect carries the text; the clearing is a second step
/// the floor triggers. A dropped write therefore loses nothing.
#[test]
fn a_cut_clears_the_draft_only_after_the_floor_confirms_the_write() {
    let mut s = two_messages();
    s.composer.refocus();
    s.composer.text = "to be cut".into();
    let effects = handle_command(&mut s, Command::Cut);
    assert!(
        matches!(effects.iter().next(), Some(Effect::CutToClipboard(t)) if t == "to be cut"),
        "a cut effect, carrying the text: {effects:?}"
    );
    assert_eq!(
        s.composer.text, "to be cut",
        "the draft is INTACT until the floor confirms"
    );
    // The floor confirms: now it clears.
    let after = cut_confirmed(&mut s);
    assert_eq!(s.composer.text, "", "and cleared once it does");
    assert!(
        after.iter().any(|e| matches!(e, Effect::Repaint)),
        "{after:?}"
    );
}

/// The floor says the cut's write failed: the draft stays, and the
/// failure is reported in words.
#[test]
fn a_cut_whose_write_failed_leaves_the_draft_and_says_so() {
    let mut s = two_messages();
    s.composer.refocus();
    s.composer.text = "to be cut".into();
    handle_command(&mut s, Command::Cut);
    let effects = handle_clipboard_unavailable(CopyOrCut::Cut);
    assert_eq!(s.composer.text, "to be cut", "nothing was lost");
    assert!(
        effects.iter().any(|e| matches!(e, Effect::Report(_))),
        "{effects:?}"
    );
}

/// A press on the RIGHT half of a glyph and a drag to the LEFT must
/// select FROM that glyph - the glyph you pressed on is yours. The
/// user: pressed on the "r" of "computer", dragged left, and the copy
/// was "compute" ([PAIN] #63 survived its first fix). The anchor is a
/// boundary, and which boundary only the first move can decide: so
/// the press records the glyph (`utf16` is its start, `trailing` says
/// the mouse was past its midpoint) and the first extend resolves it.
#[test]
fn a_drag_left_from_the_right_half_of_a_glyph_takes_the_glyph() {
    let mut s = two_messages();
    let r = text_row(&s, 2);
    // Press on "t" in "alpha beta": the "t" starts at 8, "a" ends it at 9.
    let on_t = selection::Pos {
        block: 2,
        row: r,
        utf16: 8,
        trailing: true,
    };
    s.selection_anchor(on_t);
    // Drag left onto the "b" (6), its left half.
    let on_b = selection::Pos {
        block: 2,
        row: r,
        utf16: 6,
        trailing: false,
    };
    s.selection_extend(on_b);
    s.selection_end(on_b, &all_rows(&s));
    assert_eq!(
        s.selection.as_ref().map(|sel| sel.text.as_str()),
        Some("bet"),
        "the glyph the press was on must be the selection's edge"
    );
}

/// And a drag RIGHT from the same press takes the glyph too: "t" and
/// onward. The two tests together are the rule - the pressed glyph
/// belongs to the selection whichever way the drag leaves it.
#[test]
fn a_drag_right_from_the_right_half_of_a_glyph_takes_the_glyph() {
    let mut s = two_messages();
    let r = text_row(&s, 2);
    let on_t = selection::Pos {
        block: 2,
        row: r,
        utf16: 8,
        trailing: true,
    };
    // Release on the LEFT half of the "a" at 9: the right edge is the
    // glyph's start, so "t" and the "a" at 9 are in, and the glyph
    // under the mouse is not - the mirror of the leftward case. (The
    // row is "alpha beta"; "t" is at 8, "a" at 9.)
    let end = selection::Pos {
        block: 2,
        row: r,
        utf16: 9,
        trailing: false,
    };
    s.selection_anchor(on_t);
    s.selection_extend(end);
    s.selection_end(end, &all_rows(&s));
    assert_eq!(s.selection.as_ref().map(|sel| sel.text.as_str()), Some("t"));
}

/// Press on the right half of "t", release on the right half of the
/// "a" after it: both glyphs are the user's - "ta".
#[test]
fn a_drag_right_ending_on_a_glyphs_right_half_takes_that_glyph() {
    let mut s = two_messages();
    let r = text_row(&s, 2);
    let on_t = selection::Pos {
        block: 2,
        row: r,
        utf16: 8,
        trailing: true,
    };
    let on_a = selection::Pos {
        block: 2,
        row: r,
        utf16: 9,
        trailing: true,
    };
    s.selection_anchor(on_t);
    s.selection_extend(on_a);
    s.selection_end(on_a, &all_rows(&s));
    assert_eq!(
        s.selection.as_ref().map(|sel| sel.text.as_str()),
        Some("ta")
    );
}

#[test]
fn table_selection_and_visible_text_share_tsv_offsets() {
    let mut s = AppState::default();
    s.transcript.push(ChatBlock::Response {
        text: "| L | R |\n| --- | --- |\n| **a** | b |".into(),
        expanded: false,
    });
    assert!(super::visible_text(&s).contains("\nL\tR\na\tb\n"));
    let at = |utf16| selection::Pos {
        block: 0,
        row: 0,
        utf16,
        trailing: false,
    };
    assert_eq!(select(&s, at(4), at(7)).text, "a\tb");
    assert_eq!(select(&s, at(7), at(2)).text, "R\na\tb");
}
