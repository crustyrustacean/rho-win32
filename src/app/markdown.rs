//! A small, pure CommonMark-subset parser for assistant responses.
//!
//! Turns raw response text into structured [`MdBlock`]s (paragraphs,
//! headings, fenced code blocks, lists, tables, blockquotes, horizontal rules)
//! with inline [`Span`]s (bold, italic, bold+italic, inline code,
//! strikethrough, links). Everything uses UTF-16 code-unit ranges so
//! DirectWrite can style a single `IDWriteTextLayout` per block without
//! re-encoding or guessing byte offsets.
//!
//! Zero unsafe code, zero extra dependencies, fully unit-tested.
#![forbid(unsafe_code)]

/// Inline formatting style on a range of UTF-16 code units.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SpanKind {
    Bold,
    Italic,
    BoldItalic,
    Code,
    Strike,
    Link,
}

/// A styled range inside a line's plain text, in UTF-16 code units
/// (`start` and `len` match `DWRITE_TEXT_RANGE` directly).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: u32,
    pub len: u32,
    pub kind: SpanKind,
}

/// One parsed line of plain text plus its inline formatting spans.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RichText {
    pub text: String,
    pub spans: Vec<Span>,
}

impl RichText {
    pub fn plain(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            spans: Vec::new(),
        }
    }
}

/// Horizontal alignment of a table column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

/// Block-level Markdown element emitted by [`parse`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MdBlock {
    Heading {
        level: u8,
        text: RichText,
    },
    Paragraph(RichText),
    CodeBlock {
        lang: Option<String>,
        code: String,
    },
    ListItem {
        marker: String,
        text: RichText,
    },
    BlockQuote(RichText),
    Table {
        align: Vec<Align>,
        rows: Vec<Vec<RichText>>,
    },
    Rule,
}

/// Parse a response string into block-level Markdown elements.
pub fn parse(input: &str) -> Vec<MdBlock> {
    let lines: Vec<&str> = input.lines().collect();
    let mut blocks = Vec::new();
    let mut i = 0;
    // Synthetic (padding) cells are budgeted per RESPONSE, not per table:
    // the cap on a response is ~12k chars, and a dozen wide tables each
    // just under a per-table limit would still render thousands of empty
    // layouts. Exhausted, the rest of a table is prose - never lost.
    let mut padding_left = 4096_u32;

    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim();

        if trimmed.is_empty() {
            i += 1;
            continue;
        }

        // Fenced code block: ``` or ~~~
        if let Some((fence_ch, fence_len, lang)) = parse_fence_open(line) {
            i += 1;
            let mut code_lines = Vec::new();
            while i < lines.len() {
                if is_fence_close(lines[i], fence_ch, fence_len) {
                    i += 1;
                    break;
                }
                code_lines.push(lines[i]);
                i += 1;
            }
            blocks.push(MdBlock::CodeBlock {
                lang,
                code: code_lines.join("\n"),
            });
            continue;
        }

        // Horizontal rule: ---, ***, ___
        if is_rule(trimmed) {
            blocks.push(MdBlock::Rule);
            i += 1;
            continue;
        }

        // ATX heading: # .. ######
        if let Some((level, body)) = parse_heading(line) {
            blocks.push(MdBlock::Heading {
                level,
                text: parse_inline(body),
            });
            i += 1;
            continue;
        }

        // Blockquote: > ... (merge consecutive quote lines)
        if let Some(first) = strip_quote(line) {
            let mut quote_lines = vec![first.trim_end().to_owned()];
            i += 1;
            while i < lines.len() {
                if let Some(next) = strip_quote(lines[i]) {
                    quote_lines.push(next.trim_end().to_owned());
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(MdBlock::BlockQuote(parse_inline(&quote_lines.join(
                "
",
            ))));
            continue;
        }

        // List item: -, *, +, or 1.
        if let Some((marker, body)) = parse_list_item(line) {
            let mut item_lines = vec![body.to_owned()];
            i += 1;
            // Continuation lines indented by at least 2 spaces join the item.
            while i < lines.len() {
                let next = lines[i];
                if starts_block(next) || table_header(&lines[i..]).is_some() {
                    break;
                }
                if next.starts_with("  ") || next.starts_with(char::from(9)) {
                    item_lines.push(next.trim().to_owned());
                    i += 1;
                } else {
                    break;
                }
            }
            blocks.push(MdBlock::ListItem {
                marker,
                text: parse_inline(&item_lines.join(" ")),
            });
            continue;
        }

        if let Some((header, align)) = table_header(&lines[i..]) {
            let mut rows = vec![header.into_iter().map(table_cell).collect()];
            i += 2;
            // A wide header followed by many short rows must not create
            // quadratic numbers of empty RichTexts. Resume parsing as prose
            // at the first row that would exhaust the response's budget.
            while let Some(&next) = lines.get(i) {
                if starts_block(next) {
                    break;
                }
                let Some(cells) = table_cells(next) else {
                    break;
                };
                let missing = align.len().saturating_sub(cells.len()) as u32;
                if missing > padding_left {
                    break;
                }
                padding_left -= missing;
                let mut row: Vec<_> = cells
                    .into_iter()
                    .take(align.len())
                    .map(table_cell)
                    .collect();
                row.resize_with(align.len(), || RichText::plain(""));
                rows.push(row);
                i += 1;
            }
            blocks.push(MdBlock::Table { align, rows });
            continue;
        }

        // Paragraph: collect contiguous non-special lines.
        let mut para = vec![line.trim_end().to_owned()];
        i += 1;
        while i < lines.len() {
            let next = lines[i];
            if starts_block(next) || table_header(&lines[i..]).is_some() {
                break;
            }
            para.push(next.trim_end().to_owned());
            i += 1;
        }
        blocks.push(MdBlock::Paragraph(parse_inline(&para.join(
            "
",
        ))));
    }

    blocks
}

fn starts_block(line: &str) -> bool {
    line.trim().is_empty()
        || parse_fence_open(line).is_some()
        || parse_heading(line).is_some()
        || parse_list_item(line).is_some()
        || strip_quote(line).is_some()
        || is_rule(line.trim())
}

fn table_header<'a>(lines: &[&'a str]) -> Option<(Vec<&'a str>, Vec<Align>)> {
    let [header, divider, ..] = lines else {
        return None;
    };
    if !divider.contains('-') {
        return None;
    }
    let mut align = Vec::new();
    for cell in table_cells(divider)? {
        let dashes = cell.strip_prefix(':').unwrap_or(cell);
        let dashes = dashes.strip_suffix(':').unwrap_or(dashes);
        if dashes.is_empty() || !dashes.bytes().all(|b| b == b'-') {
            return None;
        }
        align.push(match (cell.starts_with(':'), cell.ends_with(':')) {
            (true, true) => Align::Center,
            (false, true) => Align::Right,
            _ => Align::Left,
        });
    }
    let cells = table_cells(header)?;
    (cells.len() == align.len()).then_some((cells, align))
}

// Only structural pipes count, including the optional outer ones. An
// unmatched backtick run is literal and cannot hide the next separator.
fn table_cells(line: &str) -> Option<Vec<&str>> {
    let line = line.trim();
    if !line.contains('|') {
        return None;
    }
    let bytes = line.as_bytes();
    let mut cells = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if bytes.get(i + 1).is_some_and(u8::is_ascii_punctuation) => i += 2,
            b'`' => {
                let run = bytes[i..].iter().take_while(|&&b| b == b'`').count();
                i += run;
                if let Some(close) = find_exact_ticks(&line[i..], run) {
                    i += close + run;
                }
            }
            b'|' => {
                if i != 0 {
                    cells.push(line[start..i].trim());
                }
                i += 1;
                start = i;
            }
            _ => i += 1,
        }
    }
    if start == 0 {
        return None;
    }
    if start < line.len() {
        cells.push(line[start..].trim());
    }
    (!cells.is_empty()).then_some(cells)
}

fn table_cell(cell: &str) -> RichText {
    // Table escapes apply even inside code spans, before inline styling.
    if cell.contains(r"\|") {
        parse_inline(&cell.replace(r"\|", "|"))
    } else {
        parse_inline(cell)
    }
}

fn parse_fence_open(line: &str) -> Option<(char, usize, Option<String>)> {
    let s = line.trim_start();
    let ch = s.chars().next()?;
    if ch != '`' && ch != '~' {
        return None;
    }
    let len = s.chars().take_while(|&c| c == ch).count();
    if len < 3 {
        return None;
    }
    let rest = s[len..].trim();
    // Backtick info strings cannot contain backticks (otherwise it's inline code).
    if ch == '`' && rest.contains('`') {
        return None;
    }
    let lang = if rest.is_empty() {
        None
    } else {
        Some(rest.split_whitespace().next().unwrap_or(rest).to_owned())
    };
    Some((ch, len, lang))
}

fn is_fence_close(line: &str, fence_ch: char, min_len: usize) -> bool {
    let s = line.trim_start();
    let len = s.chars().take_while(|&c| c == fence_ch).count();
    len >= min_len && s[len..].trim().is_empty()
}

fn is_rule(trimmed: &str) -> bool {
    let chars: Vec<char> = trimmed.chars().filter(|c| !c.is_whitespace()).collect();
    if chars.len() < 3 {
        return false;
    }
    let first = chars[0];
    (first == '-' || first == '*' || first == '_') && chars.iter().all(|&c| c == first)
}

fn parse_heading(line: &str) -> Option<(u8, &str)> {
    let s = line.trim_start();
    let level = s.chars().take_while(|&c| c == '#').count();
    if !(1..=6).contains(&level) {
        return None;
    }
    let rest = &s[level..];
    let body = if rest.is_empty() {
        ""
    } else if let Some(b) = rest.strip_prefix(' ') {
        b.trim_end_matches('#').trim()
    } else {
        rest.strip_prefix(char::from(9))?
            .trim_end_matches('#')
            .trim()
    };
    Some((level as u8, body))
}

fn strip_quote(line: &str) -> Option<&str> {
    let s = line.trim_start();
    let rest = s.strip_prefix('>')?;
    Some(rest.strip_prefix(' ').unwrap_or(rest))
}

fn parse_list_item(line: &str) -> Option<(String, &str)> {
    let indent_len = line.len() - line.trim_start().len();
    let s = &line[indent_len..];
    let indent = "  ".repeat(indent_len / 2);
    // Unordered: -, *, +
    for ch in ['-', '*', '+'] {
        if let Some(rest) = s.strip_prefix(ch)
            && let Some(body) = rest.strip_prefix(' ')
        {
            return Some((format!("{indent}• "), body.trim_end()));
        }
    }
    // Ordered: 1. item or 1) item
    let digits = s.bytes().take_while(|b| b.is_ascii_digit()).count();
    if digits > 0 && digits < 10 {
        let after = &s[digits..];
        if (after.starts_with(". ") || after.starts_with(") ")) && after.len() >= 2 {
            let num = &s[..digits];
            let sep = &after[..1];
            return Some((format!("{indent}{num}{sep} "), after[2..].trim_end()));
        }
    }
    None
}

/// Parse inline Markdown inside a single block into plain text plus
/// UTF-16 [`Span`] ranges.
///
/// Supports `` `code` ``, `***bold italic***`, `**bold**`, `__bold__`,
/// `*italic*`, `_italic_` (word-boundary guarded so `foo_bar` stays literal),
/// `~~strike~~`, and `[label](url)` (rendered as `label` with `Link` style).
pub fn parse_inline(input: &str) -> RichText {
    let mut out = String::with_capacity(input.len());
    let mut spans = Vec::new();
    let mut utf16_len = 0u32;
    let bytes = input.as_bytes();
    let mut i = 0;

    let push_char = |out: &mut String, utf16_len: &mut u32, ch: char| {
        out.push(ch);
        *utf16_len += ch.len_utf16() as u32;
    };
    let push_str = |out: &mut String, utf16_len: &mut u32, s: &str| {
        out.push_str(s);
        *utf16_len += s.encode_utf16().count() as u32;
    };

    while i < bytes.len() {
        let rest = &input[i..];

        // Backslash escape for ASCII punctuation.
        if bytes[i] == b'\\' && i + 1 < bytes.len() && bytes[i + 1].is_ascii_punctuation() {
            push_char(&mut out, &mut utf16_len, bytes[i + 1] as char);
            i += 2;
            continue;
        }

        // Inline code span: `...` (multi-backtick supported).
        if bytes[i] == b'`' {
            let tick_len = rest.bytes().take_while(|&b| b == b'`').count();
            let ticks = &rest[..tick_len];
            let after = &rest[tick_len..];
            if let Some(close) = find_exact_ticks(after, tick_len) {
                let mut inner = &after[..close];
                // CommonMark rule: strip one single leading and trailing space
                // when both are present and content is not all spaces.
                if inner.len() >= 2
                    && inner.starts_with(' ')
                    && inner.ends_with(' ')
                    && inner.chars().any(|c| c != ' ')
                {
                    inner = &inner[1..inner.len() - 1];
                }
                let start = utf16_len;
                push_str(&mut out, &mut utf16_len, inner);
                let len = utf16_len - start;
                if len > 0 {
                    spans.push(Span {
                        start,
                        len,
                        kind: SpanKind::Code,
                    });
                }
                i += tick_len + close + ticks.len();
                continue;
            }
            // Unclosed run: emit verbatim so we don't rescan inside it.
            push_str(&mut out, &mut utf16_len, ticks);
            i += tick_len;
            continue;
        }

        // Inline link: [label](url) -> render label with Link span.
        if bytes[i] == b'['
            && let Some((label, consumed)) = parse_link(rest)
        {
            let start = utf16_len;
            push_str(&mut out, &mut utf16_len, label);
            let len = utf16_len - start;
            if len > 0 {
                spans.push(Span {
                    start,
                    len,
                    kind: SpanKind::Link,
                });
            }
            i += consumed;
            continue;
        }

        // Strikethrough: ~~...~~
        if rest.starts_with("~~")
            && let Some(end) = find_delim(&rest[2..], "~~")
            && end > 0
        {
            let inner = &rest[2..2 + end];
            let start = utf16_len;
            push_nested_inline(
                inner,
                SpanKind::Strike,
                &mut out,
                &mut utf16_len,
                &mut spans,
            );
            i += 2 + end + 2;
            let _ = start;
            continue;
        }

        // Bold + Italic: ***...***
        if rest.starts_with("***")
            && let Some(end) = find_delim(&rest[3..], "***")
            && end > 0
        {
            let inner = &rest[3..3 + end];
            push_nested_inline(
                inner,
                SpanKind::BoldItalic,
                &mut out,
                &mut utf16_len,
                &mut spans,
            );
            i += 3 + end + 3;
            continue;
        }

        // Bold: **...** or __...__
        if (rest.starts_with("**") || rest.starts_with("__"))
            && (rest.starts_with("**") || is_word_boundary_before(input, i))
        {
            let delim = &rest[..2];
            if let Some(end) = find_delim(&rest[2..], delim)
                && end > 0
                && (delim == "**" || is_word_boundary_after(input, i + 2 + end + 2))
            {
                let inner = &rest[2..2 + end];
                push_nested_inline(inner, SpanKind::Bold, &mut out, &mut utf16_len, &mut spans);
                i += 2 + end + 2;
                continue;
            }
        }

        // Italic: *...* or _..._
        if (bytes[i] == b'*' || bytes[i] == b'_')
            && (bytes[i] == b'*' || is_word_boundary_before(input, i))
        {
            let ch = bytes[i] as char;
            let delim = &rest[..1];
            if !rest.starts_with(if ch == '*' { "**" } else { "__" })
                && let Some(end) = find_single_delim(&rest[1..], bytes[i])
                && end > 0
                && (bytes[i] == b'*' || is_word_boundary_after(input, i + 1 + end + 1))
            {
                let inner = &rest[1..1 + end];
                // Do not treat `* ` at the start of italic as valid emphasis.
                if !inner.starts_with(' ') && !inner.ends_with(' ') {
                    push_nested_inline(
                        inner,
                        SpanKind::Italic,
                        &mut out,
                        &mut utf16_len,
                        &mut spans,
                    );
                    i += 1 + end + delim.len();
                    continue;
                }
            }
        }

        // Regular UTF-8 character.
        let ch = rest.chars().next().unwrap_or('\0');
        push_char(&mut out, &mut utf16_len, ch);
        i += ch.len_utf8();
    }

    RichText { text: out, spans }
}

fn push_nested_inline(
    inner: &str,
    outer: SpanKind,
    out: &mut String,
    utf16_len: &mut u32,
    spans: &mut Vec<Span>,
) {
    let start = *utf16_len;
    let parsed = parse_inline(inner);
    out.push_str(&parsed.text);
    let len = parsed.text.encode_utf16().count() as u32;
    *utf16_len += len;
    if len > 0 {
        spans.push(Span {
            start,
            len,
            kind: outer,
        });
    }
    for sp in parsed.spans {
        spans.push(Span {
            start: start + sp.start,
            len: sp.len,
            kind: sp.kind,
        });
    }
}

fn find_exact_ticks(s: &str, want: usize) -> Option<usize> {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'`' {
            let run = b[i..].iter().take_while(|&&c| c == b'`').count();
            if run == want {
                return Some(i);
            }
            i += run;
        } else {
            i += 1;
        }
    }
    None
}

fn find_delim(s: &str, delim: &str) -> Option<usize> {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 1 < b.len() {
            // Skip the backslash and the CHARACTER it escapes - which may be
            // more than one byte. Skipping two bytes landed inside a
            // multibyte character and panicked on the slice ([PAIN] #66]).
            i += 1 + s[i + 1..].chars().next().map_or(1, char::len_utf8);
            continue;
        }
        // Skip inline code spans when searching for closing emphasis.
        if b[i] == b'`' {
            let run = b[i..].iter().take_while(|&&c| c == b'`').count();
            if let Some(close) = find_exact_ticks(&s[i + run..], run) {
                i += run + close + run;
                continue;
            }
            i += run;
            continue;
        }
        if s[i..].starts_with(delim) {
            return Some(i);
        }
        let ch = s[i..].chars().next().unwrap_or('\0');
        i += ch.len_utf8();
    }
    None
}

fn find_single_delim(s: &str, ch: u8) -> Option<usize> {
    let b = s.as_bytes();
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'\\' && i + 1 < b.len() {
            // Skip the backslash and the CHARACTER it escapes - which may be
            // more than one byte. Skipping two bytes landed inside a
            // multibyte character and panicked on the slice ([PAIN] #66]).
            i += 1 + s[i + 1..].chars().next().map_or(1, char::len_utf8);
            continue;
        }
        if b[i] == b'`' {
            let run = b[i..].iter().take_while(|&&c| c == b'`').count();
            if let Some(close) = find_exact_ticks(&s[i + run..], run) {
                i += run + close + run;
                continue;
            }
            i += run;
            continue;
        }
        if b[i] == ch {
            // Skip doubled delimiters (e.g. `**` inside `*...*`).
            if i + 1 < b.len() && b[i + 1] == ch {
                i += 2;
                continue;
            }
            return Some(i);
        }
        let c = s[i..].chars().next().unwrap_or('\0');
        i += c.len_utf8();
    }
    None
}

fn parse_link(rest: &str) -> Option<(&str, usize)> {
    let close_bracket = rest[1..].find(']')? + 1;
    let after = &rest[close_bracket + 1..];
    if !after.starts_with('(') {
        return None;
    }
    let close_paren = after[1..].find(')')? + 1;
    let label = &rest[1..close_bracket];
    let consumed = close_bracket + 1 + close_paren + 1;
    Some((label, consumed))
}

fn is_word_boundary_before(s: &str, byte_idx: usize) -> bool {
    s[..byte_idx]
        .chars()
        .next_back()
        .is_none_or(|c| !c.is_alphanumeric())
}

fn is_word_boundary_after(s: &str, byte_idx: usize) -> bool {
    s[byte_idx..]
        .chars()
        .next()
        .is_none_or(|c| !c.is_alphanumeric())
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use super::*;

    fn slice_utf16(text: &str, sp: Span) -> String {
        let units: Vec<u16> = text.encode_utf16().collect();
        let s = sp.start as usize;
        let e = s + sp.len as usize;
        String::from_utf16(&units[s..e]).unwrap()
    }

    #[test]
    fn parses_headings_paragraphs_rules_and_quotes() {
        let md = "# Title\n\nHello **world**.\n\n---\n\n> Quoted *line*\n> second";
        let blocks = parse(md);
        assert_eq!(blocks.len(), 4);
        assert_eq!(
            blocks[0],
            MdBlock::Heading {
                level: 1,
                text: RichText::plain("Title")
            }
        );
        match &blocks[1] {
            MdBlock::Paragraph(rt) => {
                assert_eq!(rt.text, "Hello world.");
                assert_eq!(rt.spans.len(), 1);
                assert_eq!(rt.spans[0].kind, SpanKind::Bold);
                assert_eq!(slice_utf16(&rt.text, rt.spans[0]), "world");
            }
            other => panic!("expected paragraph, got {other:?}"),
        }
        assert_eq!(blocks[2], MdBlock::Rule);
        match &blocks[3] {
            MdBlock::BlockQuote(rt) => {
                assert_eq!(rt.text, "Quoted line\nsecond");
                assert_eq!(rt.spans.len(), 1);
                assert_eq!(rt.spans[0].kind, SpanKind::Italic);
                assert_eq!(slice_utf16(&rt.text, rt.spans[0]), "line");
            }
            other => panic!("expected blockquote, got {other:?}"),
        }
    }

    #[test]
    fn parses_fenced_code_blocks_without_inline_parsing() {
        let md = "```rust\nlet x = **not bold**;\n```\n\n~~~py\nprint(1)";
        let blocks = parse(md);
        assert_eq!(
            blocks,
            vec![
                MdBlock::CodeBlock {
                    lang: Some("rust".into()),
                    code: "let x = **not bold**;".into(),
                },
                MdBlock::CodeBlock {
                    lang: Some("py".into()),
                    code: "print(1)".into(),
                },
            ]
        );
    }

    #[test]
    fn parses_unordered_and_ordered_lists_with_continuations() {
        let md = "- first\n  continued\n- second\n\n1. alpha\n2. beta";
        let blocks = parse(md);
        assert_eq!(
            blocks,
            vec![
                MdBlock::ListItem {
                    marker: "• ".into(),
                    text: RichText::plain("first continued"),
                },
                MdBlock::ListItem {
                    marker: "• ".into(),
                    text: RichText::plain("second"),
                },
                MdBlock::ListItem {
                    marker: "1. ".into(),
                    text: RichText::plain("alpha"),
                },
                MdBlock::ListItem {
                    marker: "2. ".into(),
                    text: RichText::plain("beta"),
                },
            ]
        );
    }

    #[test]
    fn keeps_snake_case_literal_and_tracks_utf16_offsets() {
        let rt = parse_inline(
            "🚀 call foo_bar with `x` and **bold** and ~~old~~ and [docs](https://example.com)",
        );
        assert_eq!(rt.text, "🚀 call foo_bar with x and bold and old and docs");
        let kinds: Vec<(SpanKind, String)> = rt
            .spans
            .iter()
            .map(|&sp| (sp.kind, slice_utf16(&rt.text, sp)))
            .collect();
        assert_eq!(
            kinds,
            vec![
                (SpanKind::Code, "x".into()),
                (SpanKind::Bold, "bold".into()),
                (SpanKind::Strike, "old".into()),
                (SpanKind::Link, "docs".into()),
            ]
        );
    }

    #[test]
    fn nested_bold_italic_and_code_inside_bold_keep_both_spans() {
        let rt = parse_inline("**bold *em* and `c`** and ***bi***");
        assert_eq!(rt.text, "bold em and c and bi");
        let kinds: Vec<(SpanKind, String)> = rt
            .spans
            .iter()
            .map(|&sp| (sp.kind, slice_utf16(&rt.text, sp)))
            .collect();
        assert_eq!(
            kinds,
            vec![
                (SpanKind::Bold, "bold em and c".into()),
                (SpanKind::Italic, "em".into()),
                (SpanKind::Code, "c".into()),
                (SpanKind::BoldItalic, "bi".into()),
            ]
        );
    }

    #[test]
    fn unclosed_delimiters_and_multi_backtick_code_do_not_panic() {
        let rt = parse_inline(r"a * b ``use `tick` here`` \*lit\* **unclosed");
        assert_eq!(rt.text, "a * b use `tick` here *lit* **unclosed");
        assert_eq!(rt.spans.len(), 1);
        assert_eq!(rt.spans[0].kind, SpanKind::Code);
        assert_eq!(slice_utf16(&rt.text, rt.spans[0]), "use `tick` here");
    }

    #[test]
    fn table_keeps_header_and_inline_cells() {
        let md = "| Name | Value |\n| :--- | ---: |\n| 🚀 **x** | `42` |\n| y | 7 |";
        assert_eq!(
            parse(md),
            vec![MdBlock::Table {
                align: vec![Align::Left, Align::Right],
                rows: vec![
                    vec![RichText::plain("Name"), RichText::plain("Value")],
                    vec![parse_inline("🚀 **x**"), parse_inline("`42`")],
                    vec![RichText::plain("y"), RichText::plain("7")],
                ],
            }]
        );
    }

    #[test]
    fn table_splits_only_structural_pipes() {
        let blocks = parse(
            r"a\|b | `c|d`
--- | :---:
``x`|y`` | z\|
left\\| `open
`a\|b` | end",
        );
        let [MdBlock::Table { align, rows }] = blocks.as_slice() else {
            panic!("expected table")
        };
        assert_eq!(align, &[Align::Left, Align::Center]);
        assert_eq!(rows[0], [RichText::plain("a|b"), parse_inline("`c|d`")]);
        assert_eq!(rows[1], [parse_inline("``x`|y``"), RichText::plain("z|")]);
        assert_eq!(
            rows[2],
            [RichText::plain("left\\"), RichText::plain("`open")]
        );
        assert_eq!(rows[3], [parse_inline("`a|b`"), RichText::plain("end")]);
    }

    #[test]
    fn table_normalizes_width_and_respects_block_boundaries() {
        let blocks = parse(
            "intro\na|b|c\n---|---|---\nx|y\nx||z|extra\nafter\n\n| h |\n| --- |\n# next | heading",
        );
        let [
            MdBlock::Paragraph(before),
            MdBlock::Table { rows, .. },
            MdBlock::Paragraph(after),
            MdBlock::Table { rows: header, .. },
            MdBlock::Heading { .. },
        ] = blocks.as_slice()
        else {
            panic!("{blocks:?}")
        };
        assert_eq!(before.text, "intro");
        assert_eq!(after.text, "after");
        assert_eq!(header.len(), 1);
        assert_eq!(
            rows[1],
            [
                RichText::plain("x"),
                RichText::plain("y"),
                RichText::plain("")
            ]
        );
        assert_eq!(
            rows[2],
            [
                RichText::plain("x"),
                RichText::plain(""),
                RichText::plain("z")
            ]
        );
    }

    #[test]
    fn table_requires_matching_delimiters_outside_fences() {
        for md in [
            "a|b\n---|---|---",
            "a|b\n---|::",
            "a|b\n---|--x",
            "```\na|b\n---|---\n```",
            "text\n---",
        ] {
            assert!(!parse(md).iter().any(|b| matches!(b, MdBlock::Table { .. })));
        }
        assert!(matches!(
            parse("a|b\n---|---").as_slice(),
            [MdBlock::Table { .. }]
        ));
    }

    #[test]
    fn table_limits_synthetic_cells_without_losing_remaining_lines() {
        let md = format!(
            "{}h\n{}---\n{}last|line",
            "h|".repeat(255),
            "---|".repeat(255),
            "x|y\n".repeat(256)
        );
        let blocks = parse(&md);
        let [MdBlock::Table { rows, .. }, MdBlock::Paragraph(rest)] = blocks.as_slice() else {
            panic!("expected bounded table then prose")
        };
        assert!((rows.len() - 1) * 254 <= 4096);
        assert_eq!(rows.len() - 1 + rest.text.matches("x|y").count(), 256);
        assert!(rest.text.ends_with("last|line"));
    }
    /// The synthetic-cell budget is per RESPONSE, not per table: three
    /// tables each just under the limit must not triple the padding.
    #[test]
    fn table_padding_budget_is_per_response_not_per_table() {
        // 100 columns; each "x|y" row pads 98 empty cells. A single table
        // stops at ~41 rows; three tables would pad ~12,000 on a per-table
        // budget, ~4,000 on a per-response one.
        let one = format!(
            "{}{}{}{}{}",
            vec!["h"; 100].join("|"),
            nl(),
            vec!["---"; 100].join("|"),
            nl(),
            format!("x|y{}", nl()).repeat(300)
        );
        let blocks = parse(&one.repeat(3));
        let padded: usize = blocks
            .iter()
            .map(|b| match b {
                MdBlock::Table { rows, .. } => rows
                    .iter()
                    .map(|r| r.iter().filter(|c| c.text.is_empty()).count())
                    .sum(),
                _ => 0,
            })
            .sum();
        assert!(padded <= 4096, "padded cells across the response: {padded}");
        // And the lines that overflowed are not lost: they are prose.
        assert!(
            blocks.iter().any(|b| matches!(b, MdBlock::Paragraph(_))),
            "overflow became paragraphs"
        );
    }

    fn nl() -> char {
        char::from(10)
    }

    /// A backslash before a MULTIBYTE character: the delimiter scanner
    /// used to skip two bytes after a backslash, landing mid-character and
    /// panicking on the slice. Found by review of the table parser, which
    /// splits a row into cells and so reaches the scanner more often.
    #[test]
    fn a_backslash_before_a_multibyte_char_does_not_panic() {
        let bs = char::from(92u8);
        let md = format!(
            "x | y{nl}---|---{nl}*a{bs}{bs}é* | *b{bs}{bs}日*",
            nl = char::from(10)
        );
        let blocks = parse(&md);
        let [MdBlock::Table { rows, .. }] = blocks.as_slice() else {
            panic!("expected a table")
        };
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0][0].text, "x");
        assert!(rows[1][0].text.contains('é') && rows[1][1].text.contains('日'));
    }

    /// The same scanner, outside a table: a lone paragraph.
    #[test]
    fn emphasis_scanning_past_a_backslashed_multibyte_char_is_safe() {
        let blocks = parse("*a\\é* and *b\\日*");
        let [MdBlock::Paragraph(p)] = blocks.as_slice() else {
            panic!("expected a paragraph")
        };
        assert!(p.text.contains('é') && p.text.contains('日'));
    }
}
