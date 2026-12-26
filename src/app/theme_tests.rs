//! The window palettes as a spec: what makes a header strip right for
//! a chat window, stated so a change to the colours is a decision.
use super::{DARK, HIGH_CONTRAST, LIGHT, Rgba};

/// WCAG relative luminance, on the sRGB curve.
fn luminance(c: Rgba) -> f32 {
    let f = |v: u8| {
        let v = v as f32 / 255.0;
        if v <= 0.03928 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * f(c.0) + 0.7152 * f(c.1) + 0.0722 * f(c.2)
}

/// WCAG contrast ratio: 1 (same) to 21 (black on white).
fn contrast(a: Rgba, b: Rgba) -> f32 {
    let (la, lb) = (luminance(a), luminance(b));
    (la.max(lb) + 0.05) / (la.min(lb) + 0.05)
}

/// Saturation, 0 (grey) to 1 (fully saturated), in HSV terms.
fn saturation(c: Rgba) -> f32 {
    let (r, g, b) = (c.0 as f32, c.1 as f32, c.2 as f32);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    if max == 0.0 { 0.0 } else { (max - min) / max }
}

/// The header is a strip of the window's chrome, not a brand: it sits
/// a step off the paper (so the eye sees where it ends), in the paper's
/// own family (no saturated accent competing with the transcript's
/// frames), and its text reads on it at WCAG AA (4.5:1) at least.
#[test]
fn the_header_is_a_quiet_step_off_the_paper_its_text_readable() {
    for (name, t) in [("LIGHT", LIGHT), ("DARK", DARK)] {
        let paper_gap = (luminance(t.header) - luminance(t.paper)).abs();
        assert!(
            paper_gap > 0.01,
            "{name}: the header ({:?}) is not a step off the paper ({:?})",
            t.header,
            t.paper
        );
        assert!(
            saturation(t.header) < 0.25,
            "{name}: the header {:?} is an accent ({:.2} saturated); the transcript's frames are the colour",
            t.header,
            saturation(t.header)
        );
        let c = contrast(t.header_text, t.header);
        assert!(
            c >= 4.5,
            "{name}: header text {:?} on {:?} is {c:.2}:1, under AA",
            t.header_text,
            t.header
        );
    }
}

/// The High Contrast palette is the user's, not ours: it is not held to
/// the taste above, only to being readable - which the system colours
/// guarantee. This pins that it is NOT restyled along with the others.
#[test]
fn high_contrast_keeps_its_system_header() {
    assert_eq!(HIGH_CONTRAST.header, Rgba(0, 0, 255, 255));
    assert!(contrast(HIGH_CONTRAST.header_text, HIGH_CONTRAST.header) >= 4.5);
}

/// The switch is `RHO_WIN32_SOFTWARE=1`, exactly - absent, empty, or
/// any other value means hardware. The harness's safety depends on the
/// "1" being the only spelling that counts.
#[test]
fn software_rendering_is_opt_in_by_exactly_one() {
    for (v, want) in [
        (Some("1"), true),
        (Some(""), false),
        (Some("true"), false),
        (Some("0"), false),
        (None, false),
    ] {
        assert_eq!(
            super::software_rendering_for(v),
            want,
            "RHO_WIN32_SOFTWARE={v:?}"
        );
    }
}
