//! Truncating text for display, ported from rho-egui's
//! `util/formatting.rs` with its tests.
//!
//! All three cut by `char`s, never bytes, so a cut never splits a
//! multi-byte glyph. [`cap_head_lines`] additionally backs up to a line
//! boundary so the kept text stays well-formed markdown: a hard cut at an
//! exact character count lands inside a list item, a code fence or a table
//! row, and the result reads as broken output rather than a preview.
#![forbid(unsafe_code)]

/// Return the first `max` characters and note how many were omitted.
pub fn cap_head(value: &str, max: usize) -> String {
    let count = value.chars().count();
    if count <= max {
        value.to_owned()
    } else {
        let head: String = value.chars().take(max).collect();
        format!("{head}\n\u{2026} ({} more chars)", count - max)
    }
}

/// Return the last `max` characters and note how many earlier ones were
/// omitted.
pub fn cap_tail(value: &str, max: usize) -> String {
    let count = value.chars().count();
    if count <= max {
        value.to_owned()
    } else {
        let tail: String = value.chars().skip(count - max).collect();
        format!("\u{2026} ({} earlier chars)\n{tail}", count - max)
    }
}

/// Never keep fewer than this many characters when backing up to a boundary.
const MIN_KEPT_CHARS: usize = 80;

/// Truncate to `max` characters, backing up to a line boundary.
///
/// Two rules, applied in order:
///   1. never end on an odd number of ``` fences - that would leave a code
///      block unterminated, so back up past the opening fence;
///   2. otherwise end at the last line break, provided it is not so far
///      back that little text would remain.
pub fn cap_head_lines(value: &str, max: usize) -> String {
    let count = value.chars().count();
    if count <= max {
        return value.to_owned();
    }
    let head: String = value.chars().take(max).collect();

    let mut cut = match head.rfind('\n') {
        Some(idx) if idx >= MIN_KEPT_CHARS.min(max) => idx,
        // No usable line break: fall back to the last whitespace so a long
        // line does not end mid-word.
        _ => last_whitespace(&head).unwrap_or(max),
    };

    // A dangling ``` fence renders as an open code block to the end of the
    // message. Back up to before the opening fence when there is one.
    if count_fences(&head[..cut]) % 2 == 1
        && let Some(idx) = head[..cut].rfind("```")
    {
        cut = head[..idx].rfind('\n').unwrap_or(0);
    }

    // Never end on a bare list marker: a trailing "-" renders as an empty
    // bullet with nothing in it, which looks like a rendering fault.
    if let Some(idx) = head[..cut].rfind('\n') {
        let line = &head[idx + 1..cut];
        if line.len() <= 2 && line.chars().all(|c| c == '-' || c == '*' || c == '+') {
            cut = idx;
        }
    }

    let kept: String = head.chars().take(cut).collect();
    let kept_count = kept.chars().count();
    let omitted = format_thousands(count.saturating_sub(kept_count));
    format!("{kept}\n\n[...{omitted} more chars...]")
}

fn last_whitespace(s: &str) -> Option<usize> {
    s.char_indices()
        .rev()
        .find(|(_, c)| c.is_whitespace())
        .map(|(i, _)| i)
}

/// Count ``` fence markers in `s`.
fn count_fences(s: &str) -> usize {
    s.matches("```").count()
}

/// Group digits: `1234567` -> `1,234,567`.
fn format_thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
// Tests unwrap and assert by name: that is what tests are for.
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    #[test]
    fn cap_head_truncates_with_suffix() {
        assert_eq!(cap_head("hello world", 5), "hello\n\u{2026} (6 more chars)");
    }

    #[test]
    fn cap_tail_truncates_with_prefix() {
        assert_eq!(
            cap_tail("hello world", 5),
            "\u{2026} (6 earlier chars)\nworld"
        );
    }

    #[test]
    fn cap_head_lines_passes_through_short_text() {
        assert_eq!(cap_head_lines("short", 100), "short");
    }

    #[test]
    fn cap_head_lines_backs_up_to_a_line_break() {
        // A hard cut at 28 would land inside the second list item and leave
        // the markdown half-open.
        let text = "# Title\n\n- alpha beta gamma\n- delta epsilon zeta";
        let out = cap_head_lines(text, 28);
        assert!(
            out.starts_with("# Title\n\n- alpha beta gamma"),
            "kept text should stop at the line break, got: {out:?}"
        );
    }

    #[test]
    fn cap_head_lines_never_ends_on_a_bare_list_marker() {
        // A 30-char budget lands right after the "-" of the second item.
        let text = "# Title\n\n- alpha beta gamma\n- delta epsilon zeta";
        let out = cap_head_lines(text, 30);
        let kept = out.split("\n\n[").next().unwrap();
        assert!(
            !kept.trim_end().ends_with('-'),
            "must not end on a dangling bullet, got: {kept:?}"
        );
    }

    #[test]
    fn cap_head_lines_does_not_split_an_unclosed_fence() {
        let text = "before\n\n```rust\nfn main() {}\nlet x = 1;\nlet y = 2;\n```\n\nafter";
        let out = cap_head_lines(text, 20);
        // The fence starts after the budget, so the prefix must not contain a
        // stray opening fence with no closing one.
        let opens = out.matches("```").count();
        assert_eq!(opens % 2, 0, "unbalanced code fence in: {out:?}");
    }

    #[test]
    fn cap_head_lines_keeps_most_of_a_single_long_line() {
        // No line break within reach of the budget, so we must not give back
        // almost the whole allowance looking for one.
        let text = "x".repeat(100);
        let out = cap_head_lines(&text, 40);
        let kept = out.split("\n\n[").next().unwrap();
        assert!(
            kept.len() >= 30,
            "single-line text should keep most of itself, kept {}",
            kept.len()
        );
    }

    #[test]
    fn cap_head_lines_reports_omitted_count() {
        let text = "a".repeat(2000);
        let out = cap_head_lines(&text, 100);
        assert!(out.contains("more chars"), "missing suffix: {out:?}");
    }

    #[test]
    fn format_thousands_groups_digits() {
        assert_eq!(format_thousands(0), "0");
        assert_eq!(format_thousands(999), "999");
        assert_eq!(format_thousands(1_000), "1,000");
        assert_eq!(format_thousands(1_234_567), "1,234,567");
    }
}
