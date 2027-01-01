//! The transcript selection, decided without a window.
//!
//! A position is LOGICAL - a block, a row within it, and a UTF-16
//! offset within that row's text - never a pixel: the floor turns a
//! click into a position through the layout, and the app turns a range
//! of positions into text. The text a selection copies is CAPTURED when
//! the selection is made, not re-read at copy time: a streaming reply
//! grows under the highlight every delta, and what the user swept over
//! is what they meant, not whatever the block says by the time Ctrl+C
//! arrives.

use super::layout::Row;

/// A logical position in the transcript: the glyph at `utf16` (its
/// start), and whether the mouse was past that glyph's midpoint when
/// the floor found it. `trailing` is what makes a press grab the glyph
/// it is on: a leftward drag from the right half selects FROM the
/// glyph, a rightward one THROUGH it ([PAIN] #63).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pos {
    pub block: usize,
    pub row: usize,
    pub utf16: u32,
    pub trailing: bool,
}

impl Pos {
    /// The boundary this position names when it is the selection's
    /// LEFT edge: the glyph's start - the pressed glyph is inside,
    /// whichever half of it the mouse was on.
    pub fn left_edge(&self) -> u32 {
        self.utf16
    }

    /// The boundary when it is the RIGHT edge: past the glyph - the
    /// pressed glyph is inside from this side too. A press grabs the
    /// glyph, not a boundary; where the drag ENDS is the user's own
    /// edge, and `Pos::release_edge` reads the half there.
    pub fn right_edge(&self) -> u32 {
        self.utf16 + 1
    }

    /// The boundary for the FOCUS - where the drag ends: the mouse's
    /// own half of the glyph decides, so a drag that stops on a
    /// glyph's left half selects up to it and one that stops on its
    /// right half selects through it, as in every text editor.
    pub fn release_edge(&self, left: bool) -> u32 {
        if left {
            self.utf16
        } else if self.trailing {
            self.utf16 + 1
        } else {
            self.utf16
        }
    }
}

/// A selection: where it started, where it ended, and the text it
/// covers - in document order, so `anchor <= focus` always.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Selection {
    pub anchor: Pos,
    pub focus: Pos,
    /// The display text between anchor and focus, as it was when the
    /// mouse came up.
    pub text: String,
}

/// The display text between `sel`'s anchor and focus, in document
/// order. Rows are joined with a newline (a row IS a line); blocks with
/// a blank line. A position past the end of its row reads as the end; a
/// position in a block or row that no longer exists yields the empty
/// string - the caller clears the selection.
pub fn text(rows: &[Vec<Row>], sel: &Selection) -> String {
    let mut out = String::new();
    let mut last_block = None;
    for (b, r, a, z) in ranges(rows, sel) {
        let t = row_text(&rows[b][r]).unwrap_or_default();
        if let Some(prev) = last_block {
            out.push_str(if prev == b { "\n" } else { "\n\n" });
        }
        last_block = Some(b);
        out.push_str(&slice_utf16(t, a, z));
    }
    out
}

/// The selected UTF-16 range of every row the selection touches, in
/// document order: `(block, row, from, to)`. Rows with no text (the
/// Copy button) are skipped. A stale position yields nothing. This is
/// the ONE walk: `text` copies what this says, and the floor paints
/// what this says, so the highlight and the clipboard cannot disagree.
pub fn ranges(rows: &[Vec<Row>], sel: &Selection) -> Vec<(usize, usize, usize, usize)> {
    let (from, to) = ordered(sel);
    let mut out = Vec::new();
    for b in from.block..=to.block {
        let Some(rows) = rows.get(b) else {
            return Vec::new();
        };
        // The first block starts at `from.row`; the last ends at
        // `to.row`; a block in between takes every row.
        let first = if b == from.block { from.row } else { 0 };
        let last = if b == to.block {
            to.row
        } else {
            rows.len().saturating_sub(1)
        };
        for r in first..=last {
            let Some(row) = rows.get(r) else {
                return Vec::new();
            };
            let Some(t) = row_text(row) else {
                continue;
            };
            let units = t.encode_utf16().count();
            // Which end is the anchor (the press: the glyph is the
            // user's, both halves) and which the focus (the release:
            // the mouse's half is the edge) - `ordered` has put them
            // in document order, so the anchor may be either.
            let (anchor_is_from, anchor_is_to) = (sel.anchor <= sel.focus, sel.anchor > sel.focus);
            let (a, z) = if b == from.block && r == from.row && b == to.block && r == to.row {
                let a = if anchor_is_from {
                    from.left_edge()
                } else {
                    from.release_edge(true)
                };
                let z = if anchor_is_to {
                    to.right_edge()
                } else {
                    to.release_edge(false)
                };
                (a as usize, z as usize)
            } else if b == from.block && r == from.row {
                let a = if anchor_is_from {
                    from.left_edge()
                } else {
                    from.release_edge(true)
                };
                (a as usize, units)
            } else if b == to.block && r == to.row {
                let z = if anchor_is_to {
                    to.right_edge()
                } else {
                    to.release_edge(false)
                };
                (0, z as usize)
            } else {
                (0, units)
            };
            out.push((b, r, a.min(z), z.min(units)));
        }
    }
    out
}

/// `sel` with anchor and focus in document order.
pub fn ordered(sel: &Selection) -> (Pos, Pos) {
    if sel.anchor <= sel.focus {
        (sel.anchor, sel.focus)
    } else {
        (sel.focus, sel.anchor)
    }
}

/// The index of block `block`'s first text row - the `Text` or
/// `RichText` row a drag over a message starts on. `None` for a block
/// that is not there or has no text (a tool call, an approval).
pub fn text_row_of(blocks: &[(super::layout::Frame, Vec<Row>)], block: usize) -> Option<usize> {
    blocks
        .get(block)?
        .1
        .iter()
        .position(|r| row_text(r).is_some())
}

/// The text a `Row` displays, or `None` for a button or input.
pub fn row_text(row: &Row) -> Option<&str> {
    match row {
        Row::Text(t, _) | Row::RichText { text: t, .. } | Row::Table { text: t, .. } => Some(t),
        Row::Button { .. } | Row::Input { .. } => None,
    }
}

/// The text between UTF-16 offsets `a` and `z`, never splitting a
/// surrogate pair: an offset that lands inside one snaps to the start
/// of the pair.
fn slice_utf16(t: &str, a: usize, z: usize) -> String {
    let units: Vec<u16> = t.encode_utf16().collect();
    let is_high = |i: usize| i < units.len() && (0xD800..0xDC00).contains(&units[i]);
    let is_low = |i: usize| i < units.len() && (0xDC00..0xE000).contains(&units[i]);
    // An offset between a high surrogate and its low is inside a
    // pair. Step back to the high: the pair is whole or not present at
    // all - never a lone half.
    let snap = |i: usize| -> usize {
        let i = i.min(units.len());
        if i > 0 && is_high(i - 1) && is_low(i) {
            i - 1
        } else {
            i
        }
    };
    let a = snap(a);
    let z = snap(z).max(a);
    String::from_utf16(&units[a..z]).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slice_never_splits_a_surrogate_pair() {
        // U+1F600 is two UTF-16 units.
        let t = "a\u{1F600}b";
        assert_eq!(slice_utf16(t, 0, 3), "a\u{1F600}");
        // Offset 2 is inside the pair; it snaps back to 1.
        assert_eq!(slice_utf16(t, 0, 2), "a");
        assert_eq!(slice_utf16(t, 2, 3), "\u{1F600}");
    }
}
